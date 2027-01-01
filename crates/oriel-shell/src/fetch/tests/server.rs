use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Mutex, OnceLock},
    thread::{self, JoinHandle},
};

pub const LARGE: usize = 8 * 1024 * 1024;
pub const MAX: usize = 32 * 1024 * 1024;

pub fn body() -> &'static [u8] {
    static DATA: OnceLock<Vec<u8>> = OnceLock::new();
    DATA.get_or_init(|| (0..MAX).map(|i| (i ^ (i >> 9) ^ (i >> 19)) as u8).collect())
}

#[derive(Clone, Copy, Debug)]
pub enum Reply {
    Normal,
    Full,
    WrongRange,
    WrongSize,
    Changed,
    Headers(&'static [u8]),
    NoHeaders,
    BrokenChunks,
    Signed(usize),
    Cut,
    Slow,
    SlowCut,
    Stall,
    Unknown,
    Weak,
    Status(u32, &'static str),
}

#[derive(Clone)]
pub struct Request {
    pub target: String,
    pub ranged: bool,
    pub range: Range<usize>,
    pub conditional: bool,
    pub open_end: bool,
}

pub struct Server {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<Request>>>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    pub fn new(
        size: usize,
        reply: impl Fn(usize, &Request) -> Reply + Send + Sync + 'static,
    ) -> Self {
        body();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = requests.clone();
        let worker = thread::spawn(move || {
            thread::scope(|scope| {
                for stream in listener.incoming() {
                    let mut stream = stream.unwrap();
                    let Some(request) = parse(&stream, size) else {
                        break;
                    };
                    let mut seen = log.lock().unwrap();
                    let choice = reply(seen.len(), &request);
                    seen.push(request.clone());
                    scope.spawn(move || {
                        // A rejected extra range, cancellation or a short first read closes early.
                        let _ = respond(&mut stream, size, request.range, choice);
                    });
                }
            })
        });
        Self {
            addr,
            requests,
            worker: Some(worker),
        }
    }

    pub fn url(&self) -> String {
        format!("http://{}/private-canary/blob.bin?query-canary", self.addr)
    }

    pub fn seen(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = TcpStream::connect(self.addr);
        self.worker.take().unwrap().join().unwrap();
    }
}

fn parse(stream: &TcpStream, size: usize) -> Option<Request> {
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    let mut lines = BufReader::new(stream).lines();
    let first = lines.next()?.ok()?;
    assert!(first.starts_with("GET ") && first.ends_with(" HTTP/1.1"));
    let mut range = None;
    let mut conditional = false;
    let mut identity = false;
    let mut curl = false;
    for line in lines {
        let line = line.ok()?.to_ascii_lowercase();
        if line.is_empty() {
            break;
        }
        assert!(!["authorization:", "cookie:", "referer:"]
            .iter()
            .any(|s| line.starts_with(s)));
        curl |= line.starts_with("user-agent: curl/");
        identity |= line == "accept-encoding: identity";
        if line.starts_with("if-range:") {
            assert!(line == "if-range: \"tag-canary\"");
            conditional = true;
        }
        if let Some(value) = line.strip_prefix("range: bytes=") {
            let (start, end) = value.split_once('-').unwrap();
            range = Some((start.parse().unwrap(), end.parse::<usize>().ok()));
        }
    }
    assert!(curl || identity);
    let (start, end) = range.unwrap_or((0, None));
    Some(Request {
        target: first.split_whitespace().nth(1).unwrap().to_owned(),
        ranged: range.is_some(),
        range: start..end.map_or(size, |v| v + 1),
        conditional,
        open_end: end.is_none(),
    })
}

fn respond(
    stream: &mut TcpStream,
    size: usize,
    range: Range<usize>,
    reply: Reply,
) -> std::io::Result<()> {
    use Reply::*;
    match reply {
        NoHeaders => {
            use std::io::Read;
            let _ = stream.read(&mut [0]);
            return Ok(());
        }
        BrokenChunks => {
            return stream.write_all(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n4\r\ndata\r\n"
            );
        }
        Signed(n) => {
            return write!(
                stream,
                "HTTP/1.1 302 Found\r\nLocation: /file?{n}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
        _ => {}
    }
    if let Status(code, headers) = reply {
        return write!(
            stream,
            "HTTP/1.1 {code} Test\r\nConnection: close\r\n{headers}Content-Length: 0\r\n\r\n"
        );
    }
    if matches!(reply, Unknown) {
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nConnection: close\r\nETag: \"tag-canary\"\r\n\r\n"
        )?;
        return stream.write_all(&body()[..size]);
    }
    let full = matches!(reply, Full);
    let range = if full { 0..size } else { range };
    if full {
        write!(stream, "HTTP/1.1 200 OK\r\n")?;
    } else {
        let start = range.start + usize::from(matches!(reply, WrongRange));
        let total = size + usize::from(matches!(reply, WrongSize));
        write!(
            stream,
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{total}\r\n",
            range.end - 1
        )?;
    }
    let tag = match reply {
        Changed => "\"new\"",
        Weak => "W/\"tag-canary\"",
        _ => "\"tag-canary\"",
    };
    if let Headers(bytes) = reply {
        stream.write_all(bytes)?;
    }
    write!(
        stream,
        "Connection: close\r\nETag: {tag}\r\nContent-Length: {}\r\n\r\n",
        range.len()
    )?;
    if matches!(reply, Stall) {
        use std::io::Read;
        let _ = stream.read(&mut [0]);
        return Ok(());
    }
    if matches!(reply, WrongRange | WrongSize | Changed) && size == LARGE {
        return stream.write_all(&vec![0; range.len()]);
    }
    if matches!(reply, Slow | SlowCut) {
        let end = if matches!(reply, SlowCut) {
            range.end.min(range.start + 3 * 8192)
        } else {
            range.end
        };
        for start in (range.start..end).step_by(8192) {
            thread::sleep(Duration::from_millis(100));
            stream.write_all(&body()[start..end.min(start + 8192)])?;
        }
        return Ok(());
    }
    let end = if matches!(reply, Cut) {
        if size == LARGE {
            range.start + range.len() / 2
        } else {
            range.end.min(800_000.max(range.start))
        }
    } else {
        range.end
    };
    let mut start = range.start;
    while start < end {
        let local = start % MAX;
        let len = (end - start).min(MAX - local);
        stream.write_all(&body()[local..local + len])?;
        start += len;
    }
    Ok(())
}

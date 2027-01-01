use super::*;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::windows::fs::MetadataExt,
    process::Command,
};
use windows::{core::w, Win32::System::LibraryLoader::GetModuleHandleW};

const SIZE: usize = 1024 * 1024;
const HALF: usize = SIZE / 2;

fn bytes() -> Vec<u8> {
    (0..SIZE).map(|i| (i ^ (i >> 9)) as u8).collect()
}

struct Server {
    port: u16,
    offsets: Arc<Mutex<Vec<usize>>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    fn new(stall: bool, changed: bool) -> Self {
        let socket = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let offsets = Arc::new(Mutex::new(Vec::new()));
        let quit = stop.clone();
        let seen = offsets.clone();
        let worker = thread::spawn(move || {
            for stream in socket.incoming() {
                if quit.load(Ordering::Acquire) {
                    break;
                }
                let mut stream = stream.unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(12)))
                    .unwrap();
                let first = seen.lock().unwrap().is_empty();
                let _ = serve(&mut stream, &seen, first && stall, changed);
            }
        });
        Self {
            port,
            stop,
            offsets,
            worker: Some(worker),
        }
    }

    fn url(&self) -> String {
        format!("http:{}127.0.0.1:{}/data?{CANARY}", "//", self.port)
    }

    fn request(&self, f: &Fixture, id: u64) -> Request {
        Request {
            url: self.url(),
            site: Some("portal.test".into()),
            ..f.request(id)
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        self.worker.take().unwrap().join().unwrap();
    }
}

fn serve(
    stream: &mut TcpStream,
    seen: &Mutex<Vec<usize>>,
    stall: bool,
    changed: bool,
) -> io::Result<()> {
    let mut offset = None;
    for line in BufReader::new(&*stream).lines() {
        let line = line?.to_ascii_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(range) = line.strip_prefix("range: bytes=") {
            offset = range
                .split('-')
                .next()
                .and_then(|n| n.parse::<usize>().ok());
        }
    }
    let Some(start) = offset else { return Ok(()) };
    seen.lock().unwrap().push(start);
    let tag = if changed { "second" } else { "first" };
    write!(stream, "HTTP/1.1 206 Partial Content\r\nContent-Disposition: attachment; filename=payload.bin\r\nContent-Range: bytes {start}-{}/{SIZE}\r\nContent-Length: {}\r\nETag: \"{tag}\"\r\nConnection: close\r\n\r\n", SIZE-1, SIZE-start)?;
    let body = bytes();
    if stall {
        stream.write_all(&body[..HALF - 1])?;
        // Release the final byte after the checkpoint interval.
        thread::sleep(Duration::from_millis(2150));
        stream.write_all(&body[HALF - 1..HALF])?;
        let _ = stream.read(&mut [0]);
    } else {
        stream.write_all(&body[start..])?;
    }
    Ok(())
}

fn open(f: &Fixture) -> Queue {
    Queue::open(f.paths.clone(), Config::default()).unwrap()
}

fn paused(f: &Fixture, server: &Server) -> PathBuf {
    let mut q = open(f);
    q.submit(server.request(f, 1)).unwrap();
    wait(|| q.snapshot()[0].progress.downloaded > 0);
    q.pause(1).unwrap();
    q.shutdown().unwrap();
    let q = open(f);
    assert_eq!(q.snapshot()[0].phase, Phase::Paused);
    let part = q.state.lock().unwrap().tasks[0].part();
    assert_ne!(part.metadata().unwrap().file_attributes() & 2, 0);
    part
}

fn verify(f: &Fixture, q: &Queue) {
    wait(|| q.snapshot()[0].phase == Phase::Complete);
    let path = f.dir.path().join("payload.bin");
    assert!(fs::read(&path).unwrap() == bytes());
    assert_eq!(path.metadata().unwrap().file_attributes() & 2, 0);
    let source = oriel_downloads::read_source(&path).unwrap();
    assert!(source.marked && source.site().is_none());
}

#[test]
fn same_name_and_existing_file_all_survive() {
    let f = Fixture::new();
    let server = Server::new(false, false);
    let mut q = open(&f);
    fs::write(f.dir.path().join("payload.bin"), b"keep").unwrap();
    for id in [1, 1, 2] {
        q.submit(server.request(&f, id)).unwrap();
    }
    wait(|| {
        q.snapshot()
            .iter()
            .filter(|t| t.phase == Phase::Complete && !t.pending_copy)
            .count()
            == 2
    });
    assert_eq!(fs::read(f.dir.path().join("payload.bin")).unwrap(), b"keep");
    for name in ["payload (1).bin", "payload (2).bin"] {
        assert!(fs::read(f.dir.path().join(name)).unwrap() == bytes());
    }
    assert_eq!(*server.offsets.lock().unwrap(), [0, 0]);
    let journal = fs::read_to_string(f.paths.downloader_queue()).unwrap();
    assert!(!journal.contains("link") && !journal.contains("resume") && !journal.contains(CANARY));
}

#[test]
fn cancel_while_writing_and_after_pause_removes_only_owned_parts() {
    for pause in [false, true] {
        let f = Fixture::new();
        let server = Server::new(true, false);
        let mut q = open(&f);
        q.submit(server.request(&f, 1)).unwrap();
        wait(|| q.snapshot()[0].progress.downloaded > 0);
        let part = q.state.lock().unwrap().tasks[0].part();
        assert!(part.is_file());
        if pause {
            q.pause(1).unwrap();
            q.shutdown().unwrap();
            q = open(&f);
        }
        q.cancel(1).unwrap();
        wait(|| q.snapshot().is_empty());
        assert!(!part.exists());
        assert!(!fs::read_to_string(f.paths.downloader_queue())
            .unwrap()
            .contains("link"));
    }
}

#[test]
fn short_and_replaced_parts_restart_without_touching_a_replacement() {
    for replace in [true, false] {
        let f = Fixture::new();
        let server = Server::new(true, false);
        let part = paused(&f, &server);
        if replace {
            let len = fs::metadata(&part).unwrap().len();
            fs::rename(&part, part.with_extension("saved")).unwrap();
            fs::write(&part, vec![77u8; len as usize]).unwrap();
        } else {
            File::options()
                .write(true)
                .open(&part)
                .unwrap()
                .set_len(1)
                .unwrap();
        }
        let mut q = open(&f);
        q.resume(1).unwrap();
        verify(&f, &q);
        assert_eq!(*server.offsets.lock().unwrap(), [0, 0]);
        if replace {
            assert!(fs::read(part).unwrap().iter().all(|b| *b == 77));
        }
    }
}

#[test]
fn replacement_link_must_prove_version_before_writing() {
    for changed in [false, true] {
        let f = Fixture::new();
        let server = Server::new(true, false);
        let part = paused(&f, &server);
        let before = fs::read(&part).unwrap();
        let next = Server::new(false, changed);
        let mut q = open(&f);
        q.replace_link(1, &next.url()).unwrap();
        if changed {
            wait(|| q.snapshot()[0].phase == Phase::Failed(Failure::Changed));
            assert!(fs::read(&part).unwrap() == before);
            q.restart(1).unwrap();
        }
        verify(&f, &q);
        assert_eq!(next.offsets.lock().unwrap()[0], before.len());
    }
}

#[test]
fn isolated_process() {
    let root = std::env::current_dir().unwrap();
    if !oriel_core::test_root::is_run_path(&root) {
        return;
    }
    let paths = AppPaths::from_local_app_data(&root);
    if !paths.downloader_queue().exists() {
        // SAFETY: the static DLL name is terminated; no handle ownership is transferred.
        let loaded = || unsafe { GetModuleHandleW(w!("winhttp.dll")).is_ok() };
        assert!(!loaded());
        let q = Queue::open(paths.clone(), Config::default()).unwrap();
        assert!(q.state.lock().unwrap().driver.is_none());
        assert!(q.snapshot().is_empty() && !paths.data.exists());
        assert!(!loaded());
        return;
    }
    let q = Queue::open(paths, Config::default()).unwrap();
    wait(|| q.state.lock().unwrap().tasks[0].size == HALF as u64);
    fs::write(root.join("ready"), []).unwrap();
    wait(|| root.join("exit").exists());
    // Simulate a process disappearing without running Queue::drop.
    std::process::exit(0);
}

fn child(f: &Fixture) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .current_dir(f.dir.path())
        .args(["--exact", "tests::live::isolated_process"]);
    command
}

#[test]
fn idle_process_never_loads_winhttp_or_starts_a_worker() {
    let f = Fixture::new();
    assert!(child(&f).status().unwrap().success());
}

#[test]
fn other_process_takes_over_only_after_exit_and_requests_only_the_gap() {
    let f = Fixture::new();
    let server = Server::new(true, false);
    let mut seed = f.queue(&Fake::default());
    seed.submit(server.request(&f, 1)).unwrap();
    seed.shutdown().unwrap();
    let mut owner = child(&f).spawn().unwrap();
    wait(|| f.dir.path().join("ready").exists());
    let q = open(&f);
    assert!(!q.is_owner());
    assert_eq!(*server.offsets.lock().unwrap(), [0]);
    let raw = fs::read_to_string(f.paths.downloader_queue()).unwrap();
    assert!(!raw.contains(CANARY));
    fs::write(f.dir.path().join("exit"), []).unwrap();
    assert!(owner.wait().unwrap().success());
    wait(|| q.is_owner());
    verify(&f, &q);
    assert_eq!(*server.offsets.lock().unwrap(), [0, HALF]);
}

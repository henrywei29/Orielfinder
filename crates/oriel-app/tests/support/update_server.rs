//! Minimal in-process 127.0.0.1 HTTP server for isolated M10.4 update UI/auto-check tests.
#![allow(dead_code)]

use std::{
    collections::{HashMap, VecDeque},
    io::{Read, Write},
    net::TcpListener,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

#[derive(Clone)]
pub enum Reply {
    Ok {
        body: Vec<u8>,
        content_type: &'static str,
    },
    DropMidway {
        partial: Vec<u8>,
        declared_len: u64,
    },
    Held {
        body: Vec<u8>,
        release: Arc<AtomicBool>,
    },
    Status(u16),
}

pub struct LocalUpdateServer {
    pub port: u16,
    stop: Arc<AtomicBool>,
    queues: Arc<Mutex<HashMap<String, VecDeque<Reply>>>>,
    defaults: Arc<Mutex<HashMap<String, Reply>>>,
    hits: Arc<AtomicUsize>,
    path_hits: Arc<Mutex<HashMap<String, usize>>>,
}

impl LocalUpdateServer {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let queues: Arc<Mutex<HashMap<String, VecDeque<Reply>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let defaults: Arc<Mutex<HashMap<String, Reply>>> = Arc::new(Mutex::new(HashMap::new()));
        let hits = Arc::new(AtomicUsize::new(0));
        let path_hits: Arc<Mutex<HashMap<String, usize>>> = Arc::new(Mutex::new(HashMap::new()));

        let stop_bg = stop.clone();
        let queues_bg = queues.clone();
        let defaults_bg = defaults.clone();
        let hits_bg = hits.clone();
        let path_hits_bg = path_hits.clone();
        thread::spawn(move || {
            while !stop_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let queues = queues_bg.clone();
                        let defaults = defaults_bg.clone();
                        let hits = hits_bg.clone();
                        let path_hits = path_hits_bg.clone();
                        thread::spawn(move || {
                            // Windows inherits the listener's nonblocking mode. Wait for the
                            // request even when accept wins the race with the client's send.
                            stream.set_nonblocking(false).unwrap();
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                            let mut buf = [0u8; 4096];
                            let Ok(n) = stream.read(&mut buf) else {
                                return;
                            };
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let path = req
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .unwrap_or("/")
                                .to_owned();
                            hits.fetch_add(1, Ordering::Relaxed);
                            *path_hits.lock().unwrap().entry(path.clone()).or_insert(0) += 1;

                            let reply = queues
                                .lock()
                                .unwrap()
                                .get_mut(&path)
                                .and_then(VecDeque::pop_front)
                                .or_else(|| defaults.lock().unwrap().get(&path).cloned());

                            // Let a test close Settings while a real request is in flight.
                            let reply = match reply {
                                Some(Reply::Held { body, release }) => {
                                    let deadline =
                                        std::time::Instant::now() + Duration::from_secs(20);
                                    while !release.load(Ordering::Acquire) {
                                        if std::time::Instant::now() >= deadline {
                                            return;
                                        }
                                        thread::sleep(Duration::from_millis(10));
                                    }
                                    Some(Reply::Ok {
                                        body,
                                        content_type: "application/octet-stream",
                                    })
                                }
                                other => other,
                            };
                            match reply {
                                Some(Reply::Held { .. }) => unreachable!(),
                                Some(Reply::Ok { body, content_type }) => {
                                    let hdr = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                        body.len()
                                    );
                                    let _ = stream.write_all(hdr.as_bytes());
                                    let _ = stream.write_all(&body);
                                }
                                Some(Reply::DropMidway {
                                    partial,
                                    declared_len,
                                }) => {
                                    let hdr = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Length: {declared_len}\r\nConnection: close\r\n\r\n"
                                    );
                                    let _ = stream.write_all(hdr.as_bytes());
                                    let _ = stream.write_all(&partial);
                                    let _ = stream.flush();
                                }
                                Some(Reply::Status(code)) => {
                                    let hdr = format!(
                                        "HTTP/1.1 {code} Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                    );
                                    let _ = stream.write_all(hdr.as_bytes());
                                }
                                None => {
                                    let _ = stream.write_all(
                                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                    );
                                }
                            }
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            port,
            stop,
            queues,
            defaults,
            hits,
            path_hits,
        }
    }

    pub fn set_default(&self, path: &str, reply: Reply) {
        self.defaults.lock().unwrap().insert(path.to_owned(), reply);
    }

    pub fn push_once(&self, path: &str, reply: Reply) {
        self.queues
            .lock()
            .unwrap()
            .entry(path.to_owned())
            .or_default()
            .push_back(reply);
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub fn total_hits(&self) -> usize {
        self.hits.load(Ordering::Relaxed)
    }

    pub fn hits_for(&self, path: &str) -> usize {
        *self.path_hits.lock().unwrap().get(path).unwrap_or(&0)
    }
}

impl Drop for LocalUpdateServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

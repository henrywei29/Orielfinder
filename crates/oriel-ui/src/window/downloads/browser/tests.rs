use super::super::Notice;
use super::*;
use crate::pane::ops::ShellBackend;
use oriel_core::{settings::KEY_DOWNLOAD_EXCLUDED_JSON, test_root::TestDir};
use oriel_downloader::Phase;
use oriel_downloads::{Rule, Rules, Service};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    sync::atomic::{AtomicU64, AtomicUsize, Ordering},
    thread::{self, JoinHandle},
    time::Instant,
};

static NEXT_TEST_PIPE: AtomicUsize = AtomicUsize::new(1);

const PAYLOAD_LEN: usize = 64 * 1024;
const HALF_LEN: usize = PAYLOAD_LEN / 2;
const CANARIES: [&str; 6] = [
    "canary-url-query-8b",
    "canary-final-token-8b",
    "canary-page-secret-8b",
    "canary-cookie-name-8b",
    "canary-cookie-val-8b",
    "canary-agent-8b",
];

#[test]
fn form_decode_rejects_bad_fields_and_base64() {
    let mut valid = json!({"form":{
        "type":"application/x-www-form-urlencoded", "origin":"https://portal.test", "body":"YWJjAA=="
    }});
    assert!(take_form(&mut valid).unwrap().is_some());
    for (key, value) in [
        ("type", json!("text/plain\r\nRange: bytes=0-")),
        ("type", json!("not a MIME")),
        ("type", json!("multipart/form-data")),
        ("origin", json!("https://例.test")),
        ("origin", json!(12)),
        ("body", json!("not base64")),
        ("body", json!("aaaa====")),
        ("body", json!("a".repeat(4 * 1024 * 1024))),
    ] {
        let mut message = json!({"form":{"type":"text/plain","origin":"","body":""}});
        message["form"][key] = value;
        assert!(
            take_form(&mut message).is_err(),
            "unexpectedly accepted bad {key}"
        );
    }
    assert!(take_form(&mut json!({"form":null})).is_err());
    assert!(take_form(&mut json!({})).unwrap().is_none());
    assert_eq!(decode_form_body("YWJjAA==").unwrap().as_slice(), b"abc\0");
    assert!(decode_form_body("").unwrap().is_empty());
}

fn sample_bytes() -> Vec<u8> {
    (0..PAYLOAD_LEN)
        .map(|i| ((i * 31) ^ (i >> 7) ^ 0x5a) as u8)
        .collect()
}

#[derive(Clone, Copy)]
enum Mode {
    Full,
    AwaitDisconnect,
    Half,
    Hang,
    MismatchSize,
    OneTime { used_prefix: &'static str },
}

struct SiteState {
    mode: Mode,
    required_cookie: Option<String>,
    requests: usize,
    disconnected: bool,
}

struct FakeSite {
    port: u16,
    state: Arc<Mutex<SiteState>>,
    stop: Arc<AtomicBool>,
    release_hang: Arc<(Mutex<bool>, std::sync::Condvar)>,
    worker: Option<JoinHandle<()>>,
}

impl FakeSite {
    fn new(mode: Mode) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(SiteState {
            mode,
            required_cookie: None,
            requests: 0,
            disconnected: false,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let release_hang = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let s = state.clone();
        let quit = stop.clone();
        let hang = release_hang.clone();
        let worker = thread::spawn(move || {
            for stream in listener.incoming() {
                if quit.load(Ordering::Acquire) {
                    break;
                }
                if let Ok(mut stream) = stream {
                    let s = s.clone();
                    let hang = hang.clone();
                    thread::spawn(move || {
                        let _ = serve_http(&mut stream, &s, &hang);
                    });
                }
            }
        });
        Self {
            port,
            state,
            stop,
            release_hang,
            worker: Some(worker),
        }
    }

    fn require_cookie(&self, pair: String) {
        self.state.lock().unwrap().required_cookie = Some(pair);
    }

    fn set_mode(&self, mode: Mode) {
        self.state.lock().unwrap().mode = mode;
    }

    fn disconnected(&self) -> bool {
        self.state.lock().unwrap().disconnected
    }

    fn url(&self, leaf: &str) -> String {
        format!("http://127.0.0.1:{}/{leaf}?{}", self.port, CANARIES[0])
    }

    fn final_url(&self, leaf: &str) -> String {
        format!("http://127.0.0.1:{}/{leaf}?{}", self.port, CANARIES[1])
    }
}

impl Drop for FakeSite {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        *self.release_hang.0.lock().unwrap() = true;
        self.release_hang.1.notify_all();
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn serve_http(
    stream: &mut TcpStream,
    state: &Mutex<SiteState>,
    hang: &(Mutex<bool>, std::sync::Condvar),
) -> std::io::Result<()> {
    let mut range_start = 0usize;
    let mut cookie = String::new();
    let mut target = String::new();
    for line in BufReader::new(&*stream).lines() {
        let line = line?;
        if line.is_empty() {
            break;
        }
        if let Some(rest) = line.strip_prefix("GET /") {
            target = rest
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned();
        } else if let Some(r) = line
            .strip_prefix("Range: bytes=")
            .or_else(|| line.strip_prefix("range: bytes="))
        {
            range_start = r
                .split('-')
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
        } else if let Some(c) = line
            .strip_prefix("Cookie: ")
            .or_else(|| line.strip_prefix("cookie: "))
        {
            cookie = c.to_owned();
        }
    }
    let (mode, required) = {
        let mut s = state.lock().unwrap();
        s.requests += 1;
        (s.mode, s.required_cookie.clone())
    };
    if matches!(mode, Mode::Hang) {
        let (lock, cvar) = hang;
        let mut done = lock.lock().unwrap();
        while !*done {
            done = cvar
                .wait_timeout(done, Duration::from_millis(50))
                .unwrap()
                .0;
        }
        return Ok(());
    }
    if let Mode::OneTime { used_prefix } = mode {
        if target.starts_with(used_prefix) {
            return stream
                .write_all(b"HTTP/1.1 410 Gone\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    }
    if let Some(expected) = required {
        if cookie != expected {
            return stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 5\r\nConnection: close\r\n\r\nlogin",
            );
        }
    }
    let body = sample_bytes();
    let total = if matches!(mode, Mode::MismatchSize) {
        body.len() + 99
    } else {
        body.len()
    };
    write!(
        stream,
        "HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=server.bin\r\nContent-Range: bytes {range_start}-{}/{total}\r\nContent-Length: {}\r\nETag: \"v8b\"\r\nConnection: close\r\n\r\n",
        total - 1,
        total - range_start,
    )?;
    if matches!(mode, Mode::AwaitDisconnect) {
        // Leave the response incomplete so the HTTP client cannot reuse the connection.
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        match stream.read(&mut [0]) {
            Ok(0) => {}
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
            _ => return Ok(()),
        }
        state.lock().unwrap().disconnected = true;
        return Ok(());
    }
    let end = if matches!(mode, Mode::Half) {
        HALF_LEN
    } else {
        body.len()
    };
    if range_start < end {
        stream.write_all(&body[range_start..end])?;
    }
    Ok(())
}

enum LoopMsg {
    Direct(direct::Command),
    Inbox,
    SyncOrganizer,
    Stop(mpsc::Sender<()>),
}

struct TestEnv {
    paths: AppPaths,
    settings: Arc<Mutex<Settings>>,
    ready: Arc<AtomicBool>,
    tx: mpsc::Sender<LoopMsg>,
    last_decline: Arc<AtomicU64>,
    offer_wait: Duration,
    watch: Mutex<Watch>,
}

impl HostEnv for TestEnv {
    fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    fn destination(
        &self,
        page: Option<&str>,
        url: &str,
        last_url: Option<&str>,
    ) -> Option<(PathBuf, Option<String>)> {
        let settings = self.settings.lock().unwrap().clone();
        resolve_destination(
            &self.paths,
            &settings,
            super::super::folder,
            page,
            url,
            last_url,
        )
    }

    fn send(&self, command: direct::Command) -> bool {
        if let direct::Command::Decline(id, _) = &command {
            self.last_decline.store(*id, Ordering::Release);
        }
        self.tx.send(LoopMsg::Direct(command)).is_ok()
    }

    fn downloads_folder(&self) -> Option<PathBuf> {
        super::super::folder(&self.paths)
    }

    fn add_file(&self, _: Row) {
        panic!("only `BubbleEnv` expects such a file");
    }

    fn rows(&self) -> Vec<Row> {
        Vec::new()
    }

    fn watch(&self) -> &Mutex<Watch> {
        &self.watch
    }

    fn strings(&self) -> &'static Strings {
        crate::strings::for_language(oriel_core::language::Lang::En)
    }

    fn run(&self, _: &Row, _: BubbleAction) {
        panic!("without rows there is no button");
    }

    fn excluded_sites(&self) -> ExcludedSites {
        self.settings.lock().unwrap().download_excluded_sites()
    }

    fn set_excluded(&self, host: &str, excluded: bool) -> bool {
        let mut settings = self.settings.lock().unwrap();
        let mut sites = settings.download_excluded_sites();
        sites.set(host, excluded);
        settings.set_string(KEY_DOWNLOAD_EXCLUDED_JSON, &sites.to_json());
        true
    }

    fn turn_on_takeover(&self) -> bool {
        let mut settings = self.settings.lock().unwrap();
        settings.set_bool(KEY_DOWNLOAD_TAKEOVER, true);
        true
    }

    fn offer_timeout(&self) -> Duration {
        self.offer_wait
    }
}

struct Harness {
    dir: TestDir,
    env: Arc<TestEnv>,
    paths: AppPaths,
    pipe_name: String,
    exe: PathBuf,
    ready: Arc<AtomicBool>,
    settings: Arc<Mutex<Settings>>,
    organizer_snapshots: Arc<Mutex<Vec<oriel_downloads::Snapshot>>>,
    notices: Arc<Mutex<Vec<Notice>>>,
    lose_reply: Arc<AtomicBool>,
    last_decline: Arc<AtomicU64>,
    tx: Option<mpsc::Sender<LoopMsg>>,
    server: Option<pipe::Server>,
    worker: Option<JoinHandle<()>>,
}

impl Harness {
    fn new(settings: Settings, with_organizer: bool, offer_wait: Duration) -> Self {
        Self::start(settings, with_organizer, offer_wait, true)
    }

    fn start(settings: Settings, with_organizer: bool, offer_wait: Duration, bind: bool) -> Self {
        let dir = TestDir::new("downloads", "browser_8b");
        let paths = AppPaths::from_local_app_data(dir.path());
        fs::create_dir_all(paths.data.join("Downloads")).unwrap();
        let settings = Arc::new(Mutex::new(settings));
        let ready = Arc::new(AtomicBool::new(true));
        let organizer_snapshots = Arc::new(Mutex::new(Vec::new()));
        let notices = Arc::new(Mutex::new(Vec::new()));
        let lose_reply = Arc::new(AtomicBool::new(false));
        let last_decline = Arc::new(AtomicU64::new(0));
        let (tx, rx) = mpsc::channel::<LoopMsg>();
        let worker = Self::spawn_worker(
            paths.clone(),
            settings.clone(),
            organizer_snapshots.clone(),
            notices.clone(),
            with_organizer,
            tx.clone(),
            rx,
        );
        let pipe_name = format!(
            r"\\.\pipe\OrielTest.UiBrowser.{}.{}",
            std::process::id(),
            NEXT_TEST_PIPE.fetch_add(1, Ordering::Relaxed)
        );
        let exe = std::env::current_exe().unwrap();
        let env = Arc::new(TestEnv {
            paths: paths.clone(),
            settings: settings.clone(),
            ready: ready.clone(),
            tx: tx.clone(),
            last_decline: last_decline.clone(),
            offer_wait,
            watch: Mutex::new(Watch::new()),
        });
        let lost = lose_reply.clone();
        let handler = env.clone();
        let server = bind.then(|| {
            pipe::Server::bind(&pipe_name, exe.clone(), move |raw, stop| {
                let reply = handle_with_env(raw, stop, handler.as_ref());
                if lost.swap(false, Ordering::AcqRel) {
                    return Vec::new();
                }
                reply
            })
            .unwrap()
        });
        Self {
            dir,
            env,
            paths,
            pipe_name,
            exe,
            ready,
            settings,
            organizer_snapshots,
            notices,
            lose_reply,
            last_decline,
            tx: Some(tx),
            server,
            worker: Some(worker),
        }
    }

    fn spawn_worker(
        paths: AppPaths,
        settings: Arc<Mutex<Settings>>,
        organizer_snapshots: Arc<Mutex<Vec<oriel_downloads::Snapshot>>>,
        notices: Arc<Mutex<Vec<Notice>>>,
        with_organizer: bool,
        tx: mpsc::Sender<LoopMsg>,
        rx: mpsc::Receiver<LoopMsg>,
    ) -> JoinHandle<()> {
        thread::spawn(move || {
            let report = |notice| notices.lock().unwrap().push(notice);
            let service = if with_organizer {
                let s = settings.lock().unwrap().clone();
                let rules = s.download_rules();
                let wake_tx = tx.clone();
                Some(
                    Service::start(
                        paths.data.join("Downloads"),
                        paths.clone(),
                        rules,
                        7,
                        Arc::new(ShellBackend),
                        move || {
                            let _ = wake_tx.send(LoopMsg::SyncOrganizer);
                        },
                    )
                    .unwrap(),
                )
            } else {
                None
            };
            let mut direct = direct::Worker::default();
            if paths.downloader_queue().is_file() {
                let s = settings.lock().unwrap().clone();
                direct.dispatch_with(
                    &paths,
                    &s,
                    service.as_ref(),
                    direct::Command::Restore,
                    report,
                );
            }
            loop {
                match rx.recv_timeout(Duration::from_millis(40)) {
                    Ok(LoopMsg::Direct(cmd)) => {
                        let s = settings.lock().unwrap().clone();
                        direct.dispatch_with(&paths, &s, service.as_ref(), cmd, report);
                    }
                    Ok(LoopMsg::SyncOrganizer) => {
                        if let Some(svc) = &service {
                            let (tasks, _) = svc.snapshot();
                            *organizer_snapshots.lock().unwrap() = tasks;
                        }
                    }
                    Ok(LoopMsg::Inbox) => service.as_ref().unwrap().inbox().unwrap(),
                    Ok(LoopMsg::Stop(done)) => {
                        drop(direct);
                        if let Some(svc) = service {
                            let _ = svc.shutdown();
                        }
                        let _ = done.send(());
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let s = settings.lock().unwrap().clone();
                        direct.dispatch_with(
                            &paths,
                            &s,
                            service.as_ref(),
                            direct::Command::Tick,
                            report,
                        );
                        if let Some(svc) = &service {
                            let (tasks, _) = svc.snapshot();
                            if !tasks.is_empty() {
                                *organizer_snapshots.lock().unwrap() = tasks;
                            }
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        })
    }

    fn adopt(&self, body: &Value) -> &'static str {
        adopt(&mut body.clone(), self.env.as_ref())
            .map(|rx| rx.recv_timeout(REPLY_TIMEOUT).unwrap())
            .unwrap_or("none")
    }

    fn send_json(&self, body: &Value) -> Value {
        let reply = self.exchange(body).unwrap();
        json::from_slice(reply.as_bytes()).unwrap()
    }

    fn exchange(&self, body: &Value) -> Result<pipe::Payload, pipe::Error> {
        let raw = json::to_vec(body).unwrap();
        pipe::request_named(
            &self.pipe_name,
            &self.exe,
            &raw,
            Duration::from_millis(300),
            Duration::from_secs(7),
        )
    }

    fn restart_worker(&mut self, with_organizer: bool) {
        // Shutdown order matches downloads::shutdown: stop pipe server first, then stop queue.
        drop(self.server.take());
        if let Some(tx) = self.tx.take() {
            let (done_tx, done_rx) = mpsc::channel();
            let _ = tx.send(LoopMsg::Stop(done_tx));
            let _ = done_rx.recv_timeout(Duration::from_secs(3));
        }
        if let Some(w) = self.worker.take() {
            w.join().unwrap();
        }
        let (tx, rx) = mpsc::channel();
        self.worker = Some(Self::spawn_worker(
            self.paths.clone(),
            self.settings.clone(),
            self.organizer_snapshots.clone(),
            self.notices.clone(),
            with_organizer,
            tx.clone(),
            rx,
        ));
        self.tx = Some(tx.clone());
        let env = Arc::new(TestEnv {
            paths: self.paths.clone(),
            settings: self.settings.clone(),
            ready: self.ready.clone(),
            tx,
            last_decline: self.last_decline.clone(),
            offer_wait: OFFER_TIMEOUT,
            watch: Mutex::new(Watch::new()),
        });
        self.server = Some(
            pipe::Server::bind(&self.pipe_name, self.exe.clone(), move |raw, stop| {
                handle_with_env(raw, stop, env.as_ref())
            })
            .unwrap(),
        );
    }

    fn stop_all(&mut self) {
        drop(self.server.take());
        if let Some(tx) = self.tx.take() {
            let (done_tx, done_rx) = mpsc::channel();
            let _ = tx.send(LoopMsg::Stop(done_tx));
            let _ = done_rx.recv_timeout(Duration::from_secs(3));
        }
        if let Some(w) = self.worker.take() {
            w.join().unwrap();
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop_all();
    }
}

#[track_caller]
fn wait_until(mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for condition");
        thread::sleep(Duration::from_millis(15));
    }
}

fn scan_no_canaries(root: &Path) {
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            scan_no_canaries(&path);
            continue;
        }
        let bytes = fs::read(&path).unwrap();
        for canary in CANARIES {
            let wide: Vec<u8> = canary.encode_utf16().flat_map(u16::to_le_bytes).collect();
            for needle in [canary.as_bytes(), &wide] {
                assert!(
                    !bytes.windows(needle.len()).any(|w| w == needle),
                    "leaked {canary} in {}",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn adopt_checks_the_file_and_retries_sharing_conflicts() {
    let mut h = adoption_harness();
    let path = h.dir.path().join("picked.bin");
    fs::write(&path, b"one").unwrap();
    let mut msg = adoption(&path);
    msg["size"] = json!(2);
    assert_eq!(h.adopt(&msg), "busy");
    msg["size"] = json!(3);
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    assert_eq!(h.adopt(&msg), "busy");
    drop(file);
    assert_eq!(h.adopt(&msg), "adopted");
    assert_eq!(h.adopt(&msg), "adopted");
    assert_eq!(fs::read(&path).unwrap(), b"one");
    let data = fs::read(h.paths.downloader_queue()).unwrap();
    let queue: Value = json::from_slice(&data).unwrap();
    let tasks = queue["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["site"], "portal.test");
    assert!(tasks[0].get("link").is_none());
    h.stop_all();
    scan_no_canaries(h.dir.path());
}

fn adoption(path: &Path) -> Value {
    json!({"v":1,"browser":"chrome","type":"adopt","task":801,
        "url":"https://start.test/canary-url-query-8b",
        "final":"https://cdn.test/canary-final-token-8b",
        "page":"https://portal.test/canary-page-secret-8b","path":path,"size":3})
}

fn adoption_harness() -> Harness {
    let mut settings = Settings::default();
    settings.set_bool(KEY_DOWNLOAD_TAKEOVER, true);
    Harness::start(settings, false, OFFER_TIMEOUT, false)
}

#[test]
fn adopt_rejects_invalid_paths_and_excluded_addresses_even_if_asked() {
    let h = adoption_harness();
    let root = h.dir.path();
    let file = root.join("example.bin");
    fs::write(&file, b"one").unwrap();
    let mut paths = vec![
        root.to_owned(),
        root.join("gone.bin"),
        "relative.bin".into(),
        root.join("CON.bin"),
    ];
    let link = root.join("link.bin");
    if std::os::windows::fs::symlink_file(&file, &link).is_ok() {
        paths.push(link);
    } else {
        eprintln!("symlink fixture unavailable");
    }
    for path in paths {
        assert_eq!(h.adopt(&adoption(&path)), "none");
    }
    let mut msg = adoption(&file);
    msg["asked"] = json!(true);
    h.ready.store(false, Ordering::Release);
    assert_eq!(h.adopt(&msg), "none");
    h.ready.store(true, Ordering::Release);
    for host in ["start.test", "portal.test", "cdn.test"] {
        let mut sites = ExcludedSites::default();
        sites.set(host, true);
        h.settings
            .lock()
            .unwrap()
            .set_string(KEY_DOWNLOAD_EXCLUDED_JSON, &sites.to_json());
        assert_eq!(h.adopt(&msg), "none");
    }
    *h.settings.lock().unwrap() = Settings::default();
    assert_eq!(h.adopt(&msg), "none");
    assert!(!h.paths.downloader_queue().exists());
}

fn report_browser_download(h: &Harness, rule: &Rule, path: &Path) {
    use oriel_downloads::browser::{now_ms, Report};
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    fs::write(stream, "[ZoneTransfer]\nZoneId=3\n").unwrap();
    let id = oriel_downloads::file_id(&fs::File::open(path).unwrap()).unwrap();
    let now = now_ms();
    let msg = json!({"browser":"chrome","host":"portal.test","path":path,"size":3,"start":now-3000,"end":now});
    Report::parse(&msg)
        .unwrap()
        .submit(&h.paths, path.parent().unwrap(), rule)
        .unwrap();
    h.tx.as_ref().unwrap().send(LoopMsg::Inbox).unwrap();
    wait_until(|| {
        h.organizer_snapshots
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.id == id && s.finished && s.moved)
    });
}

#[test]
fn adopt_and_done_in_either_order_move_once() {
    for adopt_first in [true, false] {
        let dir = TestDir::new("downloads", "adopt_rule");
        let target = dir.path().join("target");
        fs::create_dir(&target).unwrap();
        let rule = Rule::new("portal.test", vec![target.clone()], true).unwrap();
        let mut rules = Rules::default();
        rules.add(rule.clone()).unwrap();
        let mut settings = Settings::default();
        settings.set_bool(KEY_DOWNLOAD_TAKEOVER, true);
        settings.set_bool("DownloadRulesEnabled", true);
        settings.set_string("DownloadRulesJson", &rules.to_json());
        let h = Harness::start(settings, true, OFFER_TIMEOUT, false);
        wait_until(|| h.paths.download_state().exists());
        let root = h.paths.data.join("Downloads");
        let path = root.join("picked.bin");
        fs::write(&path, b"one").unwrap();
        if adopt_first {
            assert_eq!(h.adopt(&adoption(&path)), "adopted");
            assert!(path.exists());
        }
        report_browser_download(&h, &rule, &path);
        assert!(!path.exists());
        assert_eq!(h.adopt(&adoption(&path)), "adopted");
        assert_eq!(fs::read_dir(&target).unwrap().count(), 1);
        assert_eq!(fs::read(target.join("picked.bin")).unwrap(), b"one");
        assert_eq!(h.organizer_snapshots.lock().unwrap().len(), 1);
        let mut row = Row::sample(801, Phase::Complete);
        row.folder = root.clone();
        row.name = "picked.bin".into();
        assert_eq!(
            bubble::file_of(&row, &h.organizer_snapshots.lock().unwrap()),
            target.join("picked.bin")
        );
        let data = fs::read(h.paths.downloader_queue()).unwrap();
        assert_eq!(
            json::from_slice::<Value>(&data).unwrap()["tasks"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        // The browser can reuse the original name after a move, even at the same size.
        if !adopt_first {
            h.settings
                .lock()
                .unwrap()
                .set_bool("DownloadRulesEnabled", false);
        }
        fs::write(&path, b"two").unwrap();
        let second_id = oriel_downloads::file_id(&fs::File::open(&path).unwrap()).unwrap();
        if adopt_first {
            report_browser_download(&h, &rule, &path);
        }
        let mut second = adoption(&path);
        second["task"] = json!(802);
        assert_eq!(h.adopt(&second), "adopted");
        let data = fs::read(h.paths.downloader_queue()).unwrap();
        let tasks = &json::from_slice::<Value>(&data).unwrap()["tasks"];
        assert_eq!(tasks.as_array().unwrap().len(), 2);
        assert_eq!(
            tasks[1]["adopted"],
            json!((second_id.volume, second_id.number))
        );
        assert_ne!(tasks[0]["adopted"], tasks[1]["adopted"]);
        let snapshots = h.organizer_snapshots.lock().unwrap();
        for (task, expected) in tasks.as_array().unwrap().iter().zip([b"one", b"two"]) {
            let (volume, number) = json::from_value(task["adopted"].clone()).unwrap();
            row.adopted = Some(oriel_downloads::FileId { volume, number });
            let file = bubble::file_of(&row, &snapshots);
            assert_eq!(fs::read(&file).unwrap(), expected);
            assert_eq!(bubble::drag_file(&row, &snapshots), Some(file));
        }
    }
}

#[test]
fn protocol_validation_unknown_types_and_unprepared_idle_check() {
    // Without browser-host.json, ensure_started never opens a pipe server.
    let idle_dir = TestDir::new("downloads", "idle_8b");
    let idle_paths = AppPaths::from_local_app_data(idle_dir.path());
    ensure_started(&idle_paths);
    assert!(SERVER.lock().unwrap().is_none());

    let h = Harness::new(Settings::default(), false, OFFER_TIMEOUT);
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"chrome","type":"ready"})),
        json!({"status":"ok"})
    );
    h.ready.store(false, Ordering::Release);
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"chrome","type":"ready"})),
        json!({"status":"none"})
    );
    h.ready.store(true, Ordering::Release);

    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"edge","type":"future_cmd"})),
        json!({"status":"unsupported"})
    );
    for bubble in ["recent", "progress"] {
        let reply = h.send_json(&json!({"v":1,"browser":"edge","type":bubble}));
        assert_eq!(reply["status"], "ok", "{bubble}");
    }
    for bad in [
        json!({"v":2,"browser":"edge","type":"ready"}),
        json!({"v":1,"browser":"firefox","type":"ready"}),
        json!({"v":1,"type":"ready"}),
        json!({"v":1,"browser":"chrome","type":"confirm","task":0}),
        json!({"v":1,"browser":"chrome","type":"confirm","task":-5}),
        json!({"v":1,"browser":"chrome","type":"confirm","task":1.5}),
        json!({"v":1,"browser":"chrome","type":"confirm","task":(1u64 << 53)}),
        json!({"v":1,"browser":"chrome","type":"confirm","task":"1"}),
        json!({"v":1,"browser":"chrome","type":"take","task":1}),
        json!({"v":1,"browser":"chrome","type":"take","task":1,"url":"ftp://portal.test/a"}),
        json!({"v":1,"browser":"chrome","type":"take","task":1,"url":"http://127.0.0.1/a","cookies":[{"name":"a"}]}),
        json!({"v":1,"browser":"chrome","type":"tasks","tasks":(1..=201).collect::<Vec<u64>>()}),
        json!({"v":1,"browser":"chrome","type":"tasks","tasks":[0]}),
        json!({"v":1,"browser":"chrome","type":"cookies","task":1}),
        json!({"v":1,"browser":"chrome","type":"kept","how":"finished"}),
        json!({"v":1,"browser":"chrome","type":"act","id":1,"action":"open"}),
        json!({"v":1,"browser":"chrome","type":"act","id":"x","action":"open"}),
        json!({"v":1,"browser":"chrome","type":"act","id":"1"}),
        json!({"v":1,"browser":"chrome","type":"links","host":"portal.test"}),
        json!({"v":1,"browser":"chrome","type":"links","host":"","tasks":[1]}),
        json!({"v":1,"browser":"chrome","type":"exclude","host":"portal.test"}),
        json!({"v":1,"browser":"chrome","type":"exclude","host":"*","excluded":true}),
    ] {
        assert_eq!(h.send_json(&bad)["status"], "none", "{bad}");
    }
}

/// For the bubble of the extension: nothing reaches the queue.
struct BubbleEnv {
    ready: bool,
    downloads: PathBuf,
    rows: std::cell::RefCell<Vec<Row>>,
    watch: Mutex<Watch>,
    done: std::cell::RefCell<Vec<(u64, BubbleAction)>>,
    drags: std::cell::RefCell<Vec<(String, PathBuf)>>,
}

impl BubbleEnv {
    fn new(downloads: PathBuf) -> Self {
        Self {
            ready: true,
            downloads,
            rows: Default::default(),
            watch: Mutex::new(Watch::new()),
            done: Default::default(),
            drags: Default::default(),
        }
    }
}

impl HostEnv for BubbleEnv {
    fn is_ready(&self) -> bool {
        self.ready
    }

    fn destination(
        &self,
        _: Option<&str>,
        _: &str,
        _: Option<&str>,
    ) -> Option<(PathBuf, Option<String>)> {
        panic!("the file is where it is");
    }

    fn send(&self, _: direct::Command) -> bool {
        panic!("the file is in no queue");
    }

    fn downloads_folder(&self) -> Option<PathBuf> {
        Some(self.downloads.clone())
    }

    fn add_file(&self, file: Row) {
        self.rows.borrow_mut().push(file);
    }

    fn rows(&self) -> Vec<Row> {
        self.rows.borrow().clone()
    }

    fn watch(&self) -> &Mutex<Watch> {
        &self.watch
    }

    fn strings(&self) -> &'static Strings {
        crate::strings::for_language(oriel_core::language::Lang::ZhHans)
    }

    fn run(&self, row: &Row, action: BubbleAction) {
        self.done.borrow_mut().push((row.id, action));
    }

    fn drag(&self, browser: &str, path: PathBuf, _: Instant) -> bool {
        self.drags.borrow_mut().push((browser.into(), path));
        true
    }

    fn excluded_sites(&self) -> ExcludedSites {
        ExcludedSites::default()
    }

    fn set_excluded(&self, _: &str, _: bool) -> bool {
        panic!("the bubble shows only downloads here");
    }

    fn turn_on_takeover(&self) -> bool {
        panic!("the bubble shows only downloads here");
    }
}

#[test]
fn browser_drag_resolves_the_id_again_and_ignores_supplied_paths() {
    let dir = TestDir::new("downloads", "browser-drag");
    let env = BubbleEnv::new(dir.path().into());
    let id = u64::MAX;
    let row = Row {
        folder: dir.path().into(),
        ..Row::sample(id, Phase::Complete)
    };
    let path = dir.path().join(&row.name);
    let request = |id: Value, age: Duration| {
        let msg = json!({"v":1, "type":"drag", "browser":"edge", "id":id, "path":"elsewhere"});
        drag(&msg, "edge", &env, Instant::now() - age).is_some()
    };
    assert!(!request(json!(id.to_string()), Duration::ZERO));
    env.add_file(row);
    assert!(!request(json!(id.to_string()), Duration::ZERO));
    fs::write(&path, b"download").unwrap();
    assert!(!request(json!(id), Duration::ZERO));
    assert!(!request(json!("7"), Duration::ZERO));
    assert!(!request(json!(id.to_string()), Duration::from_millis(301)));
    assert!(request(json!(id.to_string()), Duration::ZERO));
    assert_eq!(*env.drags.borrow(), [("edge".into(), path)]);
}

#[test]
fn browser_drag_accepts_only_the_requesting_browser_image() {
    assert!(browser_matches_image(
        "chrome",
        Path::new(r"C:\Chrome\CHROME.EXE")
    ));
    assert!(browser_matches_image(
        "edge",
        Path::new(r"C:\Edge\msedge.exe")
    ));
    for (browser, file) in [
        ("edge", "chrome.exe"),
        ("chrome", "explorer.exe"),
        ("other", "chrome.exe"),
    ] {
        assert!(!browser_matches_image(browser, Path::new(file)));
    }
}

#[test]
fn lost_adoption_replies_do_not_add_a_second_bubble_row() {
    let row = Row::sample(801, Phase::Complete);
    let env = BubbleEnv::new(row.folder.clone());
    let mut message = adoption(&row.folder.join(&row.name));
    message["type"] = json!("kept");
    message["how"] = json!("finished");
    env.add_file(row);
    assert!(kept(&message, &env).is_some());
    assert_eq!(env.rows().len(), 1);
}

#[test]
fn files_that_the_browser_kept_are_only_shown() {
    let dir = TestDir::new("downloads", "kept");
    let downloads = dir.path().join("Downloads");
    let other = dir.path().join("Other");
    for folder in [&downloads, &other] {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join("Atlas.pdf"), b"12345").unwrap();
    }
    let mut env = BubbleEnv::new(downloads.clone());
    let send = |env: &BubbleEnv, how: &str, path: &Path, size: Option<u64>| {
        let message = json!({
            "v":1, "browser":"chrome", "type":"kept", "how":how, "path":path, "size":size,
        });
        let was_accepted = kept(&message, env).is_some();
        let shown = env.rows.take().pop().map(|row| {
            assert_eq!((&*row.name, row.phase), ("Atlas.pdf", Phase::Complete));
            (row.folder, row.total, row.browser_file.unwrap())
        });
        (was_accepted, shown)
    };
    let there = |in_downloads| BrowserFile::AlreadyThere { in_downloads };

    assert_eq!(
        send(&env, "finished", &other.join("Atlas.pdf"), Some(5)),
        (true, Some((other.clone(), Some(5), BrowserFile::Finished)))
    );
    assert_eq!(
        send(&env, "already", &downloads.join("Atlas.pdf"), None),
        (true, Some((downloads.clone(), None, there(true))))
    );
    assert_eq!(
        send(&env, "already", &other.join("Atlas.pdf"), None),
        (true, Some((other.clone(), None, there(false))))
    );
    for (how, path) in [
        ("already", downloads.join("missing.pdf")),
        ("already", other.clone()),
        ("finished", PathBuf::from("Atlas.pdf")),
        ("finished", PathBuf::new()),
        ("unknown", downloads.join("Atlas.pdf")),
    ] {
        assert_eq!(send(&env, how, &path, None), (false, None), "{path:?}");
    }
    env.ready = false;
    let path = downloads.join("Atlas.pdf");
    assert_eq!(send(&env, "finished", &path, None), (false, None));
}

#[test]
fn context_menu_take_without_download_metadata_holds_a_file() {
    let site = FakeSite::new(Mode::Full);
    let harness = Harness::new(Settings::default(), false, OFFER_TIMEOUT);
    let menu_request = json!({
        "v":1, "browser":"chrome", "type":"take", "task":1,
        "url":site.url("download.bin"), "agent":"Browser fixture", "cookies":[]
    });
    let mut bad_form = menu_request.clone();
    bad_form["form"] = json!({"type":"text/plain","origin":"","body":"bad!"});
    assert_eq!(harness.send_json(&bad_form)["status"], "none");
    assert_eq!(site.state.lock().unwrap().requests, 0);
    assert_eq!(harness.send_json(&menu_request)["status"], "held");
    assert_eq!(
        harness.send_json(&json!({"v":1,"browser":"chrome","type":"drop","task":1}))["status"],
        "ok"
    );
}

#[test]
fn an_excluded_site_stays_with_the_browser_unless_the_user_asks() {
    let site = FakeSite::new(Mode::Full);
    let h = Harness::new(Settings::default(), false, OFFER_TIMEOUT);
    let send = |message: Value| {
        let mut message = message;
        message["v"] = 1.into();
        message["browser"] = "chrome".into();
        h.send_json(&message)
    };
    let take = |task: u64, page: &str, asked: bool| {
        let reply = send(json!({
            "type":"take", "task":task, "url":site.url("download.bin"), "page":page,
            "agent":"Browser fixture", "cookies":[], "asked":asked,
        }));
        send(json!({"type":"drop","task":task}));
        reply["status"].as_str().unwrap().to_owned()
    };
    let exclude = |host: &str, excluded: bool| {
        send(json!({"type":"exclude","host":host,"excluded":excluded}))
    };
    let page = "https://files.portal.test/list";

    assert_eq!(take(1, page, false), "held");
    assert_eq!(
        exclude("portal.test", true),
        json!({"status":"ok","excluded":["portal.test"]})
    );
    let requests = || site.state.lock().unwrap().requests;
    let before = requests();
    assert_eq!(take(2, page, false), "none");
    assert_eq!(requests(), before, "the site must not notice anything");
    assert_eq!(take(3, page, true), "held");
    assert_eq!(take(4, "https://other.test/", false), "held");

    exclude("127.0.0.1", true);
    assert_eq!(take(5, "https://other.test/", false), "none");
    exclude("127.0.0.1", false);
    exclude("files.portal.test", false);
    assert_eq!(take(6, page, false), "held");

    assert_eq!(
        send(json!({"type":"enable"})),
        json!({"status":"ok","takeover":true})
    );
    let settings = h.settings.lock().unwrap();
    assert_eq!(settings.get_bool(KEY_DOWNLOAD_TAKEOVER), Some(true));
}

#[test]
fn the_browser_gets_the_addresses_of_its_unfinished_downloads_from_a_site() {
    let site = FakeSite::new(Mode::Half);
    let h = Harness::new(Settings::default(), false, OFFER_TIMEOUT);
    let send = |message: Value| {
        let mut message = message;
        message["v"] = 1.into();
        message["browser"] = "chrome".into();
        h.send_json(&message)
    };
    let links = |host: &str, tasks: &[u64]| send(json!({"type":"links","host":host,"tasks":tasks}));
    assert_eq!(
        links("portal.test", &[1]),
        json!({"status":"ok","tasks":[]})
    );

    let url = site.url("download.bin");
    let take = json!({
        "type":"take", "task":1, "url":url, "page":"https://files.portal.test/list",
        "agent":"Browser fixture", "cookies":[],
    });
    assert_eq!(send(take)["status"], "held");
    assert_eq!(send(json!({"type":"confirm","task":1}))["status"], "taken");

    let expected = json!({"status":"ok","tasks":[{"task":1,"url":url}]});
    for host in ["portal.test", "files.portal.test", "127.0.0.1"] {
        assert_eq!(links(host, &[1, 2]), expected, "{host}");
    }
    for (host, tasks) in [("other.test", [1]), ("portal.test", [2])] {
        assert_eq!(links(host, &tasks)["tasks"], json!([]), "{host}");
    }
}

#[test]
fn the_extension_lists_downloads_and_presses_only_the_buttons_they_have() {
    let mut env = BubbleEnv::new(PathBuf::new());
    env.rows.borrow_mut().extend([
        Row::sample(u64::MAX, Phase::Downloading),
        Row::sample(2, Phase::Failed(oriel_downloader::Failure::Network)),
    ]);
    let read = |reply: Option<Vec<u8>>| -> Value { json::from_slice(&reply.unwrap()).unwrap() };
    let act = |env: &BubbleEnv, id: &str, action: &str| {
        super::act(&json!({"id":id,"action":action}), env).is_some()
    };

    assert_eq!(read(progress(&env))["news"], "failed");
    let list = read(recent(&env));
    assert_eq!(list["rows"][1]["id"], u64::MAX.to_string());
    assert_eq!(read(progress(&env))["news"], Value::Null);

    assert!(act(&env, &u64::MAX.to_string(), "pause"));
    assert!(!act(&env, "2", "pause"), "it does not run");
    assert!(!act(&env, "2", "folder"), "there is no such button");
    assert!(!act(&env, "3", "pause"), "nothing has this number");
    let paused = (u64::MAX, BubbleAction::Download(direct::Action::Pause));
    assert_eq!(*env.done.borrow(), [paused]);

    env.ready = false;
    assert!(!act(&env, "2", "resume"));
    assert!(recent(&env).is_none());
    assert!(progress(&env).is_none());
}

#[test]
fn interrupted_steps_duplicate_confirm_late_drop_and_shutdown_leave_clean_state() {
    let site = FakeSite::new(Mode::Full);
    let mut h = Harness::new(Settings::default(), false, OFFER_TIMEOUT);
    let dl = h.paths.data.join("Downloads");

    // 1) Held then dropped -> no task, no part or final file.
    let take_1 = json!({
        "v":1, "browser":"chrome", "type":"take", "task":1,
        "url":site.url("a.bin"), "name":"a.bin", "size":PAYLOAD_LEN
    });
    assert_eq!(h.send_json(&take_1)["status"], "held");
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"chrome","type":"tasks","tasks":[1]})),
        json!({"status":"ok","tasks":[{"task":1,"state":"gone"}]})
    );
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"chrome","type":"drop","task":1}))["status"],
        "ok"
    );
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"chrome","type":"drop","task":1}))["status"],
        "ok"
    );
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"chrome","type":"confirm","task":1}))["status"],
        "none"
    );
    assert_eq!(fs::read_dir(&dl).unwrap().count(), 0);

    // 2) Held -> confirm -> duplicate confirm (lost reply) -> late drop -> 1 complete file.
    let take_2 = json!({
        "v":1, "browser":"edge", "type":"take", "task":2,
        "url":site.url("b.bin"), "name":"b.bin", "size":PAYLOAD_LEN
    });
    assert_eq!(h.send_json(&take_2)["status"], "held");
    let confirm = json!({"v":1,"browser":"edge","type":"confirm","task":2});
    h.lose_reply.store(true, Ordering::Release);
    assert_eq!(h.exchange(&confirm).unwrap_err(), pipe::Error::Disconnected);
    let journal: Value = json::from_slice(&fs::read(h.paths.downloader_queue()).unwrap()).unwrap();
    assert_eq!(journal["tasks"][0]["id"], 2);
    assert_eq!(h.send_json(&confirm)["status"], "taken");
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"edge","type":"drop","task":2}))["status"],
        "taken"
    );
    wait_until(|| {
        dl.join("b.bin").is_file()
            && fs::metadata(dl.join("b.bin")).unwrap().len() == PAYLOAD_LEN as u64
    });
    assert_eq!(fs::read(dl.join("b.bin")).unwrap(), sample_bytes());
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"edge","type":"drop","task":2}))["status"],
        "taken"
    );

    // 3) Held when OrielFolder exits without confirm -> zero tasks or temporary files for task 3.
    let take_3 = json!({
        "v":1, "browser":"chrome", "type":"take", "task":3,
        "url":site.url("c.bin"), "name":"c.bin", "size":PAYLOAD_LEN
    });
    assert_eq!(h.send_json(&take_3)["status"], "held");
    h.stop_all();
    let entries: Vec<String> = fs::read_dir(&dl)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, ["b.bin"]);
    let saved_queue = fs::read_to_string(h.paths.downloader_queue()).unwrap();
    assert!(!saved_queue.contains("\"id\":3"));
}

#[test]
fn unconfirmed_browser_disconnect_expires_after_ten_seconds_without_files() {
    let site = FakeSite::new(Mode::AwaitDisconnect);
    let h = Harness::new(Settings::default(), false, OFFER_TIMEOUT);
    let take = json!({
        "v":1, "browser":"chrome", "type":"take", "task":4,
        "url":site.url("unconfirmed.bin"), "size":PAYLOAD_LEN
    });
    // The one-shot client closes its pipe with no confirm or drop.
    assert_eq!(h.send_json(&take)["status"], "held");
    let deadline = Instant::now() + Duration::from_secs(25);
    while !site.disconnected() {
        assert!(
            Instant::now() < deadline,
            "held response did not disconnect"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"chrome","type":"tasks","tasks":[4]})),
        json!({"status":"ok","tasks":[{"task":4,"state":"gone"}]})
    );
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"chrome","type":"confirm","task":4}))["status"],
        "none"
    );
    assert!(!h.paths.downloader_queue().exists());
    assert_eq!(
        fs::read_dir(h.paths.data.join("Downloads"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn slow_site_times_out_after_five_seconds_and_declines_without_storage_alert() {
    let site = FakeSite::new(Mode::Hang);
    let h = Harness::new(Settings::default(), false, OFFER_TIMEOUT);
    let start = Instant::now();
    let reply = h.send_json(&json!({
        "v":1, "browser":"chrome", "type":"take", "task":77,
        "url":site.url("slow.bin")
    }));
    let elapsed = start.elapsed();
    assert_eq!(reply["status"], "none");
    assert_eq!(h.last_decline.load(Ordering::Acquire), 77);
    assert!(
        elapsed >= Duration::from_millis(4800) && elapsed < Duration::from_millis(6500),
        "expected ~5s offer timeout, got {elapsed:?}"
    );
    // Automatic Decline ensures a late confirm cannot promote task 77.
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"chrome","type":"confirm","task":77}))["status"],
        "none"
    );
    // Mismatched size also declines quietly without triggering any storage alert.
    let mismatch = FakeSite::new(Mode::MismatchSize);
    assert_eq!(
        h.send_json(&json!({
            "v":1, "browser":"chrome", "type":"take", "task":78,
            "url":mismatch.url("wrong.bin"), "size":PAYLOAD_LEN
        }))["status"],
        "none"
    );
    let notices = h.notices.lock().unwrap();
    assert!(
        !notices
            .iter()
            .any(|n| matches!(n, super::super::Notice::Attention(_))),
        "site failures must not raise error notices"
    );
}

#[test]
fn failed_offer_is_quiet_when_another_task_has_a_storage_error() {
    let site = FakeSite::new(Mode::Hang);
    let dir = TestDir::new("downloads", "dirty_offer");
    let paths = AppPaths::from_local_app_data(dir.path());
    let folder = paths.data.join("Downloads");
    fs::create_dir_all(&folder).unwrap();
    let settings = Settings::default();
    let mut worker = direct::Worker::default();
    let request = || Request {
        id: 79,
        url: site.url("blocked.bin"),
        folder: folder.clone(),
        name: Some("blocked.bin".into()),
        site: None,
    };
    worker.dispatch_with(
        &paths,
        &settings,
        None,
        direct::Command::Submit(vec![request()]),
        |_| {},
    );
    // Keep the queue file open without delete sharing so persisting a pause fails.
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(paths.downloader_queue())
        .unwrap();
    let is_storage = |notice| matches!(notice, Notice::Attention(super::super::Alert::Storage));
    let mut notices = Vec::new();
    worker.dispatch_with(
        &paths,
        &settings,
        None,
        direct::Command::Control(79, direct::Action::Pause),
        |notice| notices.push(notice),
    );
    assert!(notices.drain(..).any(is_storage));

    let (held, rx) = mpsc::channel();
    worker.dispatch_with(
        &paths,
        &settings,
        None,
        direct::Command::Offer {
            click: Box::new(Click {
                request: request(),
                last_url: None,
                size: None,
                content_type: None,
                identity: Identity::new("", "", Vec::new()),
            }),
            held,
            abandoned: Arc::new(AtomicBool::new(false)),
        },
        |notice| notices.push(notice),
    );
    assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    assert!(!notices.into_iter().any(is_storage));
    drop(lock);
}

#[test]
fn same_task_id_twice_creates_one_task_and_two_ids_same_url_create_two() {
    let site = FakeSite::new(Mode::OneTime {
        used_prefix: "once.bin",
    });
    let h = Harness::new(Settings::default(), false, OFFER_TIMEOUT);
    let dl = h.paths.data.join("Downloads");

    // Same task ID 101 sent twice while held, plus once after confirm -> 1 task; also exercises finalUrl fallback.
    let take_101 = json!({
        "v":1, "browser":"chrome", "type":"take", "task":101,
        "url":site.url("once.bin"),
        "final":site.final_url("real.bin"),
        "name":r"..\folder\clean.bin",
        "size":-1
    });
    assert_eq!(h.send_json(&take_101)["status"], "held");
    assert_eq!(h.send_json(&take_101)["status"], "none");
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"chrome","type":"confirm","task":101}))["status"],
        "taken"
    );
    assert_eq!(h.send_json(&take_101)["status"], "none");
    wait_until(|| dl.join("clean.bin").is_file());

    // Two distinct task IDs (201, 202) with the same URL and reserved name ("CON.txt" -> server name) -> 2 files.
    for id in [201u64, 202] {
        assert_eq!(
            h.send_json(&json!({
                "v":1, "browser":"edge", "type":"take", "task":id,
                "url":site.final_url("dup.bin"),
                "name":"CON.txt",
                "size":0
            }))["status"],
            "held"
        );
        assert_eq!(
            h.send_json(&json!({"v":1,"browser":"edge","type":"confirm","task":id}))["status"],
            "taken"
        );
    }
    wait_until(|| dl.join("server.bin").is_file() && dl.join("server (1).bin").is_file());
    assert_eq!(fs::read(dl.join("server.bin")).unwrap(), sample_bytes());
    assert_eq!(fs::read(dl.join("server (1).bin")).unwrap(), sample_bytes());
}

#[test]
fn restart_waiting_cookies_resume_without_plaintext_on_disk() {
    let site = FakeSite::new(Mode::Half);
    let cookie_pair = format!("{}={}-first", CANARIES[3], CANARIES[4]);
    site.require_cookie(cookie_pair);
    let mut h = Harness::new(Settings::default(), false, OFFER_TIMEOUT);
    let dl = h.paths.data.join("Downloads");

    let take = json!({
        "v":1,
        "browser":"chrome",
        "type":"take",
        "task":501,
        "url":site.url("auth.bin"),
        "final":site.final_url("auth.bin"),
        "page":format!("http://127.0.0.1:{}/{}", site.port, CANARIES[2]),
        "name":"auth.bin",
        "size":PAYLOAD_LEN,
        "mime":"application/octet-stream",
        "agent":CANARIES[5],
        "cookies":[{
            "name":CANARIES[3],
            "value":format!("{}-first", CANARIES[4]),
            "domain":"127.0.0.1",
            "hostOnly":true,
            "path":"/",
            "secure":false,
            "expires":4102444800.5
        }]
    });
    assert_eq!(h.send_json(&take)["status"], "held");
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"chrome","type":"confirm","task":501}))["status"],
        "taken"
    );
    // Wait until half is written and the task is retrying/active, then restart the worker.
    wait_until(|| {
        let rep = h.send_json(&json!({"v":1,"browser":"chrome","type":"tasks","tasks":[501, 999]}));
        rep["tasks"][0]["state"] == "working" && rep["tasks"][1]["state"] == "gone"
    });
    thread::sleep(Duration::from_millis(250));
    h.restart_worker(false);

    // After restart, task 501 transitions to `waiting` (`WaitingForBrowser`), with no URL/name/site in reply.
    wait_until(|| {
        let rep = h.send_json(&json!({"v":1,"browser":"chrome","type":"tasks","tasks":[501]}));
        rep["tasks"][0]["state"] == "waiting"
    });
    let tasks_reply =
        h.send_json(&json!({"v":1,"browser":"chrome","type":"tasks","tasks":[501, 888]}));
    let tasks_str = tasks_reply.to_string();
    assert!(!tasks_str.contains("auth.bin") && !tasks_str.contains("127.0.0.1"));
    assert_eq!(
        tasks_reply,
        json!({"status":"ok","tasks":[{"task":501,"state":"waiting"},{"task":888,"state":"gone"}]})
    );

    // Supply fresh cookies after restart and allow full completion.
    site.set_mode(Mode::Full);
    site.require_cookie(format!("{}={}-second", CANARIES[3], CANARIES[4]));
    assert_eq!(
        h.send_json(&json!({
            "v":1,
            "browser":"chrome",
            "type":"cookies",
            "task":501,
            "agent":CANARIES[5],
            "page":format!("http://127.0.0.1:{}/{}", site.port, CANARIES[2]),
            "cookies":[{
                "name":CANARIES[3],
                "value":format!("{}-second", CANARIES[4]),
                "domain":"127.0.0.1",
                "hostOnly":true,
                "path":"/",
                "secure":false
            }]
        }))["status"],
        "ok"
    );
    wait_until(|| dl.join("auth.bin").is_file());
    assert_eq!(fs::read(dl.join("auth.bin")).unwrap(), sample_bytes());
    wait_until(|| {
        let rep = h.send_json(&json!({"v":1,"browser":"chrome","type":"tasks","tasks":[501]}));
        rep["tasks"][0]["state"] == "gone"
    });

    h.stop_all();
    scan_no_canaries(h.dir.path());
}

#[test]
fn rules_route_to_first_folder_copy_to_secondary_and_never_move_twice() {
    let site = FakeSite::new(Mode::Full);
    let rule_dir = TestDir::new("downloads", "browser_rules_8b");
    let first = rule_dir.path().join("Primary");
    let second = rule_dir.path().join("Mirror");
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();

    let mut rules = Rules::default();
    rules
        .add(Rule::new("portal.test", vec![first.clone(), second.clone()], true).unwrap())
        .unwrap();
    let mut settings = Settings::default();
    settings.set_bool("DownloadRulesEnabled", true);
    settings.set_string("DownloadRulesJson", &rules.to_json());

    let h = Harness::new(settings, true, OFFER_TIMEOUT);
    let dl = h.paths.data.join("Downloads");

    // 1) Matched rule site -> saves to Primary, organizer copies to Mirror without moving Primary again.
    assert_eq!(
        h.send_json(&json!({
            "v":1,
            "browser":"chrome",
            "type":"take",
            "task":601,
            "url":site.url("ruled.bin"),
            "page":"https://www.portal.test/releases",
            "name":"ruled.bin",
            "size":PAYLOAD_LEN
        }))["status"],
        "held"
    );
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"chrome","type":"confirm","task":601}))["status"],
        "taken"
    );
    wait_until(|| first.join("ruled.bin").is_file() && second.join("ruled.bin").is_file());
    assert_eq!(fs::read(first.join("ruled.bin")).unwrap(), sample_bytes());
    assert_eq!(fs::read(second.join("ruled.bin")).unwrap(), sample_bytes());
    assert!(!dl.join("ruled.bin").exists());
    wait_until(|| {
        h.organizer_snapshots
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.finished)
    });

    // 2) An unmatched site saves to Downloads and does not create a copy task.
    assert_eq!(
        h.send_json(&json!({
            "v":1, "browser":"edge", "type":"take", "task":602,
            "url":site.url("plain.bin"), "page":"https://unmatched.test/items",
            "name":"plain.bin", "size":PAYLOAD_LEN
        }))["status"],
        "held"
    );
    assert_eq!(
        h.send_json(&json!({"v":1,"browser":"edge","type":"confirm","task":602}))["status"],
        "taken"
    );
    wait_until(|| {
        h.send_json(&json!({"v":1,"browser":"edge","type":"tasks","tasks":[602]}))["tasks"][0]
            ["state"]
            == "gone"
    });
    assert_eq!(fs::read(dl.join("plain.bin")).unwrap(), sample_bytes());
    let snaps = h.organizer_snapshots.lock().unwrap();
    assert_eq!(snaps.len(), 1);
    let copy = &snaps[0];
    assert_eq!(copy.original, first.join("ruled.bin"));
    assert!(copy.finished && !copy.moved);
    assert!(copy.targets.iter().any(|t| {
        t.path.as_deref() == Some(second.join("ruled.bin").as_path())
            && t.phase == oriel_downloads::Phase::Done
    }));
    assert_eq!(fs::read_dir(&first).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&second).unwrap().count(), 1);

    // The shared folder policy rejects a network rule before the organizer can access it.
    drop(snaps);
    rules
        .add(Rule::new("net.test", vec![PathBuf::from(r"\\host.test\share")], true).unwrap())
        .unwrap();
    let mut settings = h.settings.lock().unwrap().clone();
    settings.set_string("DownloadRulesJson", &rules.to_json());
    assert_eq!(
        resolve_destination(
            &h.paths,
            &settings,
            super::super::folder,
            Some("https://net.test/items"),
            &site.url("unused.bin"),
            None
        ),
        Some((dl, Some("net.test".into())))
    );
}

#[test]
fn a_place_from_the_save_window_wins_over_rules_which_still_add_their_copies() {
    let site = FakeSite::new(Mode::Full);
    let dir = TestDir::new("downloads", "browser_picked");
    let (picked, rule_folder) = (dir.path().join("Picked"), dir.path().join("Rule"));
    fs::create_dir_all(&picked).unwrap();
    fs::create_dir_all(&rule_folder).unwrap();
    let mut rules = Rules::default();
    rules
        .add(Rule::new("portal.test", vec![rule_folder.clone()], true).unwrap())
        .unwrap();
    let mut settings = Settings::default();
    settings.set_bool("DownloadRulesEnabled", true);
    settings.set_string("DownloadRulesJson", &rules.to_json());
    let h = Harness::new(settings, true, OFFER_TIMEOUT);
    let take = |task: u64, page: &str, place: &Path| {
        h.send_json(&json!({
            "v":1, "browser":"chrome", "type":"take", "task":task,
            "url":site.url("served.bin"), "page":page, "name":"ignored.bin",
            "place":place.to_str().unwrap(), "size":PAYLOAD_LEN
        }))["status"]
            .clone()
    };
    let confirm = |task: u64| {
        h.send_json(&json!({"v":1,"browser":"chrome","type":"confirm","task":task}))["status"]
            .clone()
    };

    let renamed = picked.join("我的文件.bin");
    assert_eq!(take(701, "https://portal.test/releases", &renamed), "held");
    assert_eq!(confirm(701), "taken");
    let copy = rule_folder.join("我的文件.bin");
    wait_until(|| renamed.is_file() && copy.is_file());
    assert_eq!(fs::read(&renamed).unwrap(), sample_bytes());
    assert_eq!(fs::read(&copy).unwrap(), sample_bytes());

    // Nothing of these may reach the disk: the browser saves there itself.
    fs::write(picked.join("kept.bin"), b"replace me").unwrap();
    for refused in [
        picked.join("kept.bin"),
        dir.path().join("Missing").join("a.bin"),
        PathBuf::from("relative.bin"),
        PathBuf::from(r"\\host.test\share\a.bin"),
        picked.join("CON.bin"),
    ] {
        let page = "https://unmatched.test/items";
        assert_eq!(take(702, page, &refused), "none", "{}", refused.display());
    }
    assert_eq!(fs::read(picked.join("kept.bin")).unwrap(), b"replace me");
    assert_eq!(fs::read_dir(&picked).unwrap().count(), 2);
    assert_eq!(
        fs::read_dir(h.paths.data.join("Downloads"))
            .unwrap()
            .count(),
        0
    );
}

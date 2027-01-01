//! Downloads that need the browser's sign-in, against a site that checks for it.
use super::*;
use oriel_shell::fetch::{Cookie, FormSubmission, Identity};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::mpsc,
};

const SIZE: usize = 1024 * 1024;
const HALF: usize = SIZE / 2;
const NAME: &str = "report.bin";
/// Must never be found in a file or in debug output.
const SECRETS: [&str; 4] = [
    "secret-cookie-8a",
    "secret-value-8a",
    "secret-page-8a",
    "secret-agent-8a",
];

fn bytes(version: usize) -> Vec<u8> {
    (0..SIZE).map(|i| (i ^ (i >> 9) ^ version) as u8).collect()
}

fn sign_in(value: &str) -> Identity {
    let cookie = Cookie {
        name: SECRETS[0].to_owned().into(),
        value: format!("{}-{value}", SECRETS[1]).into(),
        domain: "127.0.0.1".into(),
        host_only: true,
        path: "/".into(),
        secure: false,
        expires: None,
    };
    Identity::new(
        SECRETS[3],
        &format!("http:{}127.0.0.1/{}", "//", SECRETS[2]),
        vec![cookie],
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Refusal {
    LoginPage,
    Forbidden,
}

struct Rules {
    accepted: &'static str,
    refusal: Refusal,
    version: usize,
    /// Answer with the first half and then break off for good.
    half: bool,
    /// The path of a link that has been used up.
    used_up: &'static str,
}

pub(super) struct Site {
    port: u16,
    rules: Arc<Mutex<Rules>>,
    /// The first byte and whether each request was a POST.
    requests: Arc<Mutex<Vec<(usize, bool)>>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Site {
    pub(super) fn new() -> Self {
        let socket = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        let rules = Arc::new(Mutex::new(Rules {
            accepted: "one",
            refusal: Refusal::LoginPage,
            version: 1,
            half: false,
            used_up: "",
        }));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (current, seen, quit) = (rules.clone(), requests.clone(), stop.clone());
        let worker = thread::spawn(move || {
            for stream in socket.incoming() {
                if quit.load(Ordering::Acquire) {
                    break;
                }
                // The downloader may hang up first, for example on a pause.
                let _ = serve(&mut stream.unwrap(), &current, &seen);
            }
        });
        Self {
            port,
            rules,
            requests,
            stop,
            worker: Some(worker),
        }
    }

    fn change(&self, change: impl FnOnce(&mut Rules)) {
        change(&mut self.rules.lock().unwrap());
    }

    fn url(&self, page: &str) -> String {
        format!("http:{}127.0.0.1:{}/{page}?{CANARY}", "//", self.port)
    }

    pub(super) fn click(&self, f: &Fixture, id: u64, value: &str) -> Click {
        Click {
            request: Request {
                id,
                url: self.url("data"),
                folder: f.dir.path().to_owned(),
                name: Some(NAME.into()),
                site: Some("portal.test".into()),
            },
            last_url: None,
            size: Some(SIZE as u64),
            content_type: None,
            identity: sign_in(value),
        }
    }

    fn offsets(&self) -> Vec<usize> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|&(offset, _)| offset)
            .collect()
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        self.worker.take().unwrap().join().unwrap();
    }
}

fn serve(
    stream: &mut TcpStream,
    rules: &Mutex<Rules>,
    seen: &Mutex<Vec<(usize, bool)>>,
) -> io::Result<()> {
    let mut start = 0;
    let mut cookie = String::new();
    let mut target = String::new();
    let mut post = false;
    let mut reader = BufReader::new(&*stream);
    for line in (&mut reader).lines() {
        let line = line?;
        if line.is_empty() {
            break;
        }
        if let Some(path) = line.strip_prefix("POST /") {
            post = true;
            target = path.to_owned();
        } else if let Some(path) = line.strip_prefix("GET /") {
            target = path.to_owned();
        }
        if let Some(range) = line.strip_prefix("Range: bytes=") {
            start = range.split('-').next().unwrap().parse().unwrap();
        }
        if let Some(value) = line.strip_prefix("Cookie: ") {
            cookie = value.to_owned();
        }
    }
    if post {
        let mut body = [0; FORM_CANARY.len()];
        reader.read_exact(&mut body)?;
        assert!(body == FORM_CANARY);
    }
    seen.lock().unwrap().push((start, post));
    let rules = rules.lock().unwrap();
    if !rules.used_up.is_empty() && target.starts_with(rules.used_up) {
        return stream
            .write_all(b"HTTP/1.1 410 Gone\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }
    if cookie != format!("{}={}-{}", SECRETS[0], SECRETS[1], rules.accepted) {
        return stream.write_all(match rules.refusal {
            Refusal::LoginPage => {
                b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 5\r\nConnection: close\r\n\r\nlogin"
            }
            Refusal::Forbidden => {
                b"HTTP/1.1 403 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            }
        });
    }
    if post {
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {SIZE}\r\nConnection: close\r\n\r\n"
        )?;
    } else {
        write!(
            stream,
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{SIZE}\r\nContent-Length: {}\r\nETag: \"v{}\"\r\nConnection: close\r\n\r\n",
            SIZE - 1,
            SIZE - start,
            rules.version
        )?;
    }
    let end = if rules.half { HALF } else { SIZE };
    stream.write_all(&bytes(rules.version)[start.min(end)..end])
}

fn open(f: &Fixture) -> Queue {
    Queue::open(f.paths.clone(), Config::default()).unwrap()
}

/// Whether the site has sent what the browser expects.
pub(super) fn is_held(q: &mut Queue, click: Click) -> bool {
    let (held, answer) = mpsc::channel();
    q.offer(click, held).unwrap();
    match answer.recv_timeout(Duration::from_secs(5)) {
        Ok(()) => true,
        Err(mpsc::RecvTimeoutError::Disconnected) => false,
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("neither held nor given up"),
    }
}

fn take_over(q: &mut Queue, click: Click) {
    let id = click.request.id;
    assert!(is_held(q, click));
    q.take(id).unwrap();
}

#[test]
fn context_menu_download_without_size_or_mime_accepts_file_but_refuses_login() {
    let f = Fixture::new();
    let site = Site::new();
    let mut q = open(&f);
    for (id, credentials, expected) in [(1, "one", true), (2, "wrong", false)] {
        let mut click = site.click(&f, id, credentials);
        click.size = None;
        click.content_type = None;
        assert_eq!(is_held(&mut q, click), expected);
        q.decline(id);
    }
}

#[test]
fn context_menu_external_probe_refuses_an_html_page() {
    let f = Fixture::new();
    let site = Site::new();
    let mut q = Queue::open(
        f.paths.clone(),
        Config {
            selection: Selection::Aria2(Aria2::new(false, site.port, "fixture").unwrap()),
            allow_loopback_external: true,
            ..Config::default()
        },
    )
    .unwrap();
    let mut click = site.click(&f, 1, "wrong");
    click.request.url = site.url("login.html");
    click.request.name = None;
    click.size = None;
    click.content_type = None;
    assert!(!is_held(&mut q, click));
}

const FORM_CANARY: &[u8] = b"test-only-form=canary";

fn form_click(site: &Site, f: &Fixture) -> Click {
    let mut click = site.click(f, 1, "one");
    click.request.url = site.url("unused-first");
    click.last_url = Some(site.url("data"));
    click.identity = click.identity.with_form(
        FormSubmission::new(
            "application/x-www-form-urlencoded".to_owned().into(),
            "https://form-origin.test".to_owned().into(),
            FORM_CANARY.to_vec().into(),
        )
        .unwrap(),
    );
    click
}

#[test]
fn interrupted_form_submits_once_uses_built_in_and_reopens_as_click_again() {
    let f = Fixture::new();
    let site = Site::new();
    site.change(|rules| {
        rules.half = true;
        rules.used_up = "unused-first";
    });
    let external = Site::new();
    let mut q = Queue::open(
        f.paths.clone(),
        Config {
            selection: Selection::Aria2(Aria2::new(false, external.port, "fixture").unwrap()),
            allow_loopback_external: true,
            ..Config::default()
        },
    )
    .unwrap();
    take_over(&mut q, form_click(&site, &f));
    wait(|| phase(&q, 1) == Some(Phase::Failed(Failure::ClickAgain)));
    assert_eq!(site.offsets(), [0], "the trial must not probe or retry");
    assert!(external.offsets().is_empty());
    assert!(!holds_identity(&q, 1));
    let disk = fs::read_to_string(f.paths.downloader_queue()).unwrap();
    assert!(!disk.contains(std::str::from_utf8(FORM_CANARY).unwrap()));
    assert_no_secrets(f.dir.path());
    q.shutdown().unwrap();

    let mut q = open(&f);
    assert_eq!(phase(&q, 1), Some(Phase::Failed(Failure::ClickAgain)));
    assert!(q.waiting_for_browser().is_empty());
    assert!(q.resume(1).is_err());
    assert!(q.replace_link(1, &site.url("data")).is_err());
    assert_eq!(site.offsets(), [0]);
}

#[test]
fn only_unfinished_browser_downloads_can_go_back() {
    let f = Fixture::new();
    let site = Site::new();
    site.change(|rules| rules.half = true);
    let mut q = open(&f);
    let click = site.click(&f, 1, "one");
    let url = click.request.url.clone();
    take_over(&mut q, click);
    wait(|| q.snapshot()[0].progress.downloaded == HALF as u64);

    let links = q.unfinished_links(&[1, 2]);
    assert_eq!(links.len(), 1);
    assert_eq!((links[0].id, &*links[0].host), (1, "127.0.0.1"));
    assert_eq!(links[0].url.as_ref(), Some(&url));
    assert!(q.unfinished_links(&[2]).is_empty(), "it was not asked for");

    q.pause(1).unwrap();
    assert_eq!(q.unfinished_links(&[1]).len(), 1);
    q.cancel(1).unwrap();
    wait(|| q.unfinished_links(&[1]).is_empty());
}

#[test]
fn active_form_cannot_pause_and_can_cancel() {
    let f = Fixture::new();
    let site = Site::new();
    let mut q = Queue::open(
        f.paths.clone(),
        Config {
            speed_limit: 1,
            ..Config::default()
        },
    )
    .unwrap();
    assert!(is_held(&mut q, form_click(&site, &f)));
    let identity = q.state.lock().unwrap().trials[&1].identity.clone();
    q.take(1).unwrap();
    let task = &q.snapshot()[0];
    assert_eq!(task.phase, Phase::Downloading);
    assert!(!task.capabilities.pause);
    assert!(!task.capabilities.resume);
    assert!(task.capabilities.cancel);
    assert!(q.pause(1).is_err());
    let links = q.unfinished_links(&[1]);
    assert_eq!(links.len(), 1);
    assert!(links[0].url.is_none(), "only a new click can start it");
    q.cancel(1).unwrap();
    wait(|| phase(&q, 1).is_none());
    assert!(identity.upgrade().is_none());
    assert_eq!(site.offsets(), [0]);
}

#[test]
fn form_never_posts_to_a_downgraded_final_url() {
    let f = Fixture::new();
    let site = Site::new();
    let mut q = open(&f);
    let mut click = form_click(&site, &f);
    click.request.url = "https://portal.test/create".into();
    assert!(q.offer(click, mpsc::channel().0).is_err());
    assert!(site.offsets().is_empty());
}

/// Names of the downloaded files, finished or not.
fn downloads(f: &Fixture) -> Vec<String> {
    let entries = fs::read_dir(f.dir.path()).unwrap();
    let names = entries.map(|e| e.unwrap().file_name().into_string().unwrap());
    names
        .filter(|name| name.ends_with(".part") || name.ends_with(".bin"))
        .collect()
}

fn phase(q: &Queue, id: u64) -> Option<Phase> {
    q.snapshot().iter().find(|t| t.id == id).map(|t| t.phase)
}

fn holds_identity(q: &Queue, id: u64) -> bool {
    let mut state = q.state.lock().unwrap();
    state.task(id).unwrap().identity.is_some()
}

fn verify(f: &Fixture, q: &Queue, id: u64, version: usize) {
    wait(|| phase(q, id) == Some(Phase::Complete));
    assert!(fs::read(f.dir.path().join(NAME)).unwrap() == bytes(version));
    assert!(!holds_identity(q, id));
}

#[test]
fn published_browser_file_recovers_its_attachment_mark_without_another_request() {
    recover_published_browser_file(false);
}

#[test]
fn published_form_recovers_and_stays_complete_without_another_submission() {
    recover_published_browser_file(true);
}

fn recover_published_browser_file(form: bool) {
    #[derive(Default)]
    struct SavedPublication(Vec<u8>);
    impl fetch::Journal for SavedPublication {
        fn checkpoint(&mut self, _: &File, resume: &fetch::Resume) -> Result<(), fetch::Error> {
            self.0 = resume.encode()?;
            Ok(())
        }

        fn publishing(&mut self, _: &Path, _: fetch::Mark) -> Result<(), fetch::Error> {
            Ok(())
        }
    }

    let f = Fixture::new();
    let site = Site::new();
    let click = if form {
        form_click(&site, &f)
    } else {
        site.click(&f, 1, "one")
    };
    let mut task = Task::new(click.request.clone()).unwrap();
    task.phase = Phase::Downloading;
    let mut saved = SavedPublication::default();
    let path = fetch::download_queued(
        fetch::Source {
            url: click.last_url.as_deref().unwrap_or(&click.request.url),
            identity: Some(&click.identity),
        },
        &task.part(),
        Some(NAME),
        None,
        &fetch::Control::default(),
        |_| {},
        &mut saved,
    )
    .unwrap();
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    fs::write(
        &stream,
        "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=about:internet\r\n",
    )
    .unwrap();
    task.from_browser = true;
    task.form = form;
    task.checkpoint = saved.0;
    task.owned = Some(oriel_downloads::file_id(&File::open(&path).unwrap()).unwrap());
    task.size = SIZE as u64;
    task.publishing = Some(path);
    task.marked = true;
    let q = open(&f);
    {
        let mut state = q.state.lock().unwrap();
        assert!(state.acquire().unwrap());
        state.tasks.push(task);
        state.save().unwrap();
    }
    drop(q);

    assert_eq!(*site.requests.lock().unwrap(), [(0, form)]);
    let q = open(&f);
    verify(&f, &q, 1, 1);
    assert_eq!(*site.requests.lock().unwrap(), [(0, form)]);
    let mark = fs::read_to_string(&stream).unwrap();
    assert!(mark.lines().any(|line| line == "OrielDownload=1"));
    assert!(mark
        .lines()
        .any(|line| line == ["HostUrl=http:", "//127.0.0.1/"].concat()));
    drop(q);
    let q = open(&f);
    assert_eq!(phase(&q, 1), Some(Phase::Complete));
    assert_eq!(*site.requests.lock().unwrap(), [(0, form)]);
}

/// Stops with half a file: the site breaks off, and then refuses the sign-in.
fn refused_halfway(f: &Fixture, site: &Site, q: &mut Queue, id: u64, refusal: Refusal) {
    site.change(|rules| rules.half = true);
    take_over(q, site.click(f, id, "one"));
    wait(|| {
        let half = q
            .snapshot()
            .iter()
            .any(|t| t.id == id && t.progress.downloaded == HALF as u64);
        half && site.offsets().last() == Some(&0)
    });
    site.change(|rules| {
        rules.half = false;
        rules.accepted = "two";
        rules.refusal = refusal;
    });
    wait(|| phase(q, id) == Some(Phase::Failed(Failure::ClickAgain)));
    assert!(!holds_identity(q, id));
}

fn assert_no_secrets(folder: &Path) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            assert_no_secrets(&path);
            continue;
        }
        // The queue holds its lock file open without sharing. It is always empty.
        let Ok(content) = fs::read(&path) else {
            assert!(path.ends_with("downloader.lock"));
            continue;
        };
        for secret in SECRETS.iter().chain([&CANARY]) {
            let wide: Vec<u8> = secret.encode_utf16().flat_map(u16::to_le_bytes).collect();
            for needle in [secret.as_bytes(), &wide] {
                let found = content.windows(needle.len()).any(|w| w == needle);
                assert!(!found, "{secret} in {}", path.display());
            }
        }
    }
}

#[test]
fn browser_task_waits_after_a_restart_and_continues_with_a_new_sign_in() {
    let f = Fixture::new();
    let site = Site::new();
    site.change(|rules| rules.half = true);
    let mut q = open(&f);
    take_over(&mut q, site.click(&f, 1, "one"));
    wait(|| q.snapshot()[0].progress.downloaded == HALF as u64);
    q.shutdown().unwrap();
    assert_no_secrets(f.dir.path());

    site.change(|rules| {
        rules.half = false;
        rules.accepted = "two";
    });
    let before = site.offsets();
    let mut q = open(&f);
    wait(|| phase(&q, 1) == Some(Phase::WaitingForBrowser));
    // Asking for it to go on does not help without the sign-in.
    q.resume(1).unwrap();
    wait(|| phase(&q, 1) == Some(Phase::WaitingForBrowser));
    thread::sleep(Duration::from_millis(200));
    assert_eq!(site.offsets(), before, "a request without the sign-in");
    assert_eq!(q.waiting_for_browser(), [(1, "127.0.0.1".to_owned())]);

    assert!(q.supply_identity(2, sign_in("two")).is_err());
    q.supply_identity(1, sign_in("two")).unwrap();
    verify(&f, &q, 1, 1);
    assert_eq!(site.offsets()[before.len()..], [HALF]);
    assert!(q.waiting_for_browser().is_empty());
    assert!(q.supply_identity(1, sign_in("two")).is_err());
    assert!(!format!("{:?}", q.snapshot()).contains("secret-"));
    assert_no_secrets(f.dir.path());
}

#[test]
fn browser_task_paused_by_the_user_stays_paused_after_a_restart() {
    let f = Fixture::new();
    let site = Site::new();
    site.change(|rules| rules.half = true);
    let mut q = open(&f);
    take_over(&mut q, site.click(&f, 1, "one"));
    wait(|| q.snapshot()[0].progress.downloaded == HALF as u64);
    q.pause(1).unwrap();
    assert!(holds_identity(&q, 1), "a pause keeps it");
    q.shutdown().unwrap();
    let mut q = open(&f);
    assert_eq!(phase(&q, 1), Some(Phase::Paused));
    assert!(q.waiting_for_browser().is_empty());
    q.resume(1).unwrap();
    wait(|| phase(&q, 1) == Some(Phase::WaitingForBrowser));
}

#[test]
fn browser_task_that_is_refused_continues_with_the_next_click() {
    for refusal in [Refusal::LoginPage, Refusal::Forbidden] {
        let f = Fixture::new();
        let site = Site::new();
        let mut q = open(&f);
        refused_halfway(&f, &site, &mut q, 1, refusal);
        assert_no_secrets(f.dir.path());

        take_over(&mut q, site.click(&f, 2, "two"));
        verify(&f, &q, 2, 1);
        assert_eq!(q.snapshot().len(), 1);
        assert_eq!(site.offsets().last(), Some(&HALF));
        assert_no_secrets(f.dir.path());
    }
}

#[test]
fn browser_click_on_a_newer_version_starts_from_zero() {
    let f = Fixture::new();
    let site = Site::new();
    let mut q = open(&f);
    refused_halfway(&f, &site, &mut q, 1, Refusal::Forbidden);
    site.change(|rules| rules.version = 2);
    take_over(&mut q, site.click(&f, 2, "two"));
    verify(&f, &q, 2, 2);
    assert_eq!(site.offsets()[site.offsets().len() - 2..], [HALF, 0]);
    assert_eq!(q.snapshot().len(), 1);
}

#[test]
fn browser_click_on_anything_else_is_a_new_task() {
    let f = Fixture::new();
    let q = f.queue(&Fake::default());
    let earlier = |id| Task {
        id,
        folder: f.dir.path().to_owned(),
        site: "portal.test".into(),
        hint: Some(NAME.into()),
        total: Some(SIZE as u64),
        checkpoint: vec![1],
        from_browser: true,
        phase: Phase::Failed(Failure::ClickAgain),
        ..Default::default()
    };
    let continues = |old: Vec<Task>, size: Option<u64>, change: &dyn Fn(&mut Task)| {
        let mut click = Task {
            checkpoint: Vec::new(),
            ..earlier(9)
        };
        change(&mut click);
        let mut state = q.state.lock().unwrap();
        state.tasks = old;
        state.earlier_click(&click, size).is_some()
    };
    let size = Some(SIZE as u64);
    assert!(continues(vec![earlier(1)], size, &|_| {}));
    assert!(!continues(vec![earlier(1), earlier(2)], size, &|_| {}));
    assert!(!continues(vec![earlier(1)], Some(5), &|_| {}));
    assert!(!continues(vec![earlier(1)], None, &|_| {}));
    assert!(!continues(vec![earlier(1)], size, &|t| t.hint = None));
    assert!(!continues(vec![earlier(1)], size, &|t| {
        t.site = "b.test".into()
    }));
    assert!(!continues(vec![earlier(1)], size, &|t| t.folder.push("b")));
    let paused = Task {
        phase: Phase::Paused,
        ..earlier(1)
    };
    assert!(!continues(vec![paused], size, &|_| {}));
}

#[test]
fn browser_task_with_a_pasted_link_needs_no_sign_in() {
    let f = Fixture::new();
    let site = Site::new();
    let mut q = open(&f);
    refused_halfway(&f, &site, &mut q, 1, Refusal::Forbidden);
    let count = site.offsets().len();
    q.replace_link(1, &site.url("data")).unwrap();
    wait(|| site.offsets().len() > count);
    // This site still refuses it, but as an ordinary link.
    wait(|| phase(&q, 1) == Some(Phase::Failed(Failure::Expired)));
}

#[test]
fn browser_task_forgets_its_sign_in_when_cancelled() {
    let f = Fixture::new();
    let site = Site::new();
    site.change(|rules| rules.half = true);
    let mut q = open(&f);
    take_over(&mut q, site.click(&f, 1, "one"));
    let identity = {
        let mut state = q.state.lock().unwrap();
        Arc::downgrade(state.task(1).unwrap().identity.as_ref().unwrap())
    };
    wait(|| q.snapshot()[0].progress.downloaded == HALF as u64);
    q.cancel(1).unwrap();
    wait(|| q.snapshot().is_empty());
    wait(|| identity.upgrade().is_none());
    assert_no_secrets(f.dir.path());
}

#[test]
fn trial_leaves_no_trace_until_the_browser_agrees() {
    let f = Fixture::new();
    let site = Site::new();
    let mut q = open(&f);
    let mut click = site.click(&f, 1, "one");
    let folder = f.dir.path().join("folder");
    fs::create_dir(&folder).unwrap();
    click.request.folder.clone_from(&folder);
    assert!(is_held(&mut q, click));
    assert!(q.snapshot().is_empty());
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    assert!(!q.decline(1));
    assert!(q.take(1).is_err(), "the browser kept it");
    thread::sleep(Duration::from_millis(100));
    assert!(q.snapshot().is_empty());
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    assert_no_secrets(f.dir.path());
}

#[test]
fn trial_without_confirmation_is_forgotten() {
    let f = Fixture::new();
    let site = Site::new();
    let mut q = open(&f);
    let (held, answer) = mpsc::channel();
    let within = Duration::from_millis(100);
    q.offer_within(site.click(&f, 1, "one"), held, within)
        .unwrap();
    answer.recv_timeout(Duration::from_secs(5)).unwrap();
    wait(|| {
        let state = q.state.lock().unwrap();
        state.trials[&1].identity.upgrade().is_none()
    });
    assert!(q.take(1).is_err());
    assert!(q.snapshot().is_empty());
    assert!(downloads(&f).is_empty());
}

#[test]
fn trial_uses_the_open_answer_and_asks_only_once() {
    let f = Fixture::new();
    let site = Site::new();
    let mut q = open(&f);
    assert!(is_held(&mut q, site.click(&f, 1, "one")));
    // From now on, nobody gets the file any more.
    site.change(|rules| rules.used_up = "data");
    q.take(1).unwrap();
    q.take(1).unwrap();
    assert!(q.decline(1), "a late drop recognizes the accepted task");
    let (held, answer) = mpsc::channel();
    assert!(q.offer(site.click(&f, 1, "one"), held).is_err());
    assert!(answer.recv().is_err());
    verify(&f, &q, 1, 1);
    assert!(q.decline(1), "the completed task is still accepted");
    assert_eq!(q.snapshot().len(), 1);
    assert_eq!(site.offsets(), [0]);
}

#[test]
fn trial_falls_back_to_the_last_address_once() {
    let f = Fixture::new();
    let site = Site::new();
    site.change(|rules| {
        rules.used_up = "data";
        rules.half = true;
    });
    let mut q = open(&f);
    let mut click = site.click(&f, 1, "one");
    click.last_url = Some(site.url("last"));
    take_over(&mut q, click);
    wait(|| q.snapshot()[0].progress.downloaded == HALF as u64);
    assert_eq!(site.offsets()[..2], [0, 0]);
    // The rest has to come from the address that worked.
    site.change(|rules| rules.half = false);
    verify(&f, &q, 1, 1);

    let mut click = site.click(&f, 2, "one");
    click.last_url = Some(site.url("data"));
    let before = site.offsets().len();
    assert!(!is_held(&mut q, click));
    assert_eq!(site.offsets().len(), before + 1, "the same address again");
}

#[test]
fn trial_refuses_what_the_browser_did_not_get() {
    let f = Fixture::new();
    let site = Site::new();
    let mut q = open(&f);
    for refusal in [Refusal::LoginPage, Refusal::Forbidden] {
        site.change(|rules| rules.refusal = refusal);
        assert!(!is_held(&mut q, site.click(&f, 1, "wrong")));
    }
    let mut click = site.click(&f, 1, "one");
    click.size = Some(5);
    assert!(!is_held(&mut q, click));
    assert!(q.take(1).is_err());
    assert!(q.snapshot().is_empty() && downloads(&f).is_empty());

    let hold = |size, kind: Option<&str>| trial::Hold::expecting(size, kind);
    let answer = |total, kind: Option<&str>| oriel_shell::fetch::Answer {
        total,
        content_type: kind.map(str::to_owned),
    };
    let pdf = Some("application/pdf");
    let zip = Some("Application/ZIP; x=y");
    assert!(hold(Some(3), pdf).matches(&answer(Some(3), zip)));
    assert!(!hold(None, pdf).matches(&answer(Some(3), zip)));
    assert!(!hold(Some(3), pdf).matches(&answer(None, zip)));
    assert!(hold(None, Some("application/zip")).matches(&answer(None, zip)));
    assert!(!hold(None, Some("application/octet-stream")).matches(&answer(None, zip)));
    assert!(hold(None, None).matches(&answer(None, zip)));
}

#[test]
fn trial_twice_by_the_user_gives_two_files() {
    let f = Fixture::new();
    let site = Site::new();
    let mut q = open(&f);
    take_over(&mut q, site.click(&f, 1, "one"));
    take_over(&mut q, site.click(&f, 2, "one"));
    wait(|| phase(&q, 1) == Some(Phase::Complete) && phase(&q, 2) == Some(Phase::Complete));
    let mut names = downloads(&f);
    names.sort();
    assert_eq!(names, ["report (1).bin", NAME]);
}

#[test]
fn trial_is_only_taken_when_it_is_on_disk() {
    let f = Fixture::new();
    let site = Site::new();
    let mut q = open(&f);
    assert!(is_held(&mut q, site.click(&f, 1, "one")));
    let hold = q.state.lock().unwrap().trials[&1].hold_for_test();
    // A folder in the place of the file cannot be replaced.
    let journal = f.paths.downloader_queue();
    let _ = fs::remove_file(&journal);
    fs::create_dir_all(journal.join("x")).unwrap();
    assert!(q.take(1).is_err());
    assert!(
        !hold.is_taken(),
        "a failed save must not release the held response"
    );
    assert!(q.snapshot().is_empty());
    assert!(!q.decline(1), "a failed save cannot produce a taken reply");
    fs::remove_dir_all(&journal).unwrap();
    assert!(q.take(1).is_err(), "it was given back to the browser");
    assert!(downloads(&f).is_empty());

    site.change(|rules| rules.half = true);
    take_over(&mut q, site.click(&f, 2, "one"));
    assert!(fs::read_to_string(&journal).unwrap().contains("\"id\":2"));
}

#[test]
fn trial_does_not_continue_what_the_user_cancelled_meanwhile() {
    let f = Fixture::new();
    let site = Site::new();
    let mut q = open(&f);
    refused_halfway(&f, &site, &mut q, 1, Refusal::Forbidden);
    assert!(is_held(&mut q, site.click(&f, 2, "two")));
    q.cancel(1).unwrap();
    assert!(q.take(2).is_err());
    wait(|| q.snapshot().is_empty() && downloads(&f).is_empty());
}

#[test]
fn trial_acquires_persisted_tasks_before_checking_duplicate_id() {
    let f = Fixture::new();
    let site = Site::new();
    site.change(|rules| rules.half = true);
    let mut owner_one = open(&f);
    take_over(&mut owner_one, site.click(&f, 7, "one"));
    wait(|| owner_one.snapshot()[0].progress.downloaded == HALF as u64);
    owner_one.pause(7).unwrap();

    // Open a second queue while the first still holds downloader.lock so tasks stay unloaded.
    let mut owner_two = open(&f);
    assert!(!owner_two.is_owner());
    owner_one.shutdown().unwrap();

    let (held, answer) = mpsc::channel();
    assert_eq!(
        owner_two
            .offer(site.click(&f, 7, "one"), held)
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    assert!(answer.recv().is_err());
    assert_eq!(owner_two.snapshot().len(), 1);
    assert_eq!(phase(&owner_two, 7), Some(Phase::Paused));
}

#[test]
fn trial_keeps_to_one_connection_when_the_site_is_busy() {
    use oriel_shell::fetch::Connections::{One, Several};
    let f = Fixture::new();
    let fake = Fake::default();
    let mut q = f.queue(&fake);
    for id in [3, 6, 1] {
        q.submit(f.request(id)).unwrap();
    }
    wait(|| q.state.lock().unwrap().active.len() == 3);
    let mut state = q.state.lock().unwrap();
    assert_eq!(state.connections_for("s0.test"), One);
    assert_eq!(state.connections_for("s1.test"), Several);
    state.config.max_active = 3;
    assert_eq!(state.connections_for("s1.test"), One);
}

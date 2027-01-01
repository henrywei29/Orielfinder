use super::*;
use crate::fetch::{run, Control, Outcome, RealClock, Resume, Source};
use oriel_core::test_root::TestDir;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
};

const AGENT: &str = "Browser/1.0 (canary-agent)";
const SIZE: usize = 8 * 1024 * 1024;

fn cookie(name: &str, domain: &str) -> Cookie {
    Cookie {
        name: Zeroizing::new(name.into()),
        value: Zeroizing::new("1".into()),
        domain: domain.into(),
        host_only: true,
        path: "/".into(),
        secure: false,
        expires: None,
    }
}

fn identity(page: &str, cookies: Vec<Cookie>) -> Identity {
    Identity::new(AGENT, page, cookies)
}

fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)
}

fn headers(identity: &Identity, url: &str) -> String {
    let mut headers = Zeroizing::new(String::new());
    identity
        .add_headers(&Address::parse(url).unwrap(), now(), &mut headers)
        .unwrap();
    headers.to_string()
}

#[test]
fn identity_gives_each_address_only_its_own_cookies() {
    let below = |name| Cookie {
        host_only: false,
        ..cookie(name, ".A.test")
    };
    let id = identity(
        "",
        vec![
            cookie("host", "a.test"),
            below("domain"),
            Cookie {
                path: "/files".into(),
                ..below("path")
            },
            Cookie {
                secure: true,
                ..below("secure")
            },
            Cookie {
                expires: Some(now()),
                ..below("old")
            },
            Cookie {
                expires: Some(now() + Duration::from_secs(1)),
                ..below("fresh")
            },
            cookie("other", "b.test"),
        ],
    );
    for (url, expected) in [
        (
            "https://a.test/files/x?q",
            "path=1; host=1; domain=1; secure=1; fresh=1",
        ),
        (
            "https://a.test/files",
            "path=1; host=1; domain=1; secure=1; fresh=1",
        ),
        (
            "https://a.test/files2",
            "host=1; domain=1; secure=1; fresh=1",
        ),
        ("http://a.test/", "host=1; domain=1; fresh=1"),
        ("https://x.a.test/", "domain=1; secure=1; fresh=1"),
        ("https://b.test/", "other=1"),
    ] {
        assert_eq!(
            headers(&id, url),
            format!("Cookie: {expected}\r\n"),
            "{url}"
        );
    }
    for url in ["https://nota.test/", "https://test/", "https://a.test.b/"] {
        assert_eq!(headers(&id, url), "", "{url}");
    }
    let numeric = Cookie {
        host_only: false,
        ..cookie("ip", "0.0.1")
    };
    assert_eq!(
        headers(&identity("", vec![numeric]), "http://127.0.0.1/"),
        ""
    );
}

#[test]
fn identity_remembers_only_cookies_that_a_site_may_set() {
    let from = Address::parse("https://files.a.test/get/one?x").unwrap();
    let sent = |line: &str, url: &str| {
        let id = identity("", vec![]);
        id.remember(line, &from, now());
        headers(&id, url)
    };
    let here = "https://files.a.test/get/two";
    for (line, accepted) in [
        ("n=1", true),
        ("n=1; Domain=a.test", true),
        ("n=1; domain=.A.test; Max-Age=5; HttpOnly", true),
        ("n=1; Expires=Fri, 09-Jan-2099 10:18:14 GMT", true),
        ("n=1; Domain=b.test", false),
        ("n=1; Domain=ta.test", false),
        ("n=1; Domain=more.files.a.test", false),
        ("n=1; Domain=test", false),
        ("n=1; Path=/elsewhere", false),
        ("n=1; Max-Age=0", false),
        ("n=1; Expires=Fri, 09 Jan 1999 10:18:14 GMT", false),
        ("n=1\r\nX-Bad: 2", false),
        ("nothing", false),
    ] {
        let expected = if accepted { "Cookie: n=1\r\n" } else { "" };
        assert_eq!(sent(line, here), expected, "{line}");
    }
    assert_eq!(
        sent("n=1; Path=/", "https://a.test/"),
        "",
        "no Domain given"
    );
    assert!(!sent("n=1; Path=/; Domain=a.test", "https://a.test/").is_empty());
    assert_eq!(sent("n=1", "https://files.a.test/"), "", "default path");

    let id = identity("", vec![cookie("n", "files.a.test")]);
    id.remember("n=2; Path=/", &from, now());
    assert_eq!(headers(&id, here), "Cookie: n=2\r\n");
    id.remember("n=; Path=/; Max-Age=-1", &from, now());
    assert_eq!(headers(&id, here), "");

    let id = identity(
        "",
        vec![Cookie {
            secure: true,
            ..cookie("n", "files.a.test")
        }],
    );
    let plain = Address::parse("http://files.a.test/").unwrap();
    id.remember("n=forged; Path=/", &plain, now());
    assert_eq!(headers(&id, here), "Cookie: n=1\r\n");
}

#[test]
fn identity_shortens_the_page_for_other_sites_and_hides_it_from_http() {
    let id = identity("https://user:secret@a.test/page?q=1#part", vec![]);
    for (url, expected) in [
        (
            "https://a.test/file",
            "Referer: https://a.test/page?q=1\r\n",
        ),
        ("https://b.test/file", "Referer: https://a.test/\r\n"),
        ("https://a.test:8443/file", "Referer: https://a.test/\r\n"),
        ("http://a.test/file", ""),
    ] {
        assert_eq!(headers(&id, url), expected, "{url}");
    }
    for page in ["", "about:blank", "file:///D:/x", "https://a.test/\r\nX: 1"] {
        assert_eq!(
            headers(&identity(page, vec![]), "https://a.test/"),
            "",
            "{page}"
        );
    }
}

#[test]
fn identity_drops_values_that_would_add_a_header() {
    let mut cookies = Vec::new();
    for (name, value) in [
        ("a\r\nX-Bad: 1", "1"),
        ("b", "1\r\nX-Bad: 1"),
        ("c", "1; d=2"),
        ("e", "\u{e9}"),
        ("f\0", "1"),
        ("", "1"),
        ("good", "1"),
    ] {
        cookies.push(Cookie {
            value: Zeroizing::new(value.into()),
            ..cookie(name, "a.test")
        });
    }
    let id = Identity::new("Agent\r\nX-Bad: 1", "", cookies);
    assert_eq!(headers(&id, "https://a.test/"), "Cookie: good=1\r\n");
    assert_eq!(id.agent(), None);
    assert_eq!(format!("{id:?}"), "Identity { cookies: 1, .. }");
    assert_eq!(format!("{:?}", cookie("canary", "a.test")), "Cookie");
}

type Answer = dyn Fn(usize, &str) -> Vec<u8> + Send + Sync;

/// One site on a loopback address of its own. It keeps the text of every request.
struct Site {
    addr: SocketAddr,
    heads: Arc<Mutex<Vec<String>>>,
    bodies: Arc<Mutex<Vec<Vec<u8>>>>,
    worker: Option<JoinHandle<()>>,
}

impl Site {
    fn new(ip: &str, answer: impl Fn(usize, &str) -> Vec<u8> + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind((ip, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let heads = Arc::new(Mutex::new(Vec::new()));
        let log = heads.clone();
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let received_bodies = bodies.clone();
        let answer: Box<Answer> = Box::new(answer);
        let worker = thread::spawn(move || {
            thread::scope(|scope| {
                for stream in listener.incoming() {
                    let mut stream = stream.unwrap();
                    let mut reader = BufReader::new(&stream);
                    let head = read_head(&mut reader);
                    if head.is_empty() {
                        break;
                    }
                    let len = field(&head, "Content-Length").map_or(0, |n| n.parse().unwrap());
                    let mut body = vec![0; len];
                    reader.read_exact(&mut body).unwrap();
                    received_bodies.lock().unwrap().push(body);
                    let mut log = log.lock().unwrap();
                    let index = log.len();
                    log.push(head.clone());
                    drop(log);
                    let reply = answer(index, &head);
                    // The downloader may close first, for example after a pause.
                    scope.spawn(move || stream.write_all(&reply));
                }
            })
        });
        Self {
            addr,
            heads,
            bodies,
            worker: Some(worker),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    fn heads(&self) -> Vec<String> {
        self.heads.lock().unwrap().clone()
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = TcpStream::connect(self.addr);
        self.worker.take().unwrap().join().unwrap();
    }
}

fn read_head(reader: &mut impl BufRead) -> String {
    let mut head = String::new();
    while reader.read_line(&mut head).is_ok_and(|n| n > 2) {}
    head
}

#[test]
fn form_posts_exact_bytes_and_switches_method_only_for_301_302_303() {
    let body = b"form-canary=\0\xff&opt=one+two";
    let origin = "http://form-origin.test";
    let content_type = "text/plain; charset=windows-1252";
    for status in [301, 302, 303, 307, 308] {
        let site = Site::new("127.0.0.1", move |index, _| {
            if index == 0 {
                return format!("HTTP/1.1 {status} Redirect\r\nLocation: /file.bin\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes();
            }
            b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfile".to_vec()
        });
        let form = FormSubmission::new(
            content_type.to_owned().into(),
            origin.to_owned().into(),
            body.to_vec().into(),
        )
        .unwrap();
        let page = site.url("/page");
        let identity = identity(&page, vec![cookie("session", "127.0.0.1")]).with_form(form);
        let debug = format!("{identity:?}");
        for secret in ["form-canary", origin, content_type] {
            assert!(!debug.contains(secret));
        }
        let start = Address::parse(&site.url("/create")).unwrap();
        let cancel = crate::http::CancelToken::new();
        let response = crate::fetch::request::open(&start, None, Some(&identity), &cancel).unwrap();
        assert_eq!(response.response.read_limited(4).unwrap(), b"file");
        let requests = site.heads();
        let bodies = site.bodies.lock().unwrap();
        for (index, expected_path) in ["/create", "/file.bin"].into_iter().enumerate() {
            let post = index == 0 || matches!(status, 307 | 308);
            let head = &requests[index];
            let method = if post { "POST" } else { "GET" };
            assert!(
                head.starts_with(&format!("{method} {expected_path} ")),
                "expected {method} {expected_path}"
            );
            assert!(field(head, "Range").is_none());
            assert_eq!(field(head, "Cookie").as_deref(), Some("session=1"));
            assert_eq!(field(head, "User-Agent").as_deref(), Some(AGENT));
            assert_eq!(field(head, "Referer").as_deref(), Some(page.as_str()));
            assert_eq!(
                field(head, "Content-Type").as_deref(),
                post.then_some(content_type)
            );
            assert_eq!(field(head, "Origin").as_deref(), post.then_some(origin));
            assert_eq!(
                field(head, "Content-Length"),
                post.then(|| body.len().to_string())
            );
            assert_eq!(bodies[index], if post { &body[..] } else { &[] });
        }
        assert!(matches!(
            crate::fetch::request::open(&start, None, Some(&identity), &cancel),
            Err(Error::UseBrowser)
        ));
        assert_eq!(site.heads().len(), 2);
    }
}

#[test]
fn form_redirect_resolution_rejects_https_to_http_before_the_next_request() {
    let start = Address::parse("https://127.0.0.1/create").unwrap();
    assert!(matches!(
        start.redirect("http://127.0.0.1/file"),
        Err(Error::InvalidAddress)
    ));
    assert!(start.redirect("https://127.0.0.1/file").is_ok());
}

fn field(head: &str, name: &str) -> Option<String> {
    head.lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
        .map(str::to_owned)
}

fn redirect(to: &str, cookies: &[&str]) -> Vec<u8> {
    let mut reply = format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\n");
    for cookie in cookies {
        reply.push_str(&format!("Set-Cookie: {cookie}\r\n"));
    }
    reply.push_str("Content-Length: 0\r\nConnection: close\r\n\r\n");
    reply.into_bytes()
}

fn first_byte(head: &str) -> usize {
    let range = field(head, "Range").unwrap();
    let start = range["bytes=".len()..].split('-').next().unwrap();
    start.parse().unwrap()
}

fn file(head: &str, size: usize) -> Vec<u8> {
    let start = first_byte(head);
    let range = field(head, "Range").unwrap();
    let end = range.rsplit('-').next().unwrap();
    let end = end.parse().unwrap_or(size - 1);
    let mut reply = format!(
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{size}\r\nContent-Length: {}\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
        end + 1 - start
    )
    .into_bytes();
    reply.extend((start..=end).map(|i| (i ^ (i >> 9)) as u8));
    reply
}

fn fetch(
    url: &str,
    identity: Option<&Identity>,
    folder: &Path,
    resume: Option<&Resume>,
    pause_at_once: bool,
) -> Result<Outcome, Error> {
    let control = Control::default();
    let source = Source { url, identity };
    run(
        source,
        &folder.join("part"),
        &folder.join("done"),
        resume,
        &control,
        |progress| {
            if pause_at_once && progress.downloaded > 0 {
                control.pause();
            }
        },
        &RealClock,
    )
}

#[test]
fn identity_follows_redirects_without_mixing_sites() {
    let dir = TestDir::new("fetch", "identity");
    let third = Site::new("127.0.0.3", |_, head| file(head, 1000));
    let next = third.url("/file");
    let second = Site::new("127.0.0.2", move |_, _| {
        redirect(&next, &["third=stolen; Domain=127.0.0.3"])
    });
    let next = second.url("/hop");
    let first = Site::new("127.0.0.1", move |index, _| match index {
        0 => redirect("/again", &["step=one; Path=/", "more=two; Path=/"]),
        _ => redirect(&next, &["second=stolen; Domain=127.0.0.2"]),
    });
    let id = identity(
        &first.url("/page?canary"),
        vec![
            cookie("first", "127.0.0.1"),
            cookie("second", "127.0.0.2"),
            cookie("third", "127.0.0.3"),
        ],
    );
    fetch(&first.url("/start"), Some(&id), dir.path(), None, false).unwrap();

    let sent = |site: &Site, name| -> Vec<_> {
        site.heads().iter().map(|head| field(head, name)).collect()
    };
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(
        sent(&first, "Cookie"),
        [some("first=1"), some("first=1; step=one; more=two")]
    );
    assert_eq!(sent(&second, "Cookie"), [some("second=1")]);
    assert_eq!(sent(&third, "Cookie"), [some("third=1")]);
    let page = some(&first.url("/page?canary"));
    assert_eq!(sent(&first, "Referer"), [page.clone(), page]);
    let only_the_site = || [some(&first.url("/"))];
    assert_eq!(sent(&second, "Referer"), only_the_site());
    assert_eq!(sent(&third, "Referer"), only_the_site());
}

/// The split, a broken connection, an expired endpoint and a pause all send requests
/// from different places in the code.
#[test]
fn identity_accompanies_every_request_of_a_file() {
    let dir = TestDir::new("fetch", "identity-ranges");
    let resumed = Arc::new(AtomicBool::new(false));
    let broken_at = Arc::new(Mutex::new(None));
    let (second_run, broken) = (resumed.clone(), broken_at.clone());
    let answered = AtomicUsize::new(0);
    let site = Site::new("127.0.0.1", move |_, head| {
        if head.starts_with("GET /start") {
            return redirect("/file", &["step=one; Path=/"]);
        }
        if !second_run.load(Ordering::Acquire) {
            return file(head, SIZE)[..300_000].to_vec();
        }
        match answered.fetch_add(1, Ordering::AcqRel) {
            // An expired endpoint sends the downloader back to the start.
            0 => b"HTTP/1.1 403 Old\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
            // One stream breaks and has to be continued.
            1 => {
                *broken.lock().unwrap() = Some(first_byte(head));
                file(head, SIZE)[..50_000].to_vec()
            }
            _ => file(head, SIZE),
        }
    });
    let id = identity(&site.url("/page"), vec![cookie("login", "127.0.0.1")]);
    let url = site.url("/start");
    let paused = fetch(&url, Some(&id), dir.path(), None, true).unwrap();
    let Outcome::Paused(resume) = paused else {
        panic!("not paused")
    };
    resumed.store(true, Ordering::Release);
    fetch(&url, Some(&id), dir.path(), Some(&resume), false).unwrap();

    let done = std::fs::read(dir.path().join("done")).unwrap();
    assert!(done
        .iter()
        .enumerate()
        .all(|(i, b)| *b == (i ^ (i >> 9)) as u8));
    assert_eq!(done.len(), SIZE);
    let heads = site.heads();
    let renewals = heads.iter().filter(|h| h.starts_with("GET /start"));
    assert_eq!(renewals.count(), 2);
    let broken = broken_at.lock().unwrap().unwrap();
    assert!(heads
        .iter()
        .any(|h| (broken + 1..broken + 50_000).contains(&first_byte(h))));
    for head in &heads {
        let cookies = field(head, "Cookie").unwrap();
        assert!(cookies.starts_with("login=1"), "{cookies}");
        assert_eq!(field(head, "User-Agent").as_deref(), Some(AGENT));
        assert_eq!(field(head, "Referer"), Some(site.url("/page")));
        if head.starts_with("GET /file") {
            assert_eq!(cookies, "login=1; step=one");
        }
    }
}

#[test]
fn identity_free_requests_are_unchanged() {
    let dir = TestDir::new("fetch", "identity-none");
    let site = Site::new("127.0.0.1", |index, head| match index {
        0 => redirect("/file", &["step=one; Path=/"]),
        _ => file(head, 1000),
    });
    fetch(&site.url("/start"), None, dir.path(), None, false).unwrap();
    let expected = |path| {
        format!(
            "GET {path} HTTP/1.1\r\nConnection: Keep-Alive\r\nAccept-Encoding: identity\r\nRange: bytes=0-\r\nUser-Agent: OrielFolder\r\nHost: {}\r\n\r\n",
            site.addr
        )
    };
    assert_eq!(site.heads(), [expected("/start"), expected("/file")]);
}

#[test]
fn identity_too_large_for_a_request_is_left_to_the_browser() {
    let dir = TestDir::new("fetch", "identity-large");
    let site = Site::new("127.0.0.1", |_, head| file(head, 1000));
    let id = identity(
        "",
        vec![Cookie {
            value: Zeroizing::new("x".repeat(MAX_REQUEST_HEADERS)),
            ..cookie("big", "127.0.0.1")
        }],
    );
    let result = fetch(&site.url("/file"), Some(&id), dir.path(), None, false);
    assert_eq!(result.unwrap_err(), Error::UseBrowser);
    assert!(site.heads().is_empty());
}

//! Localhost-only WinHTTP integration tests for update manifest fetching and installer downloads.

use oriel_shell::update::{
    manifest::{installer_filename, Manifest, Version},
    net::{cleanup_updates_dir, download_installer, fetch_manifest, CancelToken, NetError},
    policy::UrlPolicy,
    verify::{inspect_leaf_fingerprint, Sha256, SignatureStatus, SignerPolicy},
};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
enum Route {
    Ok {
        body: Vec<u8>,
        content_type: &'static str,
    },
    /// Send a Content-Length header that differs from `body.len()`, or omit it.
    RawBody {
        body: Vec<u8>,
        declared_len: Option<u64>,
    },
    /// Send HTTP 200 with `declared_len`, write `partial`, flush, and drop socket.
    DropMidway {
        partial: Vec<u8>,
        declared_len: u64,
    },
    /// Stream slowly so the client can cancel mid-download.
    SlowStream {
        chunk: Vec<u8>,
        chunks: usize,
        delay: Duration,
    },
    Status(u16),
    Redirect(String),
}

struct TestServer {
    port: u16,
    stop: Arc<AtomicBool>,
    routes: Arc<Mutex<HashMap<String, Route>>>,
    hits: Arc<AtomicUsize>,
}

impl TestServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let routes: Arc<Mutex<HashMap<String, Route>>> = Arc::new(Mutex::new(HashMap::new()));
        let hits = Arc::new(AtomicUsize::new(0));

        let stop_bg = stop.clone();
        let routes_bg = routes.clone();
        let hits_bg = hits.clone();
        thread::spawn(move || {
            while !stop_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let routes = routes_bg.clone();
                        let hits = hits_bg.clone();
                        thread::spawn(move || {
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
                            let route = routes.lock().unwrap().get(&path).cloned();
                            match route {
                                Some(Route::Ok { body, content_type }) => {
                                    let hdr = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                        body.len()
                                    );
                                    let _ = stream.write_all(hdr.as_bytes());
                                    let _ = stream.write_all(&body);
                                }
                                Some(Route::RawBody { body, declared_len }) => {
                                    let cl = declared_len
                                        .map(|l| format!("Content-Length: {l}\r\n"))
                                        .unwrap_or_default();
                                    let hdr =
                                        format!("HTTP/1.1 200 OK\r\n{cl}Connection: close\r\n\r\n");
                                    let _ = stream.write_all(hdr.as_bytes());
                                    let _ = stream.write_all(&body);
                                }
                                Some(Route::DropMidway {
                                    partial,
                                    declared_len,
                                }) => {
                                    let hdr = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Length: {declared_len}\r\nConnection: close\r\n\r\n"
                                    );
                                    let _ = stream.write_all(hdr.as_bytes());
                                    let _ = stream.write_all(&partial);
                                    let _ = stream.flush();
                                    // Drop immediately without sending remaining bytes.
                                }
                                Some(Route::SlowStream {
                                    chunk,
                                    chunks,
                                    delay,
                                }) => {
                                    let total = chunk.len() * chunks;
                                    let hdr = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                                    );
                                    let _ = stream.write_all(hdr.as_bytes());
                                    let _ = stream.flush();
                                    for _ in 0..chunks {
                                        if stream.write_all(&chunk).is_err() {
                                            break;
                                        }
                                        let _ = stream.flush();
                                        thread::sleep(delay);
                                    }
                                }
                                Some(Route::Status(code)) => {
                                    let hdr = format!(
                                        "HTTP/1.1 {code} Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                    );
                                    let _ = stream.write_all(hdr.as_bytes());
                                }
                                Some(Route::Redirect(loc)) => {
                                    let hdr = format!(
                                        "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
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
            routes,
            hits,
        }
    }

    fn set(&self, path: &str, route: Route) {
        self.routes.lock().unwrap().insert(path.to_owned(), route);
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn temp_updates_dir(tag: &str) -> PathBuf {
    let root = std::env::var_os("ORIEL_TEST_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"D:\codex\m10-4\test-tmp"));
    let dir = root.join(format!(
        "{tag}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn assert_dir_empty(dir: &Path) {
    let entries: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(
        entries.is_empty(),
        "expected empty updates dir {}, found {entries:?}",
        dir.display()
    );
}

fn manifest_json(url: &str, version: &str, size: u64, sha256: &str) -> Vec<u8> {
    format!(
        r#"{{
            "schema": 1,
            "version": "{version}",
            "released": "2027-01-10",
            "notes": {{ "en": "Release notes for {version}", "zh-Hans": "版本 {version} 说明" }},
            "installer": {{
                "url": "{url}",
                "size": {size},
                "sha256": "{sha256}"
            }}
        }}"#
    )
    .into_bytes()
}

fn make_manifest(url: &str, version: &str, size: u64, sha256: &str) -> Manifest {
    oriel_shell::update::manifest::parse_manifest(
        &manifest_json(url, version, size, sha256),
        UrlPolicy::DevLoopback,
    )
    .unwrap()
}

#[test]
fn fetch_manifest_handles_success_redirects_errors_and_oversize() {
    let srv = TestServer::start();
    let payload = b"setup-bytes";
    let sha = Sha256::hash_bytes_hex(payload).unwrap();
    let body = manifest_json(&srv.url("/setup.exe"), "2.0.1", payload.len() as u64, &sha);

    srv.set(
        "/update.json",
        Route::Ok {
            body: body.clone(),
            content_type: "application/json",
        },
    );
    srv.set("/redir", Route::Redirect(srv.url("/update.json")));
    srv.set(
        "/redir-outside",
        Route::Redirect("https://evil.example/update.json".into()),
    );
    srv.set("/loop", Route::Redirect("/loop".into()));
    srv.set("/err404", Route::Status(404));
    srv.set("/err500", Route::Status(500));
    srv.set(
        "/huge.json",
        Route::Ok {
            body: vec![b' '; 65 * 1024],
            content_type: "application/json",
        },
    );

    let cancel = CancelToken::new();
    let ua = "OrielFolderDev/2.0.0 (Windows)";

    let m = fetch_manifest(
        &UrlPolicy::DevLoopback
            .validate_url(&srv.url("/update.json"))
            .unwrap(),
        UrlPolicy::DevLoopback,
        ua,
        &cancel,
    )
    .unwrap();
    assert_eq!(m.version, Version::parse("2.0.1").unwrap());
    assert_eq!(m.notes_for("zh-Hans"), "版本 2.0.1 说明");

    // Redirect within loopback works
    let m2 = fetch_manifest(
        &UrlPolicy::DevLoopback
            .validate_url(&srv.url("/redir"))
            .unwrap(),
        UrlPolicy::DevLoopback,
        ua,
        &cancel,
    )
    .unwrap();
    assert_eq!(m2.version, m.version);

    // Redirect outside allowlist is rejected before connecting
    assert!(matches!(
        fetch_manifest(
            &UrlPolicy::DevLoopback
                .validate_url(&srv.url("/redir-outside"))
                .unwrap(),
            UrlPolicy::DevLoopback,
            ua,
            &cancel,
        ),
        Err(NetError::Policy(_))
    ));

    // > 5 redirects rejected
    assert_eq!(
        fetch_manifest(
            &UrlPolicy::DevLoopback
                .validate_url(&srv.url("/loop"))
                .unwrap(),
            UrlPolicy::DevLoopback,
            ua,
            &cancel,
        ),
        Err(NetError::TooManyRedirects)
    );

    // 404 / 500
    assert_eq!(
        fetch_manifest(
            &UrlPolicy::DevLoopback
                .validate_url(&srv.url("/err404"))
                .unwrap(),
            UrlPolicy::DevLoopback,
            ua,
            &cancel,
        ),
        Err(NetError::HttpStatus(404))
    );
    assert_eq!(
        fetch_manifest(
            &UrlPolicy::DevLoopback
                .validate_url(&srv.url("/err500"))
                .unwrap(),
            UrlPolicy::DevLoopback,
            ua,
            &cancel,
        ),
        Err(NetError::HttpStatus(500))
    );

    // > 64 KB rejected
    assert!(matches!(
        fetch_manifest(
            &UrlPolicy::DevLoopback
                .validate_url(&srv.url("/huge.json"))
                .unwrap(),
            UrlPolicy::DevLoopback,
            ua,
            &cancel,
        ),
        Err(NetError::Manifest(_))
    ));
    assert!(srv.hits.load(Ordering::Relaxed) >= 6);
}

#[test]
fn download_success_and_all_failure_modes_leave_no_part_or_installer() {
    let srv = TestServer::start();
    let payload: Vec<u8> = (0..128 * 1024).map(|i| (i % 251) as u8).collect();
    let sha = Sha256::hash_bytes_hex(&payload).unwrap();
    let bad_sha = if sha.starts_with('0') {
        "f".repeat(64)
    } else {
        "0".repeat(64)
    };

    srv.set(
        "/arbitrary-url-name.bin",
        Route::Ok {
            body: payload.clone(),
            content_type: "application/octet-stream",
        },
    );
    srv.set(
        "/too-many-no-cl",
        Route::RawBody {
            body: [payload.as_slice(), b"extra-bytes"].concat(),
            declared_len: None,
        },
    );
    srv.set(
        "/too-few-no-cl",
        Route::RawBody {
            body: payload[..payload.len() - 17].to_vec(),
            declared_len: None,
        },
    );
    srv.set(
        "/drop-midway",
        Route::DropMidway {
            partial: payload[..payload.len() / 2].to_vec(),
            declared_len: payload.len() as u64,
        },
    );
    srv.set("/err404", Route::Status(404));
    srv.set("/err500", Route::Status(500));

    let ua = "OrielFolderDev/2.0.0 (Windows)";
    let cancel = CancelToken::new();

    // 1. Success: uses program-generated filename, never URL name.
    {
        let dir = temp_updates_dir("dl-ok");
        let manifest = make_manifest(
            &srv.url("/arbitrary-url-name.bin"),
            "2.0.1",
            payload.len() as u64,
            &sha,
        );
        let mut last_progress = 0;
        let path = download_installer(
            &manifest,
            UrlPolicy::DevLoopback,
            ua,
            &dir,
            true,
            &SignerPolicy::Skip,
            &cancel,
            |done, total| {
                assert_eq!(total, payload.len() as u64);
                last_progress = done;
            },
        )
        .unwrap();
        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            installer_filename(true, Version::parse("2.0.1").unwrap())
        );
        assert_eq!(fs::read(&path).unwrap(), payload);
        assert_eq!(last_progress, payload.len() as u64);
        assert!(!dir
            .join(format!(
                "{}.part",
                path.file_name().unwrap().to_str().unwrap()
            ))
            .exists());
        let _ = fs::remove_dir_all(&dir);
    }

    // 2. SHA-256 mismatch
    {
        let dir = temp_updates_dir("dl-bad-sha");
        let manifest = make_manifest(
            &srv.url("/arbitrary-url-name.bin"),
            "2.0.1",
            payload.len() as u64,
            &bad_sha,
        );
        let err = download_installer(
            &manifest,
            UrlPolicy::DevLoopback,
            ua,
            &dir,
            true,
            &SignerPolicy::Skip,
            &cancel,
            |_, _| {},
        )
        .unwrap_err();
        assert!(matches!(err, NetError::HashMismatch { .. }), "{err:?}");
        assert_dir_empty(&dir);
        let _ = fs::remove_dir_all(&dir);
    }

    // 3. Size mismatch (more bytes than manifest)
    {
        let dir = temp_updates_dir("dl-too-many");
        let manifest = make_manifest(
            &srv.url("/too-many-no-cl"),
            "2.0.1",
            payload.len() as u64,
            &sha,
        );
        let err = download_installer(
            &manifest,
            UrlPolicy::DevLoopback,
            ua,
            &dir,
            true,
            &SignerPolicy::Skip,
            &cancel,
            |_, _| {},
        )
        .unwrap_err();
        assert!(matches!(err, NetError::SizeMismatch { .. }), "{err:?}");
        assert_dir_empty(&dir);
        let _ = fs::remove_dir_all(&dir);
    }

    // 4. Size mismatch (fewer bytes than manifest)
    {
        let dir = temp_updates_dir("dl-too-few");
        let manifest = make_manifest(
            &srv.url("/too-few-no-cl"),
            "2.0.1",
            payload.len() as u64,
            &sha,
        );
        let err = download_installer(
            &manifest,
            UrlPolicy::DevLoopback,
            ua,
            &dir,
            true,
            &SignerPolicy::Skip,
            &cancel,
            |_, _| {},
        )
        .unwrap_err();
        assert!(matches!(err, NetError::SizeMismatch { .. }), "{err:?}");
        assert_dir_empty(&dir);
        let _ = fs::remove_dir_all(&dir);
    }

    // 5. Connection dropped midway
    {
        let dir = temp_updates_dir("dl-drop");
        let manifest = make_manifest(
            &srv.url("/drop-midway"),
            "2.0.1",
            payload.len() as u64,
            &sha,
        );
        let err = download_installer(
            &manifest,
            UrlPolicy::DevLoopback,
            ua,
            &dir,
            true,
            &SignerPolicy::Skip,
            &cancel,
            |_, _| {},
        )
        .unwrap_err();
        assert!(
            matches!(err, NetError::SizeMismatch { .. } | NetError::Network(_)),
            "{err:?}"
        );
        assert_dir_empty(&dir);
        let _ = fs::remove_dir_all(&dir);
    }

    // 6. 404 & 500
    for (route, expected) in [("/err404", 404u32), ("/err500", 500u32)] {
        let dir = temp_updates_dir(&format!("dl-http-{expected}"));
        let manifest = make_manifest(&srv.url(route), "2.0.1", payload.len() as u64, &sha);
        let err = download_installer(
            &manifest,
            UrlPolicy::DevLoopback,
            ua,
            &dir,
            true,
            &SignerPolicy::Skip,
            &cancel,
            |_, _| {},
        )
        .unwrap_err();
        assert_eq!(err, NetError::HttpStatus(expected));
        assert_dir_empty(&dir);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn download_cancellation_aborts_promptly_and_cleans_part_file() {
    let srv = TestServer::start();
    let chunk = vec![0xABu8; 4096];
    let chunks = 40;
    let total = (chunk.len() * chunks) as u64;
    srv.set(
        "/slow.exe",
        Route::SlowStream {
            chunk,
            chunks,
            delay: Duration::from_millis(80),
        },
    );

    let dir = temp_updates_dir("dl-cancel");
    let manifest = make_manifest(&srv.url("/slow.exe"), "2.0.1", total, &"0".repeat(64));
    let cancel = CancelToken::new();
    let cancel_bg = cancel.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(120));
        cancel_bg.cancel();
    });

    let err = download_installer(
        &manifest,
        UrlPolicy::DevLoopback,
        "OrielFolderDev/2.0.0 (Windows)",
        &dir,
        true,
        &SignerPolicy::Skip,
        &cancel,
        |_, _| {},
    )
    .unwrap_err();
    assert_eq!(err, NetError::Cancelled);
    assert_dir_empty(&dir);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn download_enforces_authenticode_signer_policy_when_required() {
    let sample = std::env::var_os("ORIEL_TEST_SIGNED_SAMPLE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"D:\project\Orielfolder\.tools\InnoSetup\ISCC.exe"));
    assert!(
        sample.is_file(),
        "Signed sample not found at {}",
        sample.display()
    );
    let bytes = fs::read(&sample).unwrap();
    let sha = Sha256::hash_bytes_hex(&bytes).unwrap();
    let fp = inspect_leaf_fingerprint(&sample).unwrap();
    let wrong_fp = if fp.starts_with('0') {
        "f".repeat(64)
    } else {
        "0".repeat(64)
    };

    let srv = TestServer::start();
    srv.set(
        "/signed.exe",
        Route::Ok {
            body: bytes.clone(),
            content_type: "application/octet-stream",
        },
    );
    let manifest = make_manifest(&srv.url("/signed.exe"), "2.0.1", bytes.len() as u64, &sha);
    let cancel = CancelToken::new();

    // Wrong signer rejected & .part cleaned
    let dir_bad = temp_updates_dir("dl-sig-bad");
    let err = download_installer(
        &manifest,
        UrlPolicy::DevLoopback,
        "OrielFolderDev/2.0.0 (Windows)",
        &dir_bad,
        true,
        &SignerPolicy::Require(vec![wrong_fp]),
        &cancel,
        |_, _| {},
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            NetError::Signature(SignatureStatus::UntrustedSigner { .. })
        ),
        "{err:?}"
    );
    assert_dir_empty(&dir_bad);
    let _ = fs::remove_dir_all(&dir_bad);

    // Matching signer passes
    let dir_ok = temp_updates_dir("dl-sig-ok");
    let path = download_installer(
        &manifest,
        UrlPolicy::DevLoopback,
        "OrielFolderDev/2.0.0 (Windows)",
        &dir_ok,
        true,
        &SignerPolicy::Require(vec![fp]),
        &cancel,
        |_, _| {},
    )
    .unwrap();
    assert!(path.is_file());
    let _ = fs::remove_dir_all(&dir_ok);
}

#[test]
fn cleanup_only_removes_owned_parts_and_old_installers() {
    let dir = temp_updates_dir("cleanup");
    fs::write(dir.join("OrielFolderDev-2.0.1-x64-Setup.exe.part"), b"part").unwrap();
    fs::write(dir.join("OrielFolderDev-2.0.0-x64-Setup.exe"), b"old").unwrap();
    fs::write(dir.join("OrielFolderDev-1.9.0-x64-Setup.exe"), b"older").unwrap();
    fs::write(dir.join("OrielFolderDev-2.0.2-x64-Setup.exe"), b"newer").unwrap();
    fs::write(
        dir.join("OrielFolder-2.0.0-x64-Setup.exe"),
        b"release-other",
    )
    .unwrap();
    fs::write(dir.join("install-2.0.1.log"), b"log").unwrap();
    fs::write(dir.join("pending.json"), b"{}").unwrap();
    fs::write(dir.join("user-file.txt"), b"keep").unwrap();

    cleanup_updates_dir(&dir, true, Version::parse("2.0.0").unwrap(), None);

    assert!(!dir.join("OrielFolderDev-2.0.1-x64-Setup.exe.part").exists());
    assert!(!dir.join("OrielFolderDev-2.0.0-x64-Setup.exe").exists());
    assert!(!dir.join("OrielFolderDev-1.9.0-x64-Setup.exe").exists());
    assert!(dir.join("OrielFolderDev-2.0.2-x64-Setup.exe").exists());
    assert!(dir.join("OrielFolder-2.0.0-x64-Setup.exe").exists());
    assert!(dir.join("install-2.0.1.log").exists());
    assert!(dir.join("pending.json").exists());
    assert!(dir.join("user-file.txt").exists());
    let _ = fs::remove_dir_all(&dir);
}

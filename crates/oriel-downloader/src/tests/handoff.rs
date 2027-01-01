use super::{external::assert_disk_clean, *};
use crate::discover::{discover_from, DiscoverySources};
use oriel_downloads::Rule;
use oriel_shell::{
    external_downloaders::UninstallEntry,
    fetch::{Cookie, Identity},
};
use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::Path,
    process::Command,
    sync::mpsc,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const COOKIE_SECRET: &str = "secret-cookie-9a";

fn compile_recorder(dir: &Path, stem: &str) -> PathBuf {
    let exe = dir.join(format!("{stem}.exe"));
    let src = dir.join(format!("{stem}.rs"));
    // Writes received arguments separated by NUL after redacting any canary query string,
    // and appends one line per invocation so duplicate launches are detected immediately.
    fs::write(
        &src,
        r#"
        use std::io::Write;
        fn main() {
            let args: Vec<String> = std::env::args()
                .skip(1)
                .map(|arg| match arg.split_once('?') {
                    Some((base, _)) if base.starts_with("http") => format!("{base}?redacted"),
                    _ => arg,
                })
                .collect();
            let log = std::env::current_exe().unwrap().with_extension("calls");
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)
                .unwrap();
            writeln!(file, "{}", args.join("\t")).unwrap();
        }
        "#,
    )
    .unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    assert!(Command::new(rustc)
        .creation_flags(CREATE_NO_WINDOW)
        .args(["--crate-name", "recorder_fixture"])
        .arg(&src)
        .arg("-o")
        .arg(&exe)
        .status()
        .unwrap()
        .success());
    let _ = fs::remove_file(&src);
    exe
}

fn read_calls(exe: &Path) -> Vec<Vec<String>> {
    let Ok(raw) = fs::read_to_string(exe.with_extension("calls")) else {
        return Vec::new();
    };
    raw.lines()
        .map(|line| line.split('\t').map(str::to_owned).collect())
        .collect()
}

#[test]
fn a_verified_candidate_uses_shared_attributes_until_the_file_changes() {
    let fixture = Fixture::new();
    let mut task = Task {
        id: 81,
        folder: fixture.dir.path().into(),
        name: Some("candidate.bin".into()),
        phase: Phase::HandedOff {
            likely_complete: false,
        },
        ..Default::default()
    };
    let start = Instant::now();
    let stable = Duration::from_secs(10);
    let interval = Duration::from_secs(1);
    let mut poll = |at| {
        let mut check = task.candidate_poll(at).unwrap();
        let due = check.check(at, stable, interval);
        check.apply(&mut task, due);
        (task.phase, due)
    };
    let (waiting, due) = poll(start);
    assert_eq!(due, start + Duration::from_secs(2));
    let (_, due) = poll(start + Duration::from_secs(600));
    assert_eq!(due, start + Duration::from_secs(630));

    let path = fixture.dir.path().join("candidate.bin");
    fs::write(&path, b"first").unwrap();
    assert_eq!(poll(due).0, waiting);
    let verified = Phase::HandedOff {
        likely_complete: true,
    };
    assert_eq!(poll(due + stable).0, verified);
    let mut writer = OpenOptions::new()
        .append(true)
        .share_mode(7)
        .open(&path)
        .unwrap();
    assert_eq!(poll(due + stable + interval).0, verified);
    writer.write_all(b" changed").unwrap();
    assert_eq!(poll(due + stable + interval * 2).0, waiting);
}

#[test]
fn confirm_rechecks_its_own_sidecar_after_the_poll() {
    let fixture = Fixture::new();
    let mut queue = Queue::open(fixture.paths.clone(), Config::default()).unwrap();
    let mut request = fixture.request(82);
    request.name = Some("candidate.bin".into());
    let mut task = Task::new(request).unwrap();
    task.backend = Selection::Idm(Idm::new(fixture.dir.path().join("fixture.exe"), false).unwrap());
    task.phase = Phase::HandedOff {
        likely_complete: false,
    };
    fs::write(task.path(), b"complete").unwrap();
    let interval = Duration::from_secs(1);
    let stable = Duration::from_secs(10);
    let start = Instant::now();
    for at in [start, start + stable] {
        let mut poll = task.candidate_poll(at).unwrap();
        let due = poll.check(at, stable, interval);
        poll.apply(&mut task, due);
    }
    assert_eq!(
        task.phase,
        Phase::HandedOff {
            likely_complete: true
        }
    );
    {
        let mut state = queue.state.lock().unwrap();
        assert!(state.acquire().unwrap());
        state.tasks.push(task);
        state.save().unwrap();
    }
    // Keep the scheduler idle so only the confirmation can see this new sidecar.
    let own_sidecar = fixture.dir.path().join("candidate.bin.aria2");
    fs::write(&own_sidecar, b"busy again").unwrap();
    assert_eq!(
        queue.confirm_complete(82).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    fs::remove_file(own_sidecar).unwrap();
    queue.confirm_complete(82).unwrap();
}

#[test]
fn cancelling_during_command_launch_leaves_a_receipt() {
    let fixture = Fixture::new();
    let mut queue = Queue::open(fixture.paths.clone(), Config::default()).unwrap();
    let (entered, launching) = mpsc::channel();
    let (release, released) = mpsc::channel();
    {
        let mut state = queue.state.lock().unwrap();
        assert!(state.acquire().unwrap());
        let mut task = Task::new(fixture.request(85)).unwrap();
        task.backend =
            Selection::Idm(Idm::new(fixture.dir.path().join("fixture.exe"), false).unwrap());
        task.phase = Phase::Downloading;
        let work = Work {
            id: 85,
            url: String::new(),
            part: task.part(),
            name: None,
            limit: 0,
            checkpoint: Vec::new(),
            replacing: false,
            identity: None,
            trial: None,
            state: queue.state.clone(),
            allow_loopback: false,
        };
        state.tasks.push(task);
        state.save().unwrap();
        let run = backend::Launcher::start("fixture-launch", move || {
            work.launch_command(
                || {
                    entered.send(()).unwrap();
                    released.recv_timeout(Duration::from_secs(3)).unwrap();
                    Err(io::ErrorKind::Interrupted.into())
                },
                true,
                Some("candidate.bin".into()),
                None,
            )
        })
        .unwrap();
        state.active.insert(85, run);
    }
    launching.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(queue.state.try_lock().is_ok());
    queue.cancel(85).unwrap();
    assert!(queue.snapshot().is_empty());
    release.send(()).unwrap();
    wait(|| {
        queue
            .state
            .lock()
            .unwrap()
            .task(85)
            .is_ok_and(|task| task.is_handoff_receipt())
    });
    queue.shutdown().unwrap();
}

#[test]
fn command_arguments_reach_a_local_fixture_as_separate_arguments() {
    let fixture = Fixture::new();
    let folder = fixture.dir.path().join("中 文 空格");
    fs::create_dir(&folder).unwrap();
    let program = compile_recorder(fixture.dir.path(), "fixture-arguments");

    // 1. IDM with spaces, Chinese and switch-like filename.
    let idm = Selection::Idm(Idm::new(program.clone(), false).unwrap());
    let mut queue = Queue::open(
        fixture.paths.clone(),
        Config {
            selection: idm,
            ..Config::default()
        },
    )
    .unwrap();
    let mut request = fixture.request(17);
    request.url = ["https:", "//files.test/data?", CANARY].concat();
    request.folder = folder.clone();
    request.name = Some("-开 关.bin".into());
    queue.submit(request).unwrap();
    wait(|| read_calls(&program).len() == 1);
    assert_eq!(
        read_calls(&program)[0],
        vec![
            "/d",
            "https://files.test/data?redacted",
            "/p",
            folder.to_str().unwrap(),
            "/f",
            "-开 关.bin",
            "/n",
        ]
    );
    wait(|| queue.snapshot().is_empty());

    // 2. IDM / Mister DM without filename omits `/f`, and never passes `/q /h /s /a`.
    let mdm = Selection::Idm(Idm::new(program.clone(), true).unwrap());
    queue
        .configure(Config {
            selection: mdm,
            ..Config::default()
        })
        .unwrap();
    let mut without_name = fixture.request(18);
    without_name.url = ["https:", "//files.test/plain.zip?", CANARY].concat();
    without_name.folder = folder.clone();
    without_name.name = None;
    queue.submit(without_name).unwrap();
    wait(|| read_calls(&program).len() == 2);
    assert_eq!(
        read_calls(&program)[1],
        vec![
            "/d",
            "https://files.test/plain.zip?redacted",
            "/p",
            folder.to_str().unwrap(),
            "/n",
        ]
    );
    wait(|| queue.snapshot().is_empty());

    // 3. Custom launcher preserves trailing backslash before next argument, spaces,
    // Chinese, switch-like filename, and never double-substitutes `{folder}` inside `{url}`.
    let custom = Custom::new(program.clone(), "--dir\n{folder}\\\n--out={name}\n{url}\n").unwrap();
    assert!(custom.has_folder() && custom.has_name());
    queue
        .configure(Config {
            selection: Selection::Custom(custom),
            ..Config::default()
        })
        .unwrap();
    let mut custom_req = fixture.request(19);
    custom_req.url = ["https:", "//files.test/{folder}/item?", CANARY].concat();
    custom_req.folder = folder.clone();
    custom_req.name = Some("/switch 名字.7z".into());
    queue.submit(custom_req).unwrap();
    wait(|| read_calls(&program).len() == 3);
    assert_eq!(
        read_calls(&program)[2],
        vec![
            "--dir",
            &format!("{}\\", folder.display()),
            "--out=switch 名字.7z",
            "https://files.test/{folder}/item?redacted",
        ]
    );
    wait(|| queue.snapshot().is_empty());
    assert_disk_clean(fixture.dir.path(), &[CANARY]);
}

#[test]
fn custom_validation_and_ineligible_urls_or_failed_launch_fall_back_safely() {
    let fixture = Fixture::new();
    let program = compile_recorder(fixture.dir.path(), "fixture-fallback");

    // Custom validation rules.
    assert!(Custom::new(PathBuf::from("relative.exe"), "{url}").is_err());
    assert!(Custom::new(PathBuf::from(r"\\server\share\tool.exe"), "{url}").is_err());
    assert!(Custom::new(fixture.dir.path().join("script.cmd"), "{url}").is_err());
    assert!(Custom::new(program.clone(), "--dir\n{folder}").is_err());

    // Ineligible URLs (credentials, quotes, spaces, loopback/IP) fall back to BuiltIn.
    let fake = Fake::default();
    fake.release.store(true, Ordering::Release);
    let mut queue = Queue::with_backend(
        fixture.paths.clone(),
        Config {
            selection: Selection::Idm(Idm::new(program.clone(), false).unwrap()),
            ..Config::default()
        },
        Arc::new(fake.clone()),
    )
    .unwrap();
    for bad in [
        "https://user:pass@files.test/a",
        "https://files.test/a b",
        "https://files.test/a\"b",
        "http://127.0.0.1/a",
        "http://[::1]/a",
        "http://[::ffff:127.0.0.1]/a",
        "http://intranet.local/a",
    ] {
        assert!(!selection::eligible_url_inner(bad, false), "{bad}");
    }
    let mut quoted = fixture.request(61);
    quoted.url = ["https:", "//files.test/item?x='1'&", CANARY].concat();
    queue.submit(quoted).unwrap();
    wait(|| queue.snapshot()[0].phase == Phase::Complete);
    assert_eq!(queue.snapshot()[0].backend, "OrielFolder");
    assert!(read_calls(&program).is_empty());
    assert_eq!(*fake.started.lock().unwrap(), [61]);

    // Missing external executable fails cleanly without auto-switching, and user can switch to BuiltIn.
    let missing_exe = fixture.dir.path().join("missing-launcher.exe");
    queue
        .configure(Config {
            selection: Selection::Idm(Idm::new(missing_exe, false).unwrap()),
            ..Config::default()
        })
        .unwrap();
    queue.submit(fixture.request(62)).unwrap();
    wait(|| {
        queue
            .snapshot()
            .iter()
            .any(|t| t.id == 62 && t.phase == Phase::Failed(Failure::Missing))
    });
    assert_eq!(*fake.started.lock().unwrap(), [61]);
    assert_eq!(queue.use_built_in(62, false).unwrap(), UseBuiltIn::Switched);
    wait(|| queue.snapshot().iter().all(|t| t.phase == Phase::Complete));
    assert_eq!(*fake.started.lock().unwrap(), [61, 62]);
}

#[test]
fn handed_off_waits_for_stability_exclusive_access_no_sidecars_and_user_confirmation_before_copy() {
    assert_eq!(scheduler::CANDIDATE_STABLE, Duration::from_secs(10));

    let fixture = Fixture::new();
    let primary = fixture.dir.path().join("primary");
    let backup = fixture.dir.path().join("backup");
    fs::create_dir_all(&primary).unwrap();
    fs::create_dir_all(&backup).unwrap();

    let mut rules = Rules::default();
    rules
        .add(Rule::new("portal.test", vec![primary.clone(), backup.clone()], true).unwrap())
        .unwrap();
    // Single-folder rule matching primary needs no secondary copy and leaves the queue immediately.
    rules
        .add(Rule::new("single.test", vec![primary.clone()], true).unwrap())
        .unwrap();

    let program = compile_recorder(fixture.dir.path(), "fixture-handoff");

    // A Custom launcher without `{folder}` cannot know where the file lands, so it never copies.
    let no_folder = Custom::new(program.clone(), "{url}").unwrap();
    assert!(!no_folder.has_folder());
    let mut queue = Queue::open(
        fixture.paths.clone(),
        Config {
            rules: rules.clone(),
            selection: Selection::Custom(no_folder),
            stable_window: Some(Duration::from_millis(250)),
            ..Config::default()
        },
    )
    .unwrap();
    let mut req_no_folder = fixture.request(70);
    req_no_folder.site = Some("portal.test".into());
    req_no_folder.folder = primary.clone();
    req_no_folder.name = Some("unknown-place.bin".into());
    queue.submit(req_no_folder).unwrap();
    wait(|| read_calls(&program).len() == 1);
    wait(|| queue.snapshot().is_empty());

    // A single-location rule with IDM also leaves the queue immediately after handoff.
    queue
        .configure(Config {
            rules: rules.clone(),
            selection: Selection::Idm(Idm::new(program.clone(), true).unwrap()),
            stable_window: Some(Duration::from_millis(250)),
            ..Config::default()
        })
        .unwrap();
    let mut req_single = fixture.request(700);
    req_single.url = ["https:", "//single.test/one.bin?", CANARY].concat();
    req_single.site = Some("single.test".into());
    req_single.folder = primary.clone();
    req_single.name = Some("one.bin".into());
    queue.submit(req_single).unwrap();
    wait(|| read_calls(&program).len() == 2);
    wait(|| queue.snapshot().is_empty());
    queue.shutdown().unwrap();
    let mut queue = Queue::open(
        fixture.paths.clone(),
        Config {
            rules: rules.clone(),
            selection: Selection::Idm(Idm::new(program.clone(), true).unwrap()),
            stable_window: Some(Duration::from_millis(250)),
            ..Config::default()
        },
    )
    .unwrap();
    // A lost confirmation can be retried even though the one-location task is hidden.
    queue.take(700).unwrap();
    let mut duplicate = fixture.request(700);
    duplicate.folder = primary.clone();
    queue.submit(duplicate).unwrap();
    assert!(queue.snapshot().is_empty());
    assert_eq!(read_calls(&program).len(), 2);

    // Pre-existing file with the same name must not count as the newly downloaded file.
    let target = primary.join("package.bin");
    fs::write(&target, b"old-bytes").unwrap();

    let mut req = fixture.request(71);
    req.url = ["https:", "//portal.test/package.bin?", CANARY].concat();
    req.site = Some("portal.test".into());
    req.folder = primary.clone();
    req.name = Some("package.bin".into());
    queue.submit(req).unwrap();

    wait(|| {
        queue.snapshot().first().is_some_and(|s| {
            s.backend == "Mister DM"
                && s.phase
                    == Phase::HandedOff {
                        likely_complete: false,
                    }
        })
    });
    thread::sleep(Duration::from_millis(320));
    assert_eq!(
        queue.snapshot()[0].phase,
        Phase::HandedOff {
            likely_complete: false
        },
        "pre-existing untouched file must not be treated as newly downloaded"
    );
    assert!(queue.confirm_complete(71).is_err());
    queue.shutdown().unwrap();
    let mut queue = Queue::open(
        fixture.paths.clone(),
        Config {
            rules: rules.clone(),
            selection: Selection::Idm(Idm::new(program.clone(), true).unwrap()),
            stable_window: Some(Duration::from_millis(250)),
            ..Config::default()
        },
    )
    .unwrap();
    thread::sleep(Duration::from_millis(400));
    assert_eq!(
        queue.snapshot()[0].phase,
        Phase::HandedOff {
            likely_complete: false
        }
    );
    assert!(queue.confirm_complete(71).is_err());

    // Replace with new file, but keep an exclusive writer lock and then sidecar files.
    fs::remove_file(&target).unwrap();
    let locked = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .read(true)
        .share_mode(1)
        .open(&target)
        .unwrap();
    (&locked).write_all(b"fresh-download").unwrap();
    thread::sleep(Duration::from_millis(320));
    assert_eq!(
        queue.snapshot()[0].phase,
        Phase::HandedOff {
            likely_complete: false
        },
        "open handle must block exclusive open"
    );
    assert!(queue.confirm_complete(71).is_err());
    drop(locked);

    for sidecar in [
        "package.bin.mdm.json",
        "package.bin.aria2",
        "package.bin.crdownload",
        "package.bin.part",
        "package.bin.tmp",
        "package.tmp",
    ] {
        let sidecar_path = primary.join(sidecar);
        fs::write(&sidecar_path, b"busy").unwrap();
        thread::sleep(Duration::from_millis(120));
        assert_eq!(
            queue.snapshot()[0].phase,
            Phase::HandedOff {
                likely_complete: false
            },
            "sidecar {sidecar} must prevent likely_complete"
        );
        assert!(queue.confirm_complete(71).is_err());
        fs::remove_file(&sidecar_path).unwrap();
    }

    // Once stable, unlocked and without sidecars, it becomes `likely_complete: true`
    // yet NEVER enters `Complete` / `pending_copy` until the user confirms.
    fs::write(primary.join("\u{522b}\u{7684}.tmp"), b"unrelated").unwrap();
    wait(|| {
        queue.snapshot()[0].phase
            == Phase::HandedOff {
                likely_complete: true,
            }
    });
    thread::sleep(Duration::from_millis(150));
    assert!(!queue.snapshot()[0].pending_copy);

    // Persisted HandedOff survives restart without spawning the external downloader again.
    queue.shutdown().unwrap();
    assert_eq!(read_calls(&program).len(), 3);
    let mut queue = Queue::open(
        fixture.paths.clone(),
        Config {
            rules: rules.clone(),
            selection: Selection::Idm(Idm::new(program.clone(), true).unwrap()),
            stable_window: Some(Duration::from_millis(100)),
            ..Config::default()
        },
    )
    .unwrap();
    assert_eq!(read_calls(&program).len(), 3);
    assert_eq!(
        queue.state.lock().unwrap().reservations.get(&71),
        Some(&target)
    );
    assert!(queue.confirm_complete(71).is_err());
    wait(|| {
        queue.snapshot()[0].phase
            == Phase::HandedOff {
                likely_complete: true,
            }
    });

    // User clicks "已下完": adds Zone.Identifier mark (`OrielDownload=1`) and queues secondary copy.
    queue.confirm_complete(71).unwrap();
    wait(|| queue.snapshot()[0].phase == Phase::Complete && queue.snapshot()[0].pending_copy);
    assert_eq!(fs::read(&target).unwrap(), b"fresh-download");
    let mark = oriel_downloads::read_source(&target).unwrap();
    assert!(mark.marked && mark.site().is_none());

    queue.shutdown().unwrap();
    assert_disk_clean(fixture.dir.path(), &[CANARY]);
}

#[test]
fn changing_downloader_setting_does_not_affect_in_flight_tasks() {
    let fixture = Fixture::new();
    let program = compile_recorder(fixture.dir.path(), "fixture-switch");
    let fake = Fake::default();
    let mut queue = Queue::with_backend(
        fixture.paths.clone(),
        Config::default(),
        Arc::new(fake.clone()),
    )
    .unwrap();

    // Task 1 starts on BuiltIn.
    queue.submit(fixture.request(81)).unwrap();
    wait(|| *fake.started.lock().unwrap() == [81]);

    // Switch settings to IDM while task 1 is still downloading, then submit task 2.
    queue
        .configure(Config {
            selection: Selection::Idm(Idm::new(program.clone(), false).unwrap()),
            ..Config::default()
        })
        .unwrap();
    let mut second = fixture.request(82);
    second.url = ["https:", "//files.test/two.bin?", CANARY].concat();
    queue.submit(second).unwrap();

    wait(|| read_calls(&program).len() == 1);
    assert_eq!(queue.snapshot()[0].id, 81);
    assert_eq!(queue.snapshot()[0].backend, "OrielFolder");

    // Pause and restart queue: task 1 remains BuiltIn even though Config now selects IDM.
    queue.pause(81).unwrap();
    queue.shutdown().unwrap();
    let mut queue = Queue::with_backend(
        fixture.paths.clone(),
        Config {
            selection: Selection::Idm(Idm::new(program.clone(), false).unwrap()),
            ..Config::default()
        },
        Arc::new(fake.clone()),
    )
    .unwrap();
    fake.release.store(true, Ordering::Release);
    queue.resume(81).unwrap();
    wait(|| queue.snapshot()[0].phase == Phase::Complete);
    assert_eq!(read_calls(&program).len(), 1);
    assert_eq!(*fake.started.lock().unwrap(), [81, 81]);
}

struct ProbeSite {
    port: u16,
    mode: Arc<Mutex<&'static str>>,
    seen_headers: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl ProbeSite {
    fn new(initial_mode: &'static str) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mode = Arc::new(Mutex::new(initial_mode));
        let seen_headers = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (m, h, s) = (mode.clone(), seen_headers.clone(), stop.clone());
        let worker = thread::spawn(move || {
            for stream in listener.incoming() {
                if s.load(Ordering::Acquire) {
                    break;
                }
                let mut stream = stream.unwrap();
                let mut raw_headers = String::new();
                let mut has_cookie = false;
                for line in BufReader::new(&stream).lines() {
                    let Ok(line) = line else { break };
                    if line.is_empty() {
                        break;
                    }
                    if line.to_ascii_lowercase().starts_with("cookie:")
                        && line.contains(COOKIE_SECRET)
                    {
                        has_cookie = true;
                    }
                    raw_headers.push_str(&line);
                    raw_headers.push('\n');
                }
                h.lock().unwrap().push(raw_headers);
                let current_mode = *m.lock().unwrap();
                let _ = match current_mode {
                    "public" => stream.write_all(
                        b"HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nContent-Range: bytes 0-11/12\r\nContent-Length: 12\r\nConnection: close\r\n\r\npublic-bytes",
                    ),
                    "cookie_only" if has_cookie => stream.write_all(
                        b"HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nContent-Range: bytes 0-11/12\r\nContent-Length: 12\r\nConnection: close\r\n\r\nsecret-bytes",
                    ),
                    "cookie_only" => stream.write_all(
                        b"HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nContent-Range: bytes 0-4/5\r\nContent-Length: 5\r\nConnection: close\r\n\r\nguest",
                    ),
                    "one_time" => stream.write_all(
                        b"HTTP/1.1 410 Gone\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    ),
                    _ => Ok(()),
                };
            }
        });
        Self {
            port,
            mode,
            seen_headers,
            stop,
            worker: Some(worker),
        }
    }

    fn click(&self, f: &Fixture, id: u64, name: &str) -> Click {
        let cookie = Cookie {
            name: "session".to_owned().into(),
            value: COOKIE_SECRET.to_owned().into(),
            domain: "127.0.0.1".into(),
            host_only: true,
            path: "/".into(),
            secure: false,
            expires: None,
        };
        Click {
            request: Request {
                id,
                url: format!("http:{}127.0.0.1:{}/item?{CANARY}", "//", self.port),
                folder: f.dir.path().to_owned(),
                name: Some(name.into()),
                site: Some("portal.test".into()),
            },
            last_url: None,
            size: Some(12),
            content_type: Some("application/octet-stream".into()),
            identity: Identity::new(
                "BrowserAgent-9a",
                &format!("http:{}127.0.0.1/private-ref", "//"),
                vec![cookie],
            ),
        }
    }
}

impl Drop for ProbeSite {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        self.worker.take().unwrap().join().unwrap();
    }
}

#[test]
fn browser_clicks_keep_cookie_downloads_built_in_and_hand_public_ones_to_external() {
    let fixture = Fixture::new();
    let program = compile_recorder(fixture.dir.path(), "fixture-browser-ext");
    let site = ProbeSite::new("cookie_only");

    let config = Config {
        selection: Selection::Idm(Idm::new(program.clone(), false).unwrap()),
        allow_loopback_external: true,
        ..Config::default()
    };
    let mut queue = Queue::open(fixture.paths.clone(), config).unwrap();

    // 1. Cookie-protected download: first request has NO Cookie/Referer/Browser-Agent,
    // gets a different payload, falls back to BuiltIn with Cookie and never invokes external IDM.
    let (tx, rx) = mpsc::channel();
    queue
        .offer(site.click(&fixture, 91, "signed-in.bin"), tx)
        .unwrap();
    rx.recv_timeout(Duration::from_secs(4)).unwrap();
    queue.take(91).unwrap();
    wait(|| {
        queue
            .snapshot()
            .iter()
            .any(|t| t.id == 91 && t.phase == Phase::Complete)
    });
    assert_eq!(
        fs::read(fixture.dir.path().join("signed-in.bin")).unwrap(),
        b"secret-bytes"
    );
    assert!(read_calls(&program).is_empty());
    let headers = site.seen_headers.lock().unwrap().clone();
    assert_eq!(headers.len(), 2);
    assert!(!headers[0].to_ascii_lowercase().contains("cookie:"));
    assert!(!headers[0].to_ascii_lowercase().contains("referer:"));
    assert!(!headers[0].contains("BrowserAgent-9a"));
    assert!(headers[1].contains(COOKIE_SECRET));

    // 2. Public download: Cookie-less probe matches -> handed to external IDM, no Cookie stored.
    *site.mode.lock().unwrap() = "public";
    site.seen_headers.lock().unwrap().clear();
    let (tx, rx) = mpsc::channel();
    queue
        .offer(site.click(&fixture, 92, "public.bin"), tx)
        .unwrap();
    rx.recv_timeout(Duration::from_secs(4)).unwrap();
    queue.take(92).unwrap();
    wait(|| read_calls(&program).len() == 1);
    wait(|| !queue.snapshot().iter().any(|t| t.id == 92));
    assert!(queue.waiting_for_browser().is_empty());
    let public_headers = site.seen_headers.lock().unwrap().clone();
    assert_eq!(public_headers.len(), 1);
    assert!(!public_headers[0].to_ascii_lowercase().contains("cookie:"));

    // 3. One-time link already consumed by the browser: neither probe matches -> left to browser.
    *site.mode.lock().unwrap() = "one_time";
    let (tx, rx) = mpsc::channel();
    queue
        .offer(site.click(&fixture, 93, "once.bin"), tx)
        .unwrap();
    assert!(rx.recv_timeout(Duration::from_secs(4)).is_err());
    assert!(queue.take(93).is_err());
    assert_eq!(read_calls(&program).len(), 1);

    // 4. External launcher missing after browser confirms: task stays durable in queue
    // without Cookie, never waiting for browser on restart, and user can `use_built_in`.
    *site.mode.lock().unwrap() = "public";
    let missing = fixture.dir.path().join("absent-idm.exe");
    queue
        .configure(Config {
            selection: Selection::Idm(Idm::new(missing, false).unwrap()),
            allow_loopback_external: true,
            ..Config::default()
        })
        .unwrap();
    let (tx, rx) = mpsc::channel();
    queue
        .offer(site.click(&fixture, 94, "rescued.bin"), tx)
        .unwrap();
    rx.recv_timeout(Duration::from_secs(4)).unwrap();
    queue.take(94).unwrap();
    wait(|| {
        queue
            .snapshot()
            .iter()
            .any(|t| t.id == 94 && t.phase == Phase::Failed(Failure::Missing))
    });
    assert!(queue.waiting_for_browser().is_empty());
    assert_eq!(queue.use_built_in(94, false).unwrap(), UseBuiltIn::Switched);
    wait(|| {
        queue
            .snapshot()
            .iter()
            .any(|t| t.id == 94 && t.phase == Phase::Complete)
    });
    assert_eq!(
        fs::read(fixture.dir.path().join("rescued.bin")).unwrap(),
        b"public-bytes"
    );
    assert_disk_clean(
        fixture.dir.path(),
        &[CANARY, COOKIE_SECRET, "BrowserAgent-9a"],
    );
}

#[test]
fn discovers_all_eight_first_batch_downloaders_from_fake_entries_without_guessing_arguments() {
    let dir = TestDir::new("downloader", "discover");
    let pf = dir.path().join("pf");
    let pf86 = dir.path().join("pf86");
    let local = dir.path().join("local");

    let touch = |path: PathBuf| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"MZ-fake").unwrap();
        path
    };

    // Mix Uninstall (InstallLocation + DisplayIcon), App Paths and fixed paths across the 8 apps.
    let idm_exe = touch(pf86.join(r"CustomIDM\IDMan.exe"));
    let mdm_dir = local.join(r"CustomMDM");
    let mdm_exe = touch(mdm_dir.join("MisterDM.exe"));
    let aria2_exe = touch(dir.path().join(r"portable\aria2c.exe"));
    let fdm_exe = touch(local.join(r"Programs\Softdeluxe\Free Download Manager\fdm.exe"));
    let xdm_exe = touch(pf.join(r"XDM\xdm-app.exe"));
    let jd_exe = touch(local.join(r"JDownloader 2.0\JDownloader2.exe"));
    let ab_exe = touch(local.join(r"Programs\ABDownloadManager\ABDownloadManager.exe"));
    let motrix_exe = touch(dir.path().join(r"apps\Motrix.exe"));

    let mut app_paths = HashMap::new();
    app_paths.insert("aria2c.exe".into(), aria2_exe.clone());
    app_paths.insert("motrix.exe".into(), motrix_exe.clone());

    let sources = DiscoverySources {
        uninstall: vec![
            UninstallEntry {
                key_name: "Internet Download Manager".into(),
                display_name: "Internet Download Manager".into(),
                display_version: Some("6.39.8.3".into()),
                install_location: None,
                display_icon: Some(format!("\"{}\",0", idm_exe.display())),
            },
            UninstallEntry {
                key_name: "MisterDM".into(),
                display_name: "Mister Download Manager".into(),
                display_version: None,
                install_location: Some(mdm_dir),
                display_icon: None,
            },
        ],
        app_paths,
        program_files: Some(pf),
        program_files_x86: Some(pf86),
        local_app_data: Some(local),
        version_reader: |path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .filter(|n| n.eq_ignore_ascii_case("MisterDM.exe"))
                .map(|_| "0.6.1".into())
        },
    };

    let found = discover_from(&sources);
    assert_eq!(
        found.iter().map(|d| d.kind).collect::<Vec<_>>(),
        KnownDownloader::ALL
    );

    assert_eq!(found[0].version.as_deref(), Some("6.39.8.3"));
    assert_eq!(found[0].path, idm_exe);
    assert_eq!(found[0].integration, Integration::IdmCommand);
    assert!(matches!(
        found[0].default_command_selection(),
        Some(Selection::Idm(ref c)) if !c.is_mister_dm()
    ));

    assert_eq!(found[1].version.as_deref(), Some("0.6.1"));
    assert_eq!(found[1].path, mdm_exe);
    assert_eq!(found[1].integration, Integration::MisterDm);
    assert!(matches!(
        found[1].default_command_selection(),
        Some(Selection::Idm(ref c)) if c.is_mister_dm()
    ));

    assert_eq!(found[2].path, aria2_exe);
    assert_eq!(found[2].integration, Integration::Aria2Rpc);
    assert!(found[2].default_command_selection().is_none());

    for (entry, expected_path) in found[3..]
        .iter()
        .zip([fdm_exe, xdm_exe, jd_exe, ab_exe, motrix_exe])
    {
        assert_eq!(entry.path, expected_path);
        assert_eq!(entry.integration, Integration::ManualOnly);
        assert!(
            entry.default_command_selection().is_none(),
            "must never guess arguments for {:?}",
            entry.kind
        );
    }
}

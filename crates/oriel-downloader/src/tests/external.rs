use super::*;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
};

const RPC_SECRET: &str = "fixture-rpc-key-9a";

struct Rpc {
    port: u16,
    ipv6: bool,
    listener: TcpListener,
}

impl Rpc {
    fn new() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        Self {
            port: listener.local_addr().unwrap().port(),
            ipv6: false,
            listener,
        }
    }

    fn new_ipv6() -> io::Result<Self> {
        let listener = TcpListener::bind(("::1", 0))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            port: listener.local_addr()?.port(),
            ipv6: true,
            listener,
        })
    }

    fn at_port(port: u16) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        listener.set_nonblocking(true).unwrap();
        Self {
            port,
            ipv6: false,
            listener,
        }
    }

    fn config(&self) -> Config {
        Config {
            selection: Selection::Aria2(Aria2::new(self.ipv6, self.port, RPC_SECRET).unwrap()),
            ..Config::default()
        }
    }

    fn request(&self, reply: impl FnOnce(&Value) -> Option<Value>) {
        self.request_raw(|request| {
            assert_eq!(request["params"][0], format!("token:{RPC_SECRET}"));
            reply(request).map(|mut response| {
                response["id"] = request["id"].clone();
                response["jsonrpc"] = json!("2.0");
                (200, response)
            })
        });
    }

    fn request_raw(&self, reply: impl FnOnce(&Value) -> Option<(u16, Value)>) {
        let deadline = Instant::now() + Duration::from_secs(6);
        let (mut stream, _) = loop {
            match self.listener.accept() {
                Ok(connection) => break connection,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "missing fake RPC request");
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("fake RPC accept: {error}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut reader = BufReader::new(&mut stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.starts_with("POST /jsonrpc HTTP/"));
        let mut length = 0;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some((key, val)) = line.split_once(':') {
                if key.eq_ignore_ascii_case("content-length") {
                    length = val.trim().parse().unwrap();
                }
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let request: Value = serde_json::from_slice(&body).unwrap();
        if let Some((status, response)) = reply(&request) {
            let body = serde_json::to_vec(&response).unwrap();
            let reason = if status == 200 { "OK" } else { "Unauthorized" };
            write!(
                stream,
                "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        }
    }

    fn assert_quiet(&self, duration: Duration) {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            match self.listener.accept() {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(15));
                }
                Ok(_) => panic!("unexpected extra RPC request"),
                Err(error) => panic!("fake RPC accept: {error}"),
            }
        }
    }

    fn version(&self) {
        self.request(|request| {
            assert_eq!(request["method"], "aria2.getVersion");
            Some(json!({"result":{"version":"1.37.0"}}))
        });
    }
}

pub(super) fn assert_disk_clean(folder: &Path, needles: &[&str]) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            assert_disk_clean(&path, needles);
            continue;
        }
        let Ok(content) = fs::read(&path) else {
            assert!(path.ends_with("downloader.lock"));
            continue;
        };
        for needle in needles {
            let wide: Vec<u8> = needle.encode_utf16().flat_map(u16::to_le_bytes).collect();
            for pat in [needle.as_bytes(), &wide] {
                assert!(
                    !content.windows(pat.len()).any(|w| w == pat),
                    "secret leaked into {}",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn external_program_selection_is_local_and_keeps_the_rpc_secret_protected() {
    let fixture = Fixture::new();
    let path = fixture.paths.downloader_program();
    assert!(matches!(
        Selection::load(&fixture.paths),
        Selection::BuiltIn
    ));

    let marker = fixture.paths.settings();
    fs::create_dir_all(&fixture.paths.data).unwrap();
    fs::write(&marker, b"{}").unwrap();
    let selection = Selection::Aria2(Aria2::for_mister_dm(false, 6801, RPC_SECRET).unwrap());
    selection.save(&fixture.paths).unwrap();
    assert!(
        matches!(Selection::load(&fixture.paths), Selection::Aria2(rpc)
        if rpc.is_mister_dm() && rpc.port() == 6801)
    );
    assert_eq!(fs::read(&marker).unwrap(), b"{}");
    assert_disk_clean(&fixture.paths.data, &[RPC_SECRET]);

    let broken = br#"{"kind":"aria2","port":6801,"ipv6":false,"secret":[1,2,3]}"#;
    fs::write(&path, broken).unwrap();
    assert!(matches!(
        Selection::load(&fixture.paths),
        Selection::BuiltIn
    ));
    assert_eq!(fs::read(&path).unwrap(), broken);
    Selection::BuiltIn.save(&fixture.paths).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"null");
}

#[test]
fn lost_add_reply_reattaches_to_persisted_gid_and_uses_verified_renamed_file() {
    let fixture = Fixture::new();
    let rpc = Rpc::new();
    let mut queue = Queue::open(fixture.paths.clone(), rpc.config()).unwrap();
    let mut request = fixture.request(10);
    request.name = Some("original.bin".into());
    queue.submit(request).unwrap();
    rpc.version();
    let mut gid = Value::Null;
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.addUri");
        assert_eq!(request["params"][2]["out"], "original.bin");
        gid = request["params"][2]["gid"].clone();
        let saved = fs::read(fixture.paths.downloader_queue()).unwrap();
        let row: Value = serde_json::from_slice(&saved).unwrap();
        assert_eq!(row["tasks"][0]["gid"], gid);
        assert!(!String::from_utf8_lossy(&saved).contains(CANARY));
        assert!(!String::from_utf8_lossy(&saved).contains(RPC_SECRET));
        assert_eq!(
            queue.state.lock().unwrap().reservations.get(&10),
            Some(&fixture.dir.path().join("original.bin"))
        );
        None
    });
    let file = fixture.dir.path().join("renamed.bin");
    fs::write(&file, b"safe").unwrap();
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.tellStatus");
        Some(json!({"result":{"status":"active","totalLength":"4",
            "completedLength":"3","files":[{"path":file}]}}))
    });
    wait(|| queue.state.lock().unwrap().reservations.get(&10) == Some(&file));
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.tellStatus");
        assert_eq!(request["params"][1], gid);
        Some(json!({"result":{"status":"complete","totalLength":"4",
            "completedLength":"4","files":[{"path":file}]}}))
    });
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.removeDownloadResult");
        assert_eq!(request["params"][1], gid);
        Some(json!({"result":"OK"}))
    });
    wait(|| queue.snapshot()[0].phase == Phase::Complete);
    assert_eq!(queue.snapshot()[0].name.as_deref(), Some("renamed.bin"));
    let source = oriel_downloads::read_source(&file).unwrap();
    assert!(source.marked && source.site().is_none());
    assert_disk_clean(fixture.dir.path(), &[CANARY, RPC_SECRET, "s1.test/data"]);
}

#[test]
fn unsupported_custom_gid_records_server_gid_or_stops_uncertain_when_reply_is_lost() {
    let fixture = Fixture::new();
    let rpc = Rpc::new();
    let mut queue = Queue::open(fixture.paths.clone(), rpc.config()).unwrap();
    queue.submit(fixture.request(11)).unwrap();

    rpc.version();
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.addUri");
        assert!(request["params"][2].get("gid").is_some());
        Some(json!({"error":{"code":1,"message":"Option gid is unsupported"}}))
    });
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.addUri");
        assert!(request["params"][2].get("gid").is_none());
        Some(json!({"result":"fedcba9876543210"}))
    });
    let file = fixture.dir.path().join("assigned.bin");
    fs::write(&file, b"assigned").unwrap();
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.tellStatus");
        assert_eq!(request["params"][1], "fedcba9876543210");
        Some(json!({"result":{"status":"complete","totalLength":"8",
            "completedLength":"8","files":[{"path":file}]}}))
    });
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.removeDownloadResult");
        Some(json!({"result":"OK"}))
    });
    wait(|| queue.snapshot()[0].phase == Phase::Complete);

    // Second submission: server rejects custom gid and the fallback reply is lost.
    queue.submit(fixture.request(12)).unwrap();
    rpc.version();
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.addUri");
        Some(json!({"error":{"code":1,"message":"Unknown option: gid"}}))
    });
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.addUri");
        assert!(request["params"][2].get("gid").is_none());
        None
    });
    wait(|| {
        queue
            .snapshot()
            .iter()
            .any(|t| t.id == 12 && t.phase == Phase::Failed(Failure::ExternalUncertain))
    });
    // Must neither resend automatically nor switch without confirmation while uncertain.
    rpc.assert_quiet(Duration::from_millis(200));
    assert_eq!(
        queue.use_built_in(12, false).unwrap(),
        UseBuiltIn::ConfirmationRequired
    );

    // User explicitly clicks retry: now a fresh addUri is permitted.
    queue.resume(12).unwrap();
    rpc.version();
    let mut retried_gid = String::new();
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.addUri");
        retried_gid = request["params"][2]["gid"].as_str().unwrap().to_owned();
        Some(json!({"result": retried_gid}))
    });
    let second = fixture.dir.path().join("second.bin");
    fs::write(&second, b"done").unwrap();
    rpc.request(|_| {
        Some(json!({"result":{"status":"complete","totalLength":"4",
            "completedLength":"4","files":[{"path":second}]}}))
    });
    rpc.request(|_| Some(json!({"result":"OK"})));
    wait(|| queue.snapshot().iter().all(|t| t.phase == Phase::Complete));
}

#[test]
fn wrong_secret_waits_with_reason_never_switches_automatically_and_allows_use_built_in() {
    let fixture = Fixture::new();
    let rpc = Rpc::new();
    let wrong = Aria2::new(false, rpc.port, "wrong-secret-9a").unwrap();
    thread::scope(|scope| {
        let check = scope.spawn(|| wrong.version());
        rpc.request_raw(|request| {
            assert_eq!(request["method"], "aria2.getVersion");
            Some((
                401,
                json!({"id":1,"jsonrpc":"2.0","error":{"message":"Unauthorized"}}),
            ))
        });
        assert_eq!(check.join().unwrap(), Err(Failure::ExternalAuthentication));
    });
    let fake = Fake::default();
    fake.release.store(true, Ordering::Release);
    let mut queue = Queue::with_backend(
        fixture.paths.clone(),
        Config {
            selection: Selection::Aria2(wrong),
            ..Config::default()
        },
        Arc::new(fake.clone()),
    )
    .unwrap();

    queue.submit(fixture.request(21)).unwrap();
    rpc.request_raw(|request| {
        assert_eq!(request["method"], "aria2.getVersion");
        assert_eq!(request["params"][0], "token:wrong-secret-9a");
        Some((
            200,
            json!({"id":1,"jsonrpc":"2.0","error":{"code":1,"message":"Unauthorized"}}),
        ))
    });
    wait(|| {
        let snap = queue.snapshot();
        matches!(snap[0].phase, Phase::RetryAt(_))
            && snap[0].backend_wait == Some(Failure::ExternalAuthentication)
    });
    assert!(fake.started.lock().unwrap().is_empty());
    assert!(!format!("{:?}", queue.snapshot()).contains("wrong-secret-9a"));
    assert_disk_clean(fixture.dir.path(), &["wrong-secret-9a", CANARY]);

    // User clicks "改用自带": downloads immediately without waiting 30 seconds.
    assert_eq!(queue.use_built_in(21, false).unwrap(), UseBuiltIn::Switched);
    wait(|| queue.snapshot()[0].phase == Phase::Complete);
    assert_eq!(queue.snapshot()[0].backend, "OrielFolder");
    assert_eq!(*fake.started.lock().unwrap(), [21]);
}

#[test]
fn bad_status_reply_retries_with_gid_and_reserved_path() {
    retry_after_rpc_error(false);
}

#[test]
fn rejected_pause_retries_and_collects_the_completed_file() {
    retry_after_rpc_error(true);
}

fn retry_after_rpc_error(pause: bool) {
    let fixture = Fixture::new();
    let rpc = Rpc::new();
    let config = Config {
        external_retry_seconds: Some(2),
        ..rpc.config()
    };
    let mut queue = Queue::open(fixture.paths.clone(), config).unwrap();
    let id = 101;
    let mut request = fixture.request(id);
    request.name = Some("sample.bin".into());
    let file = request.folder.join("sample.bin");
    queue.submit(request).unwrap();
    rpc.version();
    let mut gid = Value::Null;
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.addUri");
        gid = request["params"][2]["gid"].clone();
        Some(json!({"result":gid}))
    });

    if pause {
        queue.pause(id).unwrap();
        rpc.request(|request| {
            assert_eq!(request["method"], "aria2.tellStatus");
            Some(json!({"result":{"status":"active"}}))
        });
        rpc.request(|request| {
            assert_eq!(request["method"], "aria2.pause");
            Some(json!({"error":{"code":1,"message":"Cannot pause completed download"}}))
        });
    } else {
        rpc.request_raw(|request| {
            assert_eq!(request["method"], "aria2.tellStatus");
            Some((500, Value::Null))
        });
    }

    wait(|| {
        let snap = &queue.snapshot()[0];
        snap.backend_wait.is_some() || matches!(snap.phase, Phase::Failed(_))
    });
    let snap = &queue.snapshot()[0];
    assert_eq!(snap.backend_wait, Some(Failure::Response));
    assert!(if pause {
        snap.phase == Phase::Paused
    } else {
        matches!(snap.phase, Phase::RetryAt(_))
    });
    {
        let mut state = queue.state.lock().unwrap();
        assert_eq!(state.task(id).unwrap().external_id.as_deref(), gid.as_str());
        assert_eq!(state.reservations.get(&id), Some(&file));
    }

    fs::write(&file, b"done").unwrap();
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.tellStatus");
        assert_eq!(request["params"][1], gid);
        Some(json!({"result":{"status":"complete","totalLength":"4",
            "completedLength":"4","files":[{"path":file}]}}))
    });
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.removeDownloadResult");
        Some(json!({"result":"OK"}))
    });
    wait(|| queue.snapshot()[0].phase == Phase::Complete);
    assert!(queue.snapshot()[0].backend_wait.is_none());
}

#[test]
fn switching_a_live_remote_stops_it_before_starting_the_built_in_backend() {
    let fixture = Fixture::new();
    let rpc = Rpc::new();
    let fake = Fake::default();
    let mut queue =
        Queue::with_backend(fixture.paths.clone(), rpc.config(), Arc::new(fake.clone())).unwrap();
    queue.submit(fixture.request(22)).unwrap();
    rpc.version();
    let mut gid = Value::Null;
    rpc.request(|request| {
        gid = request["params"][2]["gid"].clone();
        Some(json!({"result":gid}))
    });
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.tellStatus");
        Some(json!({"result":{"status":"active","completedLength":"1"}}))
    });
    wait(|| queue.snapshot()[0].progress.downloaded == 1);

    thread::scope(|scope| {
        let switch = scope.spawn(|| queue.use_built_in(22, false));
        rpc.request(|request| {
            assert_eq!(request["method"], "aria2.remove");
            assert_eq!(request["params"][1], gid);
            assert!(fake.started.lock().unwrap().is_empty());
            Some(json!({"result":gid}))
        });
        rpc.request(|request| {
            assert_eq!(request["method"], "aria2.removeDownloadResult");
            Some(json!({"result":"OK"}))
        });
        assert_eq!(switch.join().unwrap().unwrap(), UseBuiltIn::Switched);
    });
    wait(|| *fake.started.lock().unwrap() == [22]);
    assert_eq!(queue.snapshot()[0].backend, "OrielFolder");
}

#[test]
fn browser_take_and_shutdown_stay_responsive_during_external_switch() {
    let fixture = Fixture::new();
    let rpc = Rpc::new();
    let mut queue = Queue::open(fixture.paths.clone(), rpc.config()).unwrap();
    let id = 103;
    queue.submit(fixture.request(id)).unwrap();
    rpc.version();
    let mut gid = Value::Null;
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.addUri");
        gid = request["params"][2]["gid"].clone();
        Some(json!({"result":gid}))
    });
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.tellStatus");
        Some(json!({"result":{"status":"active","completedLength":"1"}}))
    });
    wait(|| queue.snapshot()[0].progress.downloaded == 1);
    let site = browser::Site::new();
    assert!(browser::is_held(
        &mut queue,
        site.click(&fixture, 104, "one")
    ));

    let actions = queue.actions();
    // A download worker may still own the shared state after Queue shuts down.
    let state = queue.state.clone();
    thread::scope(|scope| {
        let (waiting, started) = mpsc::channel();
        let (release, finish) = mpsc::channel();
        scope.spawn(move || {
            rpc.request(|request| {
                assert_eq!(request["method"], "aria2.remove");
                assert_eq!(request["params"][1], gid);
                waiting.send(()).unwrap();
                finish.recv_timeout(Duration::from_secs(3)).unwrap();
                Some(json!({"result":gid}))
            });
            rpc.request(|request| {
                assert_eq!(request["method"], "aria2.removeDownloadResult");
                Some(json!({"result":"OK"}))
            });
        });

        let result = actions.use_built_in(id, true).unwrap();
        started.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(
            actions.confirm_complete(id).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        let at = Instant::now();
        queue.take(104).unwrap();
        assert!(at.elapsed() < Duration::from_millis(1500));
        assert!(matches!(result.try_recv(), Err(mpsc::TryRecvError::Empty)));

        let at = Instant::now();
        queue.shutdown().unwrap();
        assert!(at.elapsed() < Duration::from_millis(1500));
        assert!(matches!(result.try_recv(), Err(mpsc::TryRecvError::Empty)));
        let path = fixture.paths.downloader_queue();
        let saved = fs::read(&path).unwrap();
        release.send(()).unwrap();
        assert_eq!(
            result
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .unwrap_err()
                .kind(),
            io::ErrorKind::BrokenPipe
        );
        assert_eq!(fs::read(path).unwrap(), saved);
    });
    assert!(state.lock().unwrap().stopping);
    assert_eq!(
        actions.use_built_in(id, true).unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
}

#[test]
fn offline_cancellation_is_hidden_retried_after_reopen_and_expires() {
    let fixture = Fixture::new();
    let rpc = Rpc::new();
    let port = rpc.port;
    let config = rpc.config();
    let mut queue = Queue::open(fixture.paths.clone(), config.clone()).unwrap();
    queue.submit(fixture.request(23)).unwrap();
    rpc.version();
    let mut gid = Value::Null;
    rpc.request(|request| {
        gid = request["params"][2]["gid"].clone();
        Some(json!({"result":gid}))
    });
    rpc.request(|_| Some(json!({"result":{"status":"active","completedLength":"1"}})));
    wait(|| queue.snapshot()[0].progress.downloaded == 1);
    drop(rpc);
    queue.cancel(23).unwrap();
    assert!(queue.snapshot().is_empty());
    wait(|| {
        queue
            .state
            .lock()
            .unwrap()
            .task(23)
            .is_ok_and(|t| t.external_retry > now())
    });
    queue.shutdown().unwrap();

    let rpc = Rpc::at_port(port);
    let queue = Queue::open(fixture.paths.clone(), config.clone()).unwrap();
    assert!(queue.snapshot().is_empty());
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.remove");
        assert_eq!(request["params"][1], gid);
        Some(json!({"result":gid}))
    });
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.removeDownloadResult");
        Some(json!({"result":"OK"}))
    });
    wait(|| queue.state.lock().unwrap().tasks.is_empty());
    queue.shutdown().unwrap();

    let queue = Queue::open(fixture.paths.clone(), config.clone()).unwrap();
    {
        let mut state = queue.state.lock().unwrap();
        let mut task = Task::new(fixture.request(24)).unwrap();
        task.backend = config.selection.clone();
        task.external_id = gid.as_str().map(str::to_owned);
        task.give_up();
        task.ended = now() - 8 * 86_400;
        state.tasks.push(task);
        state.save().unwrap();
    }
    queue.shutdown().unwrap();
    let queue = Queue::open(fixture.paths.clone(), config).unwrap();
    assert!(queue.state.lock().unwrap().tasks.is_empty());
    rpc.assert_quiet(Duration::from_millis(250));
}

#[test]
fn offline_switch_requires_explicit_confirmation() {
    let fixture = Fixture::new();
    let rpc = Rpc::new();
    let config = rpc.config();
    drop(rpc);
    let fake = Fake::default();
    let mut queue = Queue::with_backend(
        fixture.paths.clone(),
        config.clone(),
        Arc::new(fake.clone()),
    )
    .unwrap();
    queue.submit(fixture.request(25)).unwrap();
    wait(|| queue.snapshot()[0].backend_wait == Some(Failure::ExternalUnavailable));
    {
        let mut state = queue.state.lock().unwrap();
        let task = state.task(25).unwrap();
        task.external_id = Some("1234567890abcdef".into());
        task.external_accepted = true;
        state.save().unwrap();
    }
    assert_eq!(
        queue.use_built_in(25, false).unwrap(),
        UseBuiltIn::ConfirmationRequired
    );
    assert!(fake.started.lock().unwrap().is_empty());
    assert_eq!(queue.use_built_in(25, true).unwrap(), UseBuiltIn::Switched);
    wait(|| *fake.started.lock().unwrap() == [25]);
    assert_eq!(queue.snapshot()[0].backend, "OrielFolder");
}

#[test]
fn mid_transfer_exit_and_app_restart_reattach_by_gid_or_fail_when_gid_vanished() {
    let fixture = Fixture::new();
    let rpc = Rpc::new();
    let port = rpc.port;
    let config = rpc.config();
    let mut queue = Queue::open(fixture.paths.clone(), config.clone()).unwrap();
    queue.submit(fixture.request(31)).unwrap();

    rpc.version();
    let mut gid = String::new();
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.addUri");
        gid = request["params"][2]["gid"].as_str().unwrap().to_owned();
        Some(json!({"result": gid}))
    });
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.tellStatus");
        Some(json!({"result":{"status":"active","totalLength":"100","completedLength":"40","files":[]}}))
    });
    wait(|| queue.snapshot()[0].progress.downloaded == 40);

    // Remote downloader exits abruptly mid-transfer.
    drop(rpc);
    wait(|| {
        let snap = queue.snapshot();
        matches!(snap[0].phase, Phase::RetryAt(_))
            && snap[0].backend_wait == Some(Failure::ExternalUnavailable)
    });
    // Cannot switch to built-in while remote task already holds a GID (would risk two copies).
    assert_eq!(
        queue.use_built_in(31, false).unwrap(),
        UseBuiltIn::ConfirmationRequired
    );

    // Simulate OrielFolder restarting while the remote downloader comes back online.
    queue.shutdown().unwrap();
    let rpc = Rpc::at_port(port);
    let file = fixture.dir.path().join("resumed.bin");
    fs::write(&file, [b'x'; 100]).unwrap();
    let queue = Queue::open(fixture.paths.clone(), config.clone()).unwrap();
    rpc.request(|request| {
        // Must query status by GID directly, never calling addUri a second time.
        assert_eq!(request["method"], "aria2.tellStatus");
        assert_eq!(request["params"][1], gid);
        Some(json!({"result":{"status":"complete","totalLength":"100",
            "completedLength":"100","files":[{"path":file}]}}))
    });
    rpc.request(|_| Some(json!({"result":"OK"})));
    wait(|| queue.snapshot()[0].phase == Phase::Complete);
    queue.shutdown().unwrap();

    // Another persisted GID disappears on the remote side across a restart -> Failed(Missing).
    let mut queue = Queue::open(fixture.paths.clone(), config.clone()).unwrap();
    queue.submit(fixture.request(32)).unwrap();
    rpc.version();
    let mut vanished_gid = String::new();
    rpc.request(|request| {
        vanished_gid = request["params"][2]["gid"].as_str().unwrap().to_owned();
        Some(json!({"result": vanished_gid}))
    });
    rpc.request(|_| {
        Some(json!({"result":{"status":"active","totalLength":"50","completedLength":"10","files":[]}}))
    });
    wait(|| {
        queue
            .snapshot()
            .iter()
            .any(|t| t.id == 32 && t.progress.downloaded == 10)
    });
    queue.shutdown().unwrap();

    let queue = Queue::open(fixture.paths.clone(), config).unwrap();
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.tellStatus");
        assert_eq!(request["params"][1], vanished_gid);
        Some(json!({"error":{"code":1,"message":"GID is not found"}}))
    });
    wait(|| {
        queue
            .snapshot()
            .iter()
            .any(|t| t.id == 32 && t.phase == Phase::Failed(Failure::Missing))
    });
}

#[test]
fn aria2_rejects_missing_wrong_length_or_outside_folder_on_complete() {
    let fixture = Fixture::new();
    let sub = fixture.dir.path().join("target");
    let sibling = fixture.dir.path().join("outside");
    fs::create_dir_all(&sub).unwrap();
    fs::create_dir_all(&sibling).unwrap();

    let missing = sub.join("ghost.bin");
    let wrong_len = sub.join("short.bin");
    fs::write(&wrong_len, b"123").unwrap();
    let escaped = sibling.join("escaped.bin");
    fs::write(&escaped, b"12345678").unwrap();
    let partial = sub.join("incomplete.bin");
    fs::write(&partial, b"12345678").unwrap();

    let rpc = Rpc::new();
    let mut queue = Queue::open(fixture.paths.clone(), rpc.config()).unwrap();

    for (id, reported, completed_length, expected) in [
        (41, missing, "8", Failure::Missing),
        (42, wrong_len, "8", Failure::Response),
        (43, escaped, "8", Failure::Response),
        (44, partial, "3", Failure::Response),
    ] {
        let mut req = fixture.request(id);
        req.folder = sub.clone();
        queue.submit(req).unwrap();
        rpc.version();
        rpc.request(|request| {
            let gid = request["params"][2]["gid"].clone();
            Some(json!({"result": gid}))
        });
        rpc.request(|_| {
            Some(json!({
                "result": {
                    "status": "complete",
                    "totalLength": "8",
                    "completedLength": completed_length,
                    "files": [{"path": reported}]
                }
            }))
        });
        rpc.request(|request| {
            assert_eq!(request["method"], "aria2.removeDownloadResult");
            Some(json!({"result": "OK"}))
        });
        wait(|| {
            queue
                .snapshot()
                .iter()
                .any(|t| t.id == id && t.phase == Phase::Failed(expected))
        });
    }
}

#[test]
fn aria2_pause_resume_cancel_and_ipv6_loopback() {
    let fixture = Fixture::new();
    let rpc = match Rpc::new_ipv6() {
        Ok(rpc) => rpc,
        Err(_) => Rpc::new(),
    };
    let mut queue = Queue::open(fixture.paths.clone(), rpc.config()).unwrap();
    queue.submit(fixture.request(51)).unwrap();

    rpc.version();
    let mut gid = String::new();
    rpc.request(|request| {
        gid = request["params"][2]["gid"].as_str().unwrap().to_owned();
        Some(json!({"result": gid}))
    });
    rpc.request(|_| {
        Some(json!({"result":{"status":"active","totalLength":"20","completedLength":"5","files":[]}}))
    });
    wait(|| queue.snapshot()[0].progress.downloaded == 5);

    queue.pause(51).unwrap();
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.tellStatus");
        Some(json!({"result":{"status":"active","totalLength":"20","completedLength":"5","files":[]}}))
    });
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.pause");
        assert_eq!(request["params"][1], gid);
        Some(json!({"result": gid}))
    });
    wait(|| queue.snapshot()[0].phase == Phase::Paused);

    queue.resume(51).unwrap();
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.tellStatus");
        Some(json!({"result":{"status":"paused","totalLength":"20","completedLength":"5","files":[]}}))
    });
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.unpause");
        assert_eq!(request["params"][1], gid);
        Some(json!({"result": gid}))
    });

    queue.cancel(51).unwrap();
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.remove");
        assert_eq!(request["params"][1], gid);
        Some(json!({"result": gid}))
    });
    rpc.request(|request| {
        assert_eq!(request["method"], "aria2.removeDownloadResult");
        assert_eq!(request["params"][1], gid);
        Some(json!({"result": "OK"}))
    });
    wait(|| queue.snapshot().is_empty());
}

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn unc_classification_and_probe_exclusions() {
    for path in [r"\\server", r"\\server\share", r"\\server\share\folder"] {
        assert_eq!(unc_server(Path::new(path)).as_deref(), Some("server"));
        assert!(!skip_probe("server", None));
    }
    for path in [
        r"C:\folder",
        r"\\?\C:\folder",
        r"\\.\pipe\test",
        r"ftp://host/a",
    ] {
        assert!(unc_server(Path::new(path)).is_none());
    }
    for host in [
        "wsl$",
        "WSL.LOCALHOST",
        "tsclient",
        "host@SSL",
        "host@8080",
        "localhost",
        "127.0.0.1",
        "::1",
        "my-pc",
    ] {
        assert!(skip_probe(host, Some("MY-PC")), "{host}");
    }
    assert!(!skip_probe("other", Some("my-pc")));
    assert!(!probe_mapped_provider(
        Some("WinFsp"),
        "Microsoft Windows Network"
    ));
    assert!(!probe_mapped_provider(None, "Microsoft Windows Network"));
    assert!(probe_mapped_provider(
        Some("Microsoft Windows Network"),
        "Microsoft Windows Network"
    ));
}

#[test]
fn probe_cache_uses_five_and_sixty_seconds_and_f5_clears_it() {
    let mut cache = ProbeCache::default();
    let now = Instant::now();
    cache.put("host", Probe::NoAnswer, now);
    assert_eq!(
        cache.get("HOST", now + Duration::from_millis(4999)),
        Some(Probe::NoAnswer)
    );
    assert_eq!(cache.get("host", now + Duration::from_secs(5)), None);
    cache.put("host", Probe::Alive, now);
    assert_eq!(
        cache.get("HOST", now + Duration::from_secs(59)),
        Some(Probe::Alive)
    );
    assert_eq!(cache.get("host", now + Duration::from_secs(60)), None);
    cache.put("host", Probe::Resolving, now);
    assert_eq!(cache.get("host", now), None);
    cache.put("host", Probe::Alive, now);
    cache.clear("HOST");
    assert_eq!(cache.get("host", now), None);
}

#[test]
fn mapped_drive_f5_clears_the_remembered_smb_host_without_ui_io() {
    let host = "m87-mapped-fixture.invalid";
    {
        let mut cache = cache().lock().unwrap();
        cache.1.insert(b'Q', host.into());
        cache.put(host, Probe::NoAnswer, Instant::now());
    }
    forget(Path::new(r"q:\folder"));
    assert_eq!(cache().lock().unwrap().get(host, Instant::now()), None);
}

#[test]
fn dns_still_pending_is_not_no_answer() {
    let start = Instant::now();
    let result = probe_with("example.invalid", Duration::from_millis(30), |_| {
        std::thread::sleep(Duration::from_millis(100));
        Ok(vec![])
    });
    assert_eq!(result, Probe::Resolving);
    assert!(start.elapsed() < Duration::from_millis(90));
}

#[test]
fn server_gate_shares_one_flight_and_retains_failure_for_thirty_seconds() {
    let gate = Arc::new(ServerGate::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let (entered, wait) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let g = gate.clone();
    let c = calls.clone();
    let first = std::thread::spawn(move || {
        g.list(
            "host",
            Duration::from_secs(2),
            &CancellationToken::default(),
            move || {
                c.fetch_add(1, Ordering::SeqCst);
                entered.send(()).unwrap();
                released.recv().unwrap();
                Err(network_error())
            },
        )
    });
    wait.recv_timeout(Duration::from_secs(2)).unwrap();
    let g = gate.clone();
    let c = calls.clone();
    let second = std::thread::spawn(move || {
        g.list(
            "HOST",
            Duration::from_secs(2),
            &CancellationToken::default(),
            move || {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(vec![])
            },
        )
    });
    std::thread::sleep(Duration::from_millis(30));
    release.send(()).unwrap();
    assert!(first.join().unwrap().is_err());
    assert!(second.join().unwrap().is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(gate
        .list(
            "host",
            Duration::from_secs(1),
            &CancellationToken::default(),
            || Ok(vec![])
        )
        .is_err());
    gate.forget("HOST");
    assert_eq!(
        gate.list(
            "host",
            Duration::from_secs(1),
            &CancellationToken::default(),
            || Ok(vec![])
        )
        .unwrap(),
        Some(vec![])
    );
    assert!(failure_is_fresh(
        Instant::now(),
        Instant::now() + Duration::from_secs(29)
    ));
    let now = Instant::now();
    assert!(!failure_is_fresh(now, now + Duration::from_secs(30)));
}

#[test]
fn hung_gate_times_out_without_waiting_for_the_native_call_or_allowing_overlap() {
    let gate = Arc::new(ServerGate::default());
    let (release, released) = mpsc::channel();
    let start = Instant::now();
    assert!(gate
        .list(
            "hung",
            Duration::from_millis(30),
            &CancellationToken::default(),
            move || {
                let _ = released.recv_timeout(Duration::from_secs(3));
                Ok(vec![])
            }
        )
        .is_err());
    gate.forget("hung");
    assert!(gate
        .list(
            "hung",
            Duration::from_millis(20),
            &CancellationToken::default(),
            || panic!("overlapping enumeration")
        )
        .is_err());
    assert!(start.elapsed() < Duration::from_millis(200));
    release.send(()).unwrap();
}

#[test]
fn disk_share_filter_excludes_admin_and_non_disk_shares() {
    assert!(disk_share("public", 0));
    assert!(!disk_share("ADMIN$", 0));
    assert!(!disk_share("IPC$", 3));
    assert!(!disk_share("printer", 1));
    assert!(!disk_share("special", 0x8000_0000));
}

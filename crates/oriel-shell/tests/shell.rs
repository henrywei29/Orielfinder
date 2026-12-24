use oriel_shell::*;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

fn service() -> (IconService, mpsc::Receiver<ShellResult>) {
    let (tx, rx) = mpsc::channel();
    (IconService::start(tx, Arc::new(|| {})).unwrap(), rx)
}

fn receive(rx: &mpsc::Receiver<ShellResult>) -> ShellResult {
    rx.recv_timeout(Duration::from_secs(15))
        .expect("Shell result timeout")
}

fn bitmap(rx: &mpsc::Receiver<ShellResult>, generation: u64, key: u64, px: u32) -> IconBitmap {
    match receive(rx) {
        ShellResult::Icon {
            generation: g,
            key: k,
            bitmap,
            ..
        } => {
            assert_eq!((g, k), (generation, key));
            let bitmap = bitmap.unwrap_or_else(|error| {
                panic!("generation={generation} key={key} px={px}: {error:?}")
            });
            assert_eq!(
                (bitmap.width, bitmap.height, bitmap.stride),
                (px, px, px * 4)
            );
            assert_eq!(bitmap.pixels.len(), (px * px * 4) as usize);
            assert!(bitmap.pixels.iter().any(|&v| v != 0));
            for pixel in bitmap.pixels.as_chunks::<4>().0 {
                assert!(pixel[0] <= pixel[3] && pixel[1] <= pixel[3] && pixel[2] <= pixel[3]);
            }
            bitmap
        }
        other => panic!("Unexpected result: {other:?}"),
    }
}

#[test]
fn real_icons_exact_sizes_and_per_file_exe() {
    let (service, rx) = service();
    for px in [16, 20, 24, 28, 32] {
        for (key, source) in [
            (1, IconSource::extension(".txt")),
            (2, IconSource::Folder),
            (
                3,
                IconSource::Path {
                    path: PathBuf::from(r"C:\Windows\notepad.exe"),
                    attributes: 0,
                },
            ),
        ] {
            service.request_batch(
                42,
                IconSize::new(px),
                vec![IconRequest {
                    key,
                    source,
                    priority: IconPriority::Visible,
                }],
            );
            bitmap(&rx, 42, key, px);
        }
        service.request_batch(
            43,
            IconSize::new(px),
            vec![IconRequest::visible(4, IconSource::extension("exe"))],
        );
        let generic_exe = bitmap(&rx, 43, 4, px);
        service.request_batch(
            43,
            IconSize::new(px),
            vec![IconRequest::visible(
                5,
                IconSource::Path {
                    path: PathBuf::from(r"C:\Windows\notepad.exe"),
                    attributes: 0,
                },
            )],
        );
        let specific_exe = bitmap(&rx, 43, 5, px);
        assert_ne!(generic_exe.pixels, specific_exe.pixels);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    for kind in [GenericKind::File, GenericKind::Folder] {
        for px in [16, 20, 24, 28, 32] {
            while service.generic_icon(kind, IconSize::new(px)).is_none() {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
    assert!(service.shutdown(Duration::from_millis(90)));
}

#[test]
fn type_names_and_nonexistent_open_error() {
    let (service, rx) = service();
    service.type_name(7, 1, ".TXT");
    service.folder_type_name(7, 2);
    let mut keys = std::collections::HashSet::new();
    for _ in 0..2 {
        match receive(&rx) {
            ShellResult::TypeName {
                generation,
                key: actual,
                name,
                ..
            } => {
                assert_eq!(generation, 7);
                assert!(keys.insert(actual));
                assert!(!name.unwrap().is_empty());
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(keys, [1, 2].into_iter().collect());
    assert!(!service.cached_type_name("txt").unwrap().is_empty());
    assert!(!service.cached_folder_type_name().unwrap().is_empty());
    service.open_default(
        7,
        3,
        PathBuf::from(r"D:\codex\oriel-shell-never-exists-734db8\missing.txt"),
    );
    match receive(&rx) {
        ShellResult::Opened {
            generation,
            key,
            result,
            ..
        } => {
            assert_eq!((generation, key), (7, 3));
            assert!(result.is_err());
        }
        other => panic!("{other:?}"),
    }
    // Check that the workers acknowledge shutdown, with room for scheduler delays
    // when the full workspace test suite is running.
    assert!(service.shutdown(Duration::from_millis(500)));
}

#[test]
fn eight_callers_complete_urgent_work_without_deadlock() {
    let (service, rx) = service();
    let service = Arc::new(service);
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let service = &service;
            scope.spawn(move || {
                for i in 0..20 {
                    service.type_name(thread, i, "txt");
                    service.request_batch(
                        thread,
                        IconSize::new(24),
                        vec![IconRequest::visible(i, IconSource::extension("txt"))],
                    );
                }
            });
        }
    });
    service.request_batch(
        999,
        IconSize::new(24),
        (0..8)
            .map(|key| IconRequest::visible(key, IconSource::extension("txt")))
            .collect(),
    );
    let mut seen = std::collections::HashSet::new();
    let mut icons = std::collections::HashSet::new();
    let deadline = Instant::now() + Duration::from_secs(15);
    while seen.len() < 160 || icons.len() < 8 {
        assert!(Instant::now() < deadline, "concurrent requests timed out");
        match receive(&rx) {
            ShellResult::TypeName {
                generation,
                key,
                name,
                ..
            } => {
                assert!(!name.unwrap().is_empty());
                assert!(seen.insert((generation, key)));
            }
            ShellResult::Icon {
                generation,
                key,
                bitmap,
                ..
            } => {
                let bitmap = bitmap.unwrap();
                assert_eq!((bitmap.width, bitmap.height, bitmap.stride), (24, 24, 96));
                if generation == 999 {
                    assert!(icons.insert(key));
                }
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(Arc::try_unwrap(service)
        .ok()
        .unwrap()
        .shutdown(Duration::from_millis(90)));
}

#[test]
fn shutdown_budget_detaches_a_blocked_worker() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Condvar, Mutex,
    };
    let (tx, _rx) = mpsc::channel();
    let (entered_tx, entered_rx) = mpsc::channel();
    let released = Arc::new((Mutex::new(false), Condvar::new()));
    let gate = released.clone();
    let first = AtomicBool::new(true);
    let service = IconService::start(
        tx,
        Arc::new(move || {
            if first.swap(false, Ordering::SeqCst) {
                entered_tx.send(()).unwrap();
                let (mutex, condition) = &*gate;
                let guard = mutex.lock().unwrap();
                drop(condition.wait_while(guard, |released| !*released).unwrap());
            }
        }),
    )
    .unwrap();
    // Blocks only a test callback; no hung Shell extension or GUI is required.
    entered_rx.recv_timeout(Duration::from_secs(15)).unwrap();
    let start = Instant::now();
    let finished = service.shutdown(Duration::from_millis(10));
    let elapsed = start.elapsed();
    *released.0.lock().unwrap() = true;
    released.1.notify_all();
    assert!(!finished);
    assert!(elapsed < Duration::from_millis(100), "{elapsed:?}");
}

#[test]
fn invalid_input_becomes_errors_and_service_survives() {
    let (service, rx) = service();
    for source in [
        IconSource::extension("bad\0txt"),
        IconSource::Path {
            path: PathBuf::from("bad\0.exe"),
            attributes: 0,
        },
    ] {
        service.request_batch(1, IconSize::new(20), vec![IconRequest::visible(1, source)]);
        match receive(&rx) {
            ShellResult::Icon { bitmap, .. } => assert!(bitmap.is_err()),
            other => panic!("{other:?}"),
        }
    }
    service.open_default(2, 2, PathBuf::new());
    match receive(&rx) {
        ShellResult::Opened { result, .. } => assert!(result.is_err()),
        other => panic!("{other:?}"),
    }
    service.request_batch(
        3,
        IconSize::new(20),
        vec![IconRequest::visible(3, IconSource::extension("txt"))],
    );
    bitmap(&rx, 3, 3, 20);
    assert!(service.shutdown(Duration::from_millis(90)));
}

#[test]
#[ignore = "real Shell timing; run explicitly with --ignored --nocapture"]
fn shell_timings() {
    let start = Instant::now();
    let (service, rx) = service();
    service.request_batch(
        1,
        IconSize::new(20),
        vec![IconRequest::visible(0, IconSource::extension("txt"))],
    );
    bitmap(&rx, 1, 0, 20);
    println!(
        "first_icon_ms={:.3}",
        start.elapsed().as_secs_f64() * 1000.0
    );
    let extensions = [
        "txt", "rs", "c", "cpp", "h", "pdf", "docx", "xlsx", "pptx", "zip", "7z", "png", "jpg",
        "gif", "bmp", "mp3", "mp4", "wav", "html", "css", "js", "json", "xml", "csv", "ini", "log",
        "dll", "sys", "bat", "ps1",
    ];
    let start = Instant::now();
    for (key, ext) in extensions.iter().enumerate() {
        service.request_batch(
            2,
            IconSize::new(20),
            vec![IconRequest::visible(
                key as u64,
                IconSource::extension(*ext),
            )],
        );
        bitmap(&rx, 2, key as u64, 20);
    }
    println!(
        "extension_avg_ms={:.3} count={}",
        start.elapsed().as_secs_f64() * 1000.0 / extensions.len() as f64,
        extensions.len()
    );
    let paths = [
        r"C:\Windows\notepad.exe",
        r"C:\Windows\regedit.exe",
        r"C:\Windows\System32\cmd.exe",
        r"C:\Windows\System32\whoami.exe",
        r"C:\Windows\System32\where.exe",
    ];
    let start = Instant::now();
    for (key, path) in paths.iter().enumerate() {
        service.request_batch(
            3,
            IconSize::new(20),
            vec![IconRequest::visible(
                key as u64,
                IconSource::Path {
                    path: path.into(),
                    attributes: 0,
                },
            )],
        );
        bitmap(&rx, 3, key as u64, 20);
    }
    println!(
        "per_file_avg_ms={:.3} count={}",
        start.elapsed().as_secs_f64() * 1000.0 / paths.len() as f64,
        paths.len()
    );
    let start = Instant::now();
    assert!(service.shutdown(Duration::from_millis(90)));
    println!("shutdown_ms={:.3}", start.elapsed().as_secs_f64() * 1000.0);
}

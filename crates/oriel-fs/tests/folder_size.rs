//! M3.5 folder sizes: depth limit, reparse-point skip, failures, server / share
//! skip, one calculation per folder, cancellation and cache invalidation.
use oriel_fs::{folder_size, skips_size, CancellationToken, FolderSizes, MAX_DEPTH};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

struct TestDir(PathBuf);
impl TestDir {
    fn new() -> Self {
        let path =
            oriel_core::test_root::create(&oriel_core::test_root::runs("fs-tests"), "folder_size");
        Self(path.canonicalize().unwrap())
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let root = oriel_core::test_root::runs("fs-tests")
            .canonicalize()
            .unwrap();
        assert!(self.0.starts_with(root));
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn write(path: &Path, bytes: usize) {
    fs::write(path, vec![7u8; bytes]).unwrap();
}

#[test]
fn sizes_sum_eight_levels_and_skip_junctions() {
    let dir = TestDir::new();
    // One 1-byte file per level 0..=10: levels 0..7 count (8 levels).
    let mut level = dir.0.join("tree");
    fs::create_dir(&level).unwrap();
    let tree = level.clone();
    for depth in 0..=10 {
        write(&level.join(format!("f{depth}.bin")), 1 << depth);
        level = level.join(format!("d{depth}"));
        fs::create_dir(&level).unwrap();
    }
    let cancel = CancellationToken::default();
    let expected: u64 = (0..MAX_DEPTH).map(|d| 1u64 << d).sum();
    assert_eq!(folder_size(&tree, MAX_DEPTH, &cancel).unwrap(), expected);
    assert_eq!(folder_size(&tree, 2, &cancel).unwrap(), 1 + 2);
    // A junction to a big folder adds nothing.
    let big = dir.0.join("big");
    fs::create_dir(&big).unwrap();
    write(&big.join("big.bin"), 100_000);
    let status = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(tree.join("link"))
        .arg(&big)
        .output()
        .unwrap();
    assert!(status.status.success(), "mklink /J");
    assert_eq!(
        folder_size(&tree.join("link"), MAX_DEPTH, &cancel).unwrap(),
        0
    );
    assert_eq!(folder_size(&tree, MAX_DEPTH, &cancel).unwrap(), expected);
    // Missing folder: error (shown empty); cancelled: stops early.
    assert!(folder_size(&dir.0.join("missing"), MAX_DEPTH, &cancel).is_err());
    let cancelled = CancellationToken::default();
    cancelled.cancel();
    assert_eq!(folder_size(&tree, MAX_DEPTH, &cancelled).unwrap_or(0), 0);
}

#[test]
fn offline_children_and_an_offline_root_contribute_no_bytes() {
    use windows::{
        core::HSTRING,
        Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_OFFLINE},
    };
    let dir = TestDir::new();
    let sub = dir.0.join("offline");
    let file = dir.0.join("offline.bin");
    fs::create_dir(&sub).unwrap();
    write(&dir.0.join("local.bin"), 11);
    write(&sub.join("nested.bin"), 22);
    write(&file, 33);
    for path in [&file, &sub] {
        // SAFETY: local test paths only. The temporary UTF-16 buffer lives through the call.
        unsafe { SetFileAttributesW(&HSTRING::from(path.as_os_str()), FILE_ATTRIBUTE_OFFLINE) }
            .unwrap();
    }
    let cancel = CancellationToken::default();
    assert_eq!(folder_size(&dir.0, MAX_DEPTH, &cancel).unwrap(), 11);
    assert_eq!(folder_size(&sub, MAX_DEPTH, &cancel).unwrap(), 0);
}

#[test]
fn server_roots_and_shares_are_never_calculated() {
    assert!(skips_size(Path::new(r"\\server")));
    assert!(skips_size(Path::new(r"\\server\share")));
    assert!(skips_size(Path::new(r"\\server\share\")));
    assert!(skips_size(Path::new(r"\\?\UNC\server\share")));
    assert!(!skips_size(Path::new(r"\\server\share\folder")));
    assert!(!skips_size(Path::new(r"\\?\C:\folder")));
    assert!(!skips_size(Path::new(r"C:\")));
    let sizes = FolderSizes::new(|| {});
    assert!(!sizes.request(Path::new(r"\\server\share")));
}

#[test]
fn service_runs_once_per_folder_caches_and_invalidates() {
    let dir = TestDir::new();
    let folders: Vec<PathBuf> = (0..5)
        .map(|i| {
            let f = dir.0.join(format!("f{i}"));
            fs::create_dir(&f).unwrap();
            write(&f.join("x.bin"), 1024);
            f
        })
        .collect();
    let (tx, rx) = mpsc::channel();
    let sizes = FolderSizes::new(move || {
        let _ = tx.send(());
    });
    for f in &folders {
        assert!(sizes.request(f));
        assert!(!sizes.request(f), "one calculation per folder");
    }
    let mut results = Vec::new();
    while results.len() < folders.len() {
        rx.recv_timeout(Duration::from_secs(30)).unwrap();
        results.extend(sizes.take_results());
    }
    assert!(results.iter().all(|(_, bytes)| *bytes == 1024));
    let upper = PathBuf::from(folders[0].to_string_lossy().to_uppercase() + "\\");
    assert_eq!(
        sizes.cached(&upper),
        Some(1024),
        "case / separator insensitive"
    );
    assert!(!sizes.request(&folders[0]), "cached");
    write(&folders[0].join("y.bin"), 1);
    sizes.invalidate(&folders[0]);
    assert!(sizes.request(&folders[0]));
    // A wake-up can outlive the results it announced: wait for real ones.
    let mut again = Vec::new();
    while again.is_empty() {
        rx.recv_timeout(Duration::from_secs(30)).unwrap();
        again = sizes.take_results();
    }
    assert_eq!(again, [(folders[0].clone(), 1025)]);
    // Failure caches -1 (shown empty).
    let missing = dir.0.join("missing");
    assert!(sizes.request(&missing));
    while sizes.cached(&missing).is_none() {
        rx.recv_timeout(Duration::from_secs(30)).unwrap();
        sizes.take_results();
    }
    assert_eq!(sizes.cached(&missing), Some(-1));
    sizes.shutdown();
    assert!(!sizes.request(&dir.0.join("after")));
}

#[test]
fn navigation_cancels_queued_work_and_row_unload_drops_requests() {
    let dir = TestDir::new();
    // Both workers park inside `notify` until the gate opens, so the rest stays queued.
    let (gate_tx, gate_rx) = mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(gate_rx);
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let sizes = FolderSizes::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(30));
    });
    let folders: Vec<PathBuf> = (0..20).map(|i| dir.0.join(format!("q{i}"))).collect();
    for f in &folders {
        fs::create_dir(f).unwrap();
        sizes.request(f);
    }
    while calls.load(Ordering::SeqCst) < 1 {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(50));
    let queued = sizes.pending();
    assert!(queued >= 17, "{queued}");
    sizes.retain_queued(|p| p == folders[19]);
    assert_eq!(sizes.pending(), 1);
    sizes.cancel_all();
    assert_eq!(sizes.pending(), 0);
    for _ in 0..2 {
        let _ = gate_tx.send(());
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(calls.load(Ordering::SeqCst) <= 2);
    assert_eq!(sizes.cached(&folders[19]), None, "dropped before it ran");
    sizes.shutdown();
}

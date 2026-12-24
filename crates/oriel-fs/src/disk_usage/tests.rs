use super::*;
use oriel_core::test_root::{TestDir, ROOT};
use std::os::windows::ffi::OsStringExt;
use std::sync::{atomic::Ordering, Arc};
use std::{fs, path::Path, thread, time::Instant};

const BENCH: &str = r"D:\project\Orielfolder\oriel-v2\build\m74\bench-100k";

fn fixture() -> Option<TestDir> {
    let dir = Path::new(ROOT).join(r"runs\cargo\imp-017");
    if let Err(e) = fs::create_dir_all(&dir) {
        eprintln!("SKIP writable imp-017 fixture: {e}");
        return None;
    }
    Some(TestDir::new("imp-017", "disk"))
}

pub(super) fn wait(mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(60));
        thread::sleep(Duration::from_millis(2));
    }
}

fn scan(path: &Path) -> DiskUsageScan {
    let s = DiskUsageScan::start(path.to_owned(), || {});
    wait(|| s.progress().state != ScanState::Scanning);
    assert_eq!(s.progress().state, ScanState::Done);
    s
}

fn view(s: &DiskUsageScan, directory: NodeId, generation: u64) -> Arc<DirView> {
    s.request_view(ViewRequest {
        directory,
        generation,
        width: 900.,
        height: 600.,
        metric: Metric::Size,
    });
    wait(|| {
        s.latest_view()
            .is_some_and(|v| v.request.generation == generation)
    });
    s.latest_view().unwrap()
}

fn independent(dir: &Path) -> (u64, u32, u32) {
    let mut sum = (0, 0, 0);
    for item in fs::read_dir(dir).unwrap() {
        let item = item.unwrap();
        let md = item.metadata().unwrap();
        if md.is_dir() && !md.is_symlink() {
            let sub = independent(&item.path());
            sum.0 += sub.0;
            sum.1 += sub.1;
            sum.2 += 1 + sub.2;
        } else if md.is_file() {
            sum.0 += md.len();
            sum.1 += 1;
        }
    }
    sum
}

#[test]
fn nested_matches_independent_walk_and_navigation() {
    let root = Path::new(ROOT).join(r"fixtures\readme-demo");
    let reference = independent(&root);
    assert!(reference.1 > 0 && reference.2 > 0);
    assert_eq!(
        crate::folder_size(
            &root,
            crate::MAX_DEPTH,
            &crate::CancellationToken::default()
        )
        .unwrap(),
        reference.0
    );
    let mut names = Vec::new();
    crate::enumerate::scan_all(&root, &crate::CancellationToken::default(), |name, _| {
        names.push(OsString::from_wide(name))
    })
    .unwrap();
    let s = scan(&root);
    let top = view(&s, NodeId::ROOT, 1);
    let t = top.summary;
    assert_eq!(names.len(), top.rows.len());
    assert!(top.rows.iter().all(|r| names.contains(&r.name)));
    assert_eq!((t.size, t.files, t.folders), reference);
    assert!(t.complete && t.errors == 0);
    assert!(top
        .rows
        .windows(2)
        .all(|p| p[0].summary.size >= p[1].summary.size));
    let child = top.rows.iter().find(|r| r.is_dir).unwrap();
    let sub = view(&s, child.id, 2);
    assert_eq!(sub.summary, child.summary);
    assert_eq!(sub.path, root.join(&child.name));
    assert_eq!(sub.parent, Some(NodeId::ROOT));
    assert_eq!(
        s.request_path(child.id).recv().unwrap(),
        Some(sub.path.clone())
    );
    assert_eq!(s.take_view().unwrap().request.generation, 2);
    assert!(s.take_view().is_none());
}

#[test]
fn empty_and_missing() {
    let root = Path::new(ROOT).join(r"runs\cargo\imp-017\absent");
    let s = DiskUsageScan::start(root, || {});
    wait(|| s.progress().state != ScanState::Scanning);
    assert!(matches!(s.progress().state, ScanState::Failed(2 | 3)));
    let Some(d) = fixture() else { return };
    let s = scan(d.path());
    let v = s.latest_view().unwrap();
    assert!(v.rows.is_empty() && v.tiles.is_empty() && v.summary.complete);
}

#[test]
fn hard_links_remove_restore_and_long_names() {
    let Some(d) = fixture() else { return };
    let a = d.path().join("a").join("nested");
    let z = d.path().join("z");
    fs::create_dir_all(&a).unwrap();
    fs::create_dir(&z).unwrap();
    let original = z.join("original");
    let link = a.join("link");
    fs::write(&original, vec![2; 12345]).unwrap();
    if let Err(e) = fs::hard_link(&original, &link) {
        eprintln!("SKIP hardlink: {e}");
        return;
    }
    for _ in 0..2 {
        let s = scan(d.path());
        let top = s.latest_view().unwrap();
        assert_eq!(top.summary.size, 24690);
        assert_eq!(top.summary.files, 2);
        assert_eq!(top.rows[0].name, "a");
        let allocation = top.summary.allocated;
        assert!(allocation >= 12345);
        assert_eq!(top.rows[0].summary.allocated, allocation);
        assert_eq!(top.rows[1].summary.allocated, 0);
    }
    let s = scan(d.path());
    let a_id = s.latest_view().unwrap().rows[0].id;
    let nested = view(&s, a_id, 1).rows[0].id;
    s.remove_paths(vec![link.clone()]);
    assert_eq!(view(&s, nested, 2).summary.files, 1);
    fs::remove_file(&link).unwrap();
    s.remove_paths(vec![link.clone()]);
    wait(|| s.progress().summary.files == 1);
    assert_eq!(view(&s, nested, 3).summary.size, 0);
    assert_eq!(view(&s, a_id, 4).summary.allocated, 0);
    assert!(view(&s, NodeId::ROOT, 5).rows[0].summary.allocated >= 12345);
    fs::hard_link(&original, &link).unwrap();
    s.refresh_paths(vec![link.clone()]);
    wait(|| s.progress().summary.files == 2);
    assert!(view(&s, nested, 6).summary.allocated >= 12345);
    assert_eq!(view(&s, a_id, 7).summary.size, 12345);
    let long = a.join("x".repeat(150)).join("y".repeat(120));
    fs::create_dir_all(&long).unwrap();
    let raw = OsString::from_wide(&[0xd800, 65]);
    fs::write(long.join(&raw), [1, 2, 3]).unwrap();
    s.refresh_paths(vec![a.join("x".repeat(150))]);
    wait(|| s.progress().summary.files == 3 && s.progress().summary.complete);
    let x = view(&s, nested, 8)
        .rows
        .iter()
        .find(|r| r.is_dir)
        .unwrap()
        .id;
    let y = view(&s, x, 9).rows[0].id;
    let file = &view(&s, y, 10).rows[0];
    assert_eq!(file.name, raw);
    assert_eq!(
        s.request_path(file.id).recv().unwrap(),
        Some(long.join(raw))
    );
    assert_eq!(s.progress().summary.size, 24693);
}

#[test]
fn links_and_denied_directory() {
    use std::process::Command;
    let Some(d) = fixture() else { return };
    let dir = d.path().join("denied");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("hidden"), [1]).unwrap();
    let junction = d.path().join("loop");
    let made = Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&junction)
        .arg(d.path())
        .output()
        .is_ok_and(|o| o.status.success());
    if !made {
        eprintln!("SKIP junction creation");
    }
    let symlink = d.path().join("symbolic");
    let symbolic = std::os::windows::fs::symlink_dir(d.path(), &symlink);
    if let Err(e) = &symbolic {
        eprintln!("SKIP symlink: {e}");
    }
    // Use the current token's SID, independent of domain and display name.
    let identity = Command::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .output()
        .unwrap();
    let csv = String::from_utf8_lossy(&identity.stdout);
    let sid = csv.trim().rsplit(',').next().unwrap().trim_matches('"');
    assert!(identity.status.success() && sid.starts_with("S-1-"));
    let user = format!("*{sid}");
    let acl = Command::new("icacls")
        .arg(&dir)
        .arg("/deny")
        .arg(format!("{user}:(RD)"))
        .output()
        .unwrap();
    struct Restore(PathBuf, String);
    impl Drop for Restore {
        fn drop(&mut self) {
            assert!(Command::new("icacls")
                .arg(&self.0)
                .arg("/remove:d")
                .arg(&self.1)
                .output()
                .unwrap()
                .status
                .success());
        }
    }
    let denied = acl.status.success().then(|| Restore(dir.clone(), user));
    let s = scan(d.path());
    let v = s.latest_view().unwrap();
    assert_eq!(
        v.rows
            .iter()
            .filter(|r| r.is_link && r.summary.size == 0)
            .count(),
        usize::from(made) + usize::from(symbolic.is_ok())
    );
    if denied.is_some() {
        assert_eq!(v.summary.errors, 1);
        assert!(v.rows.iter().any(|r| r.inaccessible));
        let s = DiskUsageScan::start(dir, || {});
        wait(|| s.progress().state != ScanState::Scanning);
        assert_eq!(s.progress().state, ScanState::Failed(5));
    } else {
        eprintln!("SKIP icacls deny failed");
    }
}

#[test]
fn compressed_and_sparse_allocation() {
    use std::process::Command;
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetCompressedFileSizeW};
    let Some(d) = fixture() else { return };
    for sparse in [false, true] {
        let path = d.path().join(if sparse { "sparse" } else { "compressed" });
        fs::write(&path, vec![0; 1 << 20]).unwrap();
        let status = if sparse {
            Command::new("fsutil")
                .args(["sparse", "setflag"])
                .arg(&path)
                .output()
                .unwrap()
                .status
                .success()
                && Command::new("fsutil")
                    .args(["sparse", "setrange"])
                    .arg(&path)
                    .args(["0", "524288"])
                    .output()
                    .unwrap()
                    .status
                    .success()
        } else {
            Command::new("compact")
                .args(["/C", "/F"])
                .arg(&path)
                .output()
                .unwrap()
                .status
                .success()
        };
        if !status {
            eprintln!("SKIP sparse={sparse}: unsupported");
            continue;
        }
        let wide = crate::path::wide_path(&path).unwrap();
        // SAFETY: NUL-terminated path to a test file smaller than 4 GiB.
        let bytes = unsafe { GetCompressedFileSizeW(PCWSTR(wide.as_ptr()), None) };
        assert!(bytes < 1 << 20);
        let s = scan(d.path());
        let v = s.latest_view().unwrap();
        let row = v
            .rows
            .iter()
            .find(|r| r.name == path.file_name().unwrap())
            .unwrap();
        assert_eq!(row.summary.size, 1 << 20);
        assert_eq!(row.summary.allocated, u64::from(bytes));
    }
}

#[test]
fn cancel_keeps_partial_tree_and_drop_stops_threads() {
    // The low-priority workers may not be scheduled at all while other programs
    // use every core, so the best of a few attempts is what the code itself takes.
    let limit = Duration::from_millis(200);
    for cancel in [true, false] {
        let mut best = Duration::MAX;
        for _ in 0..5 {
            let (tx, rx) = std::sync::mpsc::channel();
            let s = DiskUsageScan::start(BENCH.into(), move || {
                let _ = tx.send(());
            });
            let active = s.shared.active.clone();
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(active.load(Ordering::Acquire) > 1);
            let start = Instant::now();
            if cancel {
                s.cancel();
                wait(|| s.progress().state == ScanState::Cancelled);
                wait(|| active.load(Ordering::Acquire) == 0);
                best = best.min(start.elapsed());
                assert_eq!(view(&s, NodeId::ROOT, 77).summary, s.progress().summary);
            } else {
                drop(s);
                wait(|| active.load(Ordering::Acquire) == 0);
                best = best.min(start.elapsed());
            }
            if best <= limit {
                break;
            }
        }
        eprintln!("cancel={cancel}, workers gone after {best:?}");
        assert!(best <= limit);
    }
}

#[test]
fn automatic_scanning_notifications_are_throttled_and_stop_after_completion() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let events = calls.clone();
    let s = DiskUsageScan::start(BENCH.into(), move || {
        events.lock().unwrap().push(Instant::now())
    });
    wait(|| s.progress().state != ScanState::Scanning);
    assert_eq!(s.progress().state, ScanState::Done);
    wait(|| s.shared.active.load(Ordering::Acquire) == 0);
    let count = calls.lock().unwrap().len();
    eprintln!("notifications including completion: {count}");
    assert!(count >= 2);
    // Completion must wake immediately, even within the last 250 ms interval.
    assert!(calls.lock().unwrap()[..count - 1]
        .windows(2)
        .all(|w| w[1] - w[0] >= Duration::from_millis(249)));
    s.request_view(ViewRequest::default());
    assert_eq!(
        s.request_path(NodeId::ROOT)
            .recv_timeout(Duration::from_secs(5))
            .unwrap(),
        Some(BENCH.into())
    );
    assert_eq!(calls.lock().unwrap().len(), count);
}

#[ignore = "read-only 100k benchmark"]
#[test]
fn bench_100k() {
    let start = Instant::now();
    let (tx, rx) = std::sync::mpsc::channel();
    let s = DiskUsageScan::start(BENCH.into(), move || {
        let _ = tx.send(Instant::now());
    });
    while s.progress().state == ScanState::Scanning {
        rx.recv_timeout(Duration::from_secs(60)).unwrap();
    }
    assert_eq!(s.progress().state, ScanState::Done);
    let elapsed = start.elapsed();
    let p = s.progress();
    let t = Instant::now();
    s.request_view(ViewRequest {
        generation: 5,
        width: 900.,
        height: 600.,
        ..Default::default()
    });
    let ready = loop {
        let at = rx.recv_timeout(Duration::from_secs(60)).unwrap();
        if at >= t && s.latest_view().unwrap().request.generation == 5 {
            break at;
        }
    };
    let v = s.latest_view().unwrap();
    eprintln!(
        "files={} folders={} errors={} scan={elapsed:?} view={:?} rows={} tree_bytes={}",
        p.summary.files,
        p.summary.folders,
        p.summary.errors,
        ready.duration_since(t),
        v.rows.len(),
        p.tree_bytes
    );
    // The generator counts both files and directories. Check against a
    // separate walk outside the timed interval, including logical bytes.
    let reference = independent(Path::new(BENCH));
    eprintln!("independent (bytes, files, folders) = {reference:?}");
    assert_eq!(p.summary.errors, 0);
    assert_eq!(
        (p.summary.size, p.summary.files, p.summary.folders),
        reference
    );
}

use super::*;
use crate::CancellationToken;
use std::{
    fs,
    sync::{mpsc, Arc},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
pub(super) fn fixture() -> PathBuf {
    static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../build/m79-it")
        .join(format!(
            "{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::create_dir(&p).unwrap();
    p.canonicalize()
        .unwrap()
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .into()
}
fn sample(base: &Path) -> IndexSnapshot {
    let mut s = IndexSnapshot::default();
    let root = s.push(ROOT, "", DIR, 0, 0);
    s.roots.push(Root {
        path: base.into(),
        entry: root,
        ..Default::default()
    });
    let d = s.push(root, "dir", DIR, 0, 0);
    s.push(d, "one.txt", 0, 10, 100);
    s.push(root, "one.txt", 0, 20, 200);
    s.set_id(
        FileId {
            volume: 123,
            id: [1; 16],
        },
        d,
    );
    s.reindex();
    s
}
#[test]
fn lazy_tombstone_dedup_and_compaction() {
    let p = Path::new(r"D:\tree");
    let mut s = sample(p);
    assert_eq!(s.strings.len(), 3);
    assert_eq!(s.query_subtree(p, true, 10).len(), 3);
    s.flags[1] |= DEAD;
    assert_eq!(s.flags[2] & DEAD, 0);
    assert_eq!(s.query_subtree(p, true, 10).len(), 1);
    s.reindex();
    s.compact(s.alive());
    assert_eq!(s.parent.len(), 2);
    assert_eq!(s.ids.len(), 0);
    assert_eq!(s.query_subtree(p, true, 10)[0].size, 20);
}
#[test]
fn save_load_and_corruption() {
    let p = fixture();
    let path = p.join("index.bin");
    let s = sample(&p);
    let stop = CancellationToken::default();
    assert_eq!(disk::load(&path, &stop).0, LoadStatus::Missing);
    disk::save(&path, &s, &stop).unwrap();
    let loaded = disk::load(&path, &stop).1.unwrap();
    assert_eq!(loaded.ids, s.ids);
    assert_eq!(loaded.modified_ticks, s.modified_ticks);
    assert_eq!(loaded.query_subtree(&p, true, 9).len(), 3);
    let bytes = fs::read(&path).unwrap();
    let mut invalid = s.clone();
    invalid.parent[1] = 99;
    disk::save(&path, &invalid, &stop).unwrap();
    assert_eq!(disk::load(&path, &stop).0, LoadStatus::Corrupt);
    for i in [0, 4, 8, bytes.len() - 1] {
        let mut b = bytes.clone();
        b[i] ^= 1;
        fs::write(&path, b).unwrap();
        assert_eq!(disk::load(&path, &stop).0, LoadStatus::Corrupt);
    }
    for n in [0, 3, 15, bytes.len() - 1] {
        fs::write(&path, &bytes[..n]).unwrap();
        assert_eq!(disk::load(&path, &stop).0, LoadStatus::Corrupt);
    }
}
#[test]
fn streamed_orix_save_matches_decode_and_checksum() {
    let p = fixture();
    let file = p.join("index.bin");
    let mut s = sample(&p);
    s.excluded.push(p.join("skip"));
    s.extra_attrs.insert(2, 1);
    s.roots[0].next = 1234;
    for i in 0..12_000 {
        s.push(0, "文件.txt", ARCHIVE, i, i + 1);
    }
    let stop = CancellationToken::default();
    let written = disk::save(&file, &s, &stop).unwrap();
    let bytes = fs::read(&file).unwrap();
    assert_eq!(written, bytes.len());
    assert_eq!(&bytes[..8], b"ORIX\x02\0\0\0");
    let hash = bytes[16..].iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    });
    assert_eq!(bytes[8..16], hash.to_le_bytes());
    let (peek_status, header, peek_bytes) = disk::peek_header(&file);
    assert_eq!(peek_status, LoadStatus::Ok);
    assert_eq!(peek_bytes, written);
    let header = header.unwrap();
    assert_eq!(header.roots, vec![p.clone()]);
    assert_eq!(header.excluded, s.excluded);
    let stats = header.stats.unwrap();
    assert_eq!(stats.entries, s.live_count());
    assert_eq!(stats.dirs, s.dir_count);
    assert_eq!(stats.distinct, s.strings.len());
    let loaded = disk::load(&file, &stop).1.unwrap();
    assert_eq!(loaded.roots[0].next, 1234);
    assert_eq!(loaded.excluded, s.excluded);
    assert_eq!(loaded.strings, s.strings);
    assert_eq!(loaded.parent, s.parent);
    assert_eq!(loaded.name, s.name);
    assert_eq!(loaded.flags, s.flags);
    assert_eq!(loaded.size, s.size);
    assert_eq!(loaded.modified_ticks, s.modified_ticks);
    assert_eq!(loaded.ids, s.ids);
    assert_eq!(loaded.extra_attrs, s.extra_attrs);
}

#[test]
fn legacy_orix_v1_file_peeks_and_decodes_cleanly() {
    let p = fixture();
    let file = p.join("legacy-v1.bin");
    let s = sample(&p);
    let written = disk::save_v1_for_test(&file, &s).unwrap();
    let (peek_status, header, peek_bytes) = disk::peek_header(&file);
    assert_eq!(peek_status, LoadStatus::Ok);
    assert_eq!(peek_bytes, written);
    let header = header.unwrap();
    assert_eq!(header.roots, vec![p.clone()]);
    assert!(header.stats.is_none());
    let (status, loaded, _) = disk::load(&file, &CancellationToken::default());
    assert_eq!(status, LoadStatus::Ok);
    let loaded = loaded.unwrap();
    assert_eq!(loaded.strings, s.strings);
    assert_eq!(loaded.ids, s.ids);
    assert_eq!(loaded.query_subtree(&p, true, 10).len(), 3);
}

#[test]
fn unchanged_startup_does_not_rewrite_index() {
    // No volumes means a deterministic empty catch-up even without USN access.
    let file = fixture().join("index.bin");
    disk::save(
        &file,
        &IndexSnapshot::default(),
        &CancellationToken::default(),
    )
    .unwrap();
    let before = fs::metadata(&file).unwrap().modified().unwrap();
    let service = IndexService::start(
        IndexConfig {
            roots: Some(vec![]),
            excluded: vec![],
            file: file.clone(),
            diagnostics: None,
            idle_check: Arc::new(|| true),
        },
        |_| {},
    )
    .unwrap();
    ready(&service);
    assert!(service.snapshot().is_some());
    assert_eq!(service.state().saves, 0);
    assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), before);
}

#[test]
fn skips_and_reparse() {
    let p = Path::new(r"D:\tree");
    let e = [key(&p.join("user-skip"))];
    for skip in [
        "AppData",
        "node_modules",
        ".git",
        "code cache",
        "gpuCACHE",
        "Temp",
        ".cache",
        "InetCache",
        "Windows/WinSxS",
        "user-skip",
    ] {
        assert!(skipped(&p.join(skip).join("child"), &e));
    }
    assert!(!skipped(&p.join("user-skip-other"), &e));
    let mut s = sample(p);
    s.flags[1] |= REPARSE;
    s.reindex();
    assert!(!s.is_root_covered(&p.join("dir")));
    assert_eq!(s.query_subtree(p, true, 9).len(), 2);
}
fn start(root: &Path, file: &Path) -> (IndexService, mpsc::Receiver<IndexEvent>) {
    let (tx, rx) = mpsc::channel();
    let service = IndexService::start(
        IndexConfig {
            roots: Some(vec![root.into()]),
            excluded: vec![],
            file: file.into(),
            diagnostics: None,
            idle_check: Arc::new(|| true),
        },
        move |e| {
            let _ = tx.send(e);
        },
    )
    .unwrap();
    (service, rx)
}
fn ready(s: &IndexService) {
    let until = Instant::now() + Duration::from_secs(15);
    while !s.state().ready {
        assert!(Instant::now() < until, "index readiness timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn recursive_watch_publishes_nested_updates_and_stops_promptly() {
    let p = fixture();
    let root = p.join("tree");
    let nested = root.join("nested");
    fs::create_dir_all(&nested).unwrap();
    let outside = p.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("never-follow.txt"), b"x").unwrap();
    assert!(std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(root.join("junction"))
        .arg(&outside)
        .output()
        .unwrap()
        .status
        .success());
    let (s, _) = start(&root, &p.join("index.bin"));
    ready(&s);
    assert!(!s
        .snapshot()
        .unwrap()
        .query_subtree(&root, true, 100)
        .iter()
        .any(|row| row.name.as_str() == "never-follow.txt"));
    fs::write(nested.join("live.txt"), b"live").unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while !s.snapshot().is_some_and(|s| {
        s.query_subtree(&nested, true, 10)
            .iter()
            .any(|r| r.name.as_str() == "live.txt")
    }) {
        assert!(Instant::now() < until, "recursive notification timed out");
        std::thread::sleep(Duration::from_millis(20));
    }
    let t = Instant::now();
    s.shutdown();
    assert!(t.elapsed() < Duration::from_millis(50));
}
#[test]
#[ignore = "requires unprivileged access to the NTFS change journal on the fixture volume"]
fn real_ntfs_offline_catchup() {
    let p = fixture();
    let root = p.join("tree");
    let file = p.join("name-index.bin");
    fs::create_dir_all(root.join("old")).unwrap();
    fs::write(root.join("old/stays.txt"), b"data").unwrap();
    fs::write(root.join("gone.txt"), b"gone").unwrap();
    fs::write(root.join("old.txt"), b"move").unwrap();
    let (s, events) = start(&root, &file);
    ready(&s);
    s.shutdown();
    while events.recv_timeout(Duration::from_secs(5)).is_ok() {}
    fs::rename(root.join("old"), root.join("renamed")).unwrap();
    fs::rename(root.join("old.txt"), root.join("new.txt")).unwrap();
    fs::remove_file(root.join("gone.txt")).unwrap();
    fs::write(root.join("added.txt"), b"new").unwrap();
    let (s, events) = start(&root, &file);
    ready(&s);
    let snap = s.snapshot().unwrap();
    let events: Vec<_> = events.try_iter().collect();
    assert!(
        events.iter().any(|e| matches!(
            e,
            IndexEvent::Usn {
                fallback: false,
                ..
            }
        )),
        "{events:?}"
    );
    assert!(!events.iter().any(|e| matches!(e, IndexEvent::Scan { .. })));
    let rows = snap.query_subtree(&root, true, 100);
    let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
    for n in ["renamed", "stays.txt", "added.txt", "new.txt"] {
        assert!(names.contains(&n));
    }
    for n in ["old", "old.txt", "gone.txt"] {
        assert!(!names.contains(&n));
    }
    assert_eq!(
        snap.query_subtree(&root.join("renamed"), true, 100).len(),
        1
    );
    s.shutdown();
}
#[test]
fn hdd_busy_wait_is_cancellable_and_ssd_never_checks_input() {
    let token = CancellationToken::default();
    assert!(service::wait_idle(
        false,
        &(Arc::new(|| -> bool { panic!() }) as service::IdleCheck),
        &token
    ));
    let cancel = token.clone();
    assert!(!service::wait_idle(
        true,
        &(Arc::new(move || {
            cancel.cancel();
            false
        }) as service::IdleCheck),
        &token
    ));
}

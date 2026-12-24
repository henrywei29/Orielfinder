use oriel_fs::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime};

fn backdate_directory(path: &Path) {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES};
    let directory = fs::OpenOptions::new()
        .write(true)
        .access_mode(FILE_WRITE_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .unwrap();
    // File::set_modified uses SetFileTime; own fixture only, safely outside the
    // two-second racy margin without sleeps or scheduler/clock-tick assumptions.
    directory
        .set_modified(SystemTime::now() - Duration::from_secs(10))
        .unwrap();
}

#[test]
fn system_drive_root_supports_enumeration_mtime_and_disk_space() {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
    let root = PathBuf::from(format!("{}\\", drive.trim_end_matches(['\\', '/'])));
    assert!(is_drive_root(&root));
    let mtime = directory_mtime(&root).unwrap();
    assert!(mtime > 0);
    let listing = read_folder(&root, false, &CancellationToken::default())
        .unwrap()
        .unwrap();
    assert!(!listing.entries.is_empty());
    assert!(listing.directory_mtime > 0);
    let space = disk_space(&root).unwrap();
    assert!(space.total >= space.free && space.free > 0 && space.total > 0);
}

struct TestDir(PathBuf);
impl TestDir {
    fn new() -> Self {
        let path =
            oriel_core::test_root::create(&oriel_core::test_root::runs("fs-tests"), "filesystem");
        Self(path.canonicalize().unwrap())
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let root = oriel_core::test_root::runs("fs-tests")
            .canonicalize()
            .unwrap();
        assert!(self.0.starts_with(root));
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn directory_only_navigation_listing_preserves_attributes_and_cancels() {
    let fixture = TestDir::new();
    fs::create_dir(fixture.0.join("a")).unwrap();
    fs::write(fixture.0.join("file.txt"), b"test").unwrap();
    let cancel = CancellationToken::default();
    let listing = read_subfolders(&fixture.0, &cancel).unwrap().unwrap();
    assert_eq!(listing.entries.len(), 1);
    assert!(listing.entries[0].is_dir());
    assert_eq!(listing.entries[0].name_string(), "a");
    cancel.cancel();
    assert!(read_subfolders(&fixture.0, &cancel).unwrap().is_none());
}

#[test]
fn child_count_is_direct_filtered_and_cancellable() {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};

    let fixture = TestDir::new();
    let folder = fixture.0.join("nested");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("grandchild.txt"), b"").unwrap();
    let hidden = fixture.0.join("hidden.txt");
    fs::write(&hidden, b"").unwrap();
    let wide = hidden
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    // SAFETY: NUL-terminated path of the test's own file.
    unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_HIDDEN).unwrap() };
    let cancel = CancellationToken::default();
    assert_eq!(count_children(&fixture.0, false, &cancel).unwrap(), Some(1));
    assert_eq!(count_children(&fixture.0, true, &cancel).unwrap(), Some(2));
    cancel.cancel();
    assert_eq!(count_children(&fixture.0, true, &cancel).unwrap(), None);
}

#[test]
fn enumerate_real_metadata_hidden_long_paths_empty_and_cancel() {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM,
    };
    let dir = TestDir::new();
    assert!(read_folder(&dir.0, false, &CancellationToken::default())
        .unwrap()
        .unwrap()
        .entries
        .is_empty());
    fs::create_dir(dir.0.join("folder.ext")).unwrap();
    fs::write(dir.0.join("file10.txt"), b"1234567890").unwrap();
    fs::write(dir.0.join("file2.txt"), b"12").unwrap();
    for (name, attributes) in [
        ("hidden.txt", FILE_ATTRIBUTE_HIDDEN),
        ("system.txt", FILE_ATTRIBUTE_SYSTEM),
    ] {
        let path = dir.0.join(name);
        fs::write(&path, []).unwrap();
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: path is a live NUL-terminated string for a file created by this test.
        unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), attributes) }.unwrap();
    }
    let listing = read_folder(&dir.0, false, &CancellationToken::default())
        .unwrap()
        .unwrap();
    assert_eq!(
        listing
            .entries
            .iter()
            .map(Entry::name_string)
            .collect::<Vec<_>>(),
        ["folder.ext", "file2.txt", "file10.txt", "system.txt"]
    );
    assert_eq!(listing.entries[1].size, 2);
    assert!(listing.entries[1].modified > 0);
    assert_eq!(listing.directory_mtime, directory_mtime(&dir.0).unwrap());
    assert_eq!(
        read_folder(&dir.0, true, &CancellationToken::default())
            .unwrap()
            .unwrap()
            .entries
            .len(),
        5
    );
    let cancel = CancellationToken::default();
    cancel.cancel();
    assert!(read_folder(&dir.0, false, &cancel).unwrap().is_none());
    let mut long = dir.0.clone();
    for n in 0..6 {
        long.push(format!("long-{n}-{}", "x".repeat(48)));
    }
    fs::create_dir_all(&long).unwrap();
    fs::write(long.join("中文10.txt"), []).unwrap();
    assert_eq!(
        read_folder(&long, false, &CancellationToken::default())
            .unwrap()
            .unwrap()
            .entries[0]
            .name_string(),
        "中文10.txt"
    );
    assert_eq!(
        read_folder(&dir.0.join("missing"), false, &CancellationToken::default())
            .unwrap_err()
            .kind,
        ErrorKind::FolderNotFound
    );
    let space = disk_space(&dir.0).unwrap();
    assert!(space.total >= space.free && space.free >= space.available && space.total > 0);
}

#[test]
fn loader_cache_immediate_result_refresh_and_generations() {
    let dir = TestDir::new();
    fs::write(dir.0.join("old.txt"), []).unwrap();
    backdate_directory(&dir.0);
    let (tx, rx) = mpsc::channel();
    let mut loader = FolderLoader::new(move |result| {
        let _ = tx.send(result);
    })
    .unwrap();
    let first = loader
        .request(dir.0.clone(), LoadOptions::default(), false)
        .unwrap();
    assert!(first.immediate.is_none());
    let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(result.generation, first.generation);
    let first_listing = result.listing.unwrap();
    let start = Instant::now();
    let cached = loader
        .request(dir.0.clone(), LoadOptions::default(), false)
        .unwrap();
    assert!(start.elapsed() < Duration::from_millis(200));
    assert!(Arc::ptr_eq(
        cached.immediate.as_ref().unwrap(),
        &first_listing
    ));
    fs::write(dir.0.join("new.txt"), []).unwrap();
    let refreshed = loader
        .request(dir.0.clone(), LoadOptions::default(), true)
        .unwrap();
    assert!(refreshed.immediate.is_none());
    let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(result.generation, refreshed.generation);
    assert_eq!(result.listing.unwrap().entries.len(), 2);
    for _ in 0..100 {
        loader
            .request(dir.0.join("missing"), LoadOptions::default(), true)
            .unwrap();
    }
    let latest = loader
        .request(dir.0.clone(), LoadOptions::default(), true)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let result = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if result.generation == latest.generation {
            assert_eq!(result.listing.unwrap().entries.len(), 2);
            break;
        }
        assert!(result.generation < latest.generation);
    }
    loader.cancel();
}

#[test]
fn loader_reuses_cache_off_thread_but_rechecks_mtime_and_hidden_setting() {
    let a = TestDir::new();
    let b = TestDir::new();
    fs::write(a.0.join("first"), []).unwrap();
    backdate_directory(&a.0);
    let (tx, rx) = mpsc::channel();
    let mut loader = FolderLoader::new(move |result| {
        let _ = tx.send(result);
    })
    .unwrap();
    loader
        .request(a.0.clone(), LoadOptions::default(), false)
        .unwrap();
    assert!(!rx.recv_timeout(Duration::from_secs(10)).unwrap().from_cache);
    loader
        .request(b.0.clone(), LoadOptions::default(), false)
        .unwrap();
    rx.recv_timeout(Duration::from_secs(10))
        .unwrap()
        .listing
        .unwrap();
    loader
        .request(a.0.clone(), LoadOptions::default(), false)
        .unwrap();
    let cached = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(cached.from_cache);
    assert_eq!(cached.listing.unwrap().entries.len(), 1);
    loader
        .request(b.0.clone(), LoadOptions::default(), false)
        .unwrap();
    rx.recv_timeout(Duration::from_secs(10))
        .unwrap()
        .listing
        .unwrap();
    fs::write(a.0.join("second"), []).unwrap();
    loader
        .request(a.0.clone(), LoadOptions::default(), false)
        .unwrap();
    let changed = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(!changed.from_cache);
    assert_eq!(changed.listing.unwrap().entries.len(), 2);
    loader
        .request(
            a.0.clone(),
            LoadOptions {
                show_hidden: true,
                ..Default::default()
            },
            false,
        )
        .unwrap();
    let hidden = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(!hidden.from_cache);
    hidden.listing.unwrap();
}

#[test]
fn watcher_rejects_unc_and_repeated_immediate_shutdown_is_safe() {
    assert!(Watcher::start(PathBuf::from("\\\\server\\share"), |_| {}).is_err());
    let dir = TestDir::new();
    for _ in 0..8 {
        Watcher::start(dir.0.clone(), |_| {})
            .unwrap()
            .shutdown()
            .unwrap();
    }
}

fn wait_event(rx: &mpsc::Receiver<WatchEvent>, mut predicate: impl FnMut(&WatchEvent) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let event = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("watcher event before deadline");
        assert!(!matches!(event, WatchEvent::Failed { .. }), "{event:?}");
        if predicate(&event) {
            return;
        }
    }
}
fn changed(event: &WatchEvent, kind: ChangeKind, name: &str) -> bool {
    matches!(event, WatchEvent::Changes(changes) if changes.iter().any(|change| change.kind == kind && change.name == Path::new(name)))
}

#[test]
fn watcher_delivers_during_continuous_writes_and_includes_the_tail() {
    let dir = TestDir::new();
    let (tx, rx) = mpsc::channel();
    let watcher = Watcher::start(dir.0.clone(), move |event| {
        let _ = tx.send(event);
    })
    .unwrap();
    wait_event(&rx, |event| matches!(event, WatchEvent::Ready));

    let names: Vec<_> = (0..40).map(|i| format!("file-{i}.txt")).collect();
    let mut seen = std::collections::HashSet::new();
    let mut record = |event: &WatchEvent| match event {
        WatchEvent::Changes(changes) => {
            for change in changes {
                if change.kind == ChangeKind::Added {
                    seen.insert(change.name.clone());
                }
            }
        }
        other => panic!("unexpected watcher event: {other:?}"),
    };
    let mut during_writes = false;
    for name in &names {
        for event in rx.try_iter() {
            record(&event);
            during_writes = true;
        }
        fs::write(dir.0.join(name), []).unwrap();
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(during_writes, "no Changes before the last write");
    let last = names.last().unwrap();
    wait_event(&rx, |event| {
        record(event);
        changed(event, ChangeKind::Added, last)
    });
    watcher.shutdown().unwrap();
    for name in &names {
        assert!(seen.contains(Path::new(name)), "missing {name}");
    }
}

#[test]
fn watcher_observes_create_rename_delete_and_joins_cleanly() {
    let dir = TestDir::new();
    let (tx, rx) = mpsc::channel();
    let watcher = Watcher::start(dir.0.clone(), move |event| {
        let _ = tx.send(event);
    })
    .unwrap();
    wait_event(&rx, |event| matches!(event, WatchEvent::Ready));
    fs::write(dir.0.join("created.txt"), []).unwrap();
    wait_event(&rx, |event| {
        changed(event, ChangeKind::Added, "created.txt")
    });
    fs::rename(dir.0.join("created.txt"), dir.0.join("renamed.txt")).unwrap();
    wait_event(&rx, |event| {
        changed(event, ChangeKind::RenamedOldName, "created.txt")
            && changed(event, ChangeKind::RenamedNewName, "renamed.txt")
    });
    fs::remove_file(dir.0.join("renamed.txt")).unwrap();
    wait_event(&rx, |event| {
        changed(event, ChangeKind::Removed, "renamed.txt")
    });
    let start = Instant::now();
    watcher.shutdown().unwrap();
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(rx.recv_timeout(Duration::from_secs(1)).is_err());
}

#[test]
fn ordinary_listing_watcher_reports_attributes_and_reenumeration_sees_the_change() {
    use windows::{
        core::HSTRING,
        Win32::Storage::FileSystem::{
            SetFileAttributesW, FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN,
        },
    };
    let dir = TestDir::new();
    assert!(oriel_core::location::VirtualLocation::from_path(&dir.0).is_none());
    oriel_fs::route::write_gate(&dir.0).unwrap();
    let path = dir.0.join("attributes.txt");
    fs::write(&path, "local fixture").unwrap();
    let (tx, rx) = mpsc::channel();
    let watcher = Watcher::start(dir.0.clone(), move |event| {
        let _ = tx.send(event);
    })
    .unwrap();
    wait_event(&rx, |event| matches!(event, WatchEvent::Ready));
    // SAFETY: test-created local fixture file; this changes metadata only.
    unsafe {
        SetFileAttributesW(
            &HSTRING::from(path.as_os_str()),
            FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_HIDDEN,
        )
    }
    .unwrap();
    wait_event(&rx, |event| {
        changed(event, ChangeKind::Modified, "attributes.txt")
    });
    let listing = read_folder(&dir.0, true, &CancellationToken::default())
        .unwrap()
        .unwrap();
    assert!(listing.entries.iter().any(
        |e| e.name_string() == "attributes.txt" && e.attributes & FILE_ATTRIBUTE_HIDDEN.0 != 0
    ));
    watcher.shutdown().unwrap();
}

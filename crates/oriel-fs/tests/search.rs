use oriel_fs::search::{Walk, WalkEvent, BATCH_SIZE};
use std::os::windows::ffi::OsStrExt;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use windows::{
    core::PCWSTR,
    Win32::Storage::FileSystem::{
        SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE,
    },
};

fn collect(walk: &Walk) -> (Vec<String>, bool) {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    loop {
        match walk.events.recv_timeout(Duration::from_secs(10)).unwrap() {
            WalkEvent::Batch(batch) => {
                assert!(batch.len() <= BATCH_SIZE);
                for entry in batch {
                    assert!(
                        entry.parent.is_none_or(|p| seen.contains(&p)),
                        "parent before child"
                    );
                    assert!(seen.insert(entry.id));
                    names.push(entry.name.as_str().to_owned());
                }
            }
            WalkEvent::Done { entries, capped } => {
                assert_eq!(entries, names.len());
                return (names, capped);
            }
        }
    }
}
#[test]
fn visibility_missing_folder_and_parent_order() {
    let root_guard = oriel_core::test_root::TestDir::new("m74/walker-tests", "visibility");
    let root = root_guard.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("parent/child")).unwrap();
    std::fs::write(root.join("parent/child/报告.pdf"), b"1").unwrap();
    std::fs::write(root.join("hidden.txt"), b"1").unwrap();
    let wide: Vec<u16> = root
        .join("hidden.txt")
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    // SAFETY: terminated fixture path; changes only this test's own file.
    unsafe {
        SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_HIDDEN).unwrap();
    }
    let (names, capped) = collect(&Walk::start(root.clone(), false).unwrap());
    assert!(!capped);
    assert_eq!(names.len(), 3);
    assert!(!names.iter().any(|n| n == "hidden.txt"));
    assert_eq!(
        collect(&Walk::start(root.clone(), true).unwrap()).0.len(),
        4
    );
    assert!(
        collect(&Walk::start(root.join("missing-or-inaccessible"), true).unwrap())
            .0
            .is_empty()
    );
}
#[test]
fn cap_and_backpressure_cancel_without_join() {
    let root_guard = oriel_core::test_root::TestDir::new("m74/walker-tests", "cap");
    let root = root_guard.path().canonicalize().unwrap();
    for index in 0..2500 {
        std::fs::write(root.join(format!("report-{index}.log")), b"x").unwrap();
    }
    let (names, capped) = collect(&Walk::with_limit(root.clone(), false, 237).unwrap());
    assert_eq!(names.len(), 237);
    assert!(capped);
    let walk = Walk::start(root, false).unwrap();
    // Leave the bounded channel full, then ensure cancellation interrupts send.
    std::thread::sleep(Duration::from_millis(60));
    let started = Instant::now();
    let completion = walk.completion();
    walk.cancel();
    while !completion.is_finished() && started.elapsed() < Duration::from_millis(100) {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(walk.workers_running(), 0);
    assert!(completion.is_finished());
    assert!(started.elapsed() < Duration::from_millis(100));
}
#[test]
fn junction_is_listed_and_not_followed() {
    let root_guard = oriel_core::test_root::TestDir::new("m74/walker-tests", "junction");
    let root = root_guard.path().canonicalize().unwrap();
    let outside_guard = oriel_core::test_root::TestDir::new("m74/walker-tests", "junction-target");
    let outside = outside_guard.path().canonicalize().unwrap();
    std::fs::write(outside.join("must-not-follow.txt"), b"x").unwrap();
    // cmd's mklink is needed to create a junction without administrator rights.
    let status = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(root.join("junction"))
        .arg(&outside)
        .output()
        .unwrap();
    if !status.status.success() {
        eprintln!("junction fixture unavailable; skipped");
        return;
    }
    let (names, _) = collect(&Walk::start(root, true).unwrap());
    assert_eq!(names, ["junction"]);
}

/// The user is searching right here. The index leaves such a folder out instead.
#[test]
fn a_folder_that_is_not_downloaded_yet_is_searched() {
    let root = oriel_core::test_root::TestDir::new("m74/walker-tests", "online");
    let online = root.path().join("online");
    std::fs::create_dir(&online).unwrap();
    std::fs::write(online.join("inside.txt"), b"x").unwrap();
    let path = windows::core::HSTRING::from(online.as_path());
    // SAFETY: a folder of this test, and a path that lives until the call returns.
    unsafe { SetFileAttributesW(&path, FILE_ATTRIBUTE_OFFLINE) }.unwrap();
    let (names, _) = collect(&Walk::start(root.path().to_owned(), false).unwrap());
    assert_eq!(names, ["online", "inside.txt"]);
}

#[test]
fn inaccessible_directory_does_not_abort_siblings() {
    use std::os::windows::fs::OpenOptionsExt;
    let root_guard = oriel_core::test_root::TestDir::new("m74/walker-tests", "inaccessible");
    let root = root_guard.path().canonicalize().unwrap();
    std::fs::create_dir(root.join("locked")).unwrap();
    std::fs::write(root.join("locked/secret.txt"), b"x").unwrap();
    std::fs::write(root.join("visible.txt"), b"x").unwrap();
    // A share-denied fixture exercises failed FindFirstFileExW without modifying
    // ACLs. Some filesystems permit enumeration despite this handle; report it.
    let _lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(0x02000000)
        .open(root.join("locked"))
        .unwrap();
    if std::fs::read_dir(root.join("locked")).is_ok() {
        eprintln!("SKIP inaccessible-directory assertion: filesystem permits directory enumeration with a share-denied handle; ACL fixture required on desktop");
        return;
    }
    let (names, _) = collect(&Walk::start(root, false).unwrap());
    assert!(names.iter().any(|n| n == "locked"));
    assert!(names.iter().any(|n| n == "visible.txt"));
    assert!(!names.iter().any(|n| n == "secret.txt"));
}

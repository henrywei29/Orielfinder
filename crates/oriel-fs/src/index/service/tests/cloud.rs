//! Folders of cloud drives in the index. No real cloud drive is touched: the tests give their own
//! folders an attribute that Windows also has for folders that are not downloaded yet.

use super::*;
use windows::{
    core::HSTRING,
    Win32::Storage::FileSystem::{
        SetFileAttributesW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL,
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN,
    },
};

const FOLDER: u32 = FILE_ATTRIBUTE_DIRECTORY.0;
const REPARSE_POINT: u32 = FILE_ATTRIBUTE_REPARSE_POINT.0;
const ICLOUD: u32 = 0x9000_301a;
const JUNCTION: u32 = 0xa000_0003;

fn set_needs_download(folder: &Path, needs_download: bool) {
    let attributes = if needs_download {
        FILE_ATTRIBUTE_OFFLINE
    } else {
        FILE_ATTRIBUTE_NORMAL
    };
    // SAFETY: a folder of this test, and a path that lives until the call returns.
    unsafe { SetFileAttributesW(&HSTRING::from(folder), attributes) }.unwrap();
}

fn make_junction(junction: &Path, target: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .args([junction, target])
        .output()
        .unwrap();
    assert!(made.status.success());
}

fn row_of(s: &IndexSnapshot, name: &str) -> usize {
    let mut rows = 0..s.flags.len();
    rows.find(|&row| s.flags[row] & DEAD == 0 && s.text(row) == name)
        .unwrap()
}

/// An older version entered no folder with a reparse point. This makes the index look as if
/// `folder` had one.
fn leave_out(s: &mut IndexSnapshot, folder: &str) {
    let folder = row_of(s, folder);
    s.flags[folder] |= NOT_ENTERED;
    for row in 0..s.flags.len() {
        if s.parent[row] as usize == folder {
            s.flags[row] |= DEAD;
        }
    }
    s.ids.retain(|&(_, row)| row as usize != folder);
    s.compact(s.alive());
}

#[test]
fn a_folder_is_entered_if_its_content_is_its_own_and_already_here() {
    let is_entered_with = |attributes, tag| is_entered(FOLDER | attributes, tag);
    assert!(is_entered_with(0, 0));
    assert!(is_entered_with(REPARSE_POINT, ICLOUD));
    assert!(!is_entered_with(REPARSE_POINT, JUNCTION));
    for needs_download in [
        FILE_ATTRIBUTE_OFFLINE,
        FILE_ATTRIBUTE_RECALL_ON_OPEN,
        FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    ] {
        assert!(!is_entered_with(needs_download.0, 0));
        assert!(!is_entered_with(REPARSE_POINT | needs_download.0, ICLOUD));
    }
}

#[test]
fn the_index_follows_when_a_folder_is_downloaded_or_removed_from_this_computer() {
    let guard = fixture();
    let root = guard.path().to_owned();
    let online = root.join("online");
    fs::create_dir(&online).unwrap();
    fs::write(online.join("inside.txt"), b"x").unwrap();
    let pool = scripted_pool(|_, read_directory| read_directory());

    set_needs_download(&online, true);
    let mut s = scan_all(&pool, &root);
    assert!(finds(&s, &root, "online"));
    assert!(!finds(&s, &root, "inside.txt"));
    // A search right in it must not rely on the index.
    assert!(!s.is_root_covered(&online));

    set_needs_download(&online, false);
    assert!(apply_report(&pool, &mut s, std::slice::from_ref(&root)));
    assert!(finds(&s, &online, "inside.txt"));

    set_needs_download(&online, true);
    assert!(apply_report(&pool, &mut s, std::slice::from_ref(&root)));
    assert!(finds(&s, &root, "online"));
    assert!(!finds(&s, &root, "inside.txt"));
}

#[test]
fn an_older_index_is_completed_while_it_can_be_searched() {
    let (_guard, first, _, root, file) = live_with_child();
    let token = CancellationToken::default();
    let saved = || disk::load(&file, &token).1;
    wait_until("a.txt is not saved", || {
        saved().is_some_and(|s| finds(&s, &root, "a.txt"))
    });
    first.release();
    let mut older = saved().unwrap();
    leave_out(&mut older, "old");
    // The journal of the drive would report the folder as well, if this user may read it.
    older.roots.iter_mut().for_each(|root| root.journal = 0);
    // Windows does not replace a file that another program is reading. The service tries again too.
    wait_until("the older index is not saved", || {
        disk::save(&file, &older, &token).is_ok()
    });

    let (started, is_refreshing) = mpsc::channel();
    let (go_on, may_go_on) = mpsc::channel::<()>();
    let (second, events) = restart(&root, &file, DEFAULT_RESCAN, move |state| {
        if state.scanning {
            let _ = started.send(());
            let _ = may_go_on.recv_timeout(HANG);
        }
    });
    let loaded = second.snapshot().unwrap();
    is_refreshing.recv_timeout(HANG).unwrap();
    assert!(finds(&loaded, &root, "3.txt"));
    assert!(!finds(&loaded, &root, "a.txt"));

    drop(go_on);
    let completed = snapshot_when(&second, "the folder is still left out", |s| {
        finds(s, &root.join("old/child"), "a.txt")
    });
    assert!(finds(&completed, &root, "3.txt"));
    assert!(folders_above_newly_entered(&completed).is_empty());
    assert!(!events
        .try_iter()
        .any(|event| matches!(event, IndexEvent::Scan { .. })));
}

#[test]
fn links_stay_left_out_of_an_older_index() {
    let guard = fixture();
    let root = guard.path().join("tree");
    // cmd takes a "/" in the path of the junction for an option.
    let (cloud, link) = (root.join(r"a\cloud"), root.join(r"b\link"));
    let elsewhere = guard.path().join("elsewhere");
    for folder in [&cloud, &root.join("b"), &elsewhere] {
        fs::create_dir_all(folder).unwrap();
    }
    make_junction(&link, &elsewhere);
    assert!(can_enter(&cloud) && !can_enter(&link));
    assert!(!can_enter(&root.join("is not there")));

    let pool = scripted_pool(|_, read_directory| read_directory());
    let mut s = scan_all(&pool, &root);
    let row = row_of(&s, "link");
    assert_eq!(s.flags[row] & (DIR | NOT_ENTERED), DIR | NOT_ENTERED);
    // The attribute itself is kept as well, because a folder that is entered can have it too.
    assert_eq!(s.extra_attrs[&(row as u32)] & REPARSE_POINT, REPARSE_POINT);

    assert!(folders_above_newly_entered(&s).is_empty());
    leave_out(Arc::make_mut(&mut s), "cloud");
    let above_cloud = HashSet::from([key(&root.join("a"))]);
    assert_eq!(folders_above_newly_entered(&s), above_cloud);
}

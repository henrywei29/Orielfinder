//! An index that is updated on request. Its drive counts as slow here, so every folder first asks
//! whether the computer is idle. That lets a test hold a scan while folders are read.

use super::*;
use crate::index::service::tests::{finds, snapshot_when, wait_for, wait_until, HANG};
use std::{
    fs::{self, OpenOptions},
    os::windows::fs::OpenOptionsExt,
    sync::atomic::{AtomicBool, AtomicUsize},
};
use windows::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

#[test]
fn changing_letters_loads_the_saved_tree_without_a_scan() {
    let drive = Drive::new();
    let old = PathBuf::from(r"Q:\").join(drive.root.strip_prefix(r"D:\").unwrap());
    let saved = IndexSnapshot::synthetic_for_test(&[(&old, &[])], 1);
    saved.save_for_test(&drive.file).unwrap();
    let index = Index::start(&drive, false);
    index.wait_for("saved header", |state| state.loads > 0);
    assert!(index.service.state().ready);
    let snapshot = index.service.snapshot().unwrap();
    assert_eq!(snapshot.roots[0].path, drive.root);
    assert_eq!(snapshot.roots[0].volume, Path::new(r"D:\"));
    assert_eq!(index.scans(), 0);
    index.service.release();
}

#[test]
fn on_request_never_leaves_a_dirty_file_after_release() {
    let drive = Drive::new();
    let index = Index::not_in_memory(&drive);
    let shared = &index.service.shared;
    shared.pending.dirty([drive.root.clone()]);
    index.service.release();
    wait_until("worker exit", || Arc::strong_count(shared) == 1);
    assert!(!disk::dirty_path(&drive.file).exists());
}

/// A folder that stands for a drive, and the file of its index.
struct Drive {
    guard: oriel_core::test_root::TestDir,
    root: PathBuf,
    file: PathBuf,
}

impl Drive {
    fn new() -> Self {
        let guard = crate::index::tests::fixture();
        let root = guard.path().join("drive");
        let file = guard.path().join("drive.bin");
        fs::create_dir_all(root.join("inside")).unwrap();
        let drive = Self { guard, root, file };
        drive.write("old.txt");
        drive.write(r"inside\deep.txt");
        drive
    }

    fn write(&self, name: &str) {
        fs::write(self.root.join(name), b"x").unwrap();
    }

    /// Windows does not open a folder for one program alone while another one has it open.
    fn is_closed(&self) -> bool {
        [self.root.clone(), self.root.join("inside")]
            .iter()
            .all(|folder| {
                let mut alone = OpenOptions::new();
                alone.read(true).share_mode(0);
                alone.custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0);
                alone.open(folder).is_ok()
            })
    }

    fn saved_index_has(&self, name: &str) -> bool {
        let saved = disk::load(&self.file, &CancellationToken::default()).1;
        saved.is_some_and(|saved| finds(&saved, &self.root, name))
    }

    fn unplugged(&self) -> PathBuf {
        self.guard.path().join("unplugged")
    }

    fn unplug(&self) {
        fs::rename(&self.root, self.unplugged()).unwrap();
    }

    fn plug_in(&self) {
        fs::rename(self.unplugged(), &self.root).unwrap();
    }
}

struct Index {
    service: IndexService,
    events: mpsc::Receiver<IndexEvent>,
    may_read: Arc<AtomicBool>,
    /// How often a folder was not read yet because `may_read` was false.
    held: Arc<AtomicUsize>,
}

impl Index {
    fn start(drive: &Drive, may_read: bool) -> Self {
        Self::start_with(drive, may_read, Duration::from_secs(3600))
    }

    fn start_with(drive: &Drive, may_read: bool, evict_idle: Duration) -> Self {
        Self::with_registration(drive, may_read, evict_idle, None)
    }

    fn with_registration(
        drive: &Drive,
        may_read: bool,
        evict_idle: Duration,
        protect_read: Option<ProtectRead>,
    ) -> Self {
        let may_read = Arc::new(AtomicBool::new(may_read));
        let held = Arc::new(AtomicUsize::new(0));
        let (is_free, count) = (may_read.clone(), held.clone());
        let config = IndexConfig {
            roots: Some(vec![drive.root.clone()]),
            file: drive.file.clone(),
            updates: IndexUpdates::OnRequest,
            refresh_on_start: protect_read.is_some(),
            protect_read,
            idle_check: Arc::new(move || {
                let is_free = is_free.load(Ordering::Acquire);
                count.fetch_add(usize::from(!is_free), Ordering::AcqRel);
                is_free
            }),
            ..Default::default()
        };
        let timing = Timing {
            batch: Duration::from_millis(10),
            save_cooldown: Duration::ZERO,
            evict_idle,
            rescan: DEFAULT_RESCAN,
        };
        let shared = Arc::new(Shared {
            file: drive.file.clone(),
            updates: config.updates,
            ..Default::default()
        });
        let (send, events) = mpsc::channel();
        let service = IndexService {
            shared: shared.clone(),
        };
        thread::spawn(move || {
            let report = move |event| {
                let _ = send.send(event);
            };
            let Ok(mut worker) = Worker::start(config, &shared, timing, report) else {
                return;
            };
            let drives = worker
                .roots
                .iter()
                .filter_map(|root| root.ancestors().last());
            worker.slow_drives = OnceCell::from(SlowDrives(drives.map(key).collect()));
            let Err(Stopped) = worker.work_until_stopped();
        });
        Self {
            service,
            events,
            may_read,
            held,
        }
    }

    /// Has read the drive once and saved what it found.
    fn complete(drive: &Drive) -> Self {
        let index = Self::start(drive, true);
        index.wait_for("the first scan", |state| state.saves == 1);
        index
    }

    /// Its first scan took so long that the next refresh is skipped for ten seconds.
    fn just_scanned(drive: &Drive, evict_idle: Duration) -> Self {
        let index = Self::start_with(drive, false, evict_idle);
        wait_until("no scan", || index.held.load(Ordering::Acquire) > 0);
        thread::sleep(Duration::from_secs(1));
        index.go_on();
        index.wait_for("the first scan", |state| state.saves == 1);
        assert_eq!(index.scans(), 1);
        index
    }

    /// Started again with the saved file, which nobody has loaded yet.
    fn not_in_memory(drive: &Drive) -> Self {
        Self::complete(drive).service.release();
        let index = Self::start(drive, true);
        index.wait_for("the saved index", |state| state.ready);
        assert!(!index.is_in_memory());
        index
    }

    fn is_in_memory(&self) -> bool {
        self.service.shared.snapshot.read().unwrap().is_some()
    }

    fn wait_for(&self, what: &str, done: impl Fn(&IndexState) -> bool) {
        wait_until(what, || {
            let state = self.service.state();
            !state.scanning && done(&state)
        });
    }

    fn scans(&self) -> usize {
        let events = self.events.try_iter();
        events
            .filter(|event| matches!(event, IndexEvent::Scan { .. }))
            .count()
    }

    /// Asks again until it is done, because right after a scan it is skipped.
    fn refresh(&self) {
        self.scans();
        wait_until("no refresh", || {
            self.service.refresh();
            self.scans() > 0
        });
        self.wait_for("the refresh does not end", |_| true);
    }

    /// Returns how many scans it has led to.
    fn refresh_once(&self) -> usize {
        let saves = self.service.state().saves;
        self.service.refresh();
        self.service.save();
        self.wait_for("not saved", |state| state.saves > saves);
        self.scans()
    }

    /// Returns while the refresh waits for a folder.
    fn refresh_and_hold(&self) {
        self.may_read.store(false, Ordering::Release);
        wait_until("no refresh", || {
            self.service.refresh();
            self.held.load(Ordering::Acquire) > 0
        });
    }

    fn go_on(&self) {
        self.may_read.store(true, Ordering::Release);
    }

    fn has(&self, drive: &Drive, name: &str) -> bool {
        let found = snapshot_when(&self.service, "nothing can be searched", |_| true);
        finds(&found, &drive.root, name)
    }
}

#[test]
fn no_folder_is_open_between_two_refreshes() {
    let drive = Drive::new();
    let index = Index::complete(&drive);
    assert!(drive.is_closed());
    index.refresh();
    assert!(drive.is_closed());
    drop(index);

    let watched = IndexService::start(
        IndexConfig {
            roots: Some(vec![drive.root.clone()]),
            file: drive.guard.path().join("watched.bin"),
            ..Default::default()
        },
        |_| {},
    )
    .unwrap();
    wait_until("no index", || watched.state().ready);
    assert!(!drive.is_closed(), "the check would find an open folder");
}

#[test]
fn a_refresh_brings_the_changes_and_saves_only_then() {
    let drive = Drive::new();
    let index = Index::complete(&drive);
    // Windows can bring the time of a folder up to date a little later than its content.
    index.refresh();
    let before = index.service.snapshot().unwrap();
    let saves = index.service.state().saves;
    index.refresh();
    assert!(Arc::ptr_eq(&before, &index.service.snapshot().unwrap()));
    assert_eq!(index.service.state().saves, saves);

    drive.write(r"inside\new.txt");
    fs::remove_file(drive.root.join("old.txt")).unwrap();
    index.refresh();
    index.wait_for("not saved", |state| state.saves == saves + 1);
    let after = index.service.snapshot().unwrap();
    assert_ne!(before.content_version, after.content_version);
    assert!(index.has(&drive, "new.txt") && !index.has(&drive, "old.txt"));
    assert!(drive.saved_index_has("new.txt") && !drive.saved_index_has("old.txt"));
}

#[test]
fn the_last_index_can_be_searched_during_a_refresh() {
    let drive = Drive::new();
    for start in [Index::not_in_memory, Index::complete] {
        let index = start(&drive);
        drive.write("new.txt");
        index.refresh_and_hold();
        assert!(index.service.state().scanning);
        assert!(index.has(&drive, "old.txt") && !index.has(&drive, "new.txt"));
        index.go_on();
        wait_until("the refresh found nothing", || index.has(&drive, "new.txt"));
        index.service.release();
        fs::remove_file(drive.root.join("new.txt")).unwrap();
        wait_until("still in use", || fs::remove_file(&drive.file).is_ok());
    }
}

#[test]
fn a_reconnect_registers_until_cancelled_and_keeps_the_saved_snapshot() {
    let drive = Drive::new();
    Index::complete(&drive).service.release();
    drive.write("new.txt");
    let (send, registered) = mpsc::channel();
    let protect: ProtectRead = Arc::new(move |stop| {
        let (guard, closed) = mpsc::channel::<()>();
        send.send((stop, closed)).unwrap();
        Some(Box::new(guard))
    });
    let index = Index::with_registration(&drive, false, HANG, Some(protect));
    let (stop, closed) = registered.recv_timeout(HANG).unwrap();
    wait_until("refresh while busy", || {
        index.held.load(Ordering::Acquire) > 0
    });
    assert!(index.has(&drive, "old.txt"));
    assert!(!index.has(&drive, "new.txt"));
    assert!(matches!(closed.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert!(stop(HANG));
    assert!(matches!(
        closed.recv_timeout(HANG),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    assert!(drive.is_closed());
    drive.unplug();
    drive.plug_in();
    index.go_on();
    index.refresh();
    assert!(index.has(&drive, "new.txt"));
    assert!(drive.is_closed());
    drive.unplug();
    fs::remove_file(drive.unplugged().join("inside/deep.txt")).unwrap();
    fs::remove_dir(drive.unplugged().join("inside")).unwrap();
}

#[test]
fn a_stopped_refresh_closes_all_folders_and_changes_nothing() {
    let drive = Drive::new();
    let index = Index::complete(&drive);
    let before = index.service.snapshot().unwrap();
    drive.write("new.txt");
    index.refresh_and_hold();
    assert!(index.service.stop_reading(HANG));
    assert!(drive.is_closed());
    index.wait_for("it still reads", |_| true);
    assert!(Arc::ptr_eq(&before, &index.service.snapshot().unwrap()));
    assert!(!drive.saved_index_has("new.txt"));

    drive.unplug();
    drive.plug_in();
    index.go_on();
    index.refresh();
    assert!(index.has(&drive, "new.txt"));
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum RenameCase {
    Together,
    SplitBeforeWrite,
    SplitAfterWrite,
    SplitReuse,
    SplitLongerChain,
    BackToOriginal,
    ReuseMissingNew,
    Move,
    MoveOnlyNew,
    ReuseOriginal,
    Parallel,
    NoStoredId,
    Reuse,
    Reordered,
    MissingNew,
    Dormant,
    Ordinary,
}

fn check_rename(case: RenameCase, max_reads: usize) {
    use crate::ChangeKind::{Added, Modified, RenamedNewName, RenamedOldName};

    let drive = Drive::new();
    let root = &drive.root;
    fs::create_dir_all(root.join("a/child")).unwrap();
    fs::create_dir(root.join("other")).unwrap();
    if case == RenameCase::Parallel {
        fs::create_dir_all(root.join("other/child")).unwrap();
        drive.write("other/child/unrelated.txt");
    }
    drive.write("a/child/old.txt");
    let shared = Shared::default();
    let reads = Arc::new(AtomicUsize::new(0));
    let count = reads.clone();
    // Supply the exact watch batches ourselves. On these tiny trees the idle check runs
    // once per directory read, including failed reads and population of new subtrees.
    let config = IndexConfig {
        roots: Some(vec![root.clone()]),
        file: drive.file.clone(),
        updates: IndexUpdates::OnRequest,
        idle_check: Arc::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
            true
        }),
        ..Default::default()
    };
    let timing = Timing {
        batch: Duration::ZERO,
        save_cooldown: Duration::ZERO,
        evict_idle: Duration::from_secs(3600),
        rescan: DEFAULT_RESCAN,
    };
    let mut worker = Worker::start(config, &shared, timing, |_| {}).ok().unwrap();
    let volume = root.ancestors().last().unwrap();
    worker.slow_drives = OnceCell::from(SlowDrives(HashSet::from([key(volume)])));
    worker
        .do_round(Work {
            rebuild: true,
            ..Default::default()
        })
        .ok()
        .unwrap();
    if case == RenameCase::NoStoredId {
        Arc::make_mut(worker.index.as_mut().unwrap()).ids.clear();
    }
    if case == RenameCase::Dormant {
        assert!(drive.file.is_file());
        worker.index = None;
        shared.snapshot.write().unwrap().take();
        shared.pending.set_dormant(true);
    }
    reads.store(0, Ordering::Relaxed);
    let mut apply = |events: &[(crate::ChangeKind, &str)]| {
        let changes = events
            .iter()
            .map(|&(kind, name)| crate::Change {
                kind,
                name: name.into(),
            })
            .collect();
        note_changes(WatchEvent::Changes(changes), root, &[], &shared.pending);
        let mut work = Pending::take_work(&mut shared.pending.state.lock().unwrap());
        work.load_requested = case == RenameCase::Dormant;
        worker.do_round(work).ok().unwrap();
    };
    if case == RenameCase::Ordinary {
        fs::write(root.join("a/child/old.txt"), b"longer").unwrap();
        apply(&[(Modified, "a/child/old.txt")]);
    } else {
        fs::rename(root.join("a"), root.join("b")).unwrap();
        fs::rename(root.join("b/child/old.txt"), root.join("b/child/new.txt")).unwrap();
        drive.write("b/child/added.txt");
        let dest = match case {
            RenameCase::Move | RenameCase::MoveOnlyNew => "other/c",
            RenameCase::BackToOriginal => "a",
            _ => "c",
        };
        fs::rename(root.join("b"), root.join(dest)).unwrap();
        let mut events = vec![
            (RenamedOldName, "a"),
            (RenamedNewName, "b"),
            (RenamedOldName, "b/child/old.txt"),
            (RenamedNewName, "b/child/new.txt"),
            (Added, "b/child/added.txt"),
            (RenamedOldName, "b"),
            (RenamedNewName, dest),
        ];
        match case {
            RenameCase::MoveOnlyNew => events = vec![(RenamedNewName, dest)],
            RenameCase::Parallel => {
                fs::rename(root.join("other"), root.join("another")).unwrap();
                events.extend([(RenamedOldName, "other"), (RenamedNewName, "another")]);
            }
            RenameCase::Reuse
            | RenameCase::ReuseOriginal
            | RenameCase::SplitReuse
            | RenameCase::ReuseMissingNew => {
                let reused = if case == RenameCase::ReuseOriginal {
                    "a"
                } else {
                    "b"
                };
                fs::create_dir_all(root.join(reused).join("child")).unwrap();
                drive.write(&format!("{reused}/child/reused.txt"));
                if case == RenameCase::ReuseMissingNew {
                    events.pop();
                }
                events.push((Added, reused));
                if case == RenameCase::SplitReuse {
                    apply(&events.drain(..2).collect::<Vec<_>>());
                }
            }
            RenameCase::SplitLongerChain => {
                fs::rename(root.join("c"), root.join("d")).unwrap();
                events.extend([(RenamedOldName, "c"), (RenamedNewName, "d")]);
                apply(&events.drain(..2).collect::<Vec<_>>());
            }
            RenameCase::Reordered => events.reverse(),
            RenameCase::MissingNew => {
                events.pop();
            }
            // The disk can already be at C when the worker starts its first batch.
            RenameCase::SplitBeforeWrite => apply(&events.drain(..2).collect::<Vec<_>>()),
            RenameCase::SplitAfterWrite => apply(&events.drain(..5).collect::<Vec<_>>()),
            _ => {}
        }
        apply(&events);
    }
    let total = reads.load(Ordering::Relaxed);
    eprintln!("{case:?} read {total} directories");
    assert_tree(worker.index.as_ref().unwrap(), root);
    assert!(total <= max_reads, "{case:?} read {total} directories");
}

fn assert_tree(index: &IndexSnapshot, root: &Path) {
    let mut expected = Vec::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for item in fs::read_dir(folder).unwrap() {
            let item = item.unwrap();
            let info = item.metadata().unwrap();
            if info.is_dir() {
                folders.push(item.path());
            }
            expected.push((
                item.path().strip_prefix(root).unwrap().to_owned(),
                info.is_dir(),
                info.len(),
            ));
        }
    }
    let mut actual = Vec::new();
    for (i, alive) in index.alive().into_iter().enumerate() {
        if alive && index.parent[i] != ROOT {
            let parent = index.path_of(index.parent[i]).unwrap();
            let path = parent
                .strip_prefix(&index.roots[0].path)
                .unwrap()
                .join(index.text(i));
            actual.push((path, index.flags[i] & DIR != 0, index.size[i]));
        }
    }
    expected.sort();
    actual.sort();
    assert_eq!(actual, expected);
}

#[test]
fn rename_chain_same_batch() {
    check_rename(RenameCase::Together, 2);
}

#[test]
fn rename_chain_leaves_unrelated_sibling_alone() {
    check_rename(RenameCase::Parallel, 2);
}

#[test]
fn rename_chain_split_before_write() {
    check_rename(RenameCase::SplitBeforeWrite, 3);
}

#[test]
fn rename_chain_split_after_write() {
    check_rename(RenameCase::SplitAfterWrite, 3);
}

#[test]
fn rename_chain_second_batch_knows_reused_name() {
    check_rename(RenameCase::SplitReuse, 6);
}

#[test]
fn rename_chain_second_batch_skips_two_names() {
    check_rename(RenameCase::SplitLongerChain, 3);
}

#[test]
fn rename_chain_back_to_original() {
    check_rename(RenameCase::BackToOriginal, 2);
}

#[test]
fn rename_chain_reuse_missing_new_name() {
    check_rename(RenameCase::ReuseMissingNew, 4);
}

#[test]
fn rename_chain_cross_parent() {
    check_rename(RenameCase::Move, 4);
}

#[test]
fn rename_chain_only_destination_reported() {
    check_rename(RenameCase::MoveOnlyNew, 4);
}

#[test]
fn rename_chain_reused_original_name() {
    check_rename(RenameCase::ReuseOriginal, 4);
}

#[test]
fn rename_chain_no_stored_id() {
    check_rename(RenameCase::NoStoredId, 3);
}

#[test]
fn rename_chain_reused_intermediate_name() {
    check_rename(RenameCase::Reuse, 4);
}

#[test]
fn rename_chain_reordered() {
    check_rename(RenameCase::Reordered, 2);
}

#[test]
fn rename_chain_missing_new_name() {
    check_rename(RenameCase::MissingNew, 2);
}

#[test]
fn rename_chain_dormant() {
    check_rename(RenameCase::Dormant, 2);
}

#[test]
fn rename_chain_ordinary_write_reads_only_parent() {
    check_rename(RenameCase::Ordinary, 1);
}

#[test]
fn rename_chain_live_watcher() {
    let drive = Drive::new();
    let root = &drive.root;
    fs::create_dir_all(root.join("a/child")).unwrap();
    drive.write("a/child/old.txt");
    let service = IndexService::start(
        IndexConfig {
            roots: Some(vec![root.clone()]),
            file: drive.file.clone(),
            ..Default::default()
        },
        |_| {},
    )
    .unwrap();
    snapshot_when(&service, "initial scan", |s| {
        s.lookup_dir(&root.join("a/child")).is_some()
    });
    fs::rename(root.join("a"), root.join("b")).unwrap();
    drive.write("b/child/added.txt");
    fs::rename(root.join("b"), root.join("c")).unwrap();
    let index = snapshot_when(&service, "watcher missed the write", |s| {
        s.lookup_dir(&root.join("c")).is_some() && finds(s, root, "added.txt")
    });
    assert_tree(&index, root);
}

#[test]
fn waiting_for_folders_that_stay_open_ends() {
    let pending = Pending::default();
    assert!(pending.begin_reading().is_some());
    assert!(!pending.stop_reading(Duration::from_millis(20)));
    pending.end_reading();
    assert!(pending.stop_reading(Duration::from_millis(20)));
}

#[test]
fn nothing_is_read_from_a_stop_to_the_next_refresh() {
    let drive = Drive::new();
    let index = Index::not_in_memory(&drive);
    drive.write("new.txt");
    assert!(index.service.stop_reading(HANG));
    let change = std::slice::from_ref(&drive.root);
    index.service.folders_changed(change);
    assert!(index.has(&drive, "old.txt") && !index.has(&drive, "new.txt"));
    index.service.folders_changed(change);
    assert!(index.has(&drive, "old.txt") && !index.has(&drive, "new.txt"));

    index.refresh();
    assert!(index.has(&drive, "new.txt"));
    drive.write("another.txt");
    index.service.folders_changed(change);
    assert!(index.has(&drive, "another.txt"), "it may read again");
}

#[test]
fn a_refresh_right_after_a_scan_is_skipped() {
    let drive = Drive::new();
    let index = Index::just_scanned(&drive, Duration::from_secs(3600));
    assert_eq!(index.refresh_once(), 0);
}

#[test]
fn a_refresh_is_not_skipped_after_something_was_not_read() {
    let drive = Drive::new();
    let index = Index::just_scanned(&drive, Duration::from_secs(3600));
    assert!(index.service.stop_reading(HANG));
    drive.write("new.txt");
    let change = std::slice::from_ref(&drive.root);
    index.service.folders_changed(change);
    assert!(!index.has(&drive, "new.txt"));
    assert_eq!(index.refresh_once(), 1, "a change was not read");
    assert!(index.has(&drive, "new.txt"));
}

#[test]
fn a_refresh_is_not_skipped_after_an_incomplete_scan() {
    let drive = Drive::new();
    let index = Index::just_scanned(&drive, Duration::from_secs(3600));
    drive.unplug();
    index.service.rebuild();
    // Taking the request off the queue does not mean the drive was checked yet.
    wait_for(&index.events, |state| state.scanning);
    wait_for(&index.events, |state| !state.scanning);
    drive.plug_in();
    assert_eq!(index.refresh_once(), 1, "the drive was gone");
}

#[test]
fn a_report_for_a_missing_drive_keeps_the_previous_files() {
    let drive = Drive::new();
    let index = Index::just_scanned(&drive, Duration::from_secs(3600));
    let before = index.service.snapshot().unwrap();
    drive.unplug();
    index
        .service
        .folders_changed(std::slice::from_ref(&drive.root));
    assert!(Arc::ptr_eq(&before, &index.service.snapshot().unwrap()));
    drive.plug_in();
    drive.write("after.txt");
    assert_eq!(index.refresh_once(), 1);
    assert!(index.has(&drive, "after.txt"));
}

#[test]
fn a_stopped_read_drains_all_outstanding_folder_jobs() {
    let drive = Drive::new();
    let config = IndexConfig {
        roots: Some(vec![drive.root.clone()]),
        file: drive.file.clone(),
        updates: IndexUpdates::OnRequest,
        scan_threads: 1,
        ..Default::default()
    };
    let timing = Timing {
        batch: Duration::ZERO,
        save_cooldown: Duration::ZERO,
        evict_idle: Duration::from_secs(3600),
        rescan: DEFAULT_RESCAN,
    };
    let shared = Shared::default();
    let worker = Worker::start(config, &shared, timing, |_| {}).ok().unwrap();
    let job = Job {
        entry: 0,
        path: drive.root.clone(),
        gated: false,
    };
    let result = worker.read_folders(|pool, stop| {
        let jobs = VecDeque::from([job.clone(), job]);
        pool.scan(jobs, stop, |_, _, _| {
            assert_eq!(pool.open_jobs.get(), 1);
            stop.cancel();
        })
    });
    assert!(matches!(result, Ok(None)));
    assert_eq!(worker.pool.open_jobs.get(), 0);
    assert!(shared.pending.stop_reading(Duration::ZERO));
}

#[test]
fn cancelling_inside_a_new_directory_discards_the_whole_change() {
    let drive = Drive::new();
    Index::complete(&drive).service.release();
    let shared = Shared::default();
    let pending = shared.pending.clone();
    let reads = AtomicUsize::new(0);
    let config = IndexConfig {
        roots: Some(vec![drive.root.clone()]),
        file: drive.file.clone(),
        updates: IndexUpdates::OnRequest,
        idle_check: Arc::new(move || {
            // The parent is already in the private copy when its new child is read.
            if reads.fetch_add(1, Ordering::Relaxed) == 1 {
                pending.stop_reading(Duration::ZERO);
            }
            true
        }),
        ..Default::default()
    };
    let timing = Timing {
        batch: Duration::ZERO,
        save_cooldown: Duration::ZERO,
        evict_idle: Duration::from_secs(3600),
        rescan: DEFAULT_RESCAN,
    };
    let mut worker = Worker::start(config, &shared, timing, |_| {}).ok().unwrap();
    let volume = drive.root.ancestors().last().unwrap();
    worker.slow_drives = OnceCell::from(SlowDrives(HashSet::from([key(volume)])));
    worker.load_saved_index(&mut Work::default()).ok().unwrap();
    let before = worker.index.clone().unwrap();
    fs::create_dir(drive.root.join("new")).unwrap();
    drive.write(r"new\child.txt");
    worker
        .follow_changes(&mut Work {
            dirty: HashSet::from([key(&drive.root)]),
            ..Default::default()
        })
        .ok()
        .unwrap();
    assert!(shared.pending.begin_reading().is_none());
    assert!(Arc::ptr_eq(&before, worker.index.as_ref().unwrap()));
    assert!(!worker.is_save_pending);
}

#[test]
fn different_indexes_have_different_content_versions() {
    let drives = [Drive::new(), Drive::new()];
    let versions = drives.each_ref().map(|drive| {
        let index = Index::complete(drive);
        index.service.snapshot().unwrap().content_version()
    });
    assert_ne!(versions[0], versions[1]);
}

#[test]
fn a_skipped_refresh_does_not_lose_a_change() {
    let drive = Drive::new();
    let index = Index::just_scanned(&drive, Duration::from_millis(500));
    wait_until("still in memory", || !index.is_in_memory());
    drive.write("new.txt");
    let change = std::slice::from_ref(&drive.root);
    index.service.folders_changed(change);
    index.service.refresh();
    wait_until("the refresh is not taken", || {
        !index.service.shared.pending.state.lock().unwrap().refresh
    });
    assert!(index.has(&drive, "new.txt"));
    assert_eq!(index.scans(), 0);
}

#[test]
fn a_stopped_first_scan_is_made_up_for_by_a_refresh() {
    let drive = Drive::new();
    let index = Index::start(&drive, false);
    wait_until("no scan", || index.held.load(Ordering::Acquire) > 0);
    assert!(index.service.stop_reading(HANG));
    index.wait_for("it still reads", |_| true);
    assert!(!index.service.state().ready);
    assert!(index.service.snapshot().is_none());
    assert!(!drive.file.exists());

    index.go_on();
    index.refresh();
    assert!(index.has(&drive, "deep.txt"));
}

#[test]
fn a_drive_that_is_gone_keeps_its_index() {
    let drive = Drive::new();
    let index = Index::complete(&drive);
    index.refresh_and_hold();
    drive.unplug();
    index.go_on();
    index.wait_for("it still reads", |_| true);
    assert!(index.has(&drive, "deep.txt"), "gone during the scan");
    index.service.release();

    let index = Index::start(&drive, true);
    index.wait_for("the saved index", |state| state.ready);
    index.service.refresh();
    index.service.save();
    index.wait_for("not saved", |state| state.saves == 1);
    assert!(index.has(&drive, "deep.txt"), "gone before the start");
    assert!(drive.saved_index_has("deep.txt"));

    drive.plug_in();
    drive.write("new.txt");
    index.refresh();
    assert!(index.has(&drive, "new.txt"));
}

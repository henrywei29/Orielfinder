use super::*;
use crate::index::service::tests::{finds, wait_until, HANG};
use oriel_core::test_root::TestDir;
use std::fs;

const GONE: u32 = 121;
const DENIED: u32 = 5;
const DELETED: u32 = 3;

type Answer = Result<Option<Vec<Item>>, FsError>;

fn config(dir: &TestDir) -> IndexConfig {
    IndexConfig {
        roots: Some(vec![r"\\localhost\D$\docs".into()]),
        file: dir.path().join("names.bin"),
        updates: IndexUpdates::Network,
        ..Default::default()
    }
}

fn shared() -> Arc<Shared> {
    Arc::new(Shared {
        updates: IndexUpdates::Network,
        ..Default::default()
    })
}

fn worker(shared: &Shared, config: IndexConfig) -> Worker<'_, impl Fn(IndexEvent)> {
    let timing = Timing {
        batch: Duration::ZERO,
        save_cooldown: Duration::ZERO,
        evict_idle: DEFAULT_EVICT_IDLE,
        rescan: DEFAULT_RESCAN,
    };
    Worker::start(config, shared, timing, |_| {}).ok().unwrap()
}

fn item(name: &str, flags: u8) -> Item {
    Item {
        name: name.into(),
        flags,
        extra: 0,
        size: 0,
        ticks: 0,
        id: None,
    }
}

fn file(name: &str) -> Item {
    item(name, 0)
}

fn folder(name: &str) -> Item {
    item(name, DIR)
}

fn failure(code: u32) -> Answer {
    Err(FsError::from_win32(code, true))
}

/// A share that answers with `list`. It answers at all if `list` does so for its root.
fn share(root: &Path, list: impl Fn(&Path) -> Answer + Send + 'static) -> Pool {
    let (tx, jobs) = mpsc::channel::<(Job, CancellationToken)>();
    let (answers, rx) = mpsc::channel();
    let root = root.to_owned();
    thread::spawn(move || {
        for (job, stop) in jobs {
            let listed = list(&job.path);
            if is_share_gone(&listed, &job.path, &root, || list(&root).is_ok()) {
                stop.cancel();
            }
            if answers.send((job, listed.ok().flatten())).is_err() {
                break;
            }
        }
    });
    Pool {
        tx,
        rx,
        threads: 1,
        open_jobs: Cell::new(0),
    }
}

fn refresh() -> Work {
    Work {
        refresh: true,
        ..Default::default()
    }
}

fn changed(folders: impl IntoIterator<Item = PathBuf>) -> Work {
    Work {
        dirty: folders.into_iter().collect(),
        ..Default::default()
    }
}

#[test]
fn a_saved_index_counts_only_for_the_same_share_and_letter() {
    let dir = TestDir::new("imp019-indexes", "share-scope");
    let shared = shared();
    for (root, wrong) in [
        (r"\\localhost\D$\docs", r"\\localhost\C$\docs"),
        (r"Z:\docs", r"Y:\docs"),
    ] {
        let mut config = config(&dir);
        config.roots = Some(vec![root.into()]);
        let worker = worker(&shared, config);
        assert!(worker.matches_scope(&[root.into()], &[]));
        assert!(!worker.matches_scope(&[wrong.into()], &[]));
    }
}

#[test]
fn only_a_share_that_does_not_answer_makes_a_reading_worthless() {
    let root = Path::new(r"\\localhost\D$");
    let child = root.join("child");
    let is_gone = |answer: Answer, is_root, share_answers| {
        let folder = if is_root { root } else { &child };
        is_share_gone(&answer, folder, root, || share_answers)
    };
    for is_root in [true, false] {
        assert!(!is_gone(Ok(Some(vec![])), is_root, false));
        assert!(is_gone(failure(GONE), is_root, true));
        // A share without permission may want a password again.
        assert_eq!(is_gone(failure(DENIED), is_root, true), is_root);
        assert_eq!(is_gone(Ok(None), is_root, true), is_root);
        assert_eq!(is_gone(failure(DELETED), is_root, true), is_root);
        assert!(is_gone(failure(DELETED), is_root, false));
    }
}

#[test]
fn a_reading_that_breaks_off_leaves_the_old_index_and_its_file() {
    let dir = TestDir::new("imp019-indexes", "broken-share");
    let config = config(&dir);
    let root = config.roots.as_ref().unwrap()[0].clone();
    let shared = shared();
    let mut worker = worker(&shared, config.clone());
    worker.pool = share(&root, |_| Ok(Some(vec![file("old")])));
    assert!(matches!(worker.read_share(refresh()), Ok(true)));
    let saved = fs::read(&config.file).unwrap();
    let version = worker.content_version;

    for answers_first in [false, true] {
        worker.pool = share(&root, move |path| {
            if answers_first && !path.ends_with("child") {
                Ok(Some(vec![file("new"), folder("child")]))
            } else {
                failure(GONE)
            }
        });
        for work in [refresh(), changed([key(&root)])] {
            assert!(matches!(worker.read_share(work), Ok(false)));
            assert!(finds(worker.index.as_ref().unwrap(), &root, "old"));
            assert_eq!(worker.content_version, version);
            assert_eq!(fs::read(&config.file).unwrap(), saved);
        }
    }

    worker.pool = share(&root, |_| Ok(Some(vec![file("new")])));
    assert!(matches!(worker.read_share(refresh()), Ok(true)));
    assert!(finds(worker.index.as_ref().unwrap(), &root, "new"));
}

#[test]
fn folders_without_permission_or_just_deleted_do_not_end_the_reading() {
    let dir = TestDir::new("imp019-indexes", "denied-share");
    let shared = shared();
    let mut worker = worker(&shared, config(&dir));
    let root = worker.roots[0].clone();
    worker.pool = share(&root, |path| {
        if path.ends_with("private") {
            failure(DENIED)
        } else if path.ends_with("deleted") {
            failure(DELETED)
        } else {
            Ok(Some(vec![
                folder("private"),
                folder("deleted"),
                file("visible"),
            ]))
        }
    });
    assert!(matches!(worker.read_share(refresh()), Ok(true)));
    let index = worker.index.unwrap();
    let unreadable = (0..index.flags.len())
        .filter(|&row| index.flags[row] & UNREADABLE != 0)
        .map(|row| index.text(row));
    assert_eq!(unreadable.collect::<Vec<_>>(), ["private", "deleted"]);
    assert!(finds(&index, &root, "visible"));
}

#[test]
fn a_denied_root_in_an_own_change_keeps_the_names_until_the_full_retry() {
    let dir = TestDir::new("imp019-indexes", "own-share-change");
    let shared = shared();
    let service = IndexService {
        shared: shared.clone(),
    };
    let mut worker = worker(&shared, config(&dir));
    let root = worker.roots[0].clone();
    worker.pool = share(&root, |_| Ok(Some(vec![file("before")])));
    assert!(matches!(worker.read_share(refresh()), Ok(true)));

    // The queue lowercases the path even when the share name has capital letters.
    worker.pool = share(&root, |_| failure(DENIED));
    service.folders_changed(std::slice::from_ref(&root));
    let mut planned = None;
    let work = worker.wait_for_share(&mut None, &mut planned).ok().unwrap();
    assert!(work.dirty.contains(&key(&root)));
    assert!(matches!(worker.read_share(work), Ok(false)));
    assert!(finds(&service.snapshot().unwrap(), &root, "before"));

    // A successful edit can be shown now but cannot account for other changes while offline.
    let retry = next_refresh(Instant::now(), None, false, false);
    planned = retry;
    worker.pool = share(&root, |_| Ok(Some(vec![file("after")])));
    service.folders_changed(std::slice::from_ref(&root));
    let work = worker.wait_for_share(&mut None, &mut planned).ok().unwrap();
    assert!(!work.refresh);
    assert!(matches!(worker.read_share(work), Ok(false)));
    assert!(finds(&service.snapshot().unwrap(), &root, "after"));
    assert_eq!(planned, retry);
}

#[test]
fn a_missing_root_stops_the_real_pool_even_on_its_last_answer() {
    let dir = TestDir::new("imp019-indexes", "missing-share");
    let shared = shared();
    let mut config = config(&dir);
    config.roots = Some(vec![dir.path().join("missing")]);
    let mut worker = worker(&shared, config);
    // A full traversal retries a missing directory. That extra iteration would hide
    // a pool that delivered its last answer after the reader cancelled the batch.
    let job = Job {
        entry: 0,
        path: worker.roots[0].clone(),
        gated: false,
    };
    let stop = CancellationToken::default();
    let result = worker.pool.scan(VecDeque::from([job]), &stop, |_, _, _| {
        panic!("a cancelled batch delivered a directory");
    });
    assert!(stop.is_cancelled() && result.is_none());
    assert!(matches!(worker.read_share(refresh()), Ok(false)));
    assert!(worker.index.is_none());
    assert!(!worker.config.file.exists());
}

/// A share with thousands of folders would never come to rest if each change read all of them.
#[test]
fn a_change_reads_only_its_own_folder() {
    let dir = TestDir::new("imp019-indexes", "changed-share");
    let shared = shared();
    let mut worker = worker(&shared, config(&dir));
    let root = worker.roots[0].clone();
    let asked: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let log = asked.clone();
    let names = Arc::new(Mutex::new("before"));
    let name = names.clone();
    worker.pool = share(&root, move |path| {
        log.lock().unwrap().push(path.to_owned());
        Ok(Some(if path.ends_with("a") || path.ends_with("b") {
            vec![file(*name.lock().unwrap())]
        } else {
            vec![folder("a"), folder("b")]
        }))
    });
    assert!(matches!(worker.read_share(refresh()), Ok(true)));
    asked.lock().unwrap().clear();
    *names.lock().unwrap() = "after";

    assert!(matches!(
        worker.read_share(changed([key(&root.join("a"))])),
        Ok(true)
    ));
    assert_eq!(asked.lock().unwrap().len(), 1);
    let index = worker.index.as_ref().unwrap();
    assert!(finds(index, &root.join("a"), "after"));
    assert!(finds(index, &root.join("b"), "before"));
}

#[test]
fn a_share_is_read_again_after_a_failure_or_when_nobody_reports_changes() {
    let now = Instant::now();
    let minutes = |count: u64| Some(now + Duration::from_secs(count * 60));
    assert_eq!(next_refresh(now, None, true, true), None);
    assert_eq!(next_refresh(now, None, true, false), minutes(60));
    for is_watched in [true, false] {
        assert_eq!(next_refresh(now, None, false, is_watched), minutes(5));
    }
    // Reading one changed folder does not put off the reading of all.
    assert_eq!(next_refresh(now, minutes(1), true, true), minutes(1));
    assert_eq!(next_refresh(now, minutes(1), true, false), minutes(1));
    assert_eq!(next_refresh(now, minutes(1), false, false), minutes(1));
}

#[test]
fn a_share_that_loses_changes_all_the_time_gets_a_rest() {
    let now = Instant::now();
    let seconds = Duration::from_secs;
    let due = |last| refresh_after_missed_changes(now, last, DEFAULT_RESCAN) - now;
    assert_eq!(due(None), seconds(10));
    assert_eq!(due(Some((now, seconds(1)))), seconds(300));
    assert_eq!(due(Some((now, seconds(60)))), seconds(600));
    let long_ago = now.checked_sub(seconds(1000)).unwrap();
    assert_eq!(due(Some((long_ago, seconds(60)))), seconds(10));
}

#[test]
fn a_watcher_that_ends_is_replaced_and_one_that_lost_changes_stays() {
    let dir = TestDir::new("imp019-indexes", "watch-loss");
    let shared = shared();
    let mut worker = worker(&shared, config(&dir));
    // An ordinary folder gives a real watcher as well.
    let folder = dir.path().join("watched");
    fs::create_dir(&folder).unwrap();
    worker.roots = vec![folder];
    let mut watcher = worker.watch_share();
    assert!(watcher.is_some());
    worker.last_scan = Some((Instant::now(), Duration::ZERO));
    let soon = worker.last_scan.unwrap().0 + DEFAULT_RESCAN.cooldown;

    let mut planned = None;
    shared.pending.overflow();
    let work = worker.wait_for_share(&mut watcher, &mut planned);
    assert!(!work.ok().unwrap().refresh);
    assert!(watcher.is_some());
    assert!(planned.take().unwrap() >= soon);

    let number = shared.pending.state.lock().unwrap().watch_number;
    planned = Some(soon + HANG);
    shared.pending.end_watch(number);
    let work = worker.wait_for_share(&mut watcher, &mut planned);
    assert!(!work.ok().unwrap().refresh);
    assert!(watcher.is_none());
    assert_eq!(planned, Some(soon));

    planned = Some(Instant::now());
    let work = worker.wait_for_share(&mut watcher, &mut planned);
    assert!(work.ok().unwrap().refresh);
}

#[test]
fn a_late_failure_cannot_end_the_replacement_watch() {
    let pending = Pending::default();
    let old = pending.begin_watch();
    let current = pending.begin_watch();
    pending.end_watch(old);
    assert_eq!(pending.take_missed_changes(), (false, false));
    pending.end_watch(current);
    assert_eq!(pending.take_missed_changes(), (true, false));
}

#[test]
fn an_overflow_while_a_share_is_scanned_keeps_the_previous_snapshot() {
    let shared = shared();
    *shared.snapshot.write().unwrap() = Some(Arc::default());
    shared.pending.overflow();
    assert!(shared.begin_scan(true, None, DEFAULT_RESCAN));
    assert!(shared.snapshot.read().unwrap().is_some());
}

#[test]
fn a_stream_of_changes_cannot_postpone_a_due_refresh() {
    let dir = TestDir::new("imp019-indexes", "busy-share");
    let shared = shared();
    let worker = worker(&shared, config(&dir));
    let mut planned = Some(Instant::now());
    shared.pending.dirty([key(&worker.roots[0])]);
    let work = worker.wait_for_share(&mut None, &mut planned).ok().unwrap();
    assert!(!work.dirty.is_empty());
    assert!(work.refresh);
}

#[test]
fn a_failed_read_keeps_its_retry_even_if_the_watcher_also_failed() {
    let dir = TestDir::new("imp019-indexes", "failed-together");
    let shared = shared();
    let mut worker = worker(&shared, config(&dir));
    worker.pool = share(&worker.roots[0], |_| failure(GONE));
    assert!(matches!(worker.read_share(refresh()), Ok(false)));
    let retry = next_refresh(Instant::now(), None, false, false);
    let mut planned = retry;
    let number = shared.pending.begin_watch();
    shared.pending.end_watch(number);
    shared.pending.overflow();
    let work = worker.wait_for_share(&mut None, &mut planned).ok().unwrap();
    assert!(!work.refresh);
    assert_eq!(planned, retry);

    shared.pending.rebuild();
    let work = worker.wait_for_share(&mut None, &mut planned).ok().unwrap();
    assert!(work.rebuild && work.refresh);
}

#[test]
fn each_share_has_its_own_two_readers_and_keeps_the_other_share_free() {
    let dir = TestDir::new("imp019-indexes", "share-pools");
    let first = shared();
    let second = shared();
    let mut one = worker(&first, config(&dir));
    let mut other = config(&dir);
    other.file = dir.path().join("other.bin");
    let folder = dir.path().join("available");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("other"), []).unwrap();
    other.roots = Some(vec![folder.clone()]);
    let mut two = worker(&second, other);
    assert_eq!(one.pool.threads, 2);
    assert_eq!(two.pool.threads, 2);
    let (resume, wait) = mpsc::channel();
    let (entered, ready) = mpsc::channel();
    one.pool = share(&one.roots[0], move |_| {
        entered.send(()).unwrap();
        wait.recv_timeout(HANG).unwrap();
        Ok(Some(vec![]))
    });
    thread::scope(|scope| {
        scope.spawn(move || assert!(matches!(one.read_share(refresh()), Ok(true))));
        ready.recv_timeout(HANG).unwrap();
        assert!(matches!(two.read_share(refresh()), Ok(true)));
        assert!(finds(two.index.as_ref().unwrap(), &folder, "other"));
        resume.send(()).unwrap();
    });
}

#[test]
fn a_search_waits_once_for_its_own_change_on_a_blocked_share() {
    let service = IndexService { shared: shared() };
    *service.shared.snapshot.write().unwrap() = Some(Arc::default());
    let start = Instant::now();
    service.folders_changed(&[r"\\localhost\D$\docs".into()]);
    assert!(service.snapshot().is_some());
    assert!(start.elapsed() >= Duration::from_secs(2));
    let again = Instant::now();
    assert!(service.snapshot().is_some());
    assert!(again.elapsed() < OWN_CHANGES_LIMIT);
}

#[test]
fn cancelling_a_search_while_waiting_for_a_share_discards_the_answer() {
    let service = IndexService { shared: shared() };
    *service.shared.snapshot.write().unwrap() = Some(Arc::default());
    service.folders_changed(&[r"\\localhost\D$\docs".into()]);
    let cancel = CancellationToken::default();
    let stop = cancel.clone();
    let canceller = thread::spawn(move || stop.cancel());
    assert!(service.snapshot_until(&cancel).is_none());
    canceller.join().unwrap();
}

#[test]
fn a_watcher_that_never_worked_misses_no_changes() {
    let dir = TestDir::new("imp019-indexes", "no-watch");
    let shared = shared();
    let mut worker = worker(&shared, config(&dir));
    worker.roots = vec![dir.path().join("missing")];
    assert!(worker.watch_share().is_none());
    assert_eq!(shared.pending.take_missed_changes(), (false, false));
}

#[test]
fn the_index_of_a_mapped_drive_serves_folders_but_not_windows_search() {
    let dir = TestDir::new("imp019-indexes", "mapped-content");
    let shared = shared();
    let service = IndexService {
        shared: shared.clone(),
    };
    let mut config = config(&dir);
    let root = Path::new(r"Z:\docs");
    config.roots = Some(vec![root.into()]);
    let mut worker = worker(&shared, config);
    worker.pool = share(root, |_| Ok(Some(vec![file("mapped")])));
    assert!(matches!(worker.read_share(refresh()), Ok(true)));
    let snapshot = service
        .snapshot_for(root, &CancellationToken::default())
        .unwrap();
    assert!(finds(&snapshot, root, "mapped"));
    assert!(snapshot.is_network());
    assert!(snapshot.indexed_drives().is_empty());
}

#[test]
fn a_share_inside_an_excluded_folder_is_not_indexed() {
    let dir = TestDir::new("imp019-indexes", "excluded-share");
    let mut config = config(&dir);
    assert_eq!(roots(&config), config.roots);
    config.excluded = vec![key(Path::new(r"\\localhost\D$"))];
    assert_eq!(roots(&config), None);
}

/// The server does not answer: neither the names from the last time nor the index of a local
/// drive nor the end of the program may wait for it.
#[test]
fn nobody_waits_for_a_share_that_does_not_answer() {
    let dir = TestDir::new("imp019-indexes", "blocked-share");
    let local = dir.path().join("local");
    fs::create_dir(&local).unwrap();
    fs::write(local.join("nearby"), []).unwrap();
    let local_service = IndexService::start(
        IndexConfig {
            file: dir.path().join("local.bin"),
            roots: Some(vec![local.clone()]),
            ..Default::default()
        },
        |_| {},
    )
    .unwrap();
    wait_until("the local index", || local_service.snapshot().is_some());

    let root = dir.path().join("remote");
    fs::create_dir(&root).unwrap();
    let mut config = config(&dir);
    config.roots = Some(vec![root.clone()]);
    {
        let first = shared();
        let mut first = worker(&first, config.clone());
        first.pool = share(&root, |_| Ok(Some(vec![file("old")])));
        assert!(matches!(first.read_share(refresh()), Ok(true)));
    }

    let shared = shared();
    let service = IndexService {
        shared: shared.clone(),
    };
    let (entered, has_entered) = mpsc::channel();
    let (resume, blocked) = mpsc::channel::<()>();
    let share_root = root.clone();
    let index = thread::spawn(move || {
        let mut worker = worker(&shared, config);
        worker.pool = share(&share_root, move |_| {
            let _ = entered.send(());
            let _ = blocked.recv_timeout(HANG);
            Ok(Some(vec![]))
        });
        let _ = worker.follow_share();
    });
    has_entered.recv_timeout(HANG).unwrap();
    let search = Instant::now();
    assert!(finds(&local_service.snapshot().unwrap(), &local, "nearby"));
    assert!(finds(&service.snapshot().unwrap(), &root, "old"));
    let searched = search.elapsed();
    let exit = Instant::now();
    service.release();
    local_service.release();
    eprintln!(
        "Search with a blocked share: {searched:?}, release: {:?}",
        exit.elapsed()
    );
    assert!(!index.is_finished());
    resume.send(()).unwrap();
    index.join().unwrap();
}

#[test]
fn a_share_of_this_computer_is_indexed_and_followed() {
    let dir = TestDir::new("imp019-indexes", "local-smb");
    let folder = dir.path().join("docs");
    fs::create_dir_all(folder.join("nested")).unwrap();
    fs::write(folder.join("nested/first"), []).unwrap();
    let below_drive: PathBuf = folder.components().skip(2).collect();
    let unc = Path::new(r"\\localhost\D$\").join(below_drive);
    if let Err(error) = fs::read_dir(&unc) {
        eprintln!("SKIPPED: the share of this computer does not open: {error}");
        return;
    }
    let service = IndexService::start(
        IndexConfig {
            roots: Some(vec![unc.clone()]),
            ..config(&dir)
        },
        |_| {},
    )
    .unwrap();
    let has = |name: &str| service.snapshot().is_some_and(|s| finds(&s, &unc, name));
    wait_until("the first reading", || has("first"));
    fs::write(folder.join("nested/second"), []).unwrap();
    wait_until("a new file", || has("second"));
    fs::remove_file(folder.join("nested/first")).unwrap();
    wait_until("a deleted file", || !has("first"));
    fs::rename(folder.join("nested"), folder.join("renamed")).unwrap();
    wait_until("a renamed folder", || {
        let index = service.snapshot().unwrap();
        finds(&index, &unc.join("renamed"), "second") && !finds(&index, &unc, "nested")
    });
    fs::remove_dir_all(folder.join("renamed")).unwrap();
    wait_until("a deleted folder", || !has("renamed"));
    assert!(service.state().last_scan.is_some());
    service.release();
    wait_until("the end of the threads", || {
        Arc::strong_count(&service.shared) == 1
    });
}

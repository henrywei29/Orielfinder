use super::*;
use std::os::windows::fs::OpenOptionsExt;

fn lock_file(path: &Path) -> fs::File {
    fs::File::options()
        .read(true)
        .share_mode(0)
        .open(path)
        .unwrap()
}

fn until(mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !check() {
        assert!(Instant::now() < deadline, "timed out");
        thread::sleep(Duration::from_millis(15));
    }
}

fn run(mut engine: Engine) -> Service {
    let shared = engine.shared.clone();
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || engine.run(rx, Rules::default()));
    Service {
        tx,
        shared,
        worker: Some(worker),
    }
}

#[test]
fn busy_rename_and_disposition_retry_without_restart() {
    for cross in [false, true] {
        let f = Fixture::new();
        let mut e = f.engine(cross);
        e.accept(f.download(vec![f.first.clone()])).unwrap();
        if cross {
            e.step().unwrap();
        }
        let held = lock_file(&f.file());
        e.drain();
        assert!(e.book.tasks[0].ended.is_none());
        assert_ne!(e.book.tasks[0].places[0].phase, Phase::Failed);
        assert!(f.file().exists());
        let s = run(e);
        drop(held);
        until(|| !f.file().exists());
        s.shutdown().unwrap();
    }
}

#[test]
fn unreadable_original_is_not_proof_of_deletion() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.step().unwrap();
    e.book.tasks[0].deleting = true;
    let _held = lock_file(&f.file());
    e.resolve_deletion(0);
    assert!(!e.book.tasks[0].moved);
    assert!(e.book.tasks[0].deleting);
}

fn interrupted_delete(f: &Fixture, removed: bool) {
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.step().unwrap();
    if removed {
        e.remove_original(0).unwrap();
        assert!(!f.file().exists());
    } else {
        e.book.tasks[0].deleting = true;
        e.persist().unwrap();
    }
}

fn check_retained(f: &Fixture) {
    let mut e = f.engine(true);
    e.drain();
    let task = &e.book.tasks[0];
    assert!(!task.deleting && !task.moved && task.ended.is_some());
    assert_eq!(task.retained, Some(Issue::SourceChanged));
    assert!(f.file().exists());
}

#[test]
fn interrupted_delete_changed_original_is_retained() {
    let f = Fixture::new();
    interrupted_delete(&f, false);
    fs::write(f.file(), b"new size and contents").unwrap();
    check_retained(&f);
}

#[test]
fn interrupted_delete_new_timestamp_is_retained() {
    let f = Fixture::new();
    interrupted_delete(&f, false);
    let file = fs::File::options().write(true).open(f.file()).unwrap();
    file.set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    drop(file);
    check_retained(&f);
}

#[test]
fn interrupted_delete_hidden_original_is_retained() {
    use windows::{
        core::HSTRING,
        Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN},
    };
    let f = Fixture::new();
    interrupted_delete(&f, false);
    // SAFETY: the terminated fixture path lives through the call.
    unsafe { SetFileAttributesW(&HSTRING::from(f.file().as_os_str()), FILE_ATTRIBUTE_HIDDEN) }
        .unwrap();
    check_retained(&f);
}

fn check_missing_original(f: &Fixture) {
    let mut e = f.engine(true);
    e.drain();
    let task = &e.book.tasks[0];
    assert!(task.moved && !task.deleting && task.ended.is_some());
    e.undo();
    assert_eq!(
        e.book.tasks[0].back.as_ref().unwrap().issue,
        Some(Issue::SourceChanged)
    );
    assert!(!f.file().exists());
}

#[test]
fn interrupted_delete_changed_primary_allows_undo_check() {
    let f = Fixture::new();
    interrupted_delete(&f, true);
    fs::write(f.first.join("sample.bin"), b"edited").unwrap();
    check_missing_original(&f);
}

#[test]
fn interrupted_delete_missing_primary_allows_undo_check() {
    let f = Fixture::new();
    interrupted_delete(&f, true);
    fs::rename(f.first.join("sample.bin"), f.first.join("aside")).unwrap();
    check_missing_original(&f);
}

#[test]
fn interrupted_delete_missing_primary_folder_allows_undo_check() {
    let f = Fixture::new();
    interrupted_delete(&f, true);
    fs::rename(&f.first, &f.other).unwrap();
    check_missing_original(&f);
    assert!(f.other.join("sample.bin").is_file());
}

#[test]
fn interrupted_delete_missing_source_folder_on_present_volume() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.step().unwrap();
    e.remove_original(0).unwrap();
    fs::rename(&f.root, &f.other).unwrap();
    e.book.tasks[0].moved = false;
    e.book.tasks[0].deleting = true;
    e.refresh(&Rules::default()).unwrap();
    assert!(e.book.tasks[0].moved && !e.book.tasks[0].deleting);
    assert!(f.first.join("sample.bin").is_file());
}

fn mounts(f: &Fixture, connected: bool) -> Drives {
    let mut roots: volume::Roots = [(f.root.clone(), Some(1))].into();
    if connected {
        roots.insert(f.first.clone(), Some(2));
    }
    Drives(roots, u64::MAX)
}

#[test]
fn unresolved_deletion_waits_for_primary_before_undo() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.volumes = Box::new(mounts(&f, true));
    e.refresh(&Rules::default()).unwrap();
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.step().unwrap();
    e.remove_original(0).unwrap();
    drop(e);
    let mut e = f.engine(true);
    e.volumes = Box::new(mounts(&f, false));
    e.refresh(&Rules::default()).unwrap();
    e.drain();
    assert!(e.book.tasks[0].deleting);
    assert!(e.book.tasks[0].ended.is_none());
    e.volumes = Box::new(mounts(&f, true));
    e.refresh(&Rules::default()).unwrap();
    e.drain();
    assert!(e.book.tasks[0].moved);
    e.undo();
    assert_eq!(fs::read(f.file()).unwrap(), b"complete");
}

#[test]
fn offline_recycle_never_claims_success_or_changed_copy() {
    for resuming in [true, false] {
        let f = Fixture::new();
        let mut e = f.engine(true);
        e.volumes = Box::new(mounts(&f, true));
        e.refresh(&Rules::default()).unwrap();
        let item = f.download(vec![f.root.clone(), f.first.clone()]);
        let id = item.id;
        e.accept(item).unwrap();
        e.drain();
        e.apply(id, None, Action::Undo).unwrap();
        e.step().unwrap();
        if resuming {
            e.book.tasks[0].places[1].phase = Phase::Recycling;
        }
        e.persist().unwrap();
        fs::rename(&f.first, &f.other).unwrap();
        e.volumes = Box::new(mounts(&f, false));
        e.refresh(&Rules::default()).unwrap();
        e.drain();
        let copy = &e.book.tasks[0].places[1];
        assert_eq!(copy.issue, Some(Issue::Disconnected));
        assert_ne!(copy.phase, Phase::Recycled);
        assert!(f.other.join("sample.bin").is_file());
    }
}

#[test]
fn paused_copy_keeps_the_same_temp_and_wakes_on_resume() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    let item = f.download(vec![f.first.clone(), f.other.clone()]);
    let id = item.id;
    e.accept(item).unwrap();
    let (tx, rx) = mpsc::channel();
    let (go, wait) = mpsc::channel();
    e.test.during_copy = Some(Box::new(move |control| {
        if tx.send(()).is_ok() {
            let _ = wait.recv_timeout(Duration::from_secs(5));
            control.checkpoint();
        }
    }));
    let s = run(e);
    rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let partial = Book::load(&f.paths).unwrap().tasks[0].places[0]
        .owned
        .unwrap();
    s.control(id, None, Action::Pause).unwrap();
    go.send(()).unwrap();
    until(|| s.snapshot().0[0].targets[0].phase == Phase::Paused);
    assert!(!f.other.exists());
    assert_eq!(fs::read_dir(&f.first).unwrap().count(), 1);
    drop(rx);
    s.control(id, None, Action::Resume).unwrap();
    until(|| s.snapshot().0[0].finished);
    assert_eq!(
        files::OpenFile::open(&f.first.join("sample.bin"))
            .unwrap()
            .id,
        partial
    );
    s.shutdown().unwrap();
}

#[test]
fn undo_does_not_drop_pending_deletion_probe() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    let item = f.download(vec![f.first.clone()]);
    let id = item.id;
    e.accept(item).unwrap();
    e.step().unwrap();
    e.book.tasks[0].deleting = true;
    let held = lock_file(&f.file());
    e.resolve_deletion(0);
    e.apply(id, None, Action::Undo).unwrap();
    e.drain();
    assert!(e.book.tasks[0].retry_delete.is_some());
    assert!(f.first.join("sample.bin").exists());
    drop(held);
    let s = run(e);
    until(|| s.snapshot().0[0].finished);
    s.shutdown().unwrap();
    assert!(f.file().exists() && f.first.join("sample.recycled").exists());
}

#[test]
fn locked_source_does_not_lose_its_original_destination() {
    let f = Fixture::new();
    let mut e = f.engine(false);
    let item = f.download(vec![f.first.clone(), f.root.clone()]);
    let id = item.id;
    let held = lock_file(&f.file());
    e.accept(item).unwrap();
    drop(held);
    e.drain();
    assert_eq!(files::OpenFile::open(&f.file()).unwrap().id, id);
    assert_eq!(fs::read(f.first.join("sample.bin")).unwrap(), b"complete");
}

#[test]
fn final_name_requires_saved_intent() {
    let f = Fixture::new();
    let mut e = f.engine(false);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    let held = lock_file(&f.paths.download_tasks());
    e.step().unwrap();
    assert!(f.file().is_file() && !f.first.join("sample.bin").exists());
    assert_eq!(e.book.tasks[0].places[0].phase, Phase::Waiting);
    assert!(e.book.tasks[0].places[0].output.is_none());
    drop(held);
}

#[test]
fn manual_selection_rechecks_and_batches_rejections() {
    let f = Fixture::new();
    let mut e = f.engine(false);
    let item = f.download(vec![f.first.clone()]);
    let mut stale = item.clone();
    stale.modified += 1;
    let mut missing = item.clone();
    missing.path = f.root.join("missing.bin");
    let paths = vec![stale.path.clone(), missing.path.clone()];
    e.command(
        Command::Organize(vec![stale, missing]),
        &mut Rules::default(),
    )
    .unwrap();
    e.drain();
    assert!(e.book.tasks.is_empty() && f.file().exists());
    assert!(
        matches!(e.shared.view.lock().unwrap().events.as_slice(), [Event::NotOrganized(rejected)] if *rejected == paths)
    );
}

#[test]
fn manual_organize_marks_and_only_replaces_fully_undone_history() {
    for cross in [false, true] {
        let f = Fixture::new();
        let e = f.engine(cross);
        let item = f.download(vec![f.root.clone(), f.first.clone()]);
        let id = item.id;
        let s = run(e);
        s.organize(vec![item.clone(), item.clone()]).unwrap();
        until(|| s.snapshot().0.first().is_some_and(|t| t.finished));
        assert_eq!(s.snapshot().0.len(), 1);
        let state =
            crate::state::State::open(f.paths.clone(), files::directory_id(&f.root).unwrap())
                .unwrap();
        assert!(state.handled(id, u64::MAX));
        s.control(id, None, Action::Undo).unwrap();
        until(|| {
            s.snapshot()
                .0
                .iter()
                .any(|t| t.finished && t.restore.is_some())
        });
        assert!(!f.first.join("sample.bin").exists());
        s.organize(vec![item]).unwrap();
        until(|| {
            s.snapshot()
                .0
                .iter()
                .any(|t| t.finished && t.restore.is_none())
        });
        assert_eq!(s.snapshot().0.len(), 1);
        assert!(f.first.join("sample.bin").exists());
        s.shutdown().unwrap();
    }
}

#[test]
fn resolve_folder_distinguishes_invalid_selections() {
    use crate::{resolve_folder, FolderError};
    let f = Fixture::new();
    assert_eq!(resolve_folder(&f.root).unwrap(), f.root);
    assert_eq!(
        resolve_folder(Path::new(r"\\server.test\share")),
        Err(FolderError::Network)
    );
    assert_eq!(resolve_folder(&f.other), Err(FolderError::Missing));
    fs::write(f.file(), b"sample").unwrap();
    assert_eq!(resolve_folder(&f.file()), Err(FolderError::NotDirectory));
    assert_eq!(
        resolve_folder(Path::new("relative")),
        Err(FolderError::Inaccessible)
    );
}

#[test]
fn status_tracks_watcher_and_storage_without_a_round_trip() {
    let f = Fixture::new();
    let (tx, rx) = mpsc::channel();
    let s = Service::start_on(
        f.root.clone(),
        f.paths.clone(),
        Rules::default(),
        7,
        f.bin.clone(),
        Arc::new(Shared::new(move || {
            let _ = tx.send(());
        })),
        Box::new(f.drives()),
    )
    .unwrap();
    until(|| s.status().watching && f.paths.download_tasks().exists());
    assert!(s.status().folder_available && s.status().storage_ok);
    s.snapshot();
    while rx.try_recv().is_ok() {}
    s.pause_monitor(true).unwrap();
    rx.recv_timeout(Duration::from_secs(4)).unwrap();
    assert!(!s.status().watching && s.status().folder_available);
    s.pause_monitor(false).unwrap();
    until(|| s.status().watching);
    let held = lock_file(&f.paths.download_tasks());
    s.set_history_days(6).unwrap();
    until(|| !s.status().storage_ok);
    drop(held);
    until(|| s.status().storage_ok);
    s.shutdown().unwrap();
}

#[test]
fn attention_once_when_settled_and_again_after_retry() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.volumes = Box::new(Drives(f.drives().0, 0));
    let item = f.download(vec![f.first.clone(), f.other.clone()]);
    let id = item.id;
    e.accept(item).unwrap();
    e.apply(id, Some(1), Action::Pause).unwrap();
    e.drain();
    assert!(e.shared.view.lock().unwrap().events.is_empty());
    e.apply(id, Some(1), Action::Cancel).unwrap();
    e.drain();
    e.refresh(&Rules::default()).unwrap();
    assert!(matches!(
        e.shared.view.lock().unwrap().events.as_slice(),
        [Event::NeedsAttention(_)]
    ));
    drop(e);
    let mut e = f.engine(true);
    assert!(e.shared.view.lock().unwrap().events.is_empty());
    e.volumes = Box::new(Drives(f.drives().0, 0));
    e.apply(id, None, Action::Retry).unwrap();
    e.drain();
    assert!(matches!(
        e.shared.view.lock().unwrap().events.as_slice(),
        [Event::NeedsAttention(_)]
    ));
}

#[test]
fn restore_monitor_save_error_backs_off_then_retries() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.drain();
    let held = lock_file(&f.paths.download_state());
    e.undo();
    let back = e.book.tasks[0].back.as_ref().unwrap();
    assert_eq!(back.phase, Phase::Waiting);
    assert!(back.retry.unwrap().due > Instant::now());
    assert!(!e.step().unwrap());
    assert!(!f.file().exists() && f.first.join("sample.bin").exists());
    drop(held);
    let s = run(e);
    until(|| s.snapshot().0[0].finished);
    s.shutdown().unwrap();
    assert_eq!(fs::read(f.file()).unwrap(), b"complete");
}

#[test]
fn create_temp_denied_fails_without_busy_wait() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.test.create_error = Some(5);
    e.drain();
    let place = &e.book.tasks[0].places[0];
    assert_eq!(place.phase, Phase::Failed);
    assert_eq!(place.issue, Some(Issue::Folder));
    assert!(place.retry.is_none() && f.file().exists());
}

#[test]
fn offline_resets_expired_busy_deadline() {
    let mut p = Place::new(PathBuf::new());
    p.fail(Issue::Busy);
    p.retry.as_mut().unwrap().started -= Duration::from_secs(1801);
    p.fail(Issue::Disconnected);
    assert_eq!(p.phase, Phase::Offline);
    assert!(p.retry.is_none());
    p.phase = Phase::Waiting;
    p.fail(Issue::Busy);
    assert_eq!(p.phase, Phase::Waiting);
    assert!(p.retry.unwrap().due > Instant::now());
}

#[test]
fn restore_failure_needs_attention() {
    let f = Fixture::new();
    let mut e = f.engine(false);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.drain();
    e.shared.view.lock().unwrap().events.clear();
    fs::write(f.first.join("sample.bin"), b"changed").unwrap();
    e.undo();
    assert!(matches!(
        e.shared.view.lock().unwrap().events.as_slice(),
        [Event::NeedsAttention(_)]
    ));
}

#[test]
fn two_readers_observe_one_copy_and_closing_one_does_not_interrupt_it() {
    let f = Fixture::new();
    let mut engine = f.engine(true);
    let item = f.download(vec![f.first.clone()]);
    let id = item.id;
    engine.accept(item.clone()).unwrap();
    engine.accept(item).unwrap();
    let (entered, wait) = mpsc::channel();
    let (go, resume) = mpsc::channel();
    engine.test.during_copy = Some(Box::new(move |_| {
        entered.send(()).unwrap();
        resume.recv_timeout(Duration::from_secs(4)).unwrap();
    }));
    let service = Arc::new(run(engine));
    wait.recv_timeout(Duration::from_secs(4)).unwrap();
    let reader = service.clone();
    let (a, _) = reader.snapshot();
    let (b, _) = service.snapshot();
    assert_eq!((a.len(), b.len()), (1, 1));
    assert_eq!((a[0].id, b[0].id), (id, id));
    assert_eq!(a[0].targets[0].phase, Phase::Copying);
    assert_eq!(b[0].targets[0].phase, Phase::Copying);
    drop(reader);
    go.send(()).unwrap();
    until(|| service.snapshot().0[0].finished);
    assert_eq!(fs::read_dir(&f.first).unwrap().count(), 1);
    assert!(wait.try_recv().is_err());
    drop(service);
}

#[test]
fn eject_releases_only_the_affected_copy_and_reconnect_resumes() {
    for paused in [false, true] {
        let f = Fixture::new();
        let mut engine = f.engine(true);
        let item = f.download(vec![f.first.clone()]);
        let id = item.id;
        engine.accept(item).unwrap();
        let (tx, rx) = mpsc::channel();
        engine.test.during_copy = Some(Box::new(move |control| {
            if tx.send(()).is_ok() {
                let until = Instant::now() + Duration::from_secs(4);
                while !control.cancelled() && Instant::now() < until {
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }));
        let service = run(engine);
        rx.recv_timeout(Duration::from_secs(4)).unwrap();
        drop(rx);
        if paused {
            service.control(id, Some(0), Action::Pause).unwrap();
        }
        service.prepare_eject(&f.other);
        assert!(!service
            .shared
            .active
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .control
            .cancelled());
        service.prepare_eject(&f.first);
        until(|| service.snapshot().0[0].targets[0].phase == Phase::Offline);
        assert!(service.shared.active.lock().unwrap().is_none());
        assert!(f.file().exists());
        assert_eq!(fs::read_dir(&f.first).unwrap().count(), 0);
        service.volumes_changed().unwrap();
        until(|| service.snapshot().0[0].finished);
        service.shutdown().unwrap();
    }
}

#[test]
fn volume_change_interrupts_only_a_paused_copy() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    let item = f.download(vec![f.first.clone()]);
    let id = item.id;
    e.accept(item).unwrap();
    let (tx, rx) = mpsc::channel();
    let (go, wait) = mpsc::channel();
    e.test.during_copy = Some(Box::new(move |control| {
        if tx.send(()).is_ok() {
            let _ = wait.recv_timeout(Duration::from_secs(4));
            control.checkpoint();
        }
    }));
    let s = run(e);
    rx.recv_timeout(Duration::from_secs(4)).unwrap();
    drop(rx);
    s.volumes_changed().unwrap();
    s.control(id, Some(0), Action::Pause).unwrap();
    assert_eq!(s.snapshot().0[0].targets[0].phase, Phase::Paused);
    go.send(()).unwrap();
    s.volumes_changed().unwrap();
    until(|| {
        s.shared.active.lock().unwrap().is_none()
            && s.snapshot().0[0].targets[0].phase == Phase::Paused
    });
    assert!(f.file().exists() && fs::read_dir(&f.first).unwrap().count() == 0);
    s.control(id, None, Action::Resume).unwrap();
    until(|| s.snapshot().0[0].finished);
    s.shutdown().unwrap();
}

#[test]
fn busy_cleanup_keeps_deadline_across_refresh() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.test.stop_copy = true;
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| e.drain())).is_err());
    drop(e);
    let book = Book::load(&f.paths).unwrap();
    let temp = book.tasks[0].places[0].temp.clone().unwrap();
    let held = lock_file(&temp);
    let mut e = f.engine(true);
    let retry = e.book.tasks[0].places[0].retry.unwrap();
    e.refresh(&Rules::default()).unwrap();
    assert_eq!(e.book.tasks[0].places[0].retry.unwrap().due, retry.due);
    drop(held);
    let s = run(e);
    until(|| s.snapshot().0[0].finished);
    assert!(!temp.exists());
    s.shutdown().unwrap();
}

#[test]
fn storage_failure_stops_before_move_and_recovers_once() {
    let f = Fixture::new();
    let mut e = f.engine(false);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    let held = lock_file(&f.paths.download_tasks());
    let s = run(e);
    until(|| {
        s.snapshot()
            .1
            .iter()
            .any(|v| matches!(v, Event::StorageError))
    });
    assert!(f.file().is_file() && !f.first.exists());
    thread::sleep(Duration::from_millis(1100));
    assert!(s.snapshot().1.is_empty());
    drop(held);
    until(|| f.first.join("sample.bin").is_file());
    s.shutdown().unwrap();
}

#[test]
fn preview_uses_resolved_download_folder() {
    let f = Fixture::new();
    let item = f.download(vec![f.first.clone()]);
    let mut rules = Rules::default();
    rules.add(item.rule.clone()).unwrap();
    let alias = f.root.join("..").join("in");
    assert_eq!(crate::preview(&alias, &rules).unwrap(), vec![item]);
}

#[test]
fn junction_watch_is_resolved_but_changed_rule_is_rejected() {
    let f = Fixture::new();
    let made = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&f.other)
        .arg(&f.root)
        .output()
        .unwrap();
    assert!(made.status.success(), "fixture junction denied");
    assert!(!crate::browser::local_folder(&f.other));
    let through_link = f.other.join("sample.bin");
    let now = crate::browser::now_ms();
    let report = serde_json::json!({"browser":"edge","host":"portal.test","path":through_link,"size":8,"start":now-3000,"end":now});
    let item = f.download(vec![f.first.clone()]);
    assert!(crate::browser::Report::parse(&report)
        .unwrap()
        .submit(&f.paths, f._dir.path(), &item.rule)
        .is_err());
    let mut rules = Rules::default();
    rules.add(item.rule.clone()).unwrap();
    assert_eq!(crate::preview(&f.other, &rules).unwrap(), vec![item]);
    let monitor = Monitor::start(f.other.clone(), f.paths.clone(), Rules::default()).unwrap();
    until(|| monitor.status().unwrap().ready);
    assert!(volume::directory(&f.other, true).is_err());
    monitor.shutdown().unwrap();
}

#[test]
fn locked_journal_blocks_disposition_and_recycle() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.step().unwrap();
    let held = lock_file(&f.paths.download_tasks());
    e.step().unwrap();
    assert!(!e.book.tasks[0].deleting && f.file().exists());
    e.undo();
    assert!(f.first.join("sample.bin").exists());
    drop(held);
    let s = run(e);
    until(|| s.snapshot().0[0].finished);
    assert!(f.file().exists() && f.first.join("sample.recycled").exists());
    s.shutdown().unwrap();
}

#[test]
fn history_pressure_waits_for_finished_space() {
    let f = Fixture::new();
    let mut e = f.engine(false);
    let item = f.download(vec![f.first.clone()]);
    e.book.bindings.insert(
        f.other.clone(),
        (1, PathBuf::from("x".repeat(7 * 1024 * 1024))),
    );
    e.accept(item).unwrap();
    assert!(e.book.tasks.is_empty());
    e.drain();
    assert!(f.file().exists());
    assert!(matches!(
        e.shared.view.lock().unwrap().events.as_slice(),
        [Event::HistoryFull]
    ));
    e.book.bindings.remove(&f.other);
    e.command(Command::History(7), &mut Rules::default())
        .unwrap();
    e.drain();
    assert!(f.first.join("sample.bin").exists());
}

#[test]
fn steady_transfer_never_rescans_all_drives() {
    use std::sync::atomic::AtomicUsize;
    struct Counted(Drives, Arc<AtomicUsize>);
    impl volume::Volumes for Counted {
        fn serial(&self, root: &Path) -> Option<u32> {
            self.0.serial(root)
        }
        fn roots(&self) -> volume::Roots {
            self.1.fetch_add(1, Ordering::Relaxed);
            self.0 .0.clone()
        }
        fn available(&self, _: &Path) -> Result<u64, Issue> {
            Ok(u64::MAX)
        }
    }
    let f = Fixture::new();
    let mut e = f.engine(true);
    let calls = Arc::new(AtomicUsize::new(0));
    e.volumes = Box::new(Counted(f.drives(), calls.clone()));
    e.accept(f.download(vec![f.first.clone(), f.other.clone()]))
        .unwrap();
    e.drain();
    assert!(e.book.tasks[0].ended.is_some());
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    e.command(Command::Volumes, &mut Rules::default()).unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

#[test]
fn busy_delete_expires_then_manual_retry_verifies_again() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.step().unwrap();
    let held = lock_file(&f.file());
    e.drain();
    assert!(e.book.tasks[0].ended.is_none());
    assert!(e.book.tasks[0].retained.is_none());
    let retry = e.book.tasks[0].retry_delete.as_mut().unwrap();
    retry.started -= Duration::from_secs(1801);
    retry.due = Instant::now();
    e.drain();
    let snapshot = e.book.tasks[0].snapshot();
    assert_eq!(snapshot.retained, Some(Issue::Busy));
    assert!(snapshot.allows(Action::Retry) && f.file().exists());
    drop(held);
    e.apply(snapshot.id, None, Action::Retry).unwrap();
    e.drain();
    assert!(!f.file().exists());
}

#[test]
fn compare_read_error_during_delete_waits_for_volume() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.step().unwrap();
    e.test.read_error = Some(1167);
    e.drain();
    assert!(f.file().exists());
    assert_eq!(e.book.tasks[0].retained, None);
    assert!(e.book.tasks[0].deleting);
    e.test.read_error = None;
    e.refresh(&Rules::default()).unwrap();
    e.drain();
    assert!(e.book.tasks[0].moved && !f.file().exists());
}

#[test]
fn compare_read_error_on_undo_is_not_a_changed_copy() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.root.clone(), f.first.clone()]))
        .unwrap();
    e.drain();
    e.test.read_error = Some(1167);
    e.undo();
    assert_eq!(e.book.tasks[0].places[1].issue, Some(Issue::Disconnected));
    assert!(f.first.join("sample.bin").exists());
}

#[test]
fn compare_read_error_on_restore_retries_after_reconnect() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.drain();
    e.test.read_error = Some(1167);
    e.undo();
    assert_eq!(e.book.tasks[0].back.as_ref().unwrap().phase, Phase::Offline);
    assert!(!f.file().exists());
    e.test.read_error = None;
    e.refresh(&Rules::default()).unwrap();
    e.drain();
    assert!(f.file().is_file());
}

#[test]
fn busy_recycle_waits_without_losing_copy() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.root.clone(), f.first.clone()]))
        .unwrap();
    e.drain();
    let held = lock_file(&f.first.join("sample.bin"));
    e.undo();
    assert!(e.book.tasks[0].ended.is_none());
    drop(held);
    let s = run(e);
    until(|| s.snapshot().0[0].finished);
    assert!(f.first.join("sample.recycled").exists());
    s.shutdown().unwrap();
}

#[test]
fn eject_timeout_and_unrelated_change() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    let start = Instant::now();
    let root = f._dir.path();
    e.shared.eject(root, Duration::ZERO);
    e.drain();
    assert_eq!(e.book.tasks[0].places[0].phase, Phase::Offline);
    e.command(Command::Volumes, &mut Rules::default()).unwrap();
    e.drain();
    assert_eq!(e.book.tasks[0].places[0].phase, Phase::Offline);
    assert!(e.delay().is_some());
    e.check_ejections(start + Duration::from_secs(9), &Rules::default())
        .unwrap();
    assert!(!e.step().unwrap());
    e.check_ejections(start + Duration::from_secs(11), &Rules::default())
        .unwrap();
    assert!(e.delay().is_none());
    e.drain();
    assert!(e.book.tasks[0].ended.is_some());
}

#[test]
fn eject_removed_then_reinserted() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.shared.eject(f._dir.path(), Duration::ZERO);
    e.drain();
    e.volumes = Box::new(Drives(Default::default(), u64::MAX));
    e.command(Command::Volumes, &mut Rules::default()).unwrap();
    assert!(e.shared.ejecting.lock().unwrap().is_empty());
    assert_eq!(e.book.tasks[0].places[0].phase, Phase::Offline);
    e.volumes = Box::new(f.drives());
    e.command(Command::Volumes, &mut Rules::default()).unwrap();
    e.drain();
    assert!(e.book.tasks[0].ended.is_some());
}

#[test]
fn progress_rate_and_final_state() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    let now = Instant::now();
    let mut updates = 0;
    for ms in 0..1000 {
        e.shared.view.lock().unwrap().notified = false;
        e.progress(0, 0, ms, now + Duration::from_millis(ms));
        updates += usize::from(e.shared.view.lock().unwrap().notified);
    }
    assert_eq!(updates, 10);
    e.shared.view.lock().unwrap().notified = false;
    e.drain();
    let view = e.shared.view.lock().unwrap();
    assert!(view.notified);
    assert!(view.tasks[0].finished);
    assert_eq!(view.tasks[0].targets[0].bytes, view.tasks[0].size);
}

#[test]
fn manual_undo_twice_leaves_other_task_untouched() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    let mut first = f.download(vec![f.first.clone()]);
    first.path = f.root.join("first.bin");
    fs::rename(f.file(), &first.path).unwrap();
    let id = first.id;
    e.accept(first).unwrap();
    e.accept(f.download(vec![f.other.clone()])).unwrap();
    e.manual = Some(Default::default());
    e.refresh(&Rules::default()).unwrap();
    e.drain();
    e.apply(id, None, Action::Undo).unwrap();
    e.apply(id, None, Action::Undo).unwrap();
    e.drain();
    let ended = e.book.tasks[0].ended.unwrap();
    e.apply(id, None, Action::Undo).unwrap();
    assert_eq!(e.book.tasks[0].ended, Some(ended));
    let other = &e.book.tasks[1];
    assert_eq!(other.places[0].phase, Phase::Waiting);
    assert!(other.ended.is_none() && !other.moved && other.back.is_none());
    assert!(f.file().exists() && !f.other.exists());
    e.manual = None;
    e.drain();
    assert!(e.book.tasks[1].ended.is_some());
}

#[test]
fn old_offline_is_silent_until_a_new_disconnect() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    e.accept(f.download(vec![f.first.clone()])).unwrap();
    e.book.tasks[0].places[0].fail(Issue::Disconnected);
    e.publish(None);
    assert!(matches!(
        e.shared.view.lock().unwrap().events.as_slice(),
        [Event::Offline]
    ));
    drop(e);
    let mut e = f.engine(true);
    assert!(e.shared.view.lock().unwrap().events.is_empty());
    e.book.tasks[0].places[0].fail(Issue::Disconnected);
    e.publish(None);
    e.publish(None);
    assert!(matches!(
        e.shared.view.lock().unwrap().events.as_slice(),
        [Event::Offline]
    ));
}

#[test]
fn manual_start_only_runs_checked_downloads() {
    let f = Fixture::new();
    let mut e = f.engine(true);
    let mut old = f.download(vec![f.first.clone()]);
    old.path = f.root.join("old.bin");
    fs::rename(f.file(), &old.path).unwrap();
    let original = old.path.clone();
    e.accept(old).unwrap();
    drop(e);

    let checked = f.download(vec![f.other.clone()]);
    let mut shared = Shared::new(|| {});
    shared.protect = Some(|_, _| None);
    let service = Service::start_on(
        f.root.clone(),
        f.paths.clone(),
        Rules::default(),
        7,
        f.bin.clone(),
        Arc::new(shared),
        Box::new(f.drives()),
    )
    .unwrap();
    service.organize(vec![checked]).unwrap();
    until(|| service.snapshot().0.get(1).is_some_and(|t| t.finished));
    service.volumes_changed().unwrap();
    service.shutdown().unwrap();

    let tasks = Service::history(&f.paths, 7).unwrap();
    assert_eq!(tasks[0].targets[0].phase, Phase::Waiting);
    assert!(original.exists() && !f.first.exists());
    assert_eq!(tasks[1].targets[0].phase, Phase::Done);
    assert!(f.other.join("sample.bin").exists());
}

use oriel_ops::{jobs::*, naming::*, progress::*};
use std::time::Duration;

#[test]
fn imp007_summary_omits_refusals_even_before_the_first_three_errors() {
    let mut errors = vec![OpError::new(NOT_RECYCLABLE, "keep", "")];
    assert_eq!(summarize(&errors, false, "partial"), None);
    for n in 1..=4 {
        errors.push(OpError::new(5, format!("fail{n}"), "denied"));
    }
    let summary = summarize(&errors, true, "partial").unwrap();
    assert_eq!(
        summary,
        "partial:\nfail1: denied (5)\nfail2: denied (5)\nfail3: denied (5)\n... (+1)"
    );
}

#[test]
fn naming_table_checks_files_and_folders() {
    for (style, name, dir, expected) in [
        (NameStyle::KeepBoth, "a.txt", false, "a (1).txt"),
        (NameStyle::KeepBoth, "v1.2", true, "v1.2 (1)"),
        (NameStyle::NewFolder, "New", true, "New (1)"),
        (NameStyle::ShellNew, "Text.txt", false, "Text (2).txt"),
        (
            NameStyle::Duplicate(" - Copy"),
            "a.txt",
            false,
            "a - Copy (2).txt",
        ),
        (
            NameStyle::Shortcut(" - Link"),
            "a.txt",
            false,
            "a - Link (1).lnk",
        ),
    ] {
        let initial = candidate(name.as_ref(), dir, style, 0);
        assert_eq!(
            unique_name(name.as_ref(), dir, style, |p| p == initial),
            expected
        );
    }
}

#[test]
fn progress_uses_active_sliding_time_and_throttles() {
    let mut p = ProgressMeter::new(1000, 2);
    let sample = |ms, bytes| Sample {
        now: Duration::from_millis(ms),
        paused: Duration::ZERO,
        bytes,
        current_file: "x".into(),
        index: 1,
        explicit_percent: None,
    };
    assert!(p.update(sample(0, 0), false).is_some());
    assert!(p.update(sample(99, 99), false).is_none());
    let v = p.update(sample(1000, 100), false).unwrap();
    assert_eq!(v.percent, 10.0);
    assert_eq!(v.speed_bps, 100.0);
    assert_eq!(v.remaining, Some(Duration::from_secs(9)));
    let mut after_pause = sample(11000, 200);
    after_pause.paused = Duration::from_secs(9);
    let v = p.update(after_pause, false).unwrap();
    assert_eq!(v.speed_bps, 100.0);
    let mut explicit = sample(12000, 1000);
    explicit.explicit_percent = Some(42.0);
    assert_eq!(p.update(explicit, true).unwrap().percent, 42.0);
    assert_eq!(percentage(0, 0, None), 0.0);
}

#[test]
fn panel_and_removal_boundaries() {
    assert!(!panel_visible(false, 10, false, 50 * 1024 * 1024));
    assert!(panel_visible(false, 11, false, 0));
    assert!(panel_visible(false, 1, true, 0));
    assert!(!panel_visible(true, 1, false, 0));
    assert!(panel_visible(true, 11, false, 0));
    assert_eq!(auto_remove_delay(10, 100.0), Duration::from_millis(300));
    assert_eq!(auto_remove_delay(11, 100.0), Duration::from_millis(1000));
}

#[test]
fn history_depth_and_failed_transitions() {
    use oriel_ops::{
        history::{History, Op},
        rename::RenameRecord,
    };
    let op = || {
        Op::Rename(RenameRecord {
            old_path: "a".into(),
            new_path: "b".into(),
            is_dir: false,
        })
    };
    for (setting, depth) in [(10, 10), (20, 20), (50, 50), (100, 100), (0, 50), (99, 50)] {
        let mut h = History::with_depth(setting);
        for _ in 0..110 {
            h.push(op());
        }
        assert_eq!(h.len(), depth);
        assert!(h.undo_with(|_| Err::<Op, _>("failed")).is_err());
        assert_eq!(h.len(), depth);
        h.undo_with(|v| Ok::<_, ()>(v.clone())).unwrap();
        assert_eq!(h.redo_len(), 1);
        assert!(h.redo_with(|_| Err::<Op, _>("failed")).is_err());
        assert_eq!(h.redo_len(), 1);
        h.redo_with(|v| Ok::<_, ()>(v.clone())).unwrap();
        assert_eq!(h.len(), depth);
    }
}

#[test]
fn progress_sliding_window_forgets_old_speed_and_keeps_bounded_samples() {
    let mut p = ProgressMeter::new(1000, 1);
    let sample = |ms, bytes| Sample {
        now: Duration::from_millis(ms),
        paused: Duration::ZERO,
        bytes,
        current_file: "x".into(),
        index: 1,
        explicit_percent: None,
    };
    p.update(sample(0, 0), false);
    p.update(sample(1000, 100), false);
    let idle = p.update(sample(5000, 100), false).unwrap();
    assert_eq!(idle.speed_bps, 0.0);
    assert_eq!(idle.remaining, None);
}

struct NoFiles {
    entered: std::sync::mpsc::Sender<()>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}
impl ShellOps for NoFiles {
    fn delete(
        &self,
        _: &[std::path::PathBuf],
        _: bool,
        _: &mut dyn FnMut(Progress),
        _: &dyn Fn() -> bool,
    ) -> Vec<DeleteResult> {
        self.entered.send(()).unwrap();
        self.release.lock().unwrap().recv().unwrap();
        vec![]
    }
    fn restore(&self, _: &[Vec<u8>]) -> Vec<RestoreResult> {
        vec![]
    }
    fn create_shortcut(
        &self,
        _: &std::path::Path,
        _: &std::path::Path,
        _: &std::path::Path,
    ) -> Result<(), OpError> {
        unreachable!()
    }
    fn can_recycle(&self, _: &std::path::Path) -> bool {
        false
    }
}
#[test]
fn manager_events_cancel_all_and_bounded_shutdown_without_files() {
    use oriel_ops::manager::{Event, JobManager, Status};
    use std::sync::{mpsc, Arc, Mutex};
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (wake_tx, wake_rx) = mpsc::channel();
    let mut manager = JobManager::new(
        Arc::new(NoFiles {
            entered: entered_tx,
            release: Mutex::new(release_rx),
        }),
        move || {
            let _ = wake_tx.send(());
        },
    );
    let id = manager
        .start(
            JobSpec::Delete {
                paths: vec![],
                recycle: true,
            },
            Options::default(),
            Texts::default(),
        )
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(manager
        .take_events()
        .iter()
        .any(|e| matches!(e,Event::Planned{job,..} if *job==id)));
    manager.cancel_all();
    assert_eq!(manager.snapshots()[0].status, Status::Cancelling);
    let before = std::time::Instant::now();
    assert!(!manager.shutdown(Duration::ZERO));
    assert!(before.elapsed() < Duration::from_millis(100));
    release_tx.send(()).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        if manager
            .take_events()
            .iter()
            .any(|e| matches!(e,Event::Finished{job,outcome} if *job==id&&outcome.cancelled))
        {
            break;
        }
        wake_rx
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            .unwrap();
    }
    assert!(manager.shutdown(Duration::from_millis(50)));
    assert!(manager.remove(id));
    assert!(manager.snapshots().is_empty());
    assert!(manager
        .start(
            JobSpec::Delete {
                paths: vec![],
                recycle: true
            },
            Options::default(),
            Texts::default()
        )
        .is_err());
}

#[test]
fn pause_blocks_until_resume_and_cancel_releases_pause() {
    use std::sync::{mpsc, Arc};
    let c = Arc::new(Control::default());
    c.pause();
    assert!(c.paused());
    let (tx, rx) = mpsc::channel();
    let other = c.clone();
    let handle = std::thread::spawn(move || {
        tx.send(()).unwrap();
        let r = other.checkpoint();
        tx.send(()).unwrap();
        r
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(rx.try_recv().is_err());
    c.resume();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(handle.join().unwrap());
    c.pause();
    c.cancel();
    assert!(!c.checkpoint());
    assert!(!c.paused());
}

#[test]
fn asynchronous_history_completion_rejects_stale_and_retains_remaining() {
    use oriel_ops::{
        history::{History, Op},
        rename::RenameRecord,
    };
    let op = |n: &str| {
        Op::Rename(RenameRecord {
            old_path: n.into(),
            new_path: "new".into(),
            is_dir: false,
        })
    };
    let mut h = History::default();
    let original = op("original");
    let remaining = op("remaining");
    h.push(original.clone());
    assert!(!h.finish_undo(&remaining, None));
    assert!(h.finish_undo(&original, Some(remaining.clone())));
    assert_eq!(h.peek_undo(), Some(&remaining));
    assert_eq!(h.redo_len(), 0);
    assert!(h.finish_undo(&remaining, None));
    assert_eq!(h.redo_len(), 1);
    assert!(h.finish_redo(&remaining, None));
    assert_eq!(h.redo_len(), 1);
    assert!(h.finish_redo(&remaining, Some(original.clone())));
    assert_eq!(h.peek_undo(), Some(&original));
    assert_eq!(h.redo_len(), 0);
}

#[test]
fn cancelled_before_undo_keeps_the_entire_record_without_backend_calls() {
    use oriel_ops::{executor::execute, planner::plan};
    use std::sync::{mpsc, Mutex};
    let (tx, rx) = mpsc::channel();
    let (_, release) = mpsc::channel();
    let shell = NoFiles {
        entered: tx,
        release: Mutex::new(release),
    };
    let record = Record {
        spec: Box::new(JobSpec::Copy {
            sources: vec!["unread-source".into()],
            dest: "unread-target".into(),
        }),
        changes: vec![Change::Moved {
            from: "unread-source".into(),
            to: "unread-target".into(),
        }],
        answers: vec![],
    };
    let c = Control::default();
    let p = plan(
        JobSpec::Undo(Box::new(record.clone())),
        &Options::default(),
        &shell,
        &c,
    )
    .unwrap();
    c.cancel();
    let out = execute(
        p,
        &[],
        &Options::default(),
        &Texts::default(),
        &shell,
        &c,
        &mut |_| {},
    );
    assert!(out.cancelled);
    assert_eq!(out.undo_remaining, Some(record));
    assert!(rx.try_recv().is_err());
}

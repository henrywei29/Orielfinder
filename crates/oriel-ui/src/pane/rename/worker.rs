//! One short-lived worker per commit; log before publishing even stale results.
use super::*;
use oriel_ops::{
    action_log::{ActionLog, LogEntry, Timestamp},
    rename::{RenameError, RenameOutcome},
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc, Arc,
};

pub(crate) struct Job {
    pub interaction: u64,
    pub target: RenameTarget,
    pub name: String,
    pub generation: u64,
    pub selection: super::super::selection::Selection,
}
pub(crate) struct Done {
    pub job: Job,
    pub outcome: Result<RenameOutcome, RenameError>,
}

pub(crate) fn entry(
    target: &RenameTarget,
    name: &str,
    result: Result<(), &RenameError>,
    strings: &crate::strings::Strings,
) -> LogEntry {
    LogEntry {
        timestamp: Timestamp::now(),
        operation: "Rename".into(),
        sources: vec![target.path.to_string_lossy().into()],
        destination: None,
        success: result.is_ok(),
        error: result.err().map(|e| strings.rename_error(e, name)),
        description: strings.rename_description(&String::from_utf16_lossy(&target.original), name),
        item_count: 1,
    }
}

/// Public-to-pane seam also used by the no-window integration test.
pub(crate) fn perform(job: Job, log: &ActionLog, strings: &crate::strings::Strings) -> Done {
    let outcome = oriel_ops::rename::rename(&job.target.path, &job.name);
    if !matches!(outcome, Ok(RenameOutcome::Unchanged)) {
        log.append(entry(
            &job.target,
            &job.name,
            outcome.as_ref().map(|_| ()),
            strings,
        ));
    }
    Done { job, outcome }
}

pub(crate) struct Worker {
    pub tx: mpsc::Sender<Done>,
    pub rx: mpsc::Receiver<Done>,
    pub active: Arc<AtomicUsize>,
    finished_tx: mpsc::Sender<()>,
    finished_rx: mpsc::Receiver<()>,
}
impl Default for Worker {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        Self {
            tx,
            rx,
            active: Arc::default(),
            finished_tx,
            finished_rx,
        }
    }
}
impl Worker {
    pub fn start(
        &self,
        job: Job,
        log: Arc<ActionLog>,
        strings: &'static crate::strings::Strings,
        window: crate::workspace::Wake,
    ) -> std::io::Result<()> {
        let (tx, active, finished) = (
            self.tx.clone(),
            self.active.clone(),
            self.finished_tx.clone(),
        );
        active.fetch_add(1, Ordering::AcqRel);
        let result = std::thread::Builder::new()
            .name("rename".into())
            .spawn(move || {
                let done = perform(job, &log, strings);
                let _ = tx.send(done);
                active.fetch_sub(1, Ordering::AcqRel);
                let _ = finished.send(());
                window.post(WM_RENAME_DONE);
            });
        if result.is_err() {
            self.active.fetch_sub(1, Ordering::AcqRel);
        }
        result.map(|_| ())
    }
    /// One shared exit deadline for worker acknowledgement and log flushing.
    /// Never joins a filesystem worker or waits during ordinary UI dispatch.
    pub fn shutdown(&self, log: &ActionLog, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        while self.active.load(Ordering::Acquire) > 0 {
            if self
                .finished_rx
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .is_err()
            {
                return false;
            }
        }
        log.shutdown(deadline.saturating_duration_since(std::time::Instant::now()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::atomic::AtomicU64,
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(prefix: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../build/tmp");
            fs::create_dir_all(&root).unwrap();
            let dir = root.join(format!(
                "{prefix}-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn shutdown_waits_for_committed_worker_and_flushes_its_log() {
        let fixture = TestDir::new("rename-close");
        let dir = &fixture.0;
        let old = dir.join("a");
        std::fs::write(&old, b"a").unwrap();
        let target = RenameTarget {
            mode: ViewMode::Details,
            column: None,
            folder: dir.clone(),
            id: 0,
            path: old,
            original: vec![97],
            is_dir: false,
        };
        let log = Arc::new(ActionLog::new(dir.join("log.json"), || {}));
        let w = Worker::default();
        w.start(
            Job {
                interaction: 0,
                target,
                name: "b".into(),
                generation: 0,
                selection: Default::default(),
            },
            log.clone(),
            &crate::strings::EN,
            crate::workspace::test_wake(),
        )
        .unwrap();
        assert!(w.shutdown(&log, Duration::from_secs(5)));
        assert_eq!(
            oriel_ops::action_log::read_newest(&dir.join("log.json"), 10)
                .unwrap()
                .len(),
            1
        );
        assert!(dir.join("b").exists());
    }
    #[test]
    fn target_worker_model_history_and_persisted_log_without_window() {
        let fixture = TestDir::new("rename-e2e");
        let dir = &fixture.0;
        let old = dir.join("old.txt");
        std::fs::write(&old, b"preserved bytes").unwrap();
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = dir.clone();
        model.set_listing(Arc::new(oriel_fs::FolderListing {
            entries: vec![
                oriel_fs::Entry::new("old.txt".encode_utf16().collect(), 0, 15, 0).unwrap(),
            ],
            directory_mtime: 0,
            timings: Default::default(),
        }));
        let target = capture_target(ViewMode::Details, None, &model, false).unwrap();
        let path = dir.join("ActionLogV2/action_log.json");
        let log = Arc::new(ActionLog::new(path.clone(), || {}));
        let worker = Worker::default();
        let job = Job {
            interaction: 0,
            target,
            name: "new.png".into(),
            generation: model.listing_generation,
            selection: model.selection.clone(),
        };
        worker
            .start(
                job,
                log.clone(),
                &crate::strings::EN,
                crate::workspace::test_wake(),
            )
            .unwrap();
        // Drain the log before assertions so its writer cannot recreate a fixture
        // during unwinding.
        assert!(worker.shutdown(&log, Duration::from_secs(5)));
        let done = worker.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let RenameOutcome::Renamed(record) = done.outcome.unwrap() else {
            panic!()
        };
        model
            .rename_item(
                done.job.target.id,
                &done.job.name,
                Some(&done.job.selection),
            )
            .unwrap();
        let mut history = oriel_ops::history::History::default();
        history.push(oriel_ops::history::Op::Rename(record));
        assert_eq!(history.len(), 1);
        assert_eq!(model.entry(0).unwrap().name_string(), "new.png");
        assert_eq!(
            std::fs::read(dir.join("new.png")).unwrap(),
            b"preserved bytes"
        );
        assert!(!old.exists());
        let entries = oriel_ops::action_log::read_newest(&path, 10).unwrap();
        assert_eq!(entries.len(), 1);
        let e = &entries[0];
        assert!(e.success);
        assert_eq!(e.operation, "Rename");
        assert_eq!(e.sources, vec![old.to_string_lossy()]);
        assert_eq!(e.destination, None);
        assert_eq!(e.item_count, 1);
        assert_eq!(e.description, "Rename 'old.txt' to 'new.png'");
    }
}

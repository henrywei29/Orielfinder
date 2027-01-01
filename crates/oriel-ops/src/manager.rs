//! Per-window jobs; UI reads owned events and snapshots without filesystem work.
use crate::{
    executor::execute,
    jobs::*,
    planner::{plan, Answer, Conflict},
    progress::Progress,
};
use std::{
    collections::BTreeMap,
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};
pub type JobId = u64;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Planning,
    Waiting,
    Running,
    Paused,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
}
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub id: JobId,
    pub description: String,
    pub status: Status,
    pub progress: Progress,
    pub visible: bool,
    pub indeterminate: bool,
    pub pausable: bool,
}
#[derive(Clone, Debug)]
pub enum Event {
    ClipboardStaged {
        job: JobId,
    },
    /// Totals of the source walk (the item inventory stays on the worker).
    Planned {
        job: JobId,
        total_bytes: u64,
        total_files: usize,
        has_folder: bool,
    },
    /// One question at a time: answer with `JobManager::answer`. `number` is
    /// 1-based, `total` an upper bound of the questions this job may still ask.
    Conflict {
        job: JobId,
        conflict: Conflict,
        number: usize,
        total: usize,
    },
    Progress {
        job: JobId,
        progress: Progress,
    },
    Finished {
        job: JobId,
        outcome: Outcome,
    },
    Failed {
        job: JobId,
        error: OpError,
    },
}
struct Job {
    snapshot: Snapshot,
    control: Arc<Control>,
    answers: mpsc::Sender<Option<Answer>>,
}
struct Shared {
    jobs: Mutex<BTreeMap<JobId, Job>>,
    events: Mutex<Vec<Event>>,
    wake: Box<dyn Fn() + Send + Sync>,
}
impl Shared {
    fn event(&self, e: Event) {
        let mut events = lock(&self.events);
        if let Event::Progress { job, .. } = &e {
            events.retain(|v| !matches!(v,Event::Progress{job:j,..} if j==job));
        }
        let wake = events.is_empty();
        events.push(e);
        drop(events);
        if wake {
            (self.wake)();
        }
    }
    fn progress(&self, id: JobId, p: Progress) {
        if let Some(j) = lock(&self.jobs).get_mut(&id) {
            j.snapshot.progress = p.clone();
        }
        self.event(Event::Progress {
            job: id,
            progress: p,
        });
    }
}
pub struct JobManager {
    shared: Arc<Shared>,
    shell: Arc<dyn ShellOps>,
    next: JobId,
    done_tx: mpsc::Sender<JobId>,
    done_rx: mpsc::Receiver<JobId>,
    outstanding_local: std::collections::HashSet<JobId>,
    stopped: bool,
}
impl JobManager {
    pub fn new(shell: Arc<dyn ShellOps>, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            shared: Arc::new(Shared {
                jobs: Mutex::new(BTreeMap::new()),
                events: Mutex::new(vec![]),
                wake: Box::new(wake),
            }),
            shell,
            next: 0,
            done_tx: tx,
            done_rx: rx,
            outstanding_local: Default::default(),
            stopped: false,
        }
    }
    pub fn start(
        &mut self,
        spec: JobSpec,
        options: Options,
        texts: Texts,
    ) -> Result<JobId, OpError> {
        let shell = self.shell.clone();
        let remote = crate::remote::applies(&spec);
        self.start_worker(
            texts.description.clone(),
            spec.pausable(),
            matches!(spec, JobSpec::Undo(_) | JobSpec::Redo(_)),
            remote,
            remote,
            move |id, shared, control, rx| {
                let p = plan(spec.clone(), &options, shell.as_ref(), &control);
                match p {
                    Err(error) => {
                        if let Some(j) = lock(&shared.jobs).get_mut(&id) {
                            j.snapshot.status = if control.cancelled() {
                                Status::Cancelled
                            } else {
                                Status::Failed
                            };
                        }
                        if remote {
                            let outcome = crate::remote::failed(spec, error, &texts, &control);
                            shared.event(Event::Finished { job: id, outcome });
                        } else {
                            shared.event(Event::Failed { job: id, error });
                        }
                    }
                    Ok(p) => {
                        let waiting = !p.conflicts.is_empty();
                        if let Some(j) = lock(&shared.jobs).get_mut(&id) {
                            j.snapshot.visible = remote
                                || matches!(
                                    spec,
                                    JobSpec::Extract { .. } | JobSpec::Compress { .. }
                                )
                                || j.snapshot.indeterminate
                                || panel_visible(
                                    matches!(spec, JobSpec::Delete { .. }),
                                    p.top_level_count,
                                    p.has_folder,
                                    p.total_bytes,
                                );
                            j.snapshot.status = if waiting {
                                Status::Waiting
                            } else {
                                Status::Running
                            };
                        }
                        shared.event(Event::Planned {
                            job: id,
                            total_bytes: p.total_bytes,
                            total_files: p.total_files,
                            has_folder: p.has_folder,
                        });
                        // Ask only conflicts that still matter given the earlier
                        // answers (a skipped / keep-both folder hides its children).
                        let mut answers = match &spec {
                            JobSpec::Redo(record) => record.answers.clone(),
                            _ => vec![],
                        };
                        while let Some(conflict) = p.next_conflict(&answers).cloned() {
                            let number = answers.len() + 1;
                            let total = answers.len() + p.open_conflicts(&answers);
                            shared.event(Event::Conflict {
                                job: id,
                                conflict,
                                number,
                                total,
                            });
                            let answer = loop {
                                if control.cancelled() {
                                    break None;
                                }
                                match rx.recv_timeout(Duration::from_millis(50)) {
                                    Ok(a) => break a,
                                    Err(mpsc::RecvTimeoutError::Disconnected) => break None,
                                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                                }
                            };
                            match answer {
                                Some(a) => answers.push(a),
                                None => {
                                    control.cancel();
                                    break;
                                }
                            }
                        }
                        if let Some(j) = lock(&shared.jobs).get_mut(&id) {
                            j.snapshot.status = if control.cancelled() {
                                Status::Cancelling
                            } else if control.paused() {
                                Status::Paused
                            } else {
                                Status::Running
                            };
                        }
                        let outcome = execute(
                            p,
                            &answers,
                            &options,
                            &texts,
                            shell.as_ref(),
                            &control,
                            &mut |p| shared.progress(id, p),
                        );
                        if let Some(j) = lock(&shared.jobs).get_mut(&id) {
                            j.snapshot.status = if outcome.cancelled {
                                Status::Cancelled
                            } else if outcome.success {
                                Status::Completed
                            } else {
                                Status::Failed
                            };
                        }
                        shared.event(Event::Finished { job: id, outcome });
                    }
                }
            },
        )
    }

    /// A clipboard staging job participates in M4 cancellation and the progress panel,
    /// without creating filesystem history or a copy destination.
    pub fn stage_clipboard(
        &mut self,
        description: String,
        large: bool,
        work: impl FnOnce(&Control) -> bool + Send + 'static,
    ) -> Result<JobId, OpError> {
        self.start_worker(
            description,
            false,
            true,
            large,
            false,
            move |id, shared, control, _| {
                let success = work(&control);
                if let Some(job) = lock(&shared.jobs).get_mut(&id) {
                    job.snapshot.status = if control.cancelled() {
                        Status::Cancelled
                    } else if success {
                        Status::Completed
                    } else {
                        Status::Failed
                    };
                }
                shared.event(Event::ClipboardStaged { job: id });
            },
        )
    }

    fn start_worker(
        &mut self,
        description: String,
        pausable: bool,
        indeterminate: bool,
        visible: bool,
        remote: bool,
        work: impl FnOnce(JobId, Arc<Shared>, Arc<Control>, mpsc::Receiver<Option<Answer>>)
            + Send
            + 'static,
    ) -> Result<JobId, OpError> {
        if self.stopped {
            return Err(OpError::new(1235, "", "manager stopped"));
        }
        self.next += 1;
        let id = self.next;
        let control = Arc::new(Control::default());
        let (tx, rx) = mpsc::channel();
        let shared = self.shared.clone();
        let done = self.done_tx.clone();
        lock(&shared.jobs).insert(
            id,
            Job {
                snapshot: Snapshot {
                    id,
                    description,
                    status: Status::Planning,
                    progress: Progress::default(),
                    visible,
                    indeterminate,
                    pausable,
                },
                control: control.clone(),
                answers: tx,
            },
        );
        if visible {
            shared.progress(id, Progress::default());
        }
        let spawned = std::thread::Builder::new()
            .name(format!("oriel-job-{id}"))
            .spawn(move || {
                work(id, shared, control, rx);
                let _ = done.send(id); // Receiver can be gone after window shutdown.
            });
        if let Err(e) = spawned {
            lock(&self.shared.jobs).remove(&id);
            return Err(OpError::new(1, "", e.to_string()));
        }
        if !remote {
            self.outstanding_local.insert(id);
        }
        Ok(id)
    }
    pub fn take_events(&self) -> Vec<Event> {
        std::mem::take(&mut *lock(&self.shared.events))
    }
    pub fn snapshots(&self) -> Vec<Snapshot> {
        lock(&self.shared.jobs)
            .values()
            .map(|j| j.snapshot.clone())
            .collect()
    }
    /// Answers the job's current `Event::Conflict`; the job then asks the next
    /// relevant conflict or starts writing. Cancel instead of answering to abort.
    pub fn answer(&self, id: JobId, answer: Answer) -> bool {
        lock(&self.shared.jobs)
            .get(&id)
            .is_some_and(|j| j.answers.send(Some(answer)).is_ok())
    }
    pub fn pause(&self, id: JobId) {
        if let Some(j) = lock(&self.shared.jobs).get_mut(&id) {
            if j.snapshot.pausable
                && matches!(
                    j.snapshot.status,
                    Status::Running | Status::Planning | Status::Waiting
                )
            {
                j.control.pause();
                j.snapshot.status = Status::Paused;
            }
        }
    }
    pub fn resume(&self, id: JobId) {
        if let Some(j) = lock(&self.shared.jobs).get_mut(&id) {
            if j.snapshot.status == Status::Paused {
                j.control.resume();
                j.snapshot.status = Status::Running;
            }
        }
    }
    pub fn cancel(&self, id: JobId) {
        if let Some(j) = lock(&self.shared.jobs).get_mut(&id) {
            if !terminal(j.snapshot.status) {
                j.control.cancel();
                let _ = j.answers.send(None);
                j.snapshot.status = Status::Cancelling;
            }
        }
    }
    pub fn cancel_all(&self) {
        let ids = lock(&self.shared.jobs).keys().copied().collect::<Vec<_>>();
        for id in ids {
            self.cancel(id);
        }
    }
    pub fn remove(&self, id: JobId) -> bool {
        let mut jobs = lock(&self.shared.jobs);
        if jobs.get(&id).is_some_and(|j| terminal(j.snapshot.status)) {
            jobs.remove(&id);
            true
        } else {
            false
        }
    }
    /// Remote workers are abandoned immediately. The bounded local-job flush is unchanged.
    pub fn shutdown(&mut self, budget: Duration) -> bool {
        self.stopped = true;
        self.cancel_all();
        let deadline = Instant::now() + budget.min(Duration::from_millis(50));
        while !self.outstanding_local.is_empty() {
            match self
                .done_rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(id) => {
                    self.outstanding_local.remove(&id);
                }
                Err(_) => return false,
            }
        }
        true
    }
}
fn terminal(s: Status) -> bool {
    matches!(s, Status::Completed | Status::Failed | Status::Cancelled)
}
impl Drop for JobManager {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

#[cfg(test)]
pub(crate) mod remote_exit_tests {
    use super::*;
    pub(crate) struct Unused;
    impl ShellOps for Unused {
        fn remote_connections(&self) -> Option<Arc<oriel_fs::remote::Table>> {
            None
        }
        fn delete(
            &self,
            _: &[std::path::PathBuf],
            _: bool,
            _: &mut dyn FnMut(Progress),
            _: &dyn Fn() -> bool,
        ) -> Vec<DeleteResult> {
            unreachable!()
        }
        fn restore(&self, _: &[Vec<u8>]) -> Vec<RestoreResult> {
            unreachable!()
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
    fn shutdown_abandons_blocked_remote_workers_without_consuming_the_flush_budget() {
        let mut manager = JobManager::new(Arc::new(Unused), || {});
        let (release, wait) = mpsc::channel();
        let (ready, started) = mpsc::channel();
        manager
            .start_worker(
                "remote upload".into(),
                true,
                false,
                true,
                true,
                move |_, _, _, _| {
                    ready.send(()).unwrap();
                    let _ = wait.recv_timeout(Duration::from_secs(5));
                },
            )
            .unwrap();
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        let before = Instant::now();
        assert!(manager.shutdown(Duration::from_millis(50)));
        let elapsed = before.elapsed();
        release.send(()).unwrap();
        assert!(
            elapsed < Duration::from_millis(25),
            "shutdown waited {elapsed:?}"
        );
    }
    #[test]
    fn remote_planning_failures_produce_a_nonundoable_action_log() {
        let mut manager = JobManager::new(Arc::new(Unused), || {});
        manager
            .start(
                JobSpec::Copy {
                    sources: vec!["sftp://test@host:22/missing.txt".into()],
                    dest: "D:\\unused".into(),
                },
                Options::default(),
                Texts::default(),
            )
            .unwrap();
        let before = Instant::now();
        loop {
            for event in manager.take_events() {
                if let Event::Finished { outcome, .. } = event {
                    assert!(!outcome.success);
                    assert!(outcome.record.is_none());
                    assert!(outcome.log.description.contains("cannot undo"));
                    assert!(outcome.log.error.is_some());
                    return;
                }
            }
            assert!(before.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn local_shutdown_remembers_workers_already_flushed() {
        let mut manager = JobManager::new(Arc::new(Unused), || {});
        manager
            .start_worker("local".into(), false, false, false, false, |_, _, _, _| {})
            .unwrap();
        assert!(manager.shutdown(Duration::from_millis(50)));
        assert!(manager.shutdown(Duration::ZERO));
    }
}

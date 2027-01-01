use super::*;
use oriel_core::test_root::TestDir;
mod browser;
mod external;
mod handoff;
mod live;
use std::{
    fs,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

struct Fixture {
    dir: TestDir,
    paths: AppPaths,
}

impl Fixture {
    fn new() -> Self {
        let dir = TestDir::new("downloader", "queue");
        let paths = AppPaths::from_local_app_data(dir.path());
        Self { dir, paths }
    }

    fn request(&self, id: u64) -> Request {
        Request {
            id,
            url: format!("https:{}s{}.test/data?{CANARY}", "//", id % 3),
            folder: self.dir.path().to_owned(),
            ..Default::default()
        }
    }

    fn queue(&self, fake: &Fake) -> Queue {
        Queue::with_backend(
            self.paths.clone(),
            Config::default(),
            Arc::new(fake.clone()),
        )
        .unwrap()
    }
}

const CANARY: &str = "private-query-7a";

#[test]
fn adopt_once_survives_restart_without_a_link_or_a_copy_job() {
    let f = Fixture::new();
    let fake = Fake::default();
    let path = f.dir.path().join("picked.bin");
    let mut q = f.queue(&fake);
    let first = FileId {
        volume: 1,
        number: [2; 16],
    };
    q.adopt(31, &path, 3, "portal.test", first).unwrap();
    q.adopt(
        31,
        &path,
        7,
        "other.test",
        FileId {
            volume: 1,
            number: [3; 16],
        },
    )
    .unwrap();
    let data = fs::read(f.paths.downloader_queue()).unwrap();
    let journal: serde_json::Value = serde_json::from_slice(&data).unwrap();
    assert!(journal["tasks"][0]["adopted"].is_array());
    q.shutdown().unwrap();
    let q = f.queue(&fake);
    let rows = q.panel_snapshot();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.phase, Phase::Complete);
    assert_eq!(row.folder.join(row.name.as_ref().unwrap()), path);
    assert_eq!(row.site, "portal.test");
    assert_eq!(row.adopted, Some(first));
    assert_eq!(row.progress.downloaded, 3);
    assert_eq!(row.progress.total, Some(3));
    assert!(!row.pending_copy && row.finished.is_some());
    assert!(fake.started.lock().unwrap().is_empty());
    let mut state = q.state.lock().unwrap();
    let task = &mut state.tasks[0];
    assert!(task.from_browser && task.link.is_empty() && task.owned.is_none());
    task.ended = 1;
    assert!(state.prune());
}

#[test]
fn adopt_rolls_back_a_failed_write() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let mut q = f.queue(&Fake::default());
    assert!(q.state.lock().unwrap().acquire().unwrap());
    let journal = f.paths.downloader_queue();
    let _lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(journal)
        .unwrap();
    assert!(q
        .adopt(
            32,
            &f.dir.path().join("picked.bin"),
            3,
            "portal.test",
            FileId {
                volume: 1,
                number: [2; 16]
            }
        )
        .is_err());
    assert!(q.snapshot().is_empty());
}

#[test]
fn downloader_program_round_trip_and_corrupt_file_survival() {
    let fixture = Fixture::new();
    let paths = &fixture.paths;
    assert!(matches!(Selection::load(paths), Selection::BuiltIn));
    let secret = "test-only-rpc-canary";
    let rpc = Aria2::new(false, 6801, secret).unwrap();
    Selection::Aria2(rpc).save(paths).unwrap();
    let bytes = fs::read(paths.downloader_program()).unwrap();
    assert!(!bytes
        .windows(secret.len())
        .any(|part| part == secret.as_bytes()));
    assert!(!paths.settings().exists());
    assert!(matches!(Selection::load(paths), Selection::Aria2(rpc) if rpc.port() == 6801));
    fs::write(paths.downloader_program(), b"invalid").unwrap();
    assert!(matches!(Selection::load(paths), Selection::BuiltIn));
    assert_eq!(fs::read(paths.downloader_program()).unwrap(), b"invalid");
}

#[track_caller]
fn wait(mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(10));
    }
}

#[derive(Default, Clone)]
struct Fake {
    started: Arc<Mutex<Vec<u64>>>,
    release: Arc<AtomicBool>,
    failure: Arc<Mutex<Option<Failure>>>,
    checking_attachment: Arc<AtomicBool>,
}

struct FakeRun {
    fake: Fake,
    task: Work,
    stopped: bool,
}

impl Backend for Fake {
    fn capabilities(&self) -> Capabilities {
        BuiltIn::default().capabilities()
    }
    fn submit(&self, task: Work) -> io::Result<Box<dyn Running>> {
        self.started.lock().unwrap().push(task.id);
        Ok(Box::new(FakeRun {
            fake: self.clone(),
            task,
            stopped: false,
        }))
    }
    fn resume(&self, task: Work) -> io::Result<Box<dyn Running>> {
        self.submit(task)
    }
}

impl Running for FakeRun {
    fn pause(&mut self) {
        self.stopped = !self.is_checking_attachment();
    }
    fn cancel(&mut self) {
        self.stopped = true;
    }
    fn progress(&self) -> Progress {
        Progress::default()
    }
    fn is_checking_attachment(&self) -> bool {
        self.fake.checking_attachment.load(Ordering::Acquire)
    }
    fn finish(&mut self) -> Option<Result<PathBuf, Failure>> {
        if self.stopped {
            return Some(Err(Failure::Stopped));
        }
        if !self.fake.release.load(Ordering::Acquire) {
            return None;
        }
        if let Some(reason) = self.fake.failure.lock().unwrap().take() {
            return Some(Err(reason));
        }
        let path = self
            .task
            .part
            .with_file_name(format!("{}.bin", self.task.id));
        fs::write(&path, b"ok").unwrap();
        Some(Ok(path))
    }
}

#[test]
fn a_blocked_attachment_stays_failed_after_queue_restarts() {
    let f = Fixture::new();
    let fake = Fake::default();
    *fake.failure.lock().unwrap() = Some(Failure::AttachmentBlocked);
    fake.release.store(true, Ordering::Release);
    let mut q = f.queue(&fake);
    q.submit(f.request(1)).unwrap();
    let blocked = Phase::Failed(Failure::AttachmentBlocked);
    wait(|| {
        q.snapshot()
            .first()
            .is_some_and(|task| task.phase == blocked)
    });
    q.shutdown().unwrap();

    let q = f.queue(&fake);
    q.wake().unwrap();
    wait(|| !q.snapshot().is_empty());
    assert_eq!(q.snapshot()[0].phase, blocked);
    assert_eq!(*fake.started.lock().unwrap(), [1]);
    assert!(!f.dir.path().join("1.bin").exists());
}

#[test]
fn shutdown_does_not_wait_for_an_attachment_check() {
    let f = Fixture::new();
    let fake = Fake::default();
    fake.checking_attachment.store(true, Ordering::Release);
    let mut q = f.queue(&fake);
    q.submit(f.request(1)).unwrap();
    wait(|| !fake.started.lock().unwrap().is_empty());

    let (done, result) = std::sync::mpsc::channel();
    thread::scope(|scope| {
        scope.spawn(move || done.send(q.shutdown()).unwrap());
        let shutdown = result.recv_timeout(Duration::from_secs(5));
        fake.release.store(true, Ordering::Release);
        shutdown
            .expect("shutdown waited for the attachment check")
            .unwrap();
    });
}

#[test]
fn snapshot_waits_for_the_journal_mutex() {
    let f = Fixture::new();
    let q = f.queue(&Fake::default());
    let state = q.state.lock().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    thread::scope(|scope| {
        scope.spawn(|| {
            tx.send(()).unwrap();
            assert!(q.snapshot().is_empty());
            tx.send(()).unwrap();
        });
        rx.recv().unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        drop(state);
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
    });
}

#[test]
fn inactive_publication_can_cancel_without_touching_the_final_file() {
    let f = Fixture::new();
    let fake = Fake::default();
    let mut q = f.queue(&fake);
    q.submit(f.request(1)).unwrap();
    wait(|| !fake.started.lock().unwrap().is_empty());
    let path = f.dir.path().join("published.bin");
    fs::write(&path, b"keep").unwrap();
    {
        let mut state = q.state.lock().unwrap();
        let t = state.task(1).unwrap();
        t.publishing = Some(path.clone());
        t.owned = Some(oriel_downloads::file_id(&File::open(&path).unwrap()).unwrap());
        t.size = 4;
    }
    assert!(q.cancel(1).is_err());
    {
        let mut state = q.state.lock().unwrap();
        state.active.remove(&1);
        state.task(1).unwrap().phase = Phase::RetryAt(now() + 100);
    }
    q.cancel(1).unwrap();
    wait(|| q.snapshot().is_empty());
    assert_eq!(fs::read(path).unwrap(), b"keep");
}

#[test]
fn missing_publication_stops_until_user_restarts() {
    let f = Fixture::new();
    let fake = Fake::default();
    let mut q = f.queue(&fake);
    q.submit(f.request(1)).unwrap();
    wait(|| !fake.started.lock().unwrap().is_empty());
    {
        let mut state = q.state.lock().unwrap();
        state.active.remove(&1);
        let t = state.task(1).unwrap();
        t.phase = Phase::Queued;
        t.publishing = Some(f.dir.path().join("gone.bin"));
        t.owned = Some(oriel_downloads::directory_id(f.dir.path()).unwrap());
        t.size = 12;
        t.checkpoint = vec![1];
        state.save().unwrap();
    }
    drop(q);
    let mut q = f.queue(&fake);
    wait(|| q.snapshot()[0].phase != Phase::Queued);
    assert_eq!(q.snapshot()[0].phase, Phase::Failed(Failure::Missing));
    assert_eq!(q.snapshot()[0].progress.downloaded, 0);
    q.resume(1).unwrap();
    fake.release.store(true, Ordering::Release);
    wait(|| q.snapshot()[0].phase == Phase::Complete);
    assert_eq!(*fake.started.lock().unwrap(), [1, 1]);
}

#[test]
fn changed_handoff_finishes_and_releases_worker() {
    for change in ["moved", "size", "different"] {
        let f = Fixture::new();
        let fake = Fake::default();
        let mut config = Config::default();
        config
            .rules
            .add(
                oriel_downloads::Rule::new("s1.test", vec![f.dir.path().join("copy")], true)
                    .unwrap(),
            )
            .unwrap();
        let mut q = f.queue(&fake);
        q.configure(config.clone()).unwrap();
        fake.release.store(true, Ordering::Release);
        q.submit(f.request(1)).unwrap();
        wait(|| q.snapshot()[0].pending_copy);
        q.shutdown().unwrap();
        let path = f.dir.path().join("1.bin");
        if change == "size" {
            fs::write(&path, b"longer").unwrap();
        } else {
            fs::rename(&path, path.with_extension("away")).unwrap();
            if change == "different" {
                fs::write(&path, b"zz").unwrap();
            }
        }
        let q = Queue::with_backend(f.paths.clone(), config, Arc::new(fake.clone())).unwrap();
        wait(|| !q.state.lock().unwrap().driving);
        assert!(!q.snapshot()[0].pending_copy);
        assert_eq!(q.snapshot()[0].phase, Phase::Complete);
        assert_eq!(*fake.started.lock().unwrap(), [1]);
    }
}

#[test]
fn network_failure_retries_and_reopens_immediately() {
    let f = Fixture::new();
    let fake = Fake::default();
    *fake.failure.lock().unwrap() = Some(Failure::Network);
    fake.release.store(true, Ordering::Release);
    let mut q = f.queue(&fake);
    let before = now();
    q.submit(f.request(1)).unwrap();
    wait(|| !matches!(q.snapshot()[0].phase, Phase::Queued | Phase::Downloading));
    assert!(matches!(q.snapshot()[0].phase, Phase::RetryAt(at) if at >= before + 30));
    drop(q);
    let q = f.queue(&fake);
    wait(|| q.snapshot()[0].phase == Phase::Complete);
    assert_eq!(*fake.started.lock().unwrap(), [1, 1]);
}

#[test]
fn fifo_limits_and_submission_identity() {
    for (sites, limit, peak) in [(3, 10, 6), (6, 10, 10), (6, 3, 3)] {
        let f = Fixture::new();
        let fake = Fake::default();
        let mut q = f.queue(&fake);
        q.configure(Config {
            max_active: limit,
            ..Config::default()
        })
        .unwrap();
        for id in 0..12 {
            let mut req = f.request(id);
            req.url = format!("https:{}s{}.test/same", "//", id % sites);
            assert_eq!(q.submit(req.clone()).unwrap(), id);
            assert_eq!(q.submit(req).unwrap(), id);
        }
        wait(|| fake.started.lock().unwrap().len() >= peak);
        thread::sleep(Duration::from_millis(80));
        assert_eq!(
            *fake.started.lock().unwrap(),
            (0..peak as u64).collect::<Vec<_>>()
        );
        fake.release.store(true, Ordering::Release);
        wait(|| {
            q.snapshot()
                .iter()
                .filter(|t| t.phase == Phase::Complete)
                .count()
                == 12
        });
        assert_eq!(*fake.started.lock().unwrap(), (0..12).collect::<Vec<_>>());
        drop(q);
        let mut reopened = f.queue(&fake);
        reopened.submit(f.request(0)).unwrap();
        assert_eq!(reopened.snapshot().len(), 12);
        assert_eq!(fake.started.lock().unwrap().len(), 12);
    }
}

#[test]
fn manual_pause_and_unreadable_link_survive_restart() {
    let f = Fixture::new();
    let fake = Fake::default();
    let mut q = f.queue(&fake);
    let req = f.request(1);
    assert!(!format!("{req:?}").contains(CANARY));
    q.submit(req).unwrap();
    wait(|| !fake.started.lock().unwrap().is_empty());
    q.pause(1).unwrap();
    drop(q);
    let mut q = f.queue(&fake);
    assert_eq!(q.snapshot()[0].phase, Phase::Paused);
    q.submit(f.request(2)).unwrap();
    drop(q);
    let path = f.paths.downloader_queue();
    let raw = fs::read_to_string(&path).unwrap();
    assert!(!raw.contains(CANARY));
    let mut doc: serde_json::Value = serde_json::from_str(&raw).unwrap();
    doc["tasks"][1]["link"] = serde_json::json!([1, 2, 3]);
    fs::write(&path, doc.to_string()).unwrap();
    let mut q = f.queue(&fake);
    wait(|| q.snapshot()[1].phase == Phase::Failed(Failure::Expired));
    assert!(!format!("{:?}", q.snapshot()).contains(CANARY));
    q.replace_link(2, &f.request(2).url).unwrap();
    fake.release.store(true, Ordering::Release);
    wait(|| q.snapshot()[1].phase == Phase::Complete);
    assert_eq!(q.snapshot()[0].phase, Phase::Paused);
    q.cancel(1).unwrap();
    wait(|| q.snapshot().len() == 1);
    assert!(!fs::read_to_string(path).unwrap().contains("link"));
}

#[test]
fn offline_full_and_denied_can_continue() {
    let f = Fixture::new();
    let fake = Fake::default();
    let mut q = f.queue(&fake);
    let mut req = f.request(1);
    req.folder.push("offline");
    q.submit(req.clone()).unwrap();
    wait(|| matches!(q.snapshot()[0].phase, Phase::RetryAt(_)));
    assert!(fake.started.lock().unwrap().is_empty());
    fs::create_dir(&req.folder).unwrap();
    fake.release.store(true, Ordering::Release);
    for reason in [Failure::DiskFull, Failure::Denied] {
        *fake.failure.lock().unwrap() = Some(reason);
        q.resume(1).unwrap();
        wait(|| q.snapshot()[0].phase == Phase::Failed(reason));
    }
    q.resume(1).unwrap();
    wait(|| q.snapshot()[0].phase == Phase::Complete);
}

#[test]
fn failed_form_keeps_disk_permission_and_attachment_errors_after_reopen() {
    for reason in [
        Failure::DiskFull,
        Failure::Denied,
        Failure::AttachmentBlocked,
    ] {
        let f = Fixture::new();
        let fake = Fake::default();
        *fake.failure.lock().unwrap() = Some(reason);
        let mut q = f.queue(&fake);
        q.submit(f.request(1)).unwrap();
        wait(|| q.snapshot()[0].phase == Phase::Downloading);
        {
            let mut state = q.state.lock().unwrap();
            let task = state.task(1).unwrap();
            task.form = true;
            task.from_browser = true;
        }
        fake.release.store(true, Ordering::Release);
        wait(|| matches!(q.snapshot()[0].phase, Phase::Failed(_)));
        assert_eq!(q.snapshot()[0].phase, Phase::Failed(reason));
        q.shutdown().unwrap();

        let q = f.queue(&fake);
        assert_eq!(q.snapshot()[0].phase, Phase::Failed(reason));
        assert_eq!(*fake.started.lock().unwrap(), [1]);
    }
}

#[test]
fn a_torn_journal_is_preserved_and_never_owns_a_part() {
    let f = Fixture::new();
    fs::create_dir_all(&f.paths.data).unwrap();
    let part = f.dir.path().join(".1-0.oriel.part");
    fs::write(&part, b"untouched").unwrap();
    fs::write(f.paths.downloader_queue(), b"{").unwrap();
    let q = f.queue(&Fake::default());
    assert!(q.snapshot().is_empty());
    assert_eq!(fs::read(part).unwrap(), b"untouched");
    assert!(fs::read_dir(&f.paths.data).unwrap().flatten().any(|e| e
        .file_name()
        .to_string_lossy()
        .contains("broken")
        && fs::read(e.path()).unwrap() == b"{"));
}

#[test]
fn publication_recovers_without_repeating_work_and_history_expires() {
    let f = Fixture::new();
    let fake = Fake::default();
    let mut q = f.queue(&fake);
    q.submit(f.request(5)).unwrap();
    q.shutdown().unwrap();
    let mut state = State {
        paths: f.paths.clone(),
        config: Config::default(),
        guard: None,
        tasks: vec![],
        active: HashMap::new(),
        trials: HashMap::new(),
        reservations: HashMap::new(),
        actions: HashSet::new(),
        run_finished: Arc::new(Condvar::new()),
        dirty: false,
        driving: false,
        driver: None,
        stopping: false,
    };
    assert!(state.acquire().unwrap());
    let path = f.dir.path().join("saved.bin");
    fs::write(&path, b"ready").unwrap();
    let t = state.task(5).unwrap();
    t.owned = Some(oriel_downloads::file_id(&File::open(&path).unwrap()).unwrap());
    t.size = 5;
    t.publishing = Some(path.clone());
    state.save().unwrap();
    drop(state);
    let fake = Fake::default();
    let q = f.queue(&fake);
    wait(|| q.snapshot()[0].phase == Phase::Complete && !q.snapshot()[0].pending_copy);
    assert!(fake.started.lock().unwrap().is_empty());
    let mut s = q.state.lock().unwrap();
    s.task(5).unwrap().ended = now() - 8 * 86400;
    s.save().unwrap();
    drop(s);
    drop(q);
    let q = f.queue(&fake);
    assert!(q.snapshot().is_empty() && path.is_file());
    assert!(!fs::read_to_string(f.paths.downloader_queue())
        .unwrap()
        .contains("saved.bin"));
}

#[test]
fn other_hosts_bypass_a_full_site_and_retry_deadline_is_durable() {
    let f = Fixture::new();
    let fake = Fake::default();
    let mut q = f.queue(&fake);
    for id in [0, 3, 6, 1] {
        q.submit(f.request(id)).unwrap();
    }
    wait(|| fake.started.lock().unwrap().len() >= 3);
    assert_eq!(*fake.started.lock().unwrap(), [0, 3, 1]);
    q.cancel(3).unwrap();
    wait(|| fake.started.lock().unwrap().len() == 4);
    assert_eq!(fake.started.lock().unwrap()[3], 6);
    let due = now() + 4000;
    *fake.failure.lock().unwrap() = Some(Failure::Retry(due));
    fake.release.store(true, Ordering::Release);
    wait(|| q.snapshot()[0].phase == Phase::RetryAt(due));
    drop(q);
    let q = f.queue(&fake);
    assert_eq!(q.snapshot()[0].phase, Phase::RetryAt(due));
}

#[test]
fn network_targets_never_start_or_fall_back_and_errors_redact_the_url() {
    let f = Fixture::new();
    let fake = Fake::default();
    let mut q = f.queue(&fake);
    let mut request = f.request(1);
    request.folder = PathBuf::from(r"\\unavailable.test\share");
    q.submit(request).unwrap();
    wait(|| matches!(q.snapshot()[0].phase, Phase::RetryAt(_)));
    assert!(fake.started.lock().unwrap().is_empty());
    let mut invalid = f.request(2);
    invalid.url = format!("invalid:{CANARY}");
    let err = q.submit(invalid).unwrap_err();
    assert!(!format!("{err:?} {err}").contains(CANARY));
    assert!(!f.paths.logs().exists());
    q.cancel(1).unwrap();
    q.shutdown().unwrap();
    assert!(f.queue(&fake).snapshot().is_empty());
}

#[test]
fn a_rule_waits_for_the_organizer_without_redownloading() {
    let f = Fixture::new();
    let fake = Fake::default();
    let mut config = Config::default();
    let rule =
        oriel_downloads::Rule::new("s1.test", vec![f.dir.path().join("copy")], true).unwrap();
    config.rules.add(rule).unwrap();
    let mut q = f.queue(&fake);
    q.configure(config.clone()).unwrap();
    fake.release.store(true, Ordering::Release);
    q.submit(f.request(1)).unwrap();
    wait(|| q.snapshot()[0].pending_copy);
    q.shutdown().unwrap();
    let q = Queue::with_backend(f.paths.clone(), config, Arc::new(fake.clone())).unwrap();
    assert!(q.snapshot()[0].pending_copy);
    assert_eq!(*fake.started.lock().unwrap(), [1]);
    assert!(!fs::read_to_string(f.paths.downloader_queue())
        .unwrap()
        .contains("link"));
}

#[test]
fn idle_wait_and_network_backoff_are_bounded() {
    let mut task = Task::default();
    for seconds in [30, 60, 120, 240, 300, 300] {
        assert_eq!(task.retry_network(100), Phase::RetryAt(100 + seconds));
    }
    assert_eq!(scheduler::retry_delay(&[], 100), Duration::from_secs(2));
    task.phase = Phase::RetryAt(500);
    let mut tasks = [task.clone(), task];
    assert_eq!(scheduler::retry_delay(&tasks, 100), Duration::from_secs(2));
    tasks[1].phase = Phase::RetryAt(101);
    assert_eq!(scheduler::retry_delay(&tasks, 100), Duration::from_secs(1));
}

#[test]
fn downloader_restart_reuses_stored_link_from_zero_and_ignores_finished_or_cancelled() {
    let f = Fixture::new();
    let fake = Fake::default();
    let mut q = f.queue(&fake);
    q.submit(f.request(1)).unwrap();
    wait(|| !fake.started.lock().unwrap().is_empty());
    let old_part = {
        let mut state = q.state.lock().unwrap();
        state.active.remove(&1);
        let t = state.task(1).unwrap();
        let part = t.part();
        fs::write(&part, b"stale-half").unwrap();
        t.owned = Some(oriel_downloads::file_id(&File::open(&part).unwrap()).unwrap());
        t.size = 10;
        t.total = Some(20);
        t.checkpoint = vec![7, 8, 9];
        t.phase = Phase::Failed(Failure::Changed);
        state.save().unwrap();
        part
    };
    assert!(old_part.exists());

    q.restart(1).unwrap();
    assert!(!old_part.exists());
    assert_eq!(q.snapshot()[0].progress.downloaded, 0);
    fake.release.store(true, Ordering::Release);
    wait(|| q.snapshot()[0].phase == Phase::Complete);
    let finished = f.dir.path().join("1.bin");
    assert_eq!(fs::read(&finished).unwrap(), b"ok");
    assert_eq!(*fake.started.lock().unwrap(), [1, 1]);

    // Restarting after completion or cancellation is a safe no-op.
    q.restart(1).unwrap();
    assert_eq!(q.snapshot()[0].phase, Phase::Complete);
    assert_eq!(fs::read(&finished).unwrap(), b"ok");
    assert_eq!(*fake.started.lock().unwrap(), [1, 1]);
    q.restart(999).unwrap();

    q.submit(f.request(2)).unwrap();
    q.cancel(2).unwrap();
    q.restart(2).unwrap();
    wait(|| !q.snapshot().iter().any(|t| t.id == 2));
}

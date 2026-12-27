//! One index, and how another one takes its place.

use super::{lock, StatusLine};
use oriel_fs::index::{IndexConfig, IndexEvent, IndexService};
use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

/// Stands for an index outside of the set. The log gets this number, because a name can tell
/// what drives the user has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct IndexId(pub usize);

impl IndexId {
    pub const MAIN: Self = Self(0);
}

/// What an index tells about itself.
#[derive(Debug)]
pub(super) enum Notice {
    StatusChanged,
    Event(IndexEvent),
    Replaced { generation: u64, is_enabled: bool },
    NotReplaced(io::Error),
}

pub(super) type Report = Arc<dyn Fn(IndexId, Notice) + Send + Sync>;

struct Current {
    /// Counts the configurations. What the index of an older one still reports is ignored.
    generation: u64,
    status: StatusLine,
}

pub(super) struct IndexSlot {
    id: IndexId,
    current: Mutex<Current>,
    service: Mutex<Option<Arc<IndexService>>>,
    /// Held while one service gives way to the next, because both write the same file.
    replacing: Mutex<()>,
    is_stopping: Arc<AtomicBool>,
    report: Report,
}

impl IndexSlot {
    pub fn new(id: IndexId, is_stopping: Arc<AtomicBool>, report: Report) -> Arc<Self> {
        Arc::new(Self {
            id,
            current: Mutex::new(Current {
                generation: 0,
                status: StatusLine::IDLE,
            }),
            service: Mutex::default(),
            replacing: Mutex::default(),
            is_stopping,
            report,
        })
    }

    pub fn id(&self) -> IndexId {
        self.id
    }

    pub fn status(&self) -> StatusLine {
        lock(&self.current).status
    }

    pub fn is_enabled(&self) -> bool {
        self.status().state != StatusLine::DISABLED.state
    }

    pub fn service(&self) -> Option<Arc<IndexService>> {
        lock(&self.service).clone()
    }

    #[cfg(not(feature = "release"))]
    pub fn generation(&self) -> u64 {
        lock(&self.current).generation
    }

    /// Starts an index with `config` in place of the old one, or with `None` only ends that.
    /// Waits for nothing.
    pub fn replace(self: &Arc<Self>, config: Option<IndexConfig>) {
        if self.is_stopping() {
            return;
        }
        let generation = self.begin_generation(match config {
            Some(_) => StatusLine::IDLE,
            None => StatusLine::DISABLED,
        });
        if let Some(old) = self.service() {
            // A status callback can outlast the entire replacement that follows this one.
            if self.is_current(generation) {
                old.shutdown();
            }
        }
        let slot = self.clone();
        let thread = std::thread::Builder::new()
            .name("oriel-index-restart".into())
            .spawn(move || slot.finish_replacing(generation, config));
        if let Err(error) = thread {
            self.report_failure(generation, error);
        }
    }

    /// Ends the index together with the program. Waits for nothing.
    pub fn stop(&self) {
        if let Some(service) = self.service() {
            service.shutdown();
        }
    }

    /// A file that is still being written is not waited for: no other index follows.
    pub fn release(&self) {
        if let Some(service) = lock(&self.service).take() {
            service.shutdown();
        }
    }

    fn begin_generation(&self, status: StatusLine) -> u64 {
        let generation = {
            let mut current = lock(&self.current);
            current.generation += 1;
            current.status = status;
            current.generation
        };
        (self.report)(self.id, Notice::StatusChanged);
        generation
    }

    /// Called by the drive worker before it deletes any files or queues any later opens.
    pub fn finish_stop(&self) {
        let _replacing = lock(&self.replacing);
        if !self.is_enabled() {
            self.release_old();
        }
    }

    fn release_old(&self) {
        let old = lock(&self.service).take();
        if let Some(old) = old {
            old.release();
        }
    }

    fn finish_replacing(self: &Arc<Self>, generation: u64, config: Option<IndexConfig>) {
        let _replacing = lock(&self.replacing);
        if !self.is_current(generation) {
            // A newer configuration waits for the lock. It also takes care of the old service.
            return;
        }
        self.release_old();
        if !self.is_current(generation) {
            return;
        }
        let service = config.map(|config| self.start_service(generation, config));
        match service.transpose() {
            Ok(service) => self.keep_if_current(generation, service.map(Arc::new)),
            Err(error) => self.report_failure(generation, error),
        }
    }

    fn start_service(
        self: &Arc<Self>,
        generation: u64,
        config: IndexConfig,
    ) -> io::Result<IndexService> {
        // The service must not keep the slot that owns it.
        let slot = Arc::downgrade(self);
        IndexService::start(config, move |event| {
            if let Some(slot) = slot.upgrade() {
                slot.accept(generation, event);
            }
        })
    }

    fn keep_if_current(&self, generation: u64, service: Option<Arc<IndexService>>) {
        let is_enabled = service.is_some();
        let unused = {
            let mut kept = lock(&self.service);
            if self.is_current(generation) {
                *kept = service;
                None
            } else {
                service
            }
        };
        if let Some(unused) = unused {
            // It may already write the file that the next service is about to read.
            unused.release();
        } else if self.is_current(generation) {
            let notice = Notice::Replaced {
                generation,
                is_enabled,
            };
            (self.report)(self.id, notice);
        }
    }

    fn accept(&self, generation: u64, event: IndexEvent) {
        if let Some(status) = status_after(&event) {
            if self.set_status(generation, status) {
                (self.report)(self.id, Notice::StatusChanged);
            }
        }
        if self.is_current(generation) {
            (self.report)(self.id, Notice::Event(event));
        }
    }

    fn report_failure(&self, generation: u64, error: io::Error) {
        if self.set_status(generation, StatusLine::ERROR) {
            (self.report)(self.id, Notice::StatusChanged);
        }
        (self.report)(self.id, Notice::NotReplaced(error));
    }

    /// Returns whether the status is another one now.
    fn set_status(&self, generation: u64, status: StatusLine) -> bool {
        let mut current = lock(&self.current);
        let counts = current.generation == generation && !self.is_stopping();
        if !counts || current.status == status {
            return false;
        }
        current.status = status;
        true
    }

    fn is_current(&self, generation: u64) -> bool {
        lock(&self.current).generation == generation && !self.is_stopping()
    }

    fn is_stopping(&self) -> bool {
        self.is_stopping.load(Ordering::Acquire)
    }
}

/// `None` if the event says nothing about it.
fn status_after(event: &IndexEvent) -> Option<StatusLine> {
    match event {
        IndexEvent::State(state) => Some(StatusLine {
            state: if state.scanning {
                "building"
            } else if state.ready {
                "ready"
            } else {
                "idle"
            },
            entries: state.entries,
        }),
        IndexEvent::Error => Some(StatusLine::ERROR),
        IndexEvent::Load { .. }
        | IndexEvent::Usn { .. }
        | IndexEvent::Scan { .. }
        | IndexEvent::Save { .. } => None,
    }
}

#[cfg(test)]
impl IndexSlot {
    /// As if the running index had reported it.
    pub(super) fn accept_for_test(&self, event: IndexEvent) {
        let generation = lock(&self.current).generation;
        self.accept(generation, event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::test_root::TestDir;

    #[test]
    fn cleanup_can_finish_a_stop_before_the_replacement_thread_runs() {
        let dir = TestDir::new("imp019-indexes", "finish-stop");
        let slot = IndexSlot::new(IndexId(1), Arc::default(), Arc::new(|_, _| {}));
        let first = slot.begin_generation(StatusLine::IDLE);
        let config = IndexConfig {
            roots: Some(Vec::new()),
            file: dir.path().join("volume.bin"),
            ..Default::default()
        };
        slot.finish_replacing(first, Some(config));
        let old = slot.service().unwrap();
        let stop = slot.begin_generation(StatusLine::DISABLED);
        slot.finish_stop();
        assert!(slot.service().is_none());
        assert!(old.snapshot().is_none());
        slot.finish_replacing(stop, None);
    }

    #[test]
    fn ready_before_installation_still_notifies_search_with_a_snapshot() {
        use super::super::Change;
        use std::{sync::mpsc, time::Duration};

        let dir = TestDir::new("imp019-indexes", "early");
        let config = || IndexConfig {
            roots: Some(Vec::new()),
            file: dir.path().join("early.bin"),
            ..Default::default()
        };
        let (sent, events) = mpsc::channel();
        let report = Arc::new(move |id, notice| sent.send(Change::Index(id, notice)).unwrap());
        let slot = IndexSlot::new(IndexId(1), Arc::default(), report);
        let generation = slot.begin_generation(StatusLine::IDLE);
        let wait_for = |done: fn(&IndexEvent) -> bool| loop {
            let change = events.recv_timeout(Duration::from_secs(120)).unwrap();
            if matches!(change, Change::Index(_, Notice::Event(ref event)) if done(event)) {
                break;
            }
        };
        let first = slot.start_service(generation, config()).unwrap();
        wait_for(|event| matches!(event, IndexEvent::Save { .. }));
        first.release();
        let generation = slot.begin_generation(StatusLine::IDLE);
        let ready = slot.start_service(generation, config()).unwrap();
        wait_for(
            |event| matches!(event, IndexEvent::State(state) if state.ready && state.saves == 0),
        );
        assert!(slot.service().is_none());
        slot.keep_if_current(generation, Some(Arc::new(ready)));
        assert!(events.try_recv().unwrap().affects_search());
        assert!(slot.service().unwrap().snapshot().is_some());
        slot.stop();
    }

    #[test]
    fn a_delayed_shutdown_cannot_stop_a_new_service() {
        use std::{sync::mpsc, time::Duration};

        let dir = TestDir::new("imp019-indexes", "shutdown");
        let (started, waiting) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let paused = Mutex::new(Some(paused));
        let (ready, saved) = mpsc::channel();
        let limit = Duration::from_secs(120);
        let report = Arc::new(move |_, notice| {
            if matches!(notice, Notice::StatusChanged) {
                let first = lock(&paused).take();
                if let Some(first) = first {
                    started.send(()).unwrap();
                    first.recv_timeout(limit).unwrap();
                }
            }
            if matches!(notice, Notice::Event(IndexEvent::Save { .. })) {
                ready.send(()).unwrap();
            }
        });
        let slot = IndexSlot::new(IndexId(1), Arc::default(), report);
        let old = slot.clone();
        let delayed = std::thread::spawn(move || old.replace(None));
        waiting.recv_timeout(limit).unwrap();
        let new = slot.begin_generation(StatusLine::IDLE);
        let config = IndexConfig {
            roots: Some(Vec::new()),
            file: dir.path().join("new.bin"),
            ..Default::default()
        };
        slot.finish_replacing(new, Some(config));
        saved.recv_timeout(limit).unwrap();
        resume.send(()).unwrap();
        delayed.join().unwrap();
        assert!(slot.service().unwrap().snapshot().is_some());
        slot.release();
    }

    #[test]
    fn what_an_older_configuration_reports_is_ignored() {
        let notices: Arc<Mutex<Vec<Notice>>> = Arc::default();
        let log = notices.clone();
        let report: Report = Arc::new(move |_, notice| lock(&log).push(notice));
        let slot = IndexSlot::new(IndexId(1), Arc::default(), report);
        let old = slot.begin_generation(StatusLine::IDLE);
        let new = slot.begin_generation(StatusLine::IDLE);
        lock(&notices).clear();

        slot.accept(old, IndexEvent::Error);
        assert_eq!(slot.status(), StatusLine::IDLE);
        assert!(lock(&notices).is_empty());

        slot.accept(new, IndexEvent::Error);
        assert_eq!(slot.status(), StatusLine::ERROR);
        let notices = lock(&notices);
        assert!(matches!(
            notices[..],
            [Notice::StatusChanged, Notice::Event(IndexEvent::Error)]
        ));
    }

    /// The threads that replace the service can get their turn in any order.
    #[test]
    fn a_configuration_that_comes_late_changes_nothing() {
        let dir = TestDir::new("imp019-indexes", "late");
        let slot = IndexSlot::new(IndexId(1), Arc::default(), Arc::new(|_, _| {}));
        let old = slot.begin_generation(StatusLine::IDLE);
        let new = slot.begin_generation(StatusLine::IDLE);
        let config = IndexConfig {
            roots: Some(Vec::new()),
            file: dir.path().join("late.bin"),
            ..Default::default()
        };
        slot.finish_replacing(new, Some(config));
        let service = slot.service().unwrap();
        let is_kept = || Arc::ptr_eq(&slot.service().unwrap(), &service);

        slot.finish_replacing(old, None);
        assert!(is_kept(), "it was too old from the beginning");
        slot.keep_if_current(old, None);
        assert!(is_kept(), "it became too old while its service started");
        slot.release();
    }
}

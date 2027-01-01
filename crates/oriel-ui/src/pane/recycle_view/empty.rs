use super::*;
use oriel_shell::{BinItem, BinTotals, ItemResult};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

// Even values are idle. A dialog opened before another window emptied the
// bin must never authorize a second empty, even if the first one has finished.
static EMPTY_EPOCH: AtomicU64 = AtomicU64::new(0);

pub(crate) fn emptying() -> bool {
    EMPTY_EPOCH.load(Ordering::Acquire) & 1 != 0
}

pub(crate) struct Emptying {
    worker: Arc<Worker>,
    pub(crate) pane: crate::workspace::PaneId,
    pub(crate) before: Vec<BinItemId>,
    pub(crate) close: Option<usize>,
}

impl Emptying {
    pub(super) fn begin(
        bin: &mut Bin,
        pane: crate::workspace::PaneId,
        items: &[BinItem],
    ) -> Option<Self> {
        let epoch = bin.confirm_epoch;
        if epoch & 1 != 0 {
            return None;
        }
        EMPTY_EPOCH
            .compare_exchange(epoch, epoch + 1, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        Some(Self {
            worker: bin.worker().clone(),
            pane,
            before: items.iter().map(|item| item.id.clone()).collect(),
            close: None,
        })
    }
    pub(super) fn submit(&self, owner: isize) {
        self.worker.service.empty(owner);
    }
    pub(crate) fn elapsed(&self) -> Duration {
        Duration::from_micros(self.worker.empty_us.load(Ordering::Acquire))
    }
    pub(crate) fn verify(&mut self) -> EmptyCheck {
        EmptyCheck::start(
            self.worker.clone(),
            self.pane,
            std::mem::take(&mut self.before),
        )
    }
    // The window retains the service if the initiating tab has gone away.
    pub(crate) fn poll_closed_pane(&self) -> Option<Result<(), BinError>> {
        self.worker.poster.clear();
        self.worker
            .service
            .take_results()
            .into_iter()
            .find_map(|event| {
                if let BinEvent::Emptied(result) = event {
                    Some(result)
                } else {
                    None
                }
            })
    }
}

impl Drop for Emptying {
    fn drop(&mut self) {
        EMPTY_EPOCH.fetch_add(1, Ordering::Release);
    }
}

// The system call has finished. The window can close immediately, but a
// surviving window still needs the actual outcome if the tab was closed.
pub(crate) struct EmptyCheck {
    worker: Arc<Worker>,
    pub(crate) pane: crate::workspace::PaneId,
    before: Vec<BinItemId>,
}

impl EmptyCheck {
    pub(super) fn start(
        worker: Arc<Worker>,
        pane: crate::workspace::PaneId,
        before: Vec<BinItemId>,
    ) -> Self {
        worker.service.enumerate();
        Self {
            worker,
            pane,
            before,
        }
    }

    pub(super) fn outcome(&self, event: &BinEvent) -> Option<bool> {
        match event {
            BinEvent::Listing { items, .. } if items.is_empty() => Some(true),
            BinEvent::Listing { items, .. } => {
                let remaining: HashSet<_> = items.iter().map(|item| &item.id).collect();
                Some(self.before.iter().all(|id| !remaining.contains(id)))
            }
            BinEvent::ListingFailed { error, .. } if *error != BinError::Cancelled => Some(false),
            _ => None,
        }
    }

    pub(crate) fn poll_closed_pane(&self) -> Option<bool> {
        self.worker.poster.clear();
        self.worker
            .service
            .take_results()
            .iter()
            .find_map(|event| self.outcome(event))
    }
}

pub(super) struct Worker {
    pub(super) service: RecycleService,
    empty_us: Arc<AtomicU64>,
    poster: Poster,
}

impl Bin {
    pub(super) fn remember_epoch(&mut self) -> bool {
        self.confirm_epoch = EMPTY_EPOCH.load(Ordering::Acquire);
        self.confirm_epoch & 1 == 0
    }
    pub(super) fn worker(&mut self) -> &Arc<Worker> {
        self.worker.get_or_insert_with(|| {
            let poster = self.poster.clone();
            #[cfg(test)]
            let factory = self.factory.take().expect("inject a test Recycle Bin");
            #[cfg(not(test))]
            let factory = self.factory.take().unwrap_or_else(|| {
                Box::new(|| {
                    oriel_shell::NativeBin::new().map(|b| Box::new(b) as Box<dyn BinBackend>)
                })
            });
            let empty_us = Arc::new(AtomicU64::new(0));
            let elapsed = empty_us.clone();
            let service = RecycleService::start(
                Box::new(move || Ok(Box::new(TimedBin(factory()?, elapsed)))),
                move || poster.post(),
            );
            Arc::new(Worker {
                service,
                empty_us,
                poster: self.poster.clone(),
            })
        })
    }
    pub(super) fn service(&mut self) -> &RecycleService {
        &self.worker().service
    }
}

// Time only the backend call on its STA. Queueing and delayed UI dispatch
// would otherwise be attributed to Windows. Keep the Shell event API intact.
struct TimedBin(Box<dyn BinBackend>, Arc<AtomicU64>);

impl BinBackend for TimedBin {
    fn empty(&mut self, owner: isize) -> Result<(), BinError> {
        let start = Instant::now();
        let result = self.0.empty(owner);
        self.1
            .store(start.elapsed().as_micros() as u64, Ordering::Release);
        result
    }
    fn enumerate(&mut self, cancel: &dyn Fn() -> bool) -> Result<Vec<BinItem>, BinError> {
        self.0.enumerate(cancel)
    }
    fn restore(&mut self, ids: &[BinItemId]) -> Vec<ItemResult> {
        self.0.restore(ids)
    }
    fn delete(&mut self, ids: &[BinItemId]) -> Vec<ItemResult> {
        self.0.delete(ids)
    }
    fn totals(&mut self) -> Result<BinTotals, BinError> {
        self.0.totals()
    }
    fn properties(&mut self, id: &BinItemId, owner: isize) -> Result<(), BinError> {
        self.0.properties(id, owner)
    }
    fn skipped(&self) -> usize {
        self.0.skipped()
    }
}

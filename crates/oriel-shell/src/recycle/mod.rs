//! Recycle Bin requests run in order on one lazy STA. Tests inject a fake backend.
pub(crate) mod native;
use crate::background::{LazyWorker, Mailbox};
pub use native::{query_totals, NativeBin};
use std::{path::PathBuf, sync::Arc, time::Duration};
use windows::Win32::Foundation::E_FAIL;

/// Absolute PIDL bytes, opaque outside this module; never match by display name.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct BinItemId(Arc<[u8]>);
impl BinItemId {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
    /// Opaque ids for fake backends (tests, Dev hooks). `NativeBin` rejects bytes
    /// that are not a well-formed ITEMIDLIST as `Stale`, so such an id can never
    /// reach the Shell.
    #[doc(hidden)]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self(Arc::from(bytes))
    }
    /// True when the bytes form a terminated ITEMIDLIST: a chain of
    /// `cb`-prefixed items (cb ≥ 2) ending in a 2-byte zero terminator exactly
    /// at the end of the buffer.
    pub(crate) fn is_well_formed(&self) -> bool {
        let bytes = &self.0;
        let mut at = 0usize;
        loop {
            let Some(cb) = bytes.get(at..at + 2) else {
                return false;
            };
            let cb = u16::from_le_bytes([cb[0], cb[1]]) as usize;
            if cb == 0 {
                return at + 2 == bytes.len();
            }
            if cb < 2 {
                return false;
            }
            at += cb;
        }
    }
}
#[derive(Clone, Debug)]
pub struct BinItem {
    pub id: BinItemId,
    pub name: String,
    pub original_folder: PathBuf,
    pub deleted: Option<u64>,
    pub size: Option<u64>,
    pub type_text: String,
    pub modified: Option<u64>,
    pub is_folder: bool,
}
impl BinItem {
    pub fn original_path(&self) -> PathBuf {
        self.original_folder.join(&self.name)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinTotals {
    pub bytes: u64,
    pub items: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BinError {
    Unavailable(i32),
    Stale,
    Cancelled,
    Failed(i32),
    Aborted,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemResult {
    pub id: BinItemId,
    pub result: Result<Option<PathBuf>, BinError>,
}

/// Constructed and dropped on the worker; implementations need not be Send.
pub trait BinBackend {
    fn enumerate(&mut self, cancel: &dyn Fn() -> bool) -> Result<Vec<BinItem>, BinError>;
    fn restore(&mut self, ids: &[BinItemId]) -> Vec<ItemResult>;
    fn delete(&mut self, ids: &[BinItemId]) -> Vec<ItemResult>;
    fn empty(&mut self, owner: isize) -> Result<(), BinError>;
    fn totals(&mut self) -> Result<BinTotals, BinError>;
    fn properties(&mut self, id: &BinItemId, owner: isize) -> Result<(), BinError>;
    /// Skips in the most recent enumeration, avoiding any logging of item data.
    fn skipped(&self) -> usize {
        0
    }
}
pub type BinFactory = Box<dyn FnOnce() -> Result<Box<dyn BinBackend>, BinError> + Send>;
#[derive(Debug)]
pub enum BinEvent {
    Listing {
        generation: u64,
        items: Vec<BinItem>,
        skipped: usize,
    },
    ListingFailed {
        generation: u64,
        error: BinError,
    },
    Restored(Vec<ItemResult>),
    Deleted(Vec<ItemResult>),
    Emptied(Result<(), BinError>),
    Totals(Result<BinTotals, BinError>),
    PropertiesFailed(BinError),
}
enum Request {
    Enumerate(u64),
    Restore(Vec<BinItemId>),
    Delete(Vec<BinItemId>),
    Empty(isize),
    Totals,
    Properties(BinItemId, isize),
}
pub struct RecycleService {
    worker: LazyWorker<Request, BinEvent>,
}
impl RecycleService {
    pub fn start(factory: BinFactory, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            worker: LazyWorker::new(
                "oriel-recycle",
                wake,
                Box::new(move |rx, shared| {
                    let apartment = crate::native::Apartment::initialize();
                    let mut backend = apartment
                        .as_ref()
                        .map_err(|e| BinError::Unavailable(e.code().0))
                        .and_then(|_| factory())
                        .map_err(unavailable);
                    while let Some(request) = shared.next(&rx) {
                        shared.push(process(request, &mut backend, &shared));
                    }
                    drop(backend);
                    drop(apartment);
                }),
            ),
        }
    }
    pub fn enumerate(&self) -> u64 {
        self.worker
            .submit(true, Request::Enumerate)
            .unwrap_or_else(|_| {
                let generation = self
                    .worker
                    .shared
                    .generation
                    .load(std::sync::atomic::Ordering::Acquire);
                self.worker.shared.push(vec![BinEvent::ListingFailed {
                    generation,
                    error: BinError::Unavailable(E_FAIL.0),
                }]);
                generation
            })
    }
    fn send(&self, request: Request, mutation: bool) {
        if let Err(request) = self.worker.submit(mutation, |_| request) {
            self.worker.shared.push(process(
                request,
                &mut Err(BinError::Unavailable(E_FAIL.0)),
                &self.worker.shared,
            ));
        }
    }
    pub fn restore(&self, ids: Vec<BinItemId>) {
        self.send(Request::Restore(ids), true);
    }
    pub fn delete(&self, ids: Vec<BinItemId>) {
        self.send(Request::Delete(ids), true);
    }
    /// Publish the outcome on its own. The UI refreshes totals after applying it.
    pub fn empty(&self, owner: isize) {
        self.send(Request::Empty(owner), true);
    }
    pub fn totals(&self) {
        self.send(Request::Totals, false);
    }
    pub fn properties(&self, id: BinItemId, owner: isize) {
        self.send(Request::Properties(id, owner), false);
    }
    pub fn take_results(&self) -> Vec<BinEvent> {
        self.worker.take(|e, g| match e {
            BinEvent::Listing { generation, .. } | BinEvent::ListingFailed { generation, .. } => {
                *generation == g
            }
            _ => true,
        })
    }
    pub fn shutdown(&self, timeout: Duration) -> bool {
        self.worker.shutdown(timeout)
    }
    #[cfg(test)]
    fn is_started(&self) -> bool {
        self.worker.is_started()
    }
}
impl Drop for RecycleService {
    fn drop(&mut self) {
        self.shutdown(Duration::from_millis(100));
    }
}
fn unavailable(error: BinError) -> BinError {
    match error {
        BinError::Unavailable(hr) | BinError::Failed(hr) => BinError::Unavailable(hr),
        _ => BinError::Unavailable(E_FAIL.0),
    }
}
fn failed_items(ids: &[BinItemId], error: &BinError) -> Vec<ItemResult> {
    ids.iter()
        .map(|id| ItemResult {
            id: id.clone(),
            result: Err(error.clone()),
        })
        .collect()
}
/// Per-item `Post*Item` status. Completion statuses — `S_OK` and the copy
/// engine's "done" codes (`S_DONT_PROCESS_CHILDREN` is what a restore of a bin item
/// reports on Windows 11, `S_COLLISIONRESOLVED` / `S_KEEP_BOTH` a renamed restore,
/// `S_ALREADY_DONE`) — pass, and the native backend then verifies the effect (restore:
/// a new file-system item; delete: the bin identity no longer resolves). Skip /
/// cancel are `Aborted`; retry / pending / not-handled and errors are `Failed`.
pub(crate) fn operation_status(status: i32) -> Result<(), BinError> {
    use windows::Win32::UI::Shell::{
        COPYENGINE_E_USER_CANCELLED, COPYENGINE_S_ALREADY_DONE, COPYENGINE_S_COLLISIONRESOLVED,
        COPYENGINE_S_DONT_PROCESS_CHILDREN, COPYENGINE_S_KEEP_BOTH, COPYENGINE_S_USER_IGNORED,
    };
    if status == 0
        || [
            COPYENGINE_S_DONT_PROCESS_CHILDREN.0,
            COPYENGINE_S_COLLISIONRESOLVED.0,
            COPYENGINE_S_KEEP_BOTH.0,
            COPYENGINE_S_ALREADY_DONE.0,
        ]
        .contains(&status)
    {
        Ok(())
    } else if status == COPYENGINE_S_USER_IGNORED.0 || status == COPYENGINE_E_USER_CANCELLED.0 {
        Err(BinError::Aborted)
    } else {
        Err(BinError::Failed(status))
    }
}
fn process(
    request: Request,
    backend: &mut Result<Box<dyn BinBackend>, BinError>,
    shared: &Mailbox<BinEvent>,
) -> Vec<BinEvent> {
    let mut backend = backend.as_mut().map_err(|e| e.clone());
    let mut events = Vec::new();
    let refresh_totals = matches!(request, Request::Restore(_) | Request::Delete(_));
    match request {
        Request::Enumerate(generation) => {
            if !shared.current(generation) {
                return events;
            }
            let result = backend
                .as_mut()
                .map_err(|e| e.clone())
                .and_then(|b| b.enumerate(&|| !shared.current(generation)));
            if shared.current(generation) {
                events.push(match result {
                    Ok(mut items) => {
                        items.sort_by(|a, b| {
                            b.deleted
                                .cmp(&a.deleted)
                                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                        });
                        BinEvent::Listing {
                            generation,
                            items,
                            skipped: backend.as_ref().map_or(0, |b| b.skipped()),
                        }
                    }
                    Err(error) => BinEvent::ListingFailed { generation, error },
                });
            }
        }
        Request::Restore(ids) => events.push(BinEvent::Restored(match &mut backend {
            Ok(b) => b.restore(&ids),
            Err(e) => failed_items(&ids, e),
        })),
        Request::Delete(ids) => events.push(BinEvent::Deleted(match &mut backend {
            Ok(b) => b.delete(&ids),
            Err(e) => failed_items(&ids, e),
        })),
        Request::Empty(owner) => events.push(BinEvent::Emptied(
            backend
                .as_mut()
                .map_err(|e| e.clone())
                .and_then(|b| b.empty(owner)),
        )),
        Request::Totals => events.push(BinEvent::Totals(
            backend
                .as_mut()
                .map_err(|e| e.clone())
                .and_then(|b| b.totals()),
        )),
        Request::Properties(id, owner) => {
            if let Err(e) = backend
                .as_mut()
                .map_err(|e| e.clone())
                .and_then(|b| b.properties(&id, owner))
            {
                events.push(BinEvent::PropertiesFailed(e));
            }
        }
    }
    if refresh_totals {
        events.push(BinEvent::Totals(
            backend
                .as_mut()
                .map_err(|e| e.clone())
                .and_then(|b| b.totals()),
        ));
    }
    events
}

#[cfg(test)]
mod tests;

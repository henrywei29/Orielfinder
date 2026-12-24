//! Home data is progressive: drive roots first, bounded details, then favorites.
mod native;
mod recent;
use crate::background::{LazyWorker, Mailbox};
use oriel_core::settings::{RecentItem, RecentItems};
pub(crate) use recent::directory as recent_directory;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{
    path::PathBuf,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    CdRom,
    Network,
    Other,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriveInfo {
    pub root: PathBuf,
    pub letter: char,
    pub kind: DriveKind,
    pub label: String,
    pub unc: Option<String>,
    pub total: Option<u64>,
    pub free: Option<u64>,
}
impl DriveInfo {
    pub fn usage_percent(&self) -> Option<f32> {
        let total = self.total?;
        let free = self.free?;
        if total == 0 {
            None
        } else {
            Some(
                ((total.saturating_sub(free) as f64 / total as f64 * 1000.0).round() / 10.0) as f32,
            )
        }
    }
}
pub use oriel_core::favorites::QuickFolder;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FavoritesSource {
    QuickAccess,
    KnownFolders,
}
#[derive(Clone, Debug)]
pub struct HomeData {
    pub drives: Vec<DriveInfo>,
    pub favorites: Vec<QuickFolder>,
    pub favorites_source: FavoritesSource,
    /// M8 provider hook; empty until cloud providers are implemented.
    pub cloud: Vec<DriveInfo>,
}
#[derive(Debug)]
pub enum HomeEvent {
    Drives {
        generation: u64,
        drives: Vec<DriveInfo>,
        complete: bool,
        cloud: Vec<DriveInfo>,
    },
    Favorites {
        generation: u64,
        favorites: Vec<QuickFolder>,
        source: FavoritesSource,
    },
}
impl HomeEvent {
    pub fn generation(&self) -> u64 {
        match self {
            Self::Drives { generation, .. } | Self::Favorites { generation, .. } => *generation,
        }
    }
}

pub fn letters_from_mask(mask: u32) -> Vec<char> {
    (0..26)
        .filter(|n| mask & (1 << n) != 0)
        .map(|n| char::from(b'A' + n as u8))
        .collect()
}
pub fn kind_from_drive_type(raw: u32) -> DriveKind {
    match raw {
        2 => DriveKind::Removable,
        3 => DriveKind::Fixed,
        4 => DriveKind::Network,
        5 => DriveKind::CdRom,
        _ => DriveKind::Other,
    }
}
pub(crate) fn filter_pinned(items: Vec<(QuickFolder, Option<bool>)>) -> Vec<QuickFolder> {
    let has_property = items.iter().any(|(_, p)| p.is_some());
    items
        .into_iter()
        .filter(|(_, p)| !has_property || *p == Some(true))
        .map(|(f, _)| f)
        .take(24)
        .collect()
}
fn choose_favorites(
    quick: Result<Vec<QuickFolder>, i32>,
    known: Vec<QuickFolder>,
) -> (Vec<QuickFolder>, FavoritesSource) {
    match quick {
        Ok(items) if !items.is_empty() => (items, FavoritesSource::QuickAccess),
        _ => (known, FavoritesSource::KnownFolders),
    }
}

/// Injectable sources. Created on the worker; no apartment-bound object may be
/// captured by detail tasks, which execute on independent short-lived threads.
pub trait HomeBackend {
    fn drives(&mut self) -> Vec<DriveInfo>;
    fn detail_task(&mut self, drive: DriveInfo) -> Box<dyn FnOnce() -> DriveInfo + Send>;
    fn quick_folders(&mut self) -> Result<Vec<(QuickFolder, Option<bool>)>, i32>;
    fn known_folders(&mut self) -> Vec<QuickFolder>;
}
pub type HomeFactory = Box<dyn FnOnce() -> Box<dyn HomeBackend> + Send>;
enum Request {
    Drives(u64),
    Recent(u64, RecentItems, Box<dyn FnOnce(Vec<RecentItem>) + Send>),
}
pub struct HomeService {
    worker: LazyWorker<Request, HomeEvent>,
    recent_generation: Arc<AtomicU64>,
    favorites: bool,
}
impl HomeService {
    /// No thread or Shell lookup until request(). Wake must be quick/non-panicking.
    pub fn start(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_backend(Box::new(|| Box::new(native::NativeHome)), wake)
    }
    pub fn with_backend(factory: HomeFactory, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_mode(factory, wake, true)
    }
    /// Drive snapshots and details only, with no Quick Access apartment.
    pub fn drives_only(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_mode(Box::new(|| Box::new(native::NativeHome)), wake, false)
    }
    fn with_mode(
        factory: HomeFactory,
        wake: impl Fn() + Send + Sync + 'static,
        favorites: bool,
    ) -> Self {
        let latest = Arc::new(AtomicU64::new(0));
        Self {
            recent_generation: latest.clone(),
            favorites,
            worker: LazyWorker::new(
                "oriel-home",
                wake,
                Box::new(move |rx, shared| {
                    let mut apartment = favorites.then(crate::native::Apartment::initialize);
                    let mut backend = factory();
                    while let Some(request) = shared.next(&rx) {
                        let generation = match request {
                            Request::Drives(g) => g,
                            Request::Recent(g, history, done) => {
                                let current = || {
                                    latest.load(Ordering::Acquire) == g
                                        && !shared.stopped.load(Ordering::Acquire)
                                };
                                if current() {
                                    let sta = apartment
                                        .get_or_insert_with(crate::native::Apartment::initialize);
                                    let items = recent::read(history, sta.is_ok(), &current);
                                    if current() {
                                        done(items);
                                    }
                                }
                                continue;
                            }
                        };
                        load(
                            generation,
                            &mut *backend,
                            &shared,
                            apartment.as_ref().filter(|_| favorites).map(Result::is_ok),
                        );
                    }
                    drop(backend);
                    drop(apartment);
                }),
            ),
        }
    }
    pub fn request(&self) -> u64 {
        self.worker
            .submit(true, Request::Drives)
            .unwrap_or_else(|_| {
                let generation = self
                    .worker
                    .shared
                    .generation
                    .load(std::sync::atomic::Ordering::Acquire);
                // Thread exhaustion degrades to empty data rather than silent waiting.
                let mut events = vec![
                    HomeEvent::Drives {
                        generation,
                        drives: Vec::new(),
                        complete: false,
                        cloud: Vec::new(),
                    },
                    HomeEvent::Drives {
                        generation,
                        drives: Vec::new(),
                        complete: true,
                        cloud: Vec::new(),
                    },
                ];
                if self.favorites {
                    events.push(HomeEvent::Favorites {
                        generation,
                        favorites: Vec::new(),
                        source: FavoritesSource::KnownFolders,
                    });
                }
                self.worker.shared.push(events);
                generation
            })
    }
    /// Independent of drive generation so activation cannot cancel in-flight drive details.
    pub fn request_recent(
        &self,
        history: RecentItems,
        done: impl FnOnce(Vec<RecentItem>) + Send + 'static,
    ) {
        let g = self
            .recent_generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        let _ = self
            .worker
            .submit(false, |_| Request::Recent(g, history, Box::new(done)));
    }
    pub fn take_results(&self) -> Vec<HomeEvent> {
        self.worker.take(|event, g| event.generation() == g)
    }
    pub fn shutdown(&self, timeout: Duration) -> bool {
        self.worker.shutdown(timeout)
    }
}
impl Drop for HomeService {
    fn drop(&mut self) {
        self.shutdown(Duration::from_millis(100));
    }
}
fn publish(shared: &Mailbox<HomeEvent>, generation: u64, event: HomeEvent) {
    if shared.current(generation) {
        shared.push(vec![event]);
    }
}
fn load(
    generation: u64,
    backend: &mut dyn HomeBackend,
    shared: &Arc<Mailbox<HomeEvent>>,
    com: Option<bool>,
) {
    if !shared.current(generation) {
        return;
    }
    let mut drives = backend.drives();
    drives.sort_by_key(|d| d.letter);
    publish(
        shared,
        generation,
        HomeEvent::Drives {
            generation,
            drives: drives.clone(),
            complete: false,
            cloud: Vec::new(),
        },
    );
    let (tx, rx) = mpsc::channel();
    let deadline = Instant::now() + Duration::from_millis(1500);
    let mut pending = 0;
    for (index, drive) in drives.iter().cloned().enumerate() {
        if !shared.current(generation) {
            return;
        }
        let task = backend.detail_task(drive);
        let tx = tx.clone();
        if std::thread::Builder::new()
            .name("oriel-drive-details".into())
            .spawn(move || {
                let detail = task();
                let _ = tx.send((index, detail));
            })
            .is_ok()
        {
            pending += 1;
        }
    }
    drop(tx);
    while pending > 0 && shared.current(generation) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match rx.recv_timeout(remaining.min(Duration::from_millis(10))) {
            Ok((index, detail)) => {
                if let Some(drive) = drives.get_mut(index) {
                    *drive = detail;
                }
                pending -= 1;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => crate::background::pump(),
        }
    }
    if !shared.current(generation) {
        return;
    }
    publish(
        shared,
        generation,
        HomeEvent::Drives {
            generation,
            drives,
            complete: true,
            cloud: Vec::new(),
        },
    );
    let Some(com) = com else { return };
    let quick = if com {
        backend.quick_folders().map(filter_pinned)
    } else {
        Err(windows::Win32::Foundation::E_FAIL.0)
    };
    if !shared.current(generation) {
        return;
    }
    let known = if quick.as_ref().is_ok_and(|q| !q.is_empty()) {
        Vec::new()
    } else {
        backend.known_folders()
    };
    let (favorites, source) = choose_favorites(quick, known);
    publish(
        shared,
        generation,
        HomeEvent::Favorites {
            generation,
            favorites,
            source,
        },
    );
}

#[cfg(test)]
mod tests;

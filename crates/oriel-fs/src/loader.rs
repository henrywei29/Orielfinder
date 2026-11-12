use crate::{
    cache::capture_is_fresh, directory_mtime, path::path_key, read_folder, sort_entries,
    CancellationToken, FolderCache, FolderListing, FsError, SortOrder,
};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc, Arc, Mutex,
};
use std::time::{SystemTime, UNIX_EPOCH};

/// Same epoch/unit as Win32 FILETIME; sampled on the worker before any read.
fn capture_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|now| {
            now.as_secs()
                .checked_add(11_644_473_600)?
                .checked_mul(10_000_000)?
                .checked_add(u64::from(now.subsec_nanos() / 100))
        })
        .unwrap_or(0) // Invalid/out-of-range clock: conservative cache misses.
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LoadOptions {
    pub show_hidden: bool,
    pub sort: SortOrder,
}

#[derive(Debug)]
pub struct LoadResult {
    pub generation: u64,
    pub path: PathBuf,
    pub listing: Result<Arc<FolderListing>, FsError>,
    pub from_cache: bool,
}
#[derive(Debug)]
pub struct LoadTicket {
    pub generation: u64,
    /// Already-loaded current folder; no freshness I/O or callback on this path.
    /// F5 / watcher / setting changes must explicitly invalidate or force a refresh.
    pub immediate: Option<Arc<FolderListing>>,
}
struct Request {
    generation: u64,
    path: PathBuf,
    options: LoadOptions,
    cancel: CancellationToken,
}
enum Command {
    Load(Request),
    Invalidate(PathBuf),
}
struct Loaded {
    generation: u64,
    key: Vec<u16>,
    options: LoadOptions,
    listing: Arc<FolderListing>,
    captured_at: u64,
}

/// Single background loader; callback executes on that worker and should only
/// enqueue/post a UI wake-up. No Win32 UI dependency is needed here. UI code must
/// still discard stale generations (a request can race the callback).
pub struct FolderLoader {
    tx: mpsc::Sender<Command>,
    generation: Arc<AtomicU64>,
    current: CancellationToken,
    loaded: Arc<Mutex<Option<Loaded>>>,
    min_generation: u64,
}
impl FolderLoader {
    pub fn new(callback: impl Fn(LoadResult) + Send + 'static) -> io::Result<Self> {
        Self::spawn(callback, read_folder)
    }
    fn spawn(
        callback: impl Fn(LoadResult) + Send + 'static,
        read: impl Fn(&Path, bool, &CancellationToken) -> Result<Option<FolderListing>, FsError>
            + Send
            + 'static,
    ) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let latest = Arc::clone(&generation);
        let loaded = Arc::new(Mutex::new(None));
        let snapshot = Arc::clone(&loaded);
        // Intentionally detached: a synchronous filesystem call on a disconnected
        // share cannot be joined within the app's <=200 ms shutdown budget.
        std::thread::Builder::new()
            .name("fs-loader".into())
            .spawn(move || {
                let mut cache = FolderCache::default();
                while let Ok(command) = rx.recv() {
                    let mut pending = None;
                    process_command(command, &mut pending, &mut cache);
                    while let Ok(command) = rx.try_recv() {
                        process_command(command, &mut pending, &mut cache);
                    }
                    let Some(req) = pending else {
                        continue;
                    };
                    if req.cancel.is_cancelled() {
                        continue;
                    }
                    let captured_at = capture_time();
                    let result = load(&req, &mut cache, &read, captured_at);
                    if req.cancel.is_cancelled() || latest.load(Ordering::Acquire) != req.generation
                    {
                        continue;
                    }
                    if let Some((listing, from_cache)) = result {
                        if let Ok(listing) = &listing {
                            if let Ok(mut slot) = snapshot.lock() {
                                *slot = Some(Loaded {
                                    generation: req.generation,
                                    key: path_key(&req.path),
                                    options: req.options,
                                    listing: Arc::clone(listing),
                                    captured_at,
                                });
                            }
                        }
                        callback(LoadResult {
                            generation: req.generation,
                            path: req.path,
                            listing,
                            from_cache,
                        });
                    }
                }
            })?;
        Ok(Self {
            tx,
            generation,
            current: CancellationToken::default(),
            loaded,
            min_generation: 0,
        })
    }

    /// Nonblocking: no filesystem calls, waits, or worker joins. `try_lock` is
    /// deliberately used for the optional in-memory immediate snapshot.
    pub fn request(
        &mut self,
        path: PathBuf,
        options: LoadOptions,
        force_refresh: bool,
    ) -> io::Result<LoadTicket> {
        if force_refresh {
            self.invalidate(&path)?;
        }
        self.current.cancel();
        self.current = CancellationToken::default();
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let key = path_key(&path);
        let immediate = if force_refresh {
            None
        } else {
            self.loaded.try_lock().ok().and_then(|mut slot| {
                slot.as_mut()
                    .filter(|s| {
                        s.generation >= self.min_generation
                            && s.generation.checked_add(1) == Some(generation)
                            && s.key == key
                            && s.options == options
                            && capture_is_fresh(s.captured_at, s.listing.directory_mtime)
                    })
                    .map(|s| {
                        s.generation = generation;
                        Arc::clone(&s.listing)
                    })
            })
        };
        if immediate.is_none() {
            self.tx
                .send(Command::Load(Request {
                    generation,
                    path,
                    options,
                    cancel: self.current.clone(),
                }))
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "folder loader stopped"))?;
        }
        Ok(LoadTicket {
            generation,
            immediate,
        })
    }
    pub fn invalidate(&mut self, path: &Path) -> io::Result<()> {
        // A stale in-flight request must never republish a just-invalidated snapshot.
        self.current.cancel();
        self.current = CancellationToken::default();
        // Logical invalidation never needs the snapshot mutex. A worker that
        // raced cancellation may still publish, but its generation is too old.
        self.min_generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.tx
            .send(Command::Invalidate(path.to_owned()))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "folder loader stopped"))
    }
    pub fn cancel(&mut self) {
        self.current.cancel();
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}
impl Drop for FolderLoader {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn process_command(command: Command, pending: &mut Option<Request>, cache: &mut FolderCache) {
    match command {
        Command::Load(request) => {
            *pending = Some(request);
        }
        Command::Invalidate(path) => cache.invalidate(&path),
    }
}
fn load(
    request: &Request,
    cache: &mut FolderCache,
    read: &impl Fn(&Path, bool, &CancellationToken) -> Result<Option<FolderListing>, FsError>,
    captured_at: u64,
) -> Option<(Result<Arc<FolderListing>, FsError>, bool)> {
    let fresh = match directory_mtime(&request.path) {
        Ok(time) => time,
        Err(error) => {
            cache.invalidate(&request.path);
            return Some((Err(error), false));
        }
    };
    if request.cancel.is_cancelled() {
        return None;
    }
    let cached = cache.get(&request.path, request.options.show_hidden, fresh);
    let from_cache = cached.is_some();
    let listing = match cached {
        Some(listing) => listing,
        None => match read(&request.path, request.options.show_hidden, &request.cancel) {
            Ok(Some(listing)) => {
                let listing = Arc::new(listing);
                cache.insert(
                    &request.path,
                    request.options.show_hidden,
                    Arc::clone(&listing),
                    captured_at,
                );
                listing
            }
            Ok(None) => return None,
            Err(error) => return Some((Err(error), false)),
        },
    };
    if request.options.sort == SortOrder::default() {
        return Some((Ok(listing), from_cache));
    }
    let mut entries = listing.entries.clone();
    if let Err(error) = sort_entries(&mut entries, request.options.sort) {
        return Some((Err(error), from_cache));
    }
    Some((
        Ok(Arc::new(FolderListing {
            entries,
            directory_mtime: listing.directory_mtime,
            timings: listing.timings,
        })),
        from_cache,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn immediate_snapshot_rejects_racy_capture_and_intervening_requests() {
        for racy in [false, true] {
            let mut loader = FolderLoader::new(|_| {}).unwrap();
            let path = PathBuf::from("D:\\snapshot-fixture-not-enumerated-on-ui");
            *loader.loaded.lock().unwrap() = Some(Loaded {
                generation: 0,
                key: path_key(&path),
                options: LoadOptions::default(),
                listing: Arc::new(FolderListing {
                    entries: vec![],
                    directory_mtime: 42,
                    timings: Default::default(),
                }),
                captured_at: 42 + crate::RACY_MARGIN - u64::from(racy),
            });
            assert_eq!(
                loader
                    .request(path.clone(), LoadOptions::default(), false)
                    .unwrap()
                    .immediate
                    .is_some(),
                !racy
            );
            if !racy {
                assert!(loader
                    .request(path.clone(), LoadOptions::default(), false)
                    .unwrap()
                    .immediate
                    .is_some());
                // An intervening failed/cancelled navigation cannot revive this
                // no-I/O snapshot; the worker must check directory freshness.
                loader
                    .request(
                        PathBuf::from("D:\\different-missing-fixture"),
                        LoadOptions::default(),
                        false,
                    )
                    .unwrap();
                assert!(loader
                    .request(path, LoadOptions::default(), false)
                    .unwrap()
                    .immediate
                    .is_none());
            }
        }
    }

    #[test]
    fn invalidation_cannot_return_a_snapshot_while_worker_holds_its_lock() {
        let mut loader = FolderLoader::new(|_| {}).unwrap();
        let path = PathBuf::from("D:\\obsolete");
        let listing = Arc::new(FolderListing {
            entries: Vec::new(),
            directory_mtime: 0,
            timings: Default::default(),
        });
        let shared = Arc::clone(&loader.loaded);
        let mut guard = shared.lock().unwrap();
        *guard = Some(Loaded {
            generation: 0,
            key: path_key(&path),
            options: LoadOptions::default(),
            listing,
            captured_at: 0,
        });
        loader.invalidate(&path).unwrap();
        drop(guard);
        assert!(loader
            .request(path, LoadOptions::default(), false)
            .unwrap()
            .immediate
            .is_none());
    }

    #[test]
    fn caller_and_drop_do_not_wait_for_blocked_worker() {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (exited_tx, exited_rx) = mpsc::channel();
        let mut loader = FolderLoader::spawn(
            |_| {},
            move |_, _, _| {
                entered_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                exited_tx.send(()).unwrap();
                Ok(None)
            },
        )
        .unwrap();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        loader
            .request(path.clone(), LoadOptions::default(), false)
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let start = Instant::now();
        loader.request(path, LoadOptions::default(), true).unwrap();
        drop(loader);
        assert!(start.elapsed() < Duration::from_millis(200));
        release_tx.send(()).unwrap();
        exited_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    }

    #[test]
    fn cancelled_generation_is_never_published_and_queue_serves_latest_only() {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();
        let calls = Arc::new(AtomicU64::new(0));
        let worker_calls = Arc::clone(&calls);
        let mut loader = FolderLoader::spawn(
            move |r| {
                result_tx.send(r).unwrap();
            },
            move |_, _, _| {
                if worker_calls.fetch_add(1, Ordering::AcqRel) == 0 {
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                }
                Ok(Some(FolderListing {
                    entries: Vec::new(),
                    directory_mtime: 0,
                    timings: Default::default(),
                }))
            },
        )
        .unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        loader
            .request(root.join("src"), LoadOptions::default(), false)
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        for _ in 0..50 {
            loader
                .request(root.join("tests"), LoadOptions::default(), false)
                .unwrap();
        }
        let latest = loader
            .request(root.join("examples"), LoadOptions::default(), false)
            .unwrap();
        release_tx.send(()).unwrap();
        let result = result_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(result.generation, latest.generation);
        assert_eq!(result.path, root.join("examples"));
        assert_eq!(calls.load(Ordering::Acquire), 2);
        result.listing.unwrap();
    }
}

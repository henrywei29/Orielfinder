use super::*;
use crate::views::miller::{Miller, Target, VisibleColumns};
use oriel_fs::{CancellationToken, FolderListing, FsError, RACY_MARGIN};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Condvar, Mutex},
};

type Queue = Arc<(Mutex<VecDeque<Job>>, Condvar)>;
struct Job {
    target: Target,
    path: PathBuf,
    cancel: CancellationToken,
    cached: Option<Count>,
    id: u64,
}
#[derive(Clone, Copy)]
struct Count {
    mtime: u64,
    captured: u64,
    count: usize,
}
enum Value {
    Listing(Result<Arc<FolderListing>, FsError>),
    Count(Option<Count>),
}
type CountKey = (Vec<u16>, bool);

pub(in crate::pane) struct Work {
    poster: shell::Poster,
    queue: Queue,
    shutdown: CancellationToken,
    sender: mpsc::Sender<(Target, u64, PathBuf, Value)>,
    results: mpsc::Receiver<(Target, u64, PathBuf, Value)>,
    next_id: u64,
    started: bool,
    running: HashMap<Target, (u64, CancellationToken)>,
    counted: HashSet<Target>,
    counts: HashMap<CountKey, Count>,
    plan: Option<VisibleColumns>,
}

impl Work {
    pub(super) fn new(wake: crate::workspace::Wake) -> Self {
        let (sender, results) = mpsc::channel();
        Self {
            poster: shell::Poster::for_pane(wake, WM_MILLER),
            queue: Arc::default(),
            shutdown: CancellationToken::default(),
            sender,
            results,
            next_id: 0,
            started: false,
            running: HashMap::new(),
            counted: HashSet::new(),
            counts: HashMap::new(),
            plan: None,
        }
    }

    fn start(&mut self, diag: &SharedDiagnostics) {
        self.started = true;
        for index in 0..2 {
            let queue = self.queue.clone();
            let shutdown = self.shutdown.clone();
            let sender = self.sender.clone();
            let poster = self.poster.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("miller-{index}"))
                .spawn(move || {
                    let (lock, available) = &*queue;
                    loop {
                        let Ok(guard) = lock.lock() else { return };
                        let Ok(mut jobs) = available
                            .wait_while(guard, |jobs| jobs.is_empty() && !shutdown.is_cancelled())
                        else {
                            return;
                        };
                        if shutdown.is_cancelled() {
                            return;
                        }
                        let Some(job) = jobs.pop_front() else {
                            continue;
                        };
                        drop(jobs);
                        let value = match job.target {
                            Target::Listing(_) => {
                                let listing = if let Some(l) =
                                    oriel_core::location::VirtualLocation::from_path(&job.path)
                                {
                                    if l.kind() == oriel_core::location::LocationKind::Archive {
                                        oriel_fs::archive::ensure_registered();
                                    }
                                    oriel_fs::route::Registry::shared().list(
                                        &l,
                                        oriel_fs::LoadOptions {
                                            show_hidden: true,
                                            ..Default::default()
                                        },
                                        &job.cancel,
                                        job.id,
                                    )
                                } else {
                                    oriel_fs::read_folder(&job.path, true, &job.cancel)
                                };
                                match listing {
                                    Ok(Some(listing)) => Value::Listing(Ok(Arc::new(listing))),
                                    Ok(None) => continue,
                                    Err(e) => Value::Listing(Err(e)),
                                }
                            }
                            Target::Count(_, _, _, hidden) => {
                                Value::Count(read_count(&job, hidden))
                            }
                        };
                        if !job.cancel.is_cancelled() {
                            if sender.send((job.target, job.id, job.path, value)).is_err() {
                                return;
                            }
                            poster.post();
                        }
                    }
                });
            if let Err(e) = spawned {
                error(diag, &format!("Miller worker: {e}"));
            }
        }
    }

    pub(in crate::pane) fn cancel(&mut self) {
        self.plan = None;
        self.counted.clear();
        for (_, (_, cancel)) in self.running.drain() {
            cancel.cancel();
        }
        if let Ok(mut jobs) = self.queue.0.lock() {
            jobs.clear();
        }
    }

    pub(in crate::pane) fn invalidate_counts(&mut self) {
        self.plan = None;
        self.counted.clear();
        self.counts.clear();
        // The next plan retires obsolete listings by generation.
        self.running.retain(|target, (_, cancel)| {
            if matches!(target, Target::Count(..)) {
                cancel.cancel();
                return false;
            }
            true
        });
    }

    pub(super) fn plan(
        &mut self,
        view: &mut Miller,
        model: &FolderModel,
        diag: &SharedDiagnostics,
    ) {
        let plan = view.visible_columns(model);
        if self.plan.as_ref() == Some(&plan) {
            return;
        }
        self.plan = Some(plan);
        let requests: Vec<_> = view.listing_jobs().chain(view.count_jobs(model)).collect();
        let desired: HashSet<_> = requests.iter().map(|(target, _)| target.clone()).collect();
        self.counted.retain(|target| desired.contains(target));
        self.running.retain(|target, (_, cancel)| {
            let keep = desired.contains(target);
            if !keep {
                cancel.cancel();
            }
            keep
        });
        if requests.is_empty() {
            return;
        }
        if !self.started {
            self.start(diag);
        }
        if let Ok(mut jobs) = self.queue.0.lock() {
            jobs.retain(|job| !job.cancel.is_cancelled());
            for (target, path) in requests {
                if self.counted.contains(&target) || self.running.contains_key(&target) {
                    continue;
                }
                let cancel = CancellationToken::default();
                let cached = match target {
                    Target::Count(_, _, _, hidden) => {
                        self.counts.get(&(key(&path), hidden)).copied()
                    }
                    Target::Listing(_) => None,
                };
                self.next_id += 1;
                let id = self.next_id;
                self.running.insert(target.clone(), (id, cancel.clone()));
                jobs.push_back(Job {
                    target,
                    path,
                    cancel,
                    cached,
                    id,
                });
            }
            self.queue.1.notify_all();
        }
    }

    pub(super) fn poll(&mut self, view: &mut Miller, model: &FolderModel) -> bool {
        self.poster.clear();
        let mut changed = false;
        for (target, id, path, value) in self.results.try_iter() {
            if !self
                .running
                .get(&target)
                .is_some_and(|(current, _)| *current == id)
            {
                continue;
            }
            self.running.remove(&target);
            match (target, value) {
                (Target::Listing(generation), Value::Listing(listing)) => {
                    if view.set_column_listing(generation, listing) {
                        changed = true;
                        self.plan = None;
                    }
                }
                (Target::Count(generation, text, id, hidden), Value::Count(count)) => {
                    self.counted
                        .insert(Target::Count(generation, text, id, hidden));
                    if let Some(count) = count {
                        if self.counts.len() >= 1024 {
                            self.counts.clear();
                        }
                        self.counts.insert((key(&path), hidden), count);
                    }
                    changed |= view.set_child_count(
                        model,
                        generation,
                        text,
                        id,
                        hidden,
                        count.map(|c| c.count),
                    );
                }
                _ => {}
            }
        }
        changed
    }
}

#[test]
fn watch_invalidation_keeps_running_listings_but_cancels_counts() {
    let mut work = Work::new(crate::workspace::test_wake());
    let listing = CancellationToken::default();
    let count = CancellationToken::default();
    work.running
        .insert(Target::Listing(1), (1, listing.clone()));
    work.running
        .insert(Target::Count(2, 1, 0, false), (2, count.clone()));
    work.invalidate_counts();
    assert!(!listing.is_cancelled());
    assert!(work.running.contains_key(&Target::Listing(1)));
    assert!(count.is_cancelled());
    assert_eq!(work.running.len(), 1);
}

impl Drop for Work {
    fn drop(&mut self) {
        self.cancel();
        if let Ok(_jobs) = self.queue.0.lock() {
            self.shutdown.cancel();
            self.queue.1.notify_all();
        }
    }
}

fn read_count(job: &Job, hidden: bool) -> Option<Count> {
    // FILETIME units, using the same conservative cache freshness rule as the loader.
    let captured = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos()
        / 100;
    let captured = u64::try_from(captured)
        .ok()?
        .checked_add(116_444_736_000_000_000)?;
    let mtime = oriel_fs::directory_mtime(&job.path).ok()?;
    if let Some(cache) = job.cached.filter(|c| {
        c.mtime == mtime
            && mtime
                .checked_add(RACY_MARGIN)
                .is_some_and(|safe| c.captured >= safe)
    }) {
        return Some(cache);
    }
    let count = oriel_fs::count_children(&job.path, hidden, &job.cancel).ok()??;
    Some(Count {
        mtime,
        captured,
        count,
    })
}

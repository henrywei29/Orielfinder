use super::*;
use crate::{enumerate::scan, CancellationToken, WatchEvent, Watcher};
use std::{
    collections::{HashSet, VecDeque},
    io,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    sync::{mpsc, Mutex, RwLock},
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives},
        System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL},
    },
};

pub type IdleCheck = Arc<dyn Fn() -> bool + Send + Sync>;
pub struct IndexConfig {
    pub roots: Option<Vec<PathBuf>>,
    pub excluded: Vec<PathBuf>,
    pub file: PathBuf,
    pub idle_check: IdleCheck,
}
#[derive(Clone, Debug, Default)]
pub struct IndexState {
    pub ready: bool,
    pub scanning: bool,
    pub entries: usize,
    pub dirs: usize,
    pub distinct: usize,
    pub roots: usize,
    pub loads: usize,
    pub usn_runs: usize,
    pub usn_fallback: bool,
    pub saves: usize,
}
#[derive(Debug)]
pub enum IndexEvent {
    /// State transitions wake consumers; an idle service needs no UI polling timer.
    State(IndexState),
    Error,
    Load {
        ms: f64,
        status: LoadStatus,
        entries: usize,
        dirs: usize,
        distinct: usize,
        bytes: usize,
    },
    Usn {
        ms: f64,
        volume: PathBuf,
        records: usize,
        dirty_dirs: usize,
        fallback: bool,
    },
    Scan {
        ms: f64,
        entries: usize,
        dirs: usize,
        threads: usize,
        hdd_gated: bool,
    },
    Save {
        ms: f64,
        entries: usize,
        bytes: usize,
    },
}
enum Command {
    Stop,
    Rebuild,
    Save,
    Dirty(Vec<PathBuf>),
}
struct Shared {
    snapshot: RwLock<Option<Arc<IndexSnapshot>>>,
    state: Mutex<IndexState>,
    stop: CancellationToken,
    disk_io: Mutex<()>,
}
pub struct IndexService {
    shared: Arc<Shared>,
    tx: mpsc::Sender<Command>,
}
impl IndexService {
    pub fn start(
        config: IndexConfig,
        report: impl Fn(IndexEvent) + Send + 'static,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            snapshot: Default::default(),
            state: Default::default(),
            stop: Default::default(),
            disk_io: Mutex::new(()),
        });
        let (tx, rx) = mpsc::channel();
        let owner = shared.clone();
        let notify = tx.clone();
        thread::Builder::new()
            .name("name-index".into())
            .spawn(move || run(config, &owner, notify, rx, report))?;
        Ok(Self { shared, tx })
    }
    pub fn snapshot(&self) -> Option<Arc<IndexSnapshot>> {
        if self.shared.stop.is_cancelled() {
            return None;
        }
        self.shared.snapshot.try_read().ok()?.clone()
    }
    pub fn is_root_covered(&self, p: &Path) -> bool {
        self.snapshot().is_some_and(|s| s.is_root_covered(p))
    }
    pub fn state(&self) -> IndexState {
        self.shared.state.lock().unwrap().clone()
    }
    pub fn rebuild(&self) {
        let _ = self.tx.send(Command::Rebuild);
    }
    pub fn save(&self) {
        let _ = self.tx.send(Command::Save);
    }
    pub fn shutdown(&self) {
        self.shared.stop.cancel();
        let _ = self.tx.send(Command::Stop);
    }

    /// Cancel scans, then finish any current local file operation. No scanner is joined.
    pub fn release(&self) {
        self.shutdown();
        let _io = self
            .shared
            .disk_io
            .lock()
            .unwrap_or_else(|e| e.into_inner());
    }
}
impl Drop for IndexService {
    fn drop(&mut self) {
        self.shutdown()
    }
}

#[cfg(test)]
mod release_tests {
    use super::*;

    #[test]
    fn release_abandons_a_delayed_scan_without_a_late_save() {
        let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../build/m87-tmp")
            .join(format!("r2-index-release-{}.bin", std::process::id()));
        let shared = Arc::new(Shared {
            snapshot: Default::default(),
            state: Default::default(),
            stop: Default::default(),
            disk_io: Mutex::new(()),
        });
        let (tx, rx) = mpsc::channel();
        let service = IndexService {
            shared: shared.clone(),
            tx: tx.clone(),
        };
        let (loaded, observed) = mpsc::channel();
        let (resume, delayed) = mpsc::channel();
        let path = file.clone();
        let worker = thread::spawn(move || {
            run(
                IndexConfig {
                    roots: Some(vec![]),
                    excluded: vec![],
                    file: path,
                    idle_check: Arc::new(|| false),
                },
                &shared,
                tx,
                rx,
                move |event| {
                    if matches!(event, IndexEvent::Load { .. }) {
                        loaded.send(()).unwrap();
                        delayed.recv_timeout(Duration::from_secs(5)).unwrap();
                    }
                },
            )
        });
        observed.recv_timeout(Duration::from_secs(5)).unwrap();
        let before = Instant::now();
        service.release();
        let elapsed = before.elapsed();
        resume.send(()).unwrap();
        worker.join().unwrap(); // Test-owned scan has now been explicitly unblocked.
        assert!(elapsed < Duration::from_millis(100));
        assert!(
            !file.exists(),
            "a stopped scan wrote the next instance's index"
        );
    }
}
fn below_normal() {
    // SAFETY: current thread pseudo-handle is valid for the synchronous priority change.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}
fn drive_type(root: &Path) -> u32 {
    let wide: Vec<_> = root.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: a live NUL-terminated drive root is passed to the synchronous query.
    unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) }
}
fn roots(config: &IndexConfig) -> Vec<PathBuf> {
    let mut roots = config.roots.clone().unwrap_or_else(|| {
        // SAFETY: no pointers or caller-owned handles.
        let mask = unsafe { GetLogicalDrives() };
        let mut paths = Vec::new();
        for i in 0..26 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let p = PathBuf::from(format!("{}:\\", (b'A' + i) as char));
            if drive_type(&p) == 3 {
                paths.push(p);
            }
        }
        paths.extend(std::env::var_os("USERPROFILE").map(PathBuf::from));
        paths
    });
    roots.sort_by_key(|p| p.components().count());
    let mut chosen: Vec<PathBuf> = Vec::new();
    for p in roots {
        if crate::is_local_drive_path(&p)
            && p.ancestors()
                .last()
                .is_some_and(|root| matches!(drive_type(root), 2 | 3 | 5 | 6))
            && p.ancestors().all(safe_directory)
            && p.is_absolute()
            && !skipped(&p, &config.excluded)
            && !chosen.iter().any(|c| key(&p).starts_with(key(c)))
        {
            chosen.push(p);
        }
    }
    chosen
}
fn safe_directory(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
}
pub(super) fn wait_idle(gated: bool, idle: &IdleCheck, token: &CancellationToken) -> bool {
    while gated && !token.is_cancelled() && !idle() {
        thread::sleep(Duration::from_millis(40));
    }
    !token.is_cancelled()
}
struct Item {
    name: String,
    flags: u8,
    extra: u32,
    size: u64,
    ticks: u64,
    id: Option<FileId>,
}
#[derive(Clone)]
struct Job {
    entry: u32,
    path: PathBuf,
    gated: bool,
}
fn listing(job: &Job, config: &IndexConfig, token: &CancellationToken) -> Option<Vec<Item>> {
    if !wait_idle(job.gated, &config.idle_check, token) || !safe_directory(&job.path) {
        return None;
    }
    let mut rows = Vec::new();
    let mut seen = 0usize;
    let ok = scan(&job.path, true, token, |name, data| {
        seen += 1;
        if seen.is_multiple_of(256) && !wait_idle(job.gated, &config.idle_check, token) {
            return;
        }
        let Ok(name) = String::from_utf16(name) else {
            return;
        };
        let p = job.path.join(&name);
        let dir = data.dwFileAttributes & 16 != 0;
        let reparse = data.dwFileAttributes & 0x400 != 0;
        if (dir && skipped(&p, &config.excluded))
            || p == config.file
            || p == config.file.with_extension("tmp")
            || config.excluded.iter().any(|e| key(&p).starts_with(e))
        {
            return;
        }
        let id = (dir && !reparse).then(|| journal::file_id(&p)).flatten();
        let flags = (u8::from(dir) * DIR)
            | (u8::from(reparse) * REPARSE)
            | (u8::from(data.dwFileAttributes & 2 != 0) * HIDDEN)
            | (u8::from(data.dwFileAttributes & 32 != 0) * ARCHIVE);
        rows.push(Item {
            name,
            extra: data.dwFileAttributes & !(16 | 2 | 32 | 0x400),
            flags,
            size: (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow),
            ticks: (u64::from(data.ftLastWriteTime.dwHighDateTime) << 32)
                | u64::from(data.ftLastWriteTime.dwLowDateTime),
            id,
        });
    })
    .ok()?;
    ok.then_some(rows)
}
fn threads() -> usize {
    thread::available_parallelism().map_or(4, |n| n.get().clamp(4, 8))
}
struct Pool {
    tx: mpsc::Sender<Job>,
    rx: mpsc::Receiver<(Job, Option<Vec<Item>>)>,
}
impl Pool {
    fn new(config: Arc<IndexConfig>, token: CancellationToken) -> io::Result<Self> {
        let (tx, input) = mpsc::channel::<Job>();
        let input = Arc::new(Mutex::new(input));
        let (output, rx) = mpsc::channel();
        for i in 0..threads() {
            let (jobs, results, c, t) =
                (input.clone(), output.clone(), config.clone(), token.clone());
            thread::Builder::new()
                .name(format!("index-scan-{i}"))
                .spawn(move || {
                    below_normal();
                    while !t.is_cancelled() {
                        let job = jobs.lock().unwrap().recv();
                        let Ok(job) = job else { break };
                        let rows = listing(&job, &c, &t);
                        if results.send((job, rows)).is_err() {
                            break;
                        }
                    }
                })?;
        }
        Ok(Self { tx, rx })
    }
    fn refresh(&self, s: &mut IndexSnapshot, initial: Vec<Job>, token: &CancellationToken) {
        if initial.is_empty() {
            return;
        }
        let mut queue = VecDeque::from(initial);
        let mut old: HashMap<u32, Vec<u32>> = HashMap::new();
        let dirty: HashSet<_> = queue.iter().map(|j| j.entry).collect();
        for (i, &p) in s.parent.iter().enumerate() {
            if s.flags[i] & DEAD == 0 && dirty.contains(&p) {
                old.entry(p).or_default().push(i as u32);
            }
        }
        let mut pending = 0;
        let limit = threads() * 2;
        while (!queue.is_empty() || pending > 0) && !token.is_cancelled() {
            while pending < limit {
                let Some(job) = queue.pop_front() else { break };
                if self.tx.send(job).is_err() {
                    return;
                }
                pending += 1;
            }
            let Ok((job, rows)) = self.rx.recv() else {
                return;
            };
            pending -= 1;
            if rows.is_none() {
                s.flags[job.entry as usize] |= UNREADABLE;
            } else {
                s.flags[job.entry as usize] &= !UNREADABLE;
            }
            let prior = old.remove(&job.entry).unwrap_or_default();
            let mut retained = HashSet::new();
            for item in rows.unwrap_or_default() {
                if let Some(existing) = item.id.and_then(|k| s.ids.get(&k)).copied() {
                    let i = existing as usize;
                    if s.parent[i] == job.entry && s.flags[i] & DEAD == 0 && s.text(i) == item.name
                    {
                        s.flags[i] = item.flags | (s.flags[i] & UNREADABLE);
                        if item.extra != 0 {
                            s.extra_attrs.insert(existing, item.extra);
                        } else {
                            s.extra_attrs.remove(&existing);
                        }
                        s.modified_ticks[i] = item.ticks;
                        retained.insert(existing);
                        continue;
                    }
                }
                let id = s.push(job.entry, &item.name, item.flags, item.size, item.ticks);
                if item.extra != 0 {
                    s.extra_attrs.insert(id, item.extra);
                }
                if let Some(fid) = item.id {
                    s.ids.insert(fid, id);
                }
                if item.flags & (DIR | REPARSE) == DIR {
                    queue.push_back(Job {
                        entry: id,
                        path: job.path.join(item.name),
                        gated: job.gated,
                    });
                }
            }
            for id in prior {
                if !retained.contains(&id) {
                    s.flags[id as usize] |= DEAD;
                }
            }
        }
    }
}
fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}
fn run(
    mut config: IndexConfig,
    shared: &Shared,
    tx: mpsc::Sender<Command>,
    rx: mpsc::Receiver<Command>,
    report: impl Fn(IndexEvent),
) {
    below_normal();
    config.excluded = config.excluded.iter().map(|p| key(p)).collect();
    let paths = roots(&config);
    let config = Arc::new(config);
    let mut watchers = Vec::new();
    for root in &paths {
        let (base, tx, c) = (root.clone(), tx.clone(), config.clone());
        let (armed, ack) = mpsc::sync_channel(1);
        if let Ok(w) = Watcher::start_with_scope(
            root.clone(),
            move |event| {
                let cmd = match event {
                    WatchEvent::Ready => {
                        let _ = armed.try_send(());
                        return;
                    }
                    WatchEvent::Failed {
                        abandoned: true, ..
                    } => {
                        let _ = armed.try_send(());
                        return;
                    }
                    WatchEvent::Reload => Command::Rebuild,
                    WatchEvent::Changes(changes) => {
                        let dirs: HashSet<_> = changes
                            .into_iter()
                            .map(|e| base.join(e.name))
                            .filter(|p| {
                                p != &c.file
                                    && *p != c.file.with_extension("tmp")
                                    && !skipped(p, &c.excluded)
                            })
                            .filter_map(|p| p.parent().map(Path::to_owned))
                            .collect();
                        if dirs.is_empty() {
                            return;
                        }
                        Command::Dirty(dirs.into_iter().collect())
                    }
                    _ => return,
                };
                let _ = tx.send(cmd);
            },
            true,
        ) {
            // Arm before choosing the USN cursor or enumerating a non-journal volume.
            while let Err(mpsc::RecvTimeoutError::Timeout) =
                ack.recv_timeout(Duration::from_millis(40))
            {
                if shared.stop.is_cancelled() {
                    return;
                }
            }
            watchers.push(w);
        }
    }
    let start = Instant::now();
    let (status, loaded, bytes) = {
        let _io = shared.disk_io.lock().unwrap_or_else(|e| e.into_inner());
        if shared.stop.is_cancelled() {
            return;
        }
        disk::load(&config.file)
    };
    let mut s = loaded.unwrap_or_default();
    report(IndexEvent::Load {
        ms: ms(start),
        status,
        entries: s.flags.len(),
        dirs: s.directories.len(),
        distinct: s.strings.len(),
        bytes,
    });
    let mut rebuild = status != LoadStatus::Ok
        || !s.roots.iter().map(|r| &r.path).eq(paths.iter())
        || s.excluded != config.excluded;
    let gates: HashMap<_, _> = paths
        .iter()
        .filter_map(|p| p.ancestors().last())
        .map(|p| (p.to_owned(), journal::seek_penalty(p)))
        .collect();
    let gated = |p: &Path| {
        p.ancestors()
            .last()
            .and_then(|v| gates.get(v))
            .copied()
            .unwrap_or(false)
    };
    let mut dirty = HashSet::new();
    {
        let mut st = shared.state.lock().unwrap();
        st.scanning = true;
        st.loads += 1;
    }
    report(IndexEvent::State(shared.state.lock().unwrap().clone()));
    if !rebuild {
        let dirs = s.directory_paths();
        let mut volumes: HashMap<PathBuf, Vec<usize>> = HashMap::new();
        for (i, r) in s.roots.iter().enumerate() {
            volumes.entry(r.volume.clone()).or_default().push(i);
        }
        for (volume, indices) in volumes {
            let start = Instant::now();
            let mut cursor = s.roots[indices[0]].clone();
            let valid = indices.iter().all(|i| {
                let root = &s.roots[*i];
                cursor.next = cursor.next.min(root.next);
                root.journal == cursor.journal
                    && root.serial == cursor.serial
                    && journal::file_id(&root.path).and_then(|id| s.ids.get(&id))
                        == Some(&root.entry)
            });
            let delta = valid
                .then(|| journal::delta(&s, &cursor, &shared.stop))
                .flatten();
            let (count, n, fallback) = match delta {
                Some((end, count, ids)) => {
                    let n = ids.len();
                    dirty.extend(ids.iter().filter_map(|v| dirs.get(v).cloned()));
                    for i in indices {
                        s.roots[i].next = end;
                    }
                    (count, n, false)
                }
                None => {
                    rebuild = true;
                    (0, 0, true)
                }
            };
            report(IndexEvent::Usn {
                ms: ms(start),
                volume,
                records: count,
                dirty_dirs: n,
                fallback,
            });
            let mut st = shared.state.lock().unwrap();
            st.usn_runs += 1;
            st.usn_fallback |= fallback;
        }
    }
    let Ok(pool) = Pool::new(config.clone(), shared.stop.clone()) else {
        report(IndexEvent::Error);
        return;
    };
    let mut published = Arc::new(s);
    let mut save = true;
    while !shared.stop.is_cancelled() {
        if rebuild || !dirty.is_empty() {
            shared.state.lock().unwrap().scanning = true;
            report(IndexEvent::State(shared.state.lock().unwrap().clone()));
            let start = Instant::now();
            let mut jobs = Vec::new();
            if rebuild {
                published = Arc::new(IndexSnapshot {
                    excluded: config.excluded.clone(),
                    ..Default::default()
                });
            }
            let s = Arc::make_mut(&mut published);
            if rebuild {
                for p in &paths {
                    let volume = p.ancestors().last().unwrap_or(p).to_owned();
                    let (journal, _, next) = journal::cursor(&volume).unwrap_or_default();
                    let entry = s.push(ROOT, "", DIR, 0, 0);
                    let fid = journal::file_id(p);
                    if let Some(id) = fid {
                        s.ids.insert(id, entry);
                    }
                    s.roots.push(Root {
                        path: p.clone(),
                        entry,
                        volume,
                        serial: fid.map_or(0, |f| f.volume),
                        journal,
                        next,
                    });
                    jobs.push(Job {
                        entry,
                        path: p.clone(),
                        gated: gated(p),
                    });
                }
            } else {
                for path in &dirty {
                    if let Some(&entry) = s.directories.get(&key(path)) {
                        jobs.push(Job {
                            entry,
                            path: path.clone(),
                            gated: gated(path),
                        });
                    }
                }
            }
            pool.refresh(s, jobs, &shared.stop);
            if shared.stop.is_cancelled() {
                return;
            }
            s.compact();
            s.reindex();
            if rebuild {
                report(IndexEvent::Scan {
                    ms: ms(start),
                    entries: s.flags.len(),
                    dirs: s.directories.len(),
                    threads: threads(),
                    hdd_gated: gates.values().any(|v| *v),
                });
            }
            save = true;
            rebuild = false;
            dirty.clear();
        }
        if save {
            let s = published.as_ref();
            let start = Instant::now();
            let saved = {
                let _io = shared.disk_io.lock().unwrap_or_else(|e| e.into_inner());
                if shared.stop.is_cancelled() {
                    return;
                }
                disk::save(&config.file, s)
            };
            let failed = saved.is_err();
            if let Ok(bytes) = saved {
                report(IndexEvent::Save {
                    ms: ms(start),
                    entries: s.flags.len(),
                    bytes,
                });
                shared.state.lock().unwrap().saves += 1;
            }
            let old = shared.snapshot.write().unwrap().replace(published.clone());
            drop(old);
            let entries = s.alive().into_iter().filter(|x| *x).count();
            let mut st = shared.state.lock().unwrap();
            st.ready = true;
            st.scanning = false;
            st.entries = entries;
            st.dirs = s.directories.len();
            st.distinct = s.strings.len();
            st.roots = s.roots.len();
            let state = st.clone();
            drop(st);
            if failed {
                report(IndexEvent::Error);
            } else {
                report(IndexEvent::State(state));
            }
            save = false;
        }
        let Ok(mut command) = rx.recv() else { return };
        let until = Instant::now() + Duration::from_secs(1);
        loop {
            match command {
                Command::Stop => return,
                Command::Save => {
                    save = true;
                    break;
                }
                Command::Rebuild => {
                    rebuild = true;
                    break;
                }
                Command::Dirty(paths) => dirty.extend(paths),
            }
            if Instant::now() >= until {
                break;
            }
            let Ok(next) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) else {
                break;
            };
            command = next;
            if shared.stop.is_cancelled() {
                return;
            }
        }
    }
}

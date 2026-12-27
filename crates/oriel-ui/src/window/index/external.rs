//! A single worker orders drive probes with changes of settings. A window never waits for a disk.

use super::cache::Kind;
use super::{cache, lock, plan, Indexes, INDEXES};
use oriel_fs::index::{
    drives::{self, Drive, DriveFolders, Scope, Volume},
    IndexConfig, IndexUpdates,
};
use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc, LazyLock, Mutex},
    time::{Duration, Instant, SystemTime},
};

pub(super) struct Options {
    pub enabled: bool,
    pub include_external: bool,
    pub protect: fn(&Volume) -> Option<oriel_fs::index::ProtectRead>,
    pub directory: PathBuf,
    pub main: IndexConfig,
}

impl Options {
    fn stop_previous(&self, indexes: &Indexes, keep_late: bool) {
        if !self.enabled {
            indexes.replace_main(None);
        }
        indexes.remove_drives(keep_late);
    }

    fn same_main(&self, other: &Self) -> bool {
        self.enabled == other.enabled
            && self.main.roots == other.main.roots
            && self.main.excluded == other.main.excluded
            && self.main.file == other.main.file
    }

    fn same_drives(&self, other: &Self) -> bool {
        self.same_main(other) && self.include_external == other.include_external
    }

    fn config(&self, kind: Kind, drive: &Volume) -> IndexConfig {
        IndexConfig {
            roots: Some(drive.folders.clone()),
            excluded: self.main.excluded.clone(),
            file: self.directory.join(kind.name(drive.serial)),
            updates: IndexUpdates::OnRequest,
            idle_check: self.main.idle_check.clone(),
            refresh_on_start: true,
            protect_read: (self.protect)(drive),
            ..Default::default()
        }
    }

    fn scope(&self, drives: &[Drive]) -> Scope {
        drives::scope(
            drives,
            self.main.roots.as_deref(),
            &self.main.excluded,
            self.include_external,
        )
    }
}

enum Request {
    Configure {
        options: Arc<Options>,
        keep_late: bool,
    },
    Device,
    Search,
}

static DRIVES: LazyLock<Controller> =
    LazyLock::new(|| Controller::start(INDEXES.clone(), drives::connected, drives::volume_serial));

struct Controller {
    current: Arc<Mutex<Option<Arc<Options>>>>,
    indexes: Arc<Indexes>,
    send: mpsc::Sender<Request>,
}

impl Controller {
    fn start(
        indexes: Arc<Indexes>,
        enumerate: impl Fn(Option<&[PathBuf]>) -> Option<Vec<Drive>> + Send + 'static,
        read_serial: impl Fn(&Path) -> Option<u32> + Send + 'static,
    ) -> Self {
        let (send, receive) = mpsc::channel();
        let current = Arc::new(Mutex::new(None));
        let latest = current.clone();
        let services = indexes.clone();
        let _ = std::thread::Builder::new()
            .name("oriel-index-drives".into())
            .spawn(move || run(&services, &latest, receive, enumerate, read_serial));
        Self {
            current,
            indexes,
            send,
        }
    }

    fn configure(&self, options: Options) {
        let mut current = lock(&self.current);
        // Only the shares may have changed. That is no reason to read the drives again.
        if current
            .as_ref()
            .is_some_and(|old| old.same_drives(&options))
        {
            return;
        }
        let options = Arc::new(options);
        // The UI and the worker must keep exactly the same slots, even for queued switches.
        let keep_late = current.as_ref().is_some_and(|old| old.same_main(&options));
        options.stop_previous(&self.indexes, keep_late);
        *current = Some(options.clone());
        let _ = self.send.send(Request::Configure { options, keep_late });
    }
}

pub(super) fn configure(options: Options) {
    DRIVES.configure(options);
}

pub(in crate::window) fn drives_changed() {
    let _ = DRIVES.send.send(Request::Device);
}

pub(in crate::window) fn search_opened() {
    let _ = DRIVES.send.send(Request::Search);
}

/// Even without device or search events, renew connected caches and expire stale ones daily.
const CACHE_MAINTENANCE_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

fn run(
    indexes: &Indexes,
    latest: &Mutex<Option<Arc<Options>>>,
    receive: mpsc::Receiver<Request>,
    enumerate: impl Fn(Option<&[PathBuf]>) -> Option<Vec<Drive>>,
    read_serial: impl Fn(&Path) -> Option<u32>,
) {
    let mut worker = Worker::default();
    let mut configured = None;
    loop {
        let request = match receive.recv_timeout(CACHE_MAINTENANCE_INTERVAL) {
            Ok(request) => request,
            Err(mpsc::RecvTimeoutError::Timeout) => Request::Device,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        if let Request::Configure { options, keep_late } = &request {
            worker.reconfigure(indexes, options, *keep_late);
            configured = Some(options.clone());
        }
        if let Some(options) = &configured {
            worker.check_drives(indexes, latest, options, &request, &enumerate, &read_serial);
        }
    }
}

#[derive(Default)]
struct Worker {
    main: Option<Arc<Options>>,
    // A main rescan follows paths, so a replacement at the same letter belongs here too.
    // Serials only prevent a clone at another letter from writing a conflicting late file.
    main_roots: Vec<Volume>,
    connected: plan::Volumes,
}

fn is_current(latest: &Option<Arc<Options>>, options: &Arc<Options>) -> bool {
    latest.as_ref().is_some_and(|o| Arc::ptr_eq(o, options))
}

impl Worker {
    fn check_drives(
        &mut self,
        indexes: &Indexes,
        latest: &Mutex<Option<Arc<Options>>>,
        options: &Arc<Options>,
        request: &Request,
        enumerate: impl FnOnce(Option<&[PathBuf]>) -> Option<Vec<Drive>>,
        read_serial: impl Fn(&Path) -> Option<u32>,
    ) {
        // A disabled or superseded configuration only needs its queued cleanup.
        if !options.enabled || !is_current(&lock(latest), options) {
            return;
        }
        // An unknown drive list cannot justify replacing any service.
        let Some(drives) = enumerate(options.main.roots.as_deref()) else {
            return;
        };
        // Settings can change while Windows is identifying the buses.
        if !is_current(&lock(latest), options) {
            return;
        }
        let scope = options.scope(&drives);
        // Reading the serial may wake a sleeping disk. Never hold the settings lock here.
        let Some(late) = self.prepare_internal(indexes, latest, options, scope.main, &read_serial)
        else {
            return;
        };

        // The main service can already answer while an external disk wakes up.
        let mut volumes: Vec<_> = late.into_iter().map(|d| (Kind::Late, d)).collect();
        let external = scope
            .external
            .into_iter()
            .filter(|folders| !self.in_main(&folders.root))
            .filter_map(|folders| folders.identify_external(&read_serial));
        volumes.extend(external.map(|drive| (Kind::External, drive)));
        {
            // A switch-off during a slow serial read must not bring the drives back.
            let current = lock(latest);
            if !is_current(&current, options) {
                return;
            }
            self.update_drives(
                indexes,
                options,
                volumes,
                matches!(request, Request::Search),
            );
        }
        cache::maintain(
            &options.directory,
            &self.connected,
            false,
            SystemTime::now(),
        );
    }

    fn prepare_internal(
        &mut self,
        indexes: &Indexes,
        latest: &Mutex<Option<Arc<Options>>>,
        options: &Arc<Options>,
        folders: Vec<DriveFolders>,
        read_serial: impl Fn(&Path) -> Option<u32>,
    ) -> Option<Vec<Volume>> {
        let first_start = self.main.is_none();
        let settings_changed = self
            .main
            .as_ref()
            .is_some_and(|old| !old.same_main(options));
        let (main, late) = if first_start {
            let internal = read_main_drives(indexes, folders, read_serial);
            internal.into_iter().partition(|drive| {
                let file = options.directory.join(Kind::Late.name(drive.serial));
                !file.is_file()
            })
        } else if settings_changed {
            (read_main_drives(indexes, folders, read_serial), Vec::new())
        } else {
            return Some(self.late_drives(folders, read_serial));
        };

        if !self.start_main(indexes, latest, options, main) {
            return None;
        }
        if settings_changed {
            for drive in &self.main_roots {
                if !is_current(&lock(latest), options) {
                    return None;
                }
                cache::remove_late(&options.directory, drive.serial);
            }
        }
        Some(late)
    }

    fn in_main(&self, root: &Path) -> bool {
        self.main_roots.iter().any(|drive| drive.root == root)
    }

    fn main_has_serial(&self, serial: u32) -> bool {
        self.main_roots.iter().any(|drive| drive.serial == serial)
    }

    fn late_drives(
        &self,
        folders: Vec<DriveFolders>,
        read_serial: impl Fn(&Path) -> Option<u32>,
    ) -> Vec<Volume> {
        folders
            .into_iter()
            .filter(|drive| !self.in_main(&drive.root))
            .filter_map(|drive| drive.identify(&read_serial))
            .filter(|drive| !self.main_has_serial(drive.serial))
            .collect()
    }

    fn reconfigure(&mut self, indexes: &Indexes, options: &Options, keep_late: bool) {
        self.connected
            .retain(|(kind, _), _| keep_late && *kind == Kind::Late);
        if !options.enabled {
            self.main = None;
        }
        if !options.include_external {
            // Even a superseded switch-off must run. This queue is the only source of
            // subsequent opens, and each slot first finishes releasing its previous writer.
            indexes.finish_drive_stops(Kind::External);
            cache::maintain(&options.directory, &self.connected, true, SystemTime::now());
        }
    }

    fn start_main(
        &mut self,
        indexes: &Indexes,
        latest: &Mutex<Option<Arc<Options>>>,
        options: &Arc<Options>,
        drives: Vec<Volume>,
    ) -> bool {
        let mut main = options.main.clone();
        main.roots = Some(drives.iter().flat_map(|d| d.folders.clone()).collect());
        let current = lock(latest);
        if !is_current(&current, options) {
            return false;
        }
        indexes.replace_main(Some(main));
        self.main_roots = drives;
        self.main = Some(options.clone());
        true
    }

    fn update_drives(
        &mut self,
        indexes: &Indexes,
        options: &Options,
        volumes: Vec<(Kind, Volume)>,
        search: bool,
    ) {
        let changes = plan::changes(&self.connected, volumes);
        for (kind, serial) in changes.remove {
            indexes.remove(&kind.name(serial));
            self.connected.remove(&(kind, serial));
        }
        if search {
            self.refresh_old(indexes);
        }
        for (kind, drive) in changes.add {
            indexes.add(&kind.name(drive.serial), options.config(kind, &drive));
            self.connected.insert((kind, drive.serial), drive);
        }
    }

    fn refresh_old(&self, indexes: &Indexes) {
        for &(kind, serial) in self.connected.keys() {
            let slot = indexes.slot_named(&kind.name(serial));
            if let Some(service) = slot.service() {
                let state = service.state();
                if !state.scanning && due(state.last_scan, Instant::now()) {
                    service.refresh();
                }
            }
        }
    }
}

fn read_main_drives(
    indexes: &Indexes,
    folders: Vec<DriveFolders>,
    read_serial: impl Fn(&Path) -> Option<u32>,
) -> Vec<Volume> {
    // A previous writer must finish before checking or deleting its saved file.
    indexes.finish_drive_stops(Kind::Late);
    folders
        .into_iter()
        .filter_map(|drive| drive.identify(&read_serial))
        .collect()
}

fn due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|end| now.duration_since(end) > Duration::from_secs(600))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_refresh_is_due_only_after_ten_minutes() {
        let end = Instant::now();
        assert!(due(None, end));
        assert!(!due(Some(end), end + Duration::from_secs(600)));
        assert!(due(Some(end), end + Duration::from_secs(601)));
    }

    mod lifecycle;
}

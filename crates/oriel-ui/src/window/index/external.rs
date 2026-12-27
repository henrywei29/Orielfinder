//! A single worker orders drive probes with changes of settings. A window never waits for a disk.

use super::{cache, lock, plan, Indexes, INDEXES};
use oriel_fs::index::{
    drives::{self, Drive, ExternalFolders, Scope, Volume},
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
    fn stop_previous(&self, indexes: &Indexes) {
        if !self.enabled {
            indexes.replace_main(None);
        }
        indexes.remove_drives();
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

    fn config(&self, drive: &Volume) -> IndexConfig {
        IndexConfig {
            roots: Some(drive.folders.clone()),
            excluded: self.main.excluded.clone(),
            file: self.directory.join(cache::name(drive.serial)),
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
    Configure(Arc<Options>),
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
        options.stop_previous(&self.indexes);
        *current = Some(options.clone());
        let _ = self.send.send(Request::Configure(options));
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
        if let Request::Configure(options) = &request {
            worker.reconfigure(indexes, options);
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
        let Some(external) = self.discover_and_start_main(indexes, latest, options, enumerate)
        else {
            return;
        };
        // Reading the serial may wake a sleeping disk. Never hold the settings lock here.
        let volumes = external
            .into_iter()
            .filter_map(|drive| drive.identify(&read_serial))
            .collect();
        {
            // A switch-off during a slow serial read must not bring the drives back.
            let current = lock(latest);
            if !is_current(&current, options) {
                return;
            }
            self.update_external(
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

    fn discover_and_start_main(
        &mut self,
        indexes: &Indexes,
        latest: &Mutex<Option<Arc<Options>>>,
        options: &Arc<Options>,
        enumerate: impl FnOnce(Option<&[PathBuf]>) -> Option<Vec<Drive>>,
    ) -> Option<Vec<ExternalFolders>> {
        // A disabled or superseded configuration only needs its queued cleanup.
        if !options.enabled || !is_current(&lock(latest), options) {
            return None;
        }
        let needs_main = self.main.as_ref().is_none_or(|old| !old.same_main(options));
        // With the main service running and external drives off, no device can change the set.
        if !needs_main && !options.include_external {
            return None;
        }
        // An unknown drive list cannot justify replacing any service.
        let drives = enumerate(options.main.roots.as_deref())?;
        let scope = options.scope(&drives);
        // Settings can change while Windows is identifying the buses.
        let current = lock(latest);
        if !is_current(&current, options) {
            return None;
        }
        if needs_main {
            self.start_main(indexes, options, scope.main);
        }
        Some(scope.external)
    }

    fn reconfigure(&mut self, indexes: &Indexes, options: &Options) {
        self.connected.clear();
        if !options.enabled {
            self.main = None;
        }
        if !options.include_external {
            // Even a superseded switch-off must run. This queue is the only source of
            // subsequent opens, and each slot first finishes releasing its previous writer.
            indexes.finish_drive_stops();
            cache::maintain(&options.directory, &self.connected, true, SystemTime::now());
        }
    }

    fn start_main(&mut self, indexes: &Indexes, options: &Arc<Options>, roots: Vec<PathBuf>) {
        let mut main = options.main.clone();
        main.roots = Some(roots);
        indexes.replace_main(Some(main));
        self.main = Some(options.clone());
    }

    fn update_external(
        &mut self,
        indexes: &Indexes,
        options: &Options,
        volumes: Vec<Volume>,
        search: bool,
    ) {
        let changes = plan::changes(&self.connected, volumes);
        for serial in changes.remove {
            indexes.remove(&cache::name(serial));
            self.connected.remove(&serial);
        }
        if search {
            self.refresh_old(indexes);
        }
        for drive in changes.add {
            indexes.add(&cache::name(drive.serial), options.config(&drive));
            self.connected.insert(drive.serial, drive);
        }
    }

    fn refresh_old(&self, indexes: &Indexes) {
        for serial in self.connected.keys() {
            let slot = indexes.slot_named(&cache::name(*serial));
            if let Some(service) = slot.service() {
                let state = service.state();
                if !state.scanning && due(state.last_scan, Instant::now()) {
                    service.refresh();
                }
            }
        }
    }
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

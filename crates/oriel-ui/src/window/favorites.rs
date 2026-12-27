//! One serialized Shell queue per process. HWND messages carry no borrowed data.
use super::{hub, AppPaths, WM_APP};
use oriel_core::{
    favorites::{
        apply_saved_order, parse_snapshot, path_key, same_entries, save_snapshot, QuickFolder,
    },
    settings::SettingsStore,
};
use oriel_shell::quick_access::{change, KnownFolder, QuickAccessBackend, Worker};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::Instant,
};

pub(super) const WM_FAVORITES: u32 = WM_APP + 71;
#[derive(Clone, Default)]
pub(crate) struct View {
    pub items: Arc<Vec<QuickFolder>>,
    pub known: Arc<Vec<(KnownFolder, PathBuf)>>,
    pub error: Option<(u64, String)>,
    pub version: u64,
    pub icons: Arc<std::collections::HashMap<PathBuf, Option<oriel_shell::IconBitmap>>>,
    icon_epoch: u64,
    reading: bool,
    stopped: bool,
    /// A user reorder/pin still needs persistence; imported preferences are already saved.
    order_dirty: bool,
    snapshot: Option<Arc<SnapshotPaint>>,
}
struct SnapshotPaint {
    start: Instant,
    painted: AtomicBool,
}

impl View {
    fn apply_saved_preference(&mut self, order: &[PathBuf]) -> bool {
        let mut items = self.items.as_ref().clone();
        apply_saved_order(&mut items, order);
        self.order_dirty = false;
        if same_entries(&self.items, &items) {
            return false;
        }
        self.items = Arc::new(items);
        self.snapshot = None;
        true
    }
    pub(crate) fn snapshot_pending(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|s| !s.painted.load(Ordering::Relaxed))
    }

    pub(crate) fn first_snapshot_paint_ms(&self) -> Option<u128> {
        let s = self.snapshot.as_ref()?;
        (!s.painted.swap(true, Ordering::Relaxed)).then(|| s.start.elapsed().as_millis())
    }
}
pub(crate) fn kind(known: &[(KnownFolder, PathBuf)], path: &Path) -> Option<KnownFolder> {
    if known.is_empty() {
        return None;
    }
    let key = path_key(path);
    known
        .iter()
        .find(|(_, p)| path_key(p) == key)
        .map(|(k, _)| *k)
}

struct Coordinator {
    worker: Worker,
    state: Arc<Mutex<View>>,
    store: SettingsStore,
    file: PathBuf,
}
static ACTIVE: Mutex<Option<Coordinator>> = Mutex::new(None);
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
pub(crate) fn view() -> View {
    lock(&ACTIVE)
        .as_ref()
        .map(|c| lock(&c.state).clone())
        .unwrap_or_default()
}
pub(crate) fn contains(path: &Path) -> bool {
    let key = path_key(path);
    view().items.iter().any(|f| path_key(&f.path) == key)
}
fn report(state: &Mutex<View>, msg: String) {
    let mut s = lock(state);
    let id = s.error.as_ref().map_or(1, |(id, _)| id + 1);
    s.error = Some((id, msg));
    drop(s);
    hub::favorites_changed();
}
fn live(backend: &mut dyn QuickAccessBackend, state: &Mutex<View>) -> Vec<QuickFolder> {
    let start = Instant::now();
    let (items, source) = match backend.pinned() {
        Ok(v) if !v.is_empty() => (v, "quick_access"),
        other => {
            if let Err(e) = other {
                report(state, e);
            }
            (backend.defaults(), "known_folders")
        }
    };
    hub::hub_event(
        "favorites_read",
        &[
            ("ms", &start.elapsed().as_millis().to_string()),
            ("count", &items.len().to_string()),
            ("source", source),
        ],
    );
    items
}
fn persist_order(store: &SettingsStore, items: &[QuickFolder]) -> std::io::Result<()> {
    store.save_favorites_order(&items.iter().map(|f| f.path.clone()).collect::<Vec<_>>())
}
fn persist(state: &Mutex<View>, file: &Path, rows: &[QuickFolder], store: Option<&SettingsStore>) {
    let mut state_lock = lock(state);
    if state_lock.stopped {
        return;
    }
    let write_order = state_lock.order_dirty && store.is_some();
    let result = store
        .filter(|_| write_order)
        .map_or(Ok(()), |store| persist_order(store, rows))
        .and_then(|()| save_snapshot(file, rows));
    if result.is_ok() && write_order {
        state_lock.order_dirty = false;
    }
    drop(state_lock);
    if let Err(e) = result {
        report(state, e.to_string());
    }
}
fn publish(
    state: &Mutex<View>,
    version: u64,
    file: &Path,
    items: Vec<QuickFolder>,
    explicit: bool,
    store: &SettingsStore,
) {
    let mut s = lock(state);
    if s.stopped || s.version != version {
        return;
    }
    s.reading = false;
    let different = !same_entries(&s.items, &items);
    if different {
        s.snapshot = None;
        s.items = Arc::new(items);
    }
    let rows = s.items.clone();
    drop(s);
    if different {
        hub::favorites_changed();
    }
    if different || explicit {
        persist(state, file, &rows, explicit.then_some(store));
    }
}
pub(super) fn start(paths: &AppPaths, store: &SettingsStore) -> Result<(), String> {
    let mut active = lock(&ACTIVE);
    if active.is_some() {
        return Ok(());
    }
    let started = Instant::now();
    let worker = Worker::start().map_err(|e| e.to_string())?;
    let state = Arc::new(Mutex::new(View {
        reading: true,
        ..Default::default()
    }));
    let file = paths.favorites_snapshot();
    let c = Coordinator {
        worker,
        state: state.clone(),
        file: file.clone(),
        store: store.clone(),
    };
    let store = store.clone();
    c.worker.submit(move |backend| {
        let start = Instant::now();
        let cached = {
            let s = lock(&state);
            if s.stopped {
                return;
            }
            std::fs::read_to_string(&file)
                .ok()
                .and_then(|s| parse_snapshot(&s))
        };
        hub::hub_event(
            "favorites_snapshot",
            &[
                ("ms", &start.elapsed().as_millis().to_string()),
                ("count", &cached.as_ref().map_or(0, Vec::len).to_string()),
            ],
        );
        let known = Arc::new(backend.known());
        {
            let mut s = lock(&state);
            s.known = known;
            if let Some(items) = cached.filter(|v| s.version == 0 && !v.is_empty()) {
                s.snapshot = Some(Arc::new(SnapshotPaint {
                    start: started,
                    painted: AtomicBool::new(false),
                }));
                s.items = Arc::new(items);
            }
        }
        hub::favorites_changed();
        let mut items = live(backend, &state);
        apply_saved_order(&mut items, &store.favorites_order());
        publish(&state, 0, &file, items, false, &store);
    })?;
    *active = Some(c);
    Ok(())
}
/// Decode/reorder on the existing worker; every window is notified from its cache.
/// Do not write the preference back: a backup may include paths not currently pinned.
pub(super) fn apply_saved_preference() {
    let active = lock(&ACTIVE);
    let Some(c) = active.as_ref() else {
        return;
    };
    let version = {
        let mut s = lock(&c.state);
        s.order_dirty = false;
        s.version
    };
    if c.store.favorites_order().is_empty() {
        // Back to the order of Windows, which has to be read again.
        drop(active);
        refresh();
        return;
    }
    let (state, store) = (c.state.clone(), c.store.clone());
    if c.worker
        .submit(move |_| {
            let order = store.favorites_order();
            let mut s = lock(&state);
            if s.stopped || s.version != version {
                return;
            }
            let changed = s.apply_saved_preference(&order);
            drop(s);
            if changed {
                hub::favorites_changed();
            }
        })
        .is_err()
    {
        hub::hub_event("favorites_settings_error", &[("kind", "worker")]);
    }
}
pub(crate) fn refresh() {
    let active = lock(&ACTIVE);
    let Some(c) = active.as_ref() else { return };
    let version = {
        let mut s = lock(&c.state);
        s.reading = true;
        s.version
    };
    let (state, store, file) = (c.state.clone(), c.store.clone(), c.file.clone());
    if let Err(e) = c.worker.submit(move |backend| {
        let mut items = live(backend, &state);
        apply_saved_order(&mut items, &store.favorites_order());
        publish(&state, version, &file, items, false, &store);
    }) {
        report(&c.state, e)
    }
}
pub(super) fn stop() {
    if let Some(c) = lock(&ACTIVE).take() {
        let mut state = lock(&c.state);
        // Flush an in-memory reorder even if the Shell queue is still reading.
        if state.order_dirty {
            let result = persist_order(&c.store, &state.items)
                .and_then(|()| save_snapshot(&c.file, &state.items));
            if let Err(e) = result {
                hub::hub_event("favorites_settings_error", &[("error", &e.to_string())]);
            }
        }
        state.stopped = true;
    }
}
pub(crate) fn edit(path: PathBuf, pin: bool) {
    let active = lock(&ACTIVE);
    let Some(c) = active.as_ref() else { return };
    let mut s = lock(&c.state);
    s.version += 1;
    s.order_dirty = true;
    s.reading = true;
    let version = s.version;
    drop(s);
    let (state, store, file) = (c.state.clone(), c.store.clone(), c.file.clone());
    if let Err(e) = c.worker.submit(move |backend| {
        let start = Instant::now();
        let result = change(backend, &path, pin);
        hub::hub_event(
            if pin {
                "favorites_pin"
            } else {
                "favorites_unpin"
            },
            &[
                ("ms", &start.elapsed().as_millis().to_string()),
                ("ok", &result.is_ok().to_string()),
            ],
        );
        let succeeded = result.is_ok();
        let mut items = match result {
            Ok(items) => items,
            Err(e) => {
                report(&state, e);
                live(backend, &state)
            }
        };
        let order = store.favorites_order();
        apply_saved_order(&mut items, &order);
        publish(&state, version, &file, items, succeeded, &store);
    }) {
        report(&c.state, e)
    }
}
/// Changes only the order OrielFolder shows, never Windows' own Quick Access.
pub(super) fn set_order(order: &[PathBuf]) {
    let active = lock(&ACTIVE);
    let Some(c) = active.as_ref() else { return };
    let mut s = lock(&c.state);
    let mut rows = s.items.as_ref().clone();
    apply_saved_order(&mut rows, order);
    if same_entries(&s.items, &rows) {
        return;
    }
    s.version += 1;
    s.order_dirty = true;
    let reconcile = s.reading;
    s.snapshot = None;
    s.items = Arc::new(rows);
    let rows = s.items.clone();
    let (state, store, file) = (c.state.clone(), c.store.clone(), c.file.clone());
    let version = s.version;
    drop(s);
    hub::favorites_changed();
    if let Err(e) = c.worker.submit(move |backend| {
        persist(&state, &file, &rows, Some(&store));
        if !reconcile {
            return;
        }
        // A preceding pin can finish after the reorder was requested.
        let mut items = live(backend, &state);
        apply_saved_order(
            &mut items,
            &rows.iter().map(|f| f.path.clone()).collect::<Vec<_>>(),
        );
        publish(&state, version, &file, items, false, &store);
    }) {
        report(&c.state, e)
    }
}

pub(crate) fn icons(enabled: bool, paths: impl Iterator<Item = PathBuf>) {
    let active = lock(&ACTIVE);
    let Some(c) = active.as_ref() else { return };
    let mut s = lock(&c.state);
    if !enabled {
        if !s.icons.is_empty() {
            s.icons = Arc::default();
            s.icon_epoch += 1;
            drop(s);
            hub::favorites_changed();
        }
        return;
    }
    let mut pending = Vec::new();
    for path in paths {
        if !s.icons.contains_key(&path) {
            Arc::make_mut(&mut s.icons).insert(path.clone(), None);
            pending.push(path);
        }
    }
    if pending.is_empty() {
        return;
    }
    let epoch = s.icon_epoch;
    drop(s);
    let state = c.state.clone();
    let _ = c.worker.submit(move |backend| {
        for path in pending {
            if lock(&state).icon_epoch != epoch {
                return;
            }
            if let Some(icon) = backend.custom_icon(&path) {
                let mut s = lock(&state);
                if s.icon_epoch != epoch {
                    return;
                }
                Arc::make_mut(&mut s.icons).insert(path, Some(icon));
                drop(s);
                hub::favorites_changed();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn applying_a_saved_order_rebuilds_rows_without_making_it_a_shutdown_write() {
        let mut view = View {
            items: Arc::new(vec![
                QuickFolder {
                    name: "A".into(),
                    path: r"C:\Example\A".into(),
                },
                QuickFolder {
                    name: "B".into(),
                    path: r"C:\Example\B".into(),
                },
            ]),
            order_dirty: true,
            version: 3,
            ..Default::default()
        };
        let old = view.items.clone();
        assert!(view.apply_saved_preference(&[r"C:\Example\B".into(), r"C:\Example\A".into()]));
        assert_eq!(
            view.items
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            ["B", "A"]
        );
        assert_eq!(old[0].name, "A");
        assert!(!view.order_dirty);
        assert_eq!(view.version, 3);
    }
}

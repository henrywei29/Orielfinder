//! Process-wide serialized tag I/O. The UI reads only the published memory index.
use super::{hub, platform, HWND, WM_APP};
use crate::{
    pane::{menus::Popup, model::SearchRows},
    strings::Strings,
    workspace::PaneId,
};
use oriel_core::{
    settings::SettingsStore,
    tags::{self, FolderTagColor, FolderTagStore},
};
use std::{
    collections::HashMap,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering},
        mpsc, Arc, Mutex, MutexGuard, OnceLock, Weak,
    },
    time::Instant,
};

pub(super) const WM_TAGS_CHANGED: u32 = WM_APP + 72;
pub(super) enum Event {
    Error(String),
    Lookup(PaneId, u64),
    Category(PaneId, u64, FolderTagColor, Arc<SearchRows>),
    Menu(PaneId, u64, Popup, Instant),
    #[cfg(not(feature = "release"))]
    MenuCheck(Vec<crate::pane::context_menu::Node>),
}
impl Event {
    fn wparam(&self) -> usize {
        match self {
            Self::Lookup(..) | Self::Menu(..) => 1,
            #[cfg(not(feature = "release"))]
            Self::MenuCheck(..) => 1,
            Self::Category(..) => 2,
            _ => 0,
        }
    }
}
type Job = Box<dyn FnOnce(&FolderTagStore) + Send>;
struct Mailbox {
    slot: Arc<AtomicIsize>,
    events: Mutex<Vec<Event>>,
}
struct Service {
    tx: mpsc::Sender<Job>,
    store: Arc<OnceLock<Arc<FolderTagStore>>>,
    stopped: Arc<AtomicBool>,
    loading: Arc<Mutex<()>>,
    windows: HashMap<isize, Arc<Mailbox>>,
}
static ACTIVE: Mutex<Option<Service>> = Mutex::new(None);
fn active() -> MutexGuard<'static, Option<Service>> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner())
}
pub(super) fn start(path: PathBuf, hwnd: HWND, slot: Arc<AtomicIsize>) -> Result<(), String> {
    let mut guard = active();
    if guard.is_none() {
        let (tx, rx) = mpsc::channel::<Job>();
        let store = Arc::new(OnceLock::new());
        let publish = store.clone();
        let stopped = Arc::new(AtomicBool::new(false));
        let cancel = stopped.clone();
        let loading = Arc::new(Mutex::new(()));
        let load = loading.clone();
        std::thread::Builder::new()
            .name("oriel-tags".into())
            .spawn(move || {
                let start = Instant::now();
                let loaded = {
                    let _loading = load.lock().unwrap_or_else(|e| e.into_inner());
                    if cancel.load(Ordering::Acquire) {
                        return;
                    }
                    let loaded = Arc::new(FolderTagStore::load(path));
                    let _ = publish.set(loaded.clone());
                    loaded
                };
                hub::hub_event(
                    "tags_load",
                    &[
                        ("ms", &start.elapsed().as_millis().to_string()),
                        ("entries", &loaded.entries().to_string()),
                        ("ok", &loaded.load_error().is_none().to_string()),
                    ],
                );
                hub::tags_changed();
                while let Ok(job) = rx.recv() {
                    if cancel.load(Ordering::Acquire) {
                        break;
                    }
                    job(&loaded);
                }
            })
            .map_err(|e| e.to_string())?;
        *guard = Some(Service {
            tx,
            store,
            stopped,
            loading,
            windows: HashMap::new(),
        });
    }
    if let Some(s) = guard.as_mut() {
        s.windows.insert(
            hwnd.0 as isize,
            Arc::new(Mailbox {
                slot,
                events: Mutex::default(),
            }),
        );
    }
    Ok(())
}
pub(super) fn stop() {
    if let Some(s) = active().take() {
        s.stopped.store(true, Ordering::Release);
        let _loading = s.loading.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(store) = s.store.get() {
            store.close();
        }
    }
}
pub(super) fn forget(hwnd: isize) {
    if let Some(s) = active().as_mut() {
        s.windows.remove(&hwnd);
    }
}
pub(crate) fn running() -> bool {
    active().is_some()
}
pub(crate) fn store() -> Option<Arc<FolderTagStore>> {
    active().as_ref()?.store.get().cloned()
}
pub(crate) fn get_cached_tag(p: &Path) -> Option<FolderTagColor> {
    store()?.get_cached_tag(p)
}
pub(crate) fn display_name(strings: &Strings, c: FolderTagColor) -> String {
    store()
        .and_then(|s| s.get_name(c))
        .unwrap_or_else(|| strings.tag_name(c).to_owned())
}
pub(crate) fn category_name(strings: &Strings, c: FolderTagColor) -> String {
    if c == FolderTagColor::None {
        strings.color_labels().into()
    } else {
        display_name(strings, c)
    }
}
fn submit(job: impl FnOnce(&FolderTagStore) + Send + 'static) -> bool {
    active()
        .as_ref()
        .is_some_and(|s| s.tx.send(Box::new(job)).is_ok())
}
// Each request captures the originating mailbox. A recycled HWND cannot
// receive a popup or lookup issued by a window that has already closed.
fn recipient(hwnd: HWND) -> Weak<Mailbox> {
    active()
        .as_ref()
        .and_then(|s| s.windows.get(&(hwnd.0 as isize)))
        .map(Arc::downgrade)
        .unwrap_or_default()
}
fn post(to: Weak<Mailbox>, event: Event) {
    if let Some(mailbox) = to.upgrade() {
        let mut events = mailbox.events.lock().unwrap_or_else(|e| e.into_inner());
        let hwnd = mailbox.slot.load(Ordering::Acquire);
        if hwnd != 0 {
            let kind = event.wparam();
            events.push(event);
            let _ = platform::post_with(HWND(hwnd as _), WM_TAGS_CHANGED, kind);
        }
    }
}
fn broadcast(make: impl Fn() -> Event) {
    let windows = active()
        .as_ref()
        .map(|s| s.windows.values().map(Arc::downgrade).collect::<Vec<_>>())
        .unwrap_or_default();
    for window in windows {
        post(window, make());
    }
}
pub(super) fn drain(hwnd: HWND) -> Vec<Event> {
    recipient(hwnd)
        .upgrade()
        .map(|m| std::mem::take(&mut *m.events.lock().unwrap_or_else(|e| e.into_inner())))
        .unwrap_or_default()
}
fn written(start: Instant, error: Option<String>, hwnd: Option<Weak<Mailbox>>) {
    hub::hub_event(
        "tags_write",
        &[
            ("ms", &start.elapsed().as_millis().to_string()),
            ("ok", &error.is_none().to_string()),
        ],
    );
    if let Some(e) = error {
        if let Some(h) = hwnd {
            post(h, Event::Error(e));
        } else {
            broadcast(|| Event::Error(e.clone()));
        }
    }
    hub::tags_changed();
}
pub(crate) fn set_tags(hwnd: HWND, paths: Vec<PathBuf>, color: FolderTagColor) {
    let h = recipient(hwnd);
    submit(move |store| {
        let start = Instant::now();
        let mut first = None;
        for p in paths {
            if let Err(e) = store.set_tag(&p, color) {
                first.get_or_insert(e);
            }
        }
        written(start, first, Some(h));
    });
}
/// Updates a custom label asynchronously (also used by the M9 name editor).
pub fn set_name(hwnd: HWND, c: FolderTagColor, name: String) {
    let h = recipient(hwnd);
    let submitted = submit(move |s| {
        let start = Instant::now();
        let error = s.set_name(c, &name).err();
        if error.is_none() {
            hub::hub_event(
                "tag_name_saved",
                &[
                    ("color", c.as_str()),
                    ("len", &name.chars().count().to_string()),
                    (
                        "ms",
                        &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.),
                    ),
                ],
            );
        }
        hub::settings_message(super::settings_window::Message::TagNameSaved {
            failed: error.is_some(),
        });
        written(start, error, Some(h));
    });
    if !submitted {
        hub::settings_message(super::settings_window::Message::TagNameSaved { failed: true });
    }
}
pub(crate) fn files_changed() {
    hub::tags_changed();
}
pub(crate) fn relocate_paths(pairs: Vec<(PathBuf, PathBuf)>) {
    if pairs.is_empty() {
        return;
    }
    submit(move |s| {
        let start = Instant::now();
        let mut changed = false;
        let mut first = None;
        let sources: std::collections::HashSet<_> = pairs
            .iter()
            .filter_map(|(old, _)| tags::path_key(old))
            .collect();
        if pairs.len() > 1
            && pairs
                .iter()
                .any(|(_, new)| tags::path_key(new).is_some_and(|k| sources.contains(&k)))
        {
            match s.move_paths(&pairs) {
                Ok(true) => written(start, None, None),
                Err(e) => written(start, Some(e), None),
                Ok(false) => hub::tags_changed(),
            }
            return;
        }
        for (old, new) in pairs {
            match s.move_path(&old, &new) {
                Ok(moved) => changed |= moved,
                Err(e) => {
                    first.get_or_insert(e);
                }
            }
        }
        if changed || first.is_some() {
            written(start, first, None);
        } else {
            hub::tags_changed();
        }
    });
}
pub(super) fn preference(hwnd: HWND, settings: SettingsStore, key: &'static str, value: bool) {
    if let Err(e) = settings.set(key, value.into()) {
        post(recipient(hwnd), Event::Error(e.to_string()));
    }
}
pub(crate) fn request_lookup(
    hwnd: HWND,
    pane: PaneId,
    generation: u64,
    paths: Vec<PathBuf>,
) -> bool {
    let h = recipient(hwnd);
    submit(move |s| {
        let start = Instant::now();
        for p in &paths {
            s.get_tag(p);
        }
        hub::hub_event(
            "tags_lookup",
            &[
                ("ms", &start.elapsed().as_millis().to_string()),
                ("count", &paths.len().to_string()),
            ],
        );
        post(h, Event::Lookup(pane, generation));
    })
}
pub(crate) fn request_category(hwnd: HWND, pane: PaneId, seq: u64, c: FolderTagColor) {
    let h = recipient(hwnd);
    submit(move |s| {
        let start = Instant::now();
        let rows = category_rows(s, c, seq);
        hub::hub_event(
            "tags_category",
            &[
                ("ms", &start.elapsed().as_millis().to_string()),
                ("count", &rows.paths.len().to_string()),
                ("color", c.as_str()),
            ],
        );
        post(h, Event::Category(pane, seq, c, rows));
    });
}
fn category_rows(s: &FolderTagStore, c: FolderTagColor, seq: u64) -> Arc<SearchRows> {
    let mut entries = Vec::new();
    let mut locations = Vec::new();
    let mut paths = Vec::new();
    let tagged = if c == FolderTagColor::None {
        let mut paths: Vec<_> = oriel_core::tags::COLORS
            .into_iter()
            .flat_map(|c| s.get_tagged_paths(c))
            .collect();
        paths.sort_unstable_by_key(|p| p.to_string_lossy().to_lowercase());
        paths
    } else {
        s.get_tagged_paths(c)
    };
    for path in tagged {
        let Ok(m) = path.metadata() else { continue };
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .encode_wide()
            .collect();
        let Ok(entry) = oriel_fs::Entry::new(
            name,
            m.file_attributes(),
            m.file_size(),
            m.last_write_time(),
        ) else {
            continue;
        };
        entries.push(entry);
        locations.push(
            path.parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
        );
        paths.push(path);
    }
    let ids = (0..entries.len() as u32).collect();
    let listing = oriel_fs::FolderListing {
        entries,
        directory_mtime: 0,
        timings: Default::default(),
    };
    SearchRows::new(seq, ids, Arc::new(listing), paths, locations)
}
#[cfg(not(feature = "release"))]
pub(super) fn menu_check(hwnd: HWND, path: PathBuf, enabled: bool, strings: &'static Strings) {
    let h = recipient(hwnd);
    submit(move |s| {
        use crate::pane::context_menu as cm;
        let info = cm::ItemInfo {
            dir: path.is_dir(),
            local: oriel_fs::archive::local_item(&path),
            extract: oriel_fs::archive::local_archive(&path, path.is_dir()),
            tag: (enabled && tags::is_taggable(&path)).then(|| s.get_tag(&path)),
            ext: path
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase(),
            count: 1,
            paste: false,
        };
        post(h, Event::MenuCheck(info.menu(strings, Some(false))));
    });
}
pub(crate) fn request_menu(
    hwnd: HWND,
    pane: PaneId,
    generation: u64,
    build: impl FnOnce(&FolderTagStore) -> Popup + Send + 'static,
) {
    let h = recipient(hwnd);
    let start = Instant::now();
    submit(move |s| post(h, Event::Menu(pane, generation, build(s), start)));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn category_refresh_filters_missing_rows_and_keeps_selection_by_full_path() {
        use crate::{
            pane::model::FolderModel,
            views::{
                details::{columns::Column, Details},
                View,
            },
        };
        let root = std::env::temp_dir().join(format!("oriel-category-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let a = root.join("A");
        let b = root.join("b");
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        let first = a.join("same.txt");
        let second = b.join("same.txt");
        let store = FolderTagStore::load(root.join("tags.json"));
        for p in [&second, &first] {
            std::fs::write(p, []).unwrap();
            store.set_tag(p, FolderTagColor::Red).unwrap();
        }
        let rows = category_rows(&store, FolderTagColor::Red, 7);
        assert_eq!(rows.paths.as_slice(), [first.clone(), second.clone()]);
        assert_eq!(
            rows.locations.as_slice(),
            [a.display().to_string(), b.display().to_string()]
        );
        let mut model = FolderModel::new(&crate::strings::EN);
        model.set_search_rows(rows.clone(), rows.order.clone(), true);
        model.selection.click(&model.indices, 1, false, false);
        std::fs::remove_file(&first).unwrap();
        let rows = category_rows(&store, FolderTagColor::Red, 8);
        model.set_search_rows(rows.clone(), rows.order.clone(), false);
        assert_eq!(model.indices.len(), 1);
        assert!(model.selection.selected.contains(&0));
        assert_eq!(model.path_of(0), Some(second));
        let mut details = Details::new();
        details.layout(&model, [0., 0., 1000., 500.], 96, Default::default());
        assert!(details.columns.shows(Column::Location));
        std::fs::remove_dir_all(root).unwrap();
    }
}

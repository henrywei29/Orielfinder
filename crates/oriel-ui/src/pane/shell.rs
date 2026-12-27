//! Shell services for the list: system icons, type names and default-app launch
//! (`oriel_shell::IconService`, created after the first frame), disk space on a
//! short-lived worker, and the status bar. WM_APP+11 = coalesced shell/disk wake.
use super::*;
use crate::pane::{
    status::{self, Disk, Info},
    types::FOLDER_TYPE_KEY,
};
use oriel_shell::{GenericKind, IconService, IconSize, ShellResult};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{atomic::AtomicBool, mpsc},
};

#[cfg(test)]
mod round4_tests {
    use super::*;
    use crate::views::ViewMode;

    fn pane(mode: ViewMode) -> crate::pane::parts::OwnedPane {
        let (sender, results) = mpsc::channel();
        let wake = browse::Wake::default();
        let load = browse::StartupLoad {
            loader: oriel_fs::FolderLoader::new(move |result| {
                let _ = sender.send(result);
            })
            .unwrap(),
            results,
            wake: wake.clone(),
            generation: 0,
            path: r"C:\root".into(),
            initial_error: None,
            fallback: None,
        };
        crate::pane::parts::OwnedPane::new(
            &Cli {
                view: Some(mode),
                ..Cli::default()
            },
            &Settings::default(),
            load,
            wake.window,
            oriel_core::test_root::runs("tmp").join("oriel-unused-rename-log.json"),
        )
    }
    fn listing() -> Arc<oriel_fs::FolderListing> {
        Arc::new(oriel_fs::FolderListing {
            entries: vec![
                oriel_fs::Entry::new(vec![98], 16, 0, 0).unwrap(),
                oriel_fs::Entry::new(vec![97], 0, 10, 0).unwrap(),
            ],
            directory_mtime: 0,
            timings: Default::default(),
        })
    }
    #[test]
    fn list_startup_and_view_grouping_keep_the_tree_projection() {
        let mut p = pane(ViewMode::List);
        assert!(p.s.model.tree_enabled());
        p.s.model.root = r"C:\root".into();
        p.s.model.set_listing(listing());
        let path = p.s.model.toggle_expanded(0).unwrap();
        p.s.model.tree_loaded(&path, Ok(listing()));
        let before = p.s.model.indices.clone();
        assert_eq!(before.len(), 4);
        p.s.views.details.prefs().borrow_mut().prefs.group_by = super::super::group::GroupBy::Name;
        for mode in [
            ViewMode::Details,
            ViewMode::List,
            ViewMode::Details,
            ViewMode::List,
        ] {
            p.s.views.set_mode(mode);
            p.as_pane().apply_grouping();
            assert!(p.s.model.tree_enabled());
            assert_eq!(p.s.model.indices.len(), 4);
            assert!(p.s.model.is_expanded(0));
            let parent = p.s.model.position(0).unwrap();
            assert_eq!(&p.s.model.indices[parent + 1..parent + 3], &before[1..3]);
            if mode == ViewMode::List {
                assert_eq!(p.s.model.indices, before);
            }
            assert_eq!(p.s.model.groups.is_empty(), mode == ViewMode::List);
            p.s.views.active_mut().refresh(&p.s.model);
        }
    }
    #[test]
    fn status_counts_roots_but_includes_nested_selections_and_bytes() {
        let mut p = pane(ViewMode::Details);
        p.s.model.root = r"C:\root".into();
        p.s.model.set_listing(listing());
        let path = p.s.model.toggle_expanded(0).unwrap();
        p.s.model.tree_loaded(&path, Ok(listing()));
        let child_file = p.s.model.indices[2];
        p.s.model.selection.selected.extend([0, 1, child_file]);
        let info = p.as_pane().status_info();
        assert_eq!(info.count, Some(2));
        assert_eq!((info.selected, info.selected_bytes), (3, 20));
        p.s.model.set_filter("b");
        assert_eq!(p.as_pane().status_info().count, Some(1));
        p.s.model.set_tree_enabled(false);
        assert_eq!(p.as_pane().status_info().count, Some(1));
    }
    #[test]
    fn special_locations_store_the_folder_state_and_status_never_leaks_folder_data() {
        let mut p = pane(ViewMode::Details);
        p.w.shell.message = Some("unrelated folder error".into());
        p.s.model.set_listing(listing());
        p.s.model.selection.selected.insert(1);
        p.w.shell.disk = Some(Disk {
            available: 1,
            total: 2,
        });
        // As in a normal run (the test pane is built with a `--view` override).
        p.s.persist_view = true;
        let prefs = p.s.prefs;
        let path = p.s.navigation.current.clone();
        for location in [special::Location::Home, special::Location::RecycleBin] {
            p.s.location = location;
            let mut settings = Settings::default();
            settings.set_number("viewMode", 3.);
            p.as_pane().store_browse_settings(&mut settings);
            // The underlying folder view / folder, never the special location.
            assert_eq!(
                settings.number_value("viewMode"),
                Some(ViewMode::Details.value() as f64)
            );
            assert_eq!(
                settings.string_value("lastFolder"),
                Some(path.to_string_lossy().as_ref())
            );
            let info = p.as_pane().status_info();
            assert_eq!(info.count, None);
            assert_eq!(info.selected, 0);
            assert_eq!(info.disk, None);
            assert!(info.message.is_none());
            if location == special::Location::Home {
                p.s.home.message = Some("recent folder unavailable".into());
                assert_eq!(
                    p.as_pane().status_info().message.as_deref(),
                    Some("recent folder unavailable")
                );
            }
            assert_eq!(
                info.view,
                Some(browse::strings().view_name(location.mode().unwrap()))
            );
            assert_eq!(p.s.prefs, prefs);
            assert_eq!(p.s.views.mode, ViewMode::Details);
            assert_eq!(p.s.navigation.current, path);
            assert_eq!(p.s.model.selection.selected.len(), 1);
        }
    }
}

use oriel_fs::archive::staging;
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ArchiveOpen {
    Folder,
    Stage,
}

pub(crate) fn note_recent_file(
    store: Option<&oriel_core::settings::SettingsStore>,
    path: &std::path::Path,
) {
    if store.is_some_and(|s| s.note_recent_file(path)) {
        crate::window::hub::recent_changed();
    }
}

/// How a local file opens. An archive that can be browsed is shown like a folder.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LocalOpen {
    Folder(PathBuf),
    /// It depends on where the shortcut leads: see `archive_behind_shortcut`.
    Shortcut,
    Program,
}

pub(crate) fn local_open(path: &std::path::Path) -> LocalOpen {
    if let Some(archive) = oriel_core::location::local_zip_root(path, false) {
        return LocalOpen::Folder(archive);
    }
    let is_shortcut = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"));
    if is_shortcut {
        LocalOpen::Shortcut
    } else {
        LocalOpen::Program
    }
}

/// The archive a shortcut leads to, to be shown like a folder. Reads the disk, so call
/// it on a background thread.
pub(crate) fn archive_behind_shortcut(link: &std::path::Path) -> Option<PathBuf> {
    let target = oriel_shell::fileops::shortcut_target(link).ok()?;
    let archive = oriel_core::location::local_zip_root(&target, false)?;
    target.is_file().then_some(archive)
}

/// What Windows says about an error, or its number if it says nothing.
pub(crate) fn error_text(error: &windows::core::Error) -> String {
    let text = error.message();
    if text.is_empty() {
        format!("0x{:08X}", error.code().0 as u32)
    } else {
        text.trim().to_owned()
    }
}

pub(super) fn archive_open(path: &std::path::Path, explicit: bool) -> Option<ArchiveOpen> {
    use oriel_core::location::{archive_location, is_browsable_archive_name};
    if !explicit {
        return None;
    }
    let loc = archive_location(path)?;
    Some(if is_browsable_archive_name(loc.inner(), false) {
        ArchiveOpen::Folder
    } else {
        ArchiveOpen::Stage
    })
}

#[test]
fn nested_archive_open_requests_a_folder_only_for_browsable_files() {
    use std::path::Path;
    for name in ["内.zip", "inner.7Z", "inner.rar", "x.part2.rar", "note.txt"] {
        let path = Path::new(r"archive://D:\outer.zip/sub").join(name);
        let expected = match name {
            "note.txt" => ArchiveOpen::Stage,
            _ => ArchiveOpen::Folder,
        };
        assert_eq!(archive_open(&path, true), Some(expected));
    }
}

enum ArchiveResult {
    Open(String, PathBuf),
    Properties(staging::EntryProperties, bool),
}
pub(crate) struct ArchiveOut {
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<Result<ArchiveResult, staging::Error>>,
    rx: mpsc::Receiver<Result<ArchiveResult, staging::Error>>,
}
impl Default for ArchiveOut {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            cancel: Default::default(),
        }
    }
}
impl Drop for ArchiveOut {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
pub(crate) const WM_ZIP: u32 = WM_APP + 77;
pub(crate) struct ShortcutInbox {
    tx: mpsc::Sender<ShortcutResult>,
    rx: mpsc::Receiver<ShortcutResult>,
}
impl Default for ShortcutInbox {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx }
    }
}
struct ShortcutResult {
    location: special::Location,
    generation: u64,
    zip: Option<PathBuf>,
    path: PathBuf,
    name: String,
}
pub(crate) const WM_SHELL: u32 = WM_APP + 11;

/// Coalesced, payload-free wake from worker threads. Clear before draining.
#[derive(Clone)]
/// `WPARAM` names the pane for pane-owned workers ([`Poster::for_pane`]) and is
/// 0 for window-level services; each poster has its own coalescing flag.
pub(crate) struct Poster {
    wake: crate::workspace::Wake,
    posted: Arc<AtomicBool>,
    message: u32,
}
impl Poster {
    /// A window-level service's wake (`WPARAM` 0).
    pub(crate) fn new(window: Arc<AtomicIsize>, message: u32) -> Self {
        Self::for_pane(
            crate::workspace::Wake::new(window, crate::workspace::PaneId::WINDOW),
            message,
        )
    }
    /// A pane-owned worker's wake (`WPARAM` = pane id).
    pub(crate) fn for_pane(wake: crate::workspace::Wake, message: u32) -> Self {
        Self {
            wake,
            posted: Arc::new(AtomicBool::new(false)),
            message,
        }
    }
    pub(crate) fn post(&self) {
        if self.wake.window.load(Ordering::Acquire) == 0 || self.posted.swap(true, Ordering::AcqRel)
        {
            return;
        }
        // Asynchronous post only (never SendMessage); a failed post resets the
        // flag so the next completion can try again.
        if !self.wake.post(self.message) {
            self.posted.store(false, Ordering::Release);
        }
    }
    pub(crate) fn clear(&self) {
        self.posted.store(false, Ordering::Release);
    }
}

pub(crate) struct Shell {
    service: Option<IconService>,
    results: mpsc::Receiver<ShellResult>,
    sender: mpsc::Sender<ShellResult>,
    disk_results: mpsc::Receiver<(u64, Option<Disk>)>,
    disk_sender: mpsc::Sender<(u64, Option<Disk>)>,
    disk_generation: u64,
    pub disk: Option<Disk>,
    pub message: Option<String>,
    poster: Poster,
    opening: HashMap<u64, String>,
    next_open: u64,
    accepted: u64,
    /// Drained results by requesting pane (generation tag), untagged.
    inbox: crate::workspace::route::Inbox<ShellResult>,
}
impl Shell {
    pub(crate) fn activate_pane(&mut self) {
        self.disk = None;
        self.disk_generation += 1;
    }
    /// Drops queued icon work of panes that are no longer shown (M5.7: the
    /// queue is per pane — owner = the pane tag of the generation).
    pub(crate) fn retain_owners(&self, owners: &[u64]) {
        if let Some(service) = &self.service {
            service.retain_owners(owners);
        }
    }
    pub(crate) fn new(window: Arc<AtomicIsize>) -> Self {
        let (sender, results) = mpsc::channel();
        let (disk_sender, disk_results) = mpsc::channel();
        Self {
            service: None,
            results,
            sender,
            disk_results,
            disk_sender,
            disk_generation: 0,
            disk: None,
            message: None,
            poster: Poster::new(window, WM_SHELL),
            opening: HashMap::new(),
            next_open: 0,
            accepted: 0,
            inbox: Default::default(),
        }
    }
    /// Moves arrived results into the inbox (sorted by the pane tag of their
    /// generation) and returns this pane's plus the window-wide ones.
    pub(crate) fn take_for(&mut self, pane: crate::workspace::PaneId) -> Vec<ShellResult> {
        use crate::workspace::{route::untag, PaneId};
        while let Ok(result) = self.results.try_recv() {
            let (owner, result) = match result {
                ShellResult::Icon {
                    generation,
                    key,
                    bitmap,
                    elapsed,
                } => {
                    let (owner, generation) = untag(generation);
                    let r = ShellResult::Icon {
                        generation,
                        key,
                        bitmap,
                        elapsed,
                    };
                    (owner, r)
                }
                ShellResult::TypeName {
                    generation,
                    key,
                    name,
                    elapsed,
                } => {
                    let (owner, generation) = untag(generation);
                    let r = ShellResult::TypeName {
                        generation,
                        key,
                        name,
                        elapsed,
                    };
                    (owner, r)
                }
                other => (PaneId::WINDOW, other),
            };
            self.inbox.push(owner, result);
        }
        self.inbox.take_for(pane)
    }
    /// Panes with results still waiting (the window drains them next).
    pub(crate) fn waiting(&self) -> Vec<crate::workspace::PaneId> {
        self.inbox.waiting()
    }
    /// Results of a pane that was closed meanwhile are dropped.
    pub(crate) fn discard(&mut self, pane: crate::workspace::PaneId) {
        self.inbox.discard(pane);
    }
    pub(crate) fn preview_assets(&self) -> Option<oriel_shell::PreviewAssets> {
        self.service.as_ref().map(IconService::preview_assets)
    }

    pub(crate) fn take_service(&mut self) -> Option<IconService> {
        self.service.take()
    }
}

impl Pane<'_> {
    /// After the first frame (with GPU init): two STA workers load Shell/WIC.
    pub(crate) fn start_shell(&mut self, ctx: &mut PaneContext<'_>) {
        if self.w.shell.service.is_some() || ctx.closing {
            return;
        }
        let poster = self.w.shell.poster.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || poster.post());
        match IconService::start(self.w.shell.sender.clone(), wake) {
            Ok(service) => {
                self.w.shell.service = Some(service);
                record(ctx.diag, "icon_service_started", &[]);
                *ctx.dirty = true;
            }
            Err(e) => error(ctx.diag, &format!("icon service: {e}")),
        }
    }
    /// Disk free/total for the current folder's volume, off the UI thread.
    pub(crate) fn request_disk(&mut self, ctx: &mut PaneContext<'_>, path: PathBuf) {
        if !ctx.active || !self.s.visible {
            return;
        }
        self.w.shell.disk_generation += 1;
        if self.s.has_no_folder()
            || oriel_core::location::VirtualLocation::from_path(&path).is_some()
        {
            self.w.shell.disk = None;
            return;
        }
        let generation = self.w.shell.disk_generation;
        let sender = self.w.shell.disk_sender.clone();
        let poster = self.w.shell.poster.clone();
        let spawned = std::thread::Builder::new()
            .name("oriel-disk-space".into())
            .spawn(move || {
                let disk = oriel_fs::disk_space(&path).ok().map(|d| Disk {
                    available: d.available,
                    total: d.total,
                });
                if sender.send((generation, disk)).is_ok() {
                    poster.post();
                }
            });
        if let Err(e) = spawned {
            error(ctx.diag, &format!("disk space worker: {e}"));
        }
    }
    pub(super) fn archive_properties(
        &mut self,
        ctx: &mut PaneContext<'_>,
        loc: oriel_core::location::VirtualLocation,
    ) {
        self.read_archive_properties(ctx, loc, true);
    }
    pub(super) fn read_archive_properties(
        &mut self,
        ctx: &mut PaneContext<'_>,
        loc: oriel_core::location::VirtualLocation,
        show: bool,
    ) {
        self.archive_work(ctx, move |cancel| {
            staging::entry_properties(&loc, cancel).map(|p| ArchiveResult::Properties(p, show))
        });
    }
    fn archive_work(
        &mut self,
        ctx: &mut PaneContext<'_>,
        work: impl FnOnce(&dyn Fn() -> bool) -> Result<ArchiveResult, staging::Error> + Send + 'static,
    ) {
        let inbox = self.s.archive_out.get_or_insert_with(Default::default);
        let (tx, cancel) = (inbox.tx.clone(), inbox.cancel.clone());
        let wake = crate::workspace::Wake::new(self.s.load.wake.window.clone(), self.s.id);
        if std::thread::Builder::new()
            .name("archive-entry".into())
            .spawn(move || {
                let r = work(&|| cancel.load(Ordering::Acquire));
                if tx.send(r).is_ok() {
                    wake.post(crate::window::WM_ARCHIVE_OUT);
                }
            })
            .is_err()
        {
            self.toast(
                ctx,
                self.s.model.strings.preview_archive_io_error(),
                toast::ToastKind::Error,
                None,
            );
        }
    }
    pub(crate) fn archive_ready(&mut self, ctx: &mut PaneContext<'_>) -> Option<(String, String)> {
        match self.s.archive_out.as_ref()?.rx.try_recv().ok()? {
            Ok(ArchiveResult::Open(name, path)) => {
                #[cfg(not(feature = "release"))]
                record(
                    ctx.diag,
                    "archive_open",
                    &[("path", &path.to_string_lossy())],
                );
                self.shell_open(ctx, name, path);
            }
            Ok(ArchiveResult::Properties(props, show)) => {
                let (title, text) = self.s.model.strings.archive_properties(&props);
                #[cfg(not(feature = "release"))]
                record(
                    ctx.diag,
                    "archive_props",
                    &[
                        ("name", &props.name),
                        ("size", &props.size.to_string()),
                        ("compressed", &props.compressed.unwrap_or(0).to_string()),
                        ("modified", &props.modified.to_string()),
                        ("crc", &format!("{:08X}", props.crc.unwrap_or(0))),
                        ("path", &props.display_path),
                    ],
                );
                return show.then_some((title, text));
            }
            Err(staging::Error::Cancelled) => {}
            Err(staging::Error::ArchiveEncrypted | staging::Error::WrongPassword) => {
                self.password_evicted(ctx)
            }
            Err(e) => self.toast(
                ctx,
                self.s.model.strings.archive_entry_error(e),
                toast::ToastKind::Error,
                None,
            ),
        }
        None
    }
    pub(crate) fn open_file(&mut self, ctx: &mut PaneContext<'_>, name: String, path: PathBuf) {
        self.record_search_pick(&path);
        if let Some(action) = archive_open(&path, true) {
            match action {
                ArchiveOpen::Folder => self.request_folder(ctx, path, None),
                ArchiveOpen::Stage => self.archive_work(ctx, move |cancel| {
                    staging::stage_open_entry(&path, cancel)
                        .map(|file| ArchiveResult::Open(name, file))
                }),
            }
            return;
        }
        if oriel_core::location::VirtualLocation::from_path(&path).is_some() {
            self.toast(
                ctx,
                self.s
                    .model
                    .strings
                    .write_refusal(oriel_fs::route::WriteRefusal::Unsupported),
                toast::ToastKind::Info,
                None,
            );
            return;
        }
        note_recent_file(ctx.store, &path);
        match local_open(&path) {
            LocalOpen::Folder(archive) => self.request_folder(ctx, archive, None),
            LocalOpen::Shortcut if self.check_shortcut(&name, &path) => {}
            LocalOpen::Shortcut | LocalOpen::Program => self.shell_open(ctx, name, path),
        }
    }
    /// The answer arrives in `shortcut_ready`. False if no thread could be started.
    fn check_shortcut(&self, name: &str, link: &std::path::Path) -> bool {
        let tx = self.s.shortcut.tx.clone();
        let location = self.s.location;
        let generation = self.s.load.generation;
        let wake = crate::workspace::Wake::new(self.s.load.wake.window.clone(), self.s.id);
        let path = link.to_owned();
        let name = name.to_owned();
        std::thread::Builder::new()
            .name("zip-shortcut".into())
            .spawn(move || {
                let result = ShortcutResult {
                    location,
                    generation,
                    zip: archive_behind_shortcut(&path),
                    path,
                    name,
                };
                if tx.send(result).is_ok() {
                    wake.post(WM_ZIP);
                }
            })
            .is_ok()
    }
    pub(crate) fn shortcut_ready(&mut self, ctx: &mut PaneContext<'_>) {
        while let Ok(result) = self.s.shortcut.rx.try_recv() {
            if result.generation != self.s.load.generation || result.location != self.s.location {
                continue;
            }
            if let Some(root) = result.zip {
                self.request_folder(ctx, root, None);
            } else {
                self.shell_open(ctx, result.name, result.path);
            }
        }
    }
    pub(super) fn shell_open(&mut self, ctx: &mut PaneContext<'_>, name: String, path: PathBuf) {
        let Some(service) = &self.w.shell.service else {
            return;
        };
        self.w.shell.next_open += 1;
        let key = self.w.shell.next_open;
        self.w.shell.opening.insert(key, name);
        self.w.shell.message = None;
        if oriel_core::location::local_zip_root(&path, false).is_some() {
            crate::window::explorer::allow_explicit_explorer();
        }
        service.open_default(0, key, path);
        record(ctx.diag, "open_requested", &[]);
    }
    pub(crate) fn poll_shell(&mut self, ctx: &mut PaneContext<'_>) {
        self.w.shell.poster.clear();
        // A wake can also mean "generic icons are ready" with no channel result.
        let mut changed = self.s.model.icons.generic_missing().contains(&true);
        let mut changed_types = false;
        let pending_before = self.s.model.types.pending();
        for result in self.w.shell.take_for(self.s.id) {
            match result {
                ShellResult::Icon {
                    generation,
                    key,
                    bitmap,
                    ..
                } => {
                    if self
                        .s
                        .views
                        .miller
                        .accept_icon(&mut self.s.model, generation, key, bitmap)
                    {
                        self.w.shell.accepted += 1;
                        changed = true;
                    }
                }
                ShellResult::TypeName { key, name, .. } => {
                    changed_types |= self.s.model.types.accept(key, name);
                }
                ShellResult::Opened { key, result, .. } => {
                    let name = self.w.shell.opening.remove(&key).unwrap_or_default();
                    if let Err(e) = result {
                        error(ctx.diag, &format!("open_default: {e}"));
                        let text = browse::strings().open_failed(&name, &error_text(&e));
                        self.w.shell.message = Some(text);
                        changed = true;
                    }
                }
                ShellResult::WorkerError { worker, error: e } => {
                    error(ctx.diag, &format!("icon worker {worker}: {e}"));
                }
            }
        }
        // The last outstanding name (even a failed one) releases a Type re-sort.
        if changed_types || (pending_before > 0 && self.s.model.types.pending() == 0) {
            self.s.model.type_names_changed();
            changed = true;
        }
        while let Ok((generation, disk)) = self.w.shell.disk_results.try_recv() {
            if generation == self.w.shell.disk_generation {
                self.w.shell.disk = disk;
                changed = true;
            }
        }
        // While scrolling/benchmarking, the next animation frame picks the change
        // up; painting now would insert an extra present between animation frames.
        if changed && !self.frame_driven() {
            *ctx.dirty = true;
        }
    }
    /// Per frame, before drawing: size/generic icons, type names for a new listing,
    /// and the icon batch when the visible rows or available icons changed.
    pub(crate) fn prepare_shell(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(service) = &self.w.shell.service else {
            return;
        };
        let home = self.s.location == special::Location::Home;
        let dip = if home {
            self.s.home_page.icon_dip()
        } else {
            self.icon_area_dip()
        };
        let size = IconSize::new((dip * ctx.g.dpi() / 96.0).round() as u32);
        self.s.model.icons.set_size(size);
        let missing = self.s.model.icons.generic_missing();
        for (folder, kind) in [(false, GenericKind::File), (true, GenericKind::Folder)] {
            if missing[usize::from(folder)] {
                if let Some(bitmap) = service.generic_icon(kind, size) {
                    self.s.model.icons.set_generic(folder, bitmap);
                }
            }
        }
        if home {
            if let Some(batch) = self.s.model.icons.plan_recent(&self.s.home_page.recent) {
                service.request_batch(
                    crate::workspace::route::tag(self.s.id, self.s.model.icons.generation),
                    size,
                    batch,
                );
            }
            return;
        }
        if self.s.location != special::Location::Folder {
            return;
        }
        let Some(listing) = self.s.model.listing.clone() else {
            // An error or password page has no rows of its own, but the parent
            // columns stay on screen and gave their icons to the new column.
            if self.s.model.load_error && self.in_miller() {
                if let Some(batch) = self.s.views.miller.plan_icons(&mut self.s.model, size) {
                    service.request_batch(
                        crate::workspace::route::tag(self.s.id, self.s.model.icons.generation),
                        size,
                        batch,
                    );
                }
            }
            return;
        };
        if oriel_core::location::VirtualLocation::from_path(&self.s.model.root).is_some() {
            if virtual_icon_batch(&self.s.model.root, self.in_miller()) {
                let batch = if self.in_miller() {
                    self.s.views.miller.plan_icons(&mut self.s.model, size)
                } else {
                    let range = self.s.views.active().visible_range(&self.s.model);
                    self.s.model.icons.plan(
                        &listing.entries,
                        &self.s.model.indices,
                        range,
                        &self.s.model.root,
                    )
                };
                if let Some(batch) = batch {
                    service.request_batch(
                        crate::workspace::route::tag(self.s.id, self.s.model.icons.generation),
                        size,
                        batch,
                    );
                }
            }
            return;
        }
        // Type names for the listing and the loaded inline-tree folders.
        let pages = self.s.model.paged_search().cloned();
        let visible = if pages.is_some() {
            self.s.views.active().visible_range(&self.s.model)
        } else {
            0..0
        };
        let listing_id = (
            Arc::as_ptr(&listing) as usize,
            self.s.model.tree.generation(),
            visible.start,
            visible.end,
        );
        if self.s.plan.typed_listing != listing_id {
            self.s.plan.typed_listing = listing_id;
            let nested: Vec<_> = self.s.model.tree.listings().cloned().collect();
            let entries = listing
                .entries
                .iter()
                .chain(visible.filter_map(|i| pages.as_ref()?.entry(i)))
                .chain(nested.iter().flat_map(|l| l.entries.iter()));
            let (extensions, folder) = self.s.model.types.missing(entries);
            let mut resolved = false;
            for (key, ext) in extensions {
                match service.cached_type_name(&ext) {
                    Some(name) => {
                        self.s.model.types.resolved(key, name);
                        resolved = true;
                    }
                    None => {
                        service.type_name(crate::workspace::route::tag(self.s.id, 0), key, &ext)
                    }
                }
            }
            if folder {
                match service.cached_folder_type_name() {
                    Some(name) => {
                        self.s.model.types.resolved(FOLDER_TYPE_KEY, name);
                        resolved = true;
                    }
                    None => service.folder_type_name(
                        crate::workspace::route::tag(self.s.id, 0),
                        FOLDER_TYPE_KEY,
                    ),
                }
            }
            if resolved {
                self.s.model.type_names_changed();
            }
        }
        if self.s.views.mode == crate::views::ViewMode::MillerColumns {
            if let Some(batch) = self.s.views.miller.plan_icons(&mut self.s.model, size) {
                service.request_batch(
                    crate::workspace::route::tag(self.s.id, self.s.model.icons.generation),
                    size,
                    batch,
                );
            }
            self.s.plan.icons = None;
            return;
        }
        let range = self.s.views.active().visible_range(&self.s.model);
        let plan_key = (
            range.start,
            range.end,
            self.s.model.icons.generation,
            self.w.shell.accepted,
            // Re-projection (inline tree, filter, grouping) changes the rows in range.
            self.s.model.text_generation,
        );
        if self.s.plan.icons != Some(plan_key) {
            self.s.plan.icons = Some(plan_key);
            let (tree, folder) = (&self.s.model.tree, self.s.navigation.current.as_path());
            let search_paths = &self.s.model.search_paths;
            let resolve = |id: u32| {
                if id >= crate::pane::tree::BASE {
                    tree.entry(id)
                } else {
                    Some((
                        listing
                            .entries
                            .get(id as usize)
                            .or_else(|| pages.as_ref()?.entry(id as usize))?,
                        search_paths
                            .as_ref()
                            .and_then(|paths| paths.get(id as usize))
                            .or_else(|| pages.as_ref()?.path(id as usize))
                            .and_then(|p| p.parent())
                            .unwrap_or(folder),
                    ))
                }
            };
            let may_read = |of: &std::path::Path| icons::may_read_files_in(of, folder);
            if let Some(batch) =
                self.s
                    .model
                    .icons
                    .plan_resolved(&resolve, &may_read, &self.s.model.indices, range)
            {
                service.request_batch(
                    crate::workspace::route::tag(self.s.id, self.s.model.icons.generation),
                    size,
                    batch,
                );
            }
        }
    }
    pub(crate) fn status_info(&self) -> Info {
        if self.s.location == special::Location::RecycleBin {
            return self.bin_status();
        }
        if let Some(disk) = &self.s.disk {
            let strings = self.s.model.strings;
            return Info {
                message: Some(disk.status(strings)),
                notice: true,
                view: Some(strings.t(oriel_core::catalogue::Key::Disk_Title)),
                ..Default::default()
            };
        }
        if let Some(mode) = self.s.location.mode() {
            return Info {
                message: self.s.home.message.clone(),
                view: Some(browse::strings().view_name(mode)),
                ..Default::default()
            };
        }
        let model = if self.in_miller() {
            self.s.views.miller.active_model(&self.s.model)
        } else {
            &self.s.model
        };
        let mut info = Info {
            count: model.listing.as_ref().map(|_| {
                (0..model.indices.len())
                    .filter(|&p| model.depth(p) == 0)
                    .count() as u64
            }),
            disk: self.w.shell.disk,
            message: if self.w.shell.message.is_some() {
                self.w.shell.message.clone()
            } else if self.s.search.active() {
                Some(self.s.search.status.clone())
            } else {
                self.w.shell.message.clone()
            },
            notice: self.s.search.active() && self.w.shell.message.is_none(),
            view: Some(browse::strings().view_name(self.s.views.mode)),
            ..Info::default()
        };
        if model.listing.is_some() {
            info.selected = model.selection.selected.len() as u64;
            info.selected_bytes = model
                .selection
                .selected
                .iter()
                .filter_map(|&id| model.entry(id))
                .filter(|e| !e.is_dir())
                .map(|e| e.size)
                .sum();
        }
        info
    }
    pub(crate) fn prepare_status(&mut self, ctx: &mut PaneContext<'_>) {
        // The window's one status bar shows the active pane (M5.7).
        if !ctx.active {
            return;
        }
        let Some(text) = &*ctx.text else {
            return;
        };
        let segments = status::segments(
            browse::strings(),
            &self.status_info(),
            &self.w.separator,
            &self.w.decimal,
        );
        if let Err(e) = self.w.status.prepare(text, segments) {
            error(ctx.diag, &format!("status text layout: {e}"));
        }
    }
    pub(crate) fn toggle_hidden(&mut self, ctx: &mut PaneContext<'_>) {
        self.apply_hidden(ctx, !self.s.model.show_hidden);
    }
    pub(crate) fn apply_hidden(&mut self, ctx: &mut PaneContext<'_>, show: bool) {
        if self.s.model.set_show_hidden(show) {
            self.ensure_focus_visible();
        }
        self.sync_miller_options();
        ctx.settings.set_bool("showHiddenFiles", show);
        record(
            ctx.diag,
            "show_hidden_toggled",
            &[("show", &show.to_string())],
        );
        ctx.changed(true);
    }
    pub(crate) fn toggle_extensions(&mut self, ctx: &mut PaneContext<'_>) {
        self.apply_extensions(ctx, !self.s.model.show_file_extensions());
    }
    pub(crate) fn apply_extensions(&mut self, ctx: &mut PaneContext<'_>, show: bool) {
        self.s.model.set_show_file_extensions(show);
        self.sync_miller_options();
        ctx.settings.set_bool("showFileExtensions", show);
        ctx.changed(true);
    }
    /// Browse state written into settings.json together with the placement.
    /// Always the folder state underneath: Home / Recycle Bin
    /// never change `prefs.mode`, so a special location is never written as the
    /// startup view (90 §04), while settings changed this session are still saved.
    pub(crate) fn store_browse_settings(&mut self, settings: &mut Settings) {
        // Do not materialize missing defaults as user preference changes.
        for (keys, order) in SORT_KEYS
            .into_iter()
            .zip([self.s.sort.details, self.s.sort.miller_list])
        {
            if read_sort(settings, keys) != order {
                write_sort(settings, keys, order);
            }
        }
        self.s.views.details.take_prefs_dirty();
        self.s.views.details.prefs().borrow().prefs.save(settings);
        self.s.views.miller.store(settings);
        if self.s.persist_view {
            self.s.prefs.store(settings);
        }
        // apply_hidden / apply_extensions already update the window snapshot.
        if self.s.model.listing.is_some() && !self.s.search.is_whole_computer() {
            let current = self.s.navigation.current.to_string_lossy().into_owned();
            settings.set_string("lastFolder", &current);
        }
    }
}

/// Sort-slot keys (03 §7): Details keeps the M2 keys; Miller / List share the other pair.
const SORT_KEYS: [(&str, &str); 2] = [
    ("detailsSortColumn", "detailsSortAscending"),
    ("millerSortColumn", "millerSortAscending"),
];
fn read_sort(settings: &Settings, (column, ascending): (&str, &str)) -> oriel_fs::SortOrder {
    let column = match settings.string_value(column) {
        Some("Modified") => oriel_fs::SortColumn::Modified,
        Some("Type") => oriel_fs::SortColumn::Type,
        Some("Size") => oriel_fs::SortColumn::Size,
        Some("Git") => oriel_fs::SortColumn::Git,
        _ => oriel_fs::SortColumn::Name,
    };
    let direction = if settings.bool_value(ascending) == Some(false) {
        oriel_fs::SortDirection::Descending
    } else {
        oriel_fs::SortDirection::Ascending
    };
    oriel_fs::SortOrder { column, direction }
}
fn write_sort(
    settings: &mut Settings,
    (column, ascending): (&str, &str),
    order: oriel_fs::SortOrder,
) {
    let name = match order.column {
        oriel_fs::SortColumn::Name => "Name",
        oriel_fs::SortColumn::Modified => "Modified",
        oriel_fs::SortColumn::Type => "Type",
        oriel_fs::SortColumn::Size => "Size",
        oriel_fs::SortColumn::Git => "Git",
    };
    settings.set_string(column, name);
    settings.set_bool(
        ascending,
        order.direction == oriel_fs::SortDirection::Ascending,
    );
}
/// Settings → both sort slots (unknown/invalid values fall back to Name ascending).
pub fn sort_from_settings(settings: &Settings) -> crate::pane::model::SortState {
    crate::pane::model::SortState {
        details: read_sort(settings, SORT_KEYS[0]),
        miller_list: read_sort(settings, SORT_KEYS[1]),
    }
}
pub fn store_sort(settings: &mut Settings, sort: &crate::pane::model::SortState) {
    write_sort(settings, SORT_KEYS[0], sort.details);
    write_sort(settings, SORT_KEYS[1], sort.miller_list);
}

fn virtual_icon_batch(root: &std::path::Path, miller: bool) -> bool {
    // Miller filters virtual columns individually, leaving local ancestors eligible.
    miller || oriel_ops::remote::is_remote(root)
}

#[test]
fn s2_archive_navigation_keeps_miller_icon_batches() {
    for path in [r"archive://D:\sample.zip", r"archive://D:\sample.zip\inner"] {
        let root = std::path::Path::new(path);
        assert!(oriel_core::location::VirtualLocation::from_path(root).is_some());
        assert!(virtual_icon_batch(root, true));
        assert!(!virtual_icon_batch(root, false));
    }
}

#[cfg(test)]
mod local_open_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn archives_open_like_folders_and_everything_else_in_its_program() {
        let open = |path: &str| local_open(Path::new(path));
        assert_eq!(open(r"D:\Work\notes.txt"), LocalOpen::Program);
        assert_eq!(open(r"D:\Work\setup.exe"), LocalOpen::Program);
        assert_eq!(open(r"D:\Work\Notes.LNK"), LocalOpen::Shortcut);
        for archive in [r"D:\Work\old.zip", r"D:\Work\old.7z"] {
            let folder = PathBuf::from(format!("archive://{archive}"));
            assert_eq!(open(archive), LocalOpen::Folder(folder));
        }
    }

    #[test]
    fn a_shortcut_that_leads_nowhere_is_no_archive() {
        assert_eq!(
            archive_behind_shortcut(Path::new(r"D:\missing\old.lnk")),
            None
        );
    }
}

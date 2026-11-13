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

pub(crate) const WM_SHELL: u32 = WM_APP + 11;

/// Coalesced, payload-free wake from worker threads. Clear before draining.
#[derive(Clone)]
pub(crate) struct Poster {
    window: Arc<AtomicIsize>,
    posted: Arc<AtomicBool>,
    message: u32,
}
impl Poster {
    pub(crate) fn new(window: Arc<AtomicIsize>, message: u32) -> Self {
        Self {
            window,
            posted: Arc::new(AtomicBool::new(false)),
            message,
        }
    }
    pub(crate) fn post(&self) {
        let hwnd = self.window.load(Ordering::Acquire);
        if hwnd == 0 || self.posted.swap(true, Ordering::AcqRel) {
            return;
        }
        // SAFETY: asynchronous post only (never SendMessage); a failed post resets
        // the flag so the next completion can try again.
        if platform::post(HWND(hwnd as *mut _), self.message).is_err() {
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
    /// Listing whose distinct extensions were already planned for type names.
    typed_listing: usize,
    planned: Option<(usize, usize, u64, u64)>,
    accepted: u64,
}
impl Shell {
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
            typed_listing: 0,
            planned: None,
            accepted: 0,
        }
    }
    pub(crate) fn take_service(&mut self) -> Option<IconService> {
        self.service.take()
    }
}

impl Pane {
    /// After the first frame (with GPU init): two STA workers load Shell/WIC.
    pub(crate) fn start_shell(&mut self, ctx: &mut PaneContext<'_>) {
        if self.shell.service.is_some() || ctx.closing {
            return;
        }
        let poster = self.shell.poster.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || poster.post());
        match IconService::start(self.shell.sender.clone(), wake) {
            Ok(service) => {
                self.shell.service = Some(service);
                record(ctx.diag, "icon_service_started", &[]);
                *ctx.dirty = true;
            }
            Err(e) => error(ctx.diag, &format!("icon service: {e}")),
        }
    }
    /// Disk free/total for the current folder's volume, off the UI thread.
    pub(crate) fn request_disk(&mut self, ctx: &mut PaneContext<'_>, path: PathBuf) {
        self.shell.disk_generation += 1;
        let generation = self.shell.disk_generation;
        let sender = self.shell.disk_sender.clone();
        let poster = self.shell.poster.clone();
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
    pub(crate) fn open_file(&mut self, ctx: &mut PaneContext<'_>, name: String, path: PathBuf) {
        let Some(service) = &self.shell.service else {
            return;
        };
        self.shell.next_open += 1;
        let key = self.shell.next_open;
        self.shell.opening.insert(key, name);
        self.shell.message = None;
        service.open_default(0, key, path);
        record(ctx.diag, "open_requested", &[]);
    }
    pub(crate) fn poll_shell(&mut self, ctx: &mut PaneContext<'_>) {
        self.shell.poster.clear();
        // A wake can also mean "generic icons are ready" with no channel result.
        let mut changed = self.model.icons.generic_missing().contains(&true);
        let mut changed_types = false;
        let pending_before = self.model.types.pending();
        while let Ok(result) = self.shell.results.try_recv() {
            match result {
                ShellResult::Icon {
                    generation,
                    key,
                    bitmap,
                    ..
                } => {
                    if self
                        .views
                        .miller
                        .accept_icon(&mut self.model, generation, key, bitmap)
                    {
                        self.shell.accepted += 1;
                        changed = true;
                    }
                }
                ShellResult::TypeName { key, name, .. } => {
                    changed_types |= self.model.types.accept(key, name);
                }
                ShellResult::Opened { key, result, .. } => {
                    let name = self.shell.opening.remove(&key).unwrap_or_default();
                    if let Err(e) = result {
                        let text = e.message();
                        let text = if text.is_empty() {
                            format!("0x{:08X}", e.code().0 as u32)
                        } else {
                            text.trim().to_owned()
                        };
                        error(ctx.diag, &format!("open_default: {e}"));
                        self.shell.message = Some(browse::strings().open_failed(&name, &text));
                        changed = true;
                    }
                }
                ShellResult::WorkerError { worker, error: e } => {
                    error(ctx.diag, &format!("icon worker {worker}: {e}"));
                }
            }
        }
        // The last outstanding name (even a failed one) releases a Type re-sort.
        if changed_types || (pending_before > 0 && self.model.types.pending() == 0) {
            self.model.type_names_changed();
            changed = true;
        }
        while let Ok((generation, disk)) = self.shell.disk_results.try_recv() {
            if generation == self.shell.disk_generation {
                self.shell.disk = disk;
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
        let Some(service) = &self.shell.service else {
            return;
        };
        let size = IconSize::new((self.icon_area_dip() * ctx.g.dpi() / 96.0).round() as u32);
        self.model.icons.set_size(size);
        let missing = self.model.icons.generic_missing();
        for (folder, kind) in [(false, GenericKind::File), (true, GenericKind::Folder)] {
            if missing[usize::from(folder)] {
                if let Some(bitmap) = service.generic_icon(kind, size) {
                    self.model.icons.set_generic(folder, bitmap);
                }
            }
        }
        let Some(listing) = self.model.listing.clone() else {
            return;
        };
        let listing_id = Arc::as_ptr(&listing) as usize;
        if self.shell.typed_listing != listing_id {
            self.shell.typed_listing = listing_id;
            let (extensions, folder) = self.model.types.missing(listing.entries.iter());
            let mut resolved = false;
            for (key, ext) in extensions {
                match service.cached_type_name(&ext) {
                    Some(name) => {
                        self.model.types.resolved(key, name);
                        resolved = true;
                    }
                    None => service.type_name(0, key, &ext),
                }
            }
            if folder {
                match service.cached_folder_type_name() {
                    Some(name) => {
                        self.model.types.resolved(FOLDER_TYPE_KEY, name);
                        resolved = true;
                    }
                    None => service.folder_type_name(0, FOLDER_TYPE_KEY),
                }
            }
            if resolved {
                self.model.type_names_changed();
            }
        }
        if self.views.mode == crate::views::ViewMode::MillerColumns {
            if let Some(batch) = self.views.miller.plan_icons(&mut self.model, size) {
                service.request_batch(self.model.icons.generation, size, batch);
            }
            self.shell.planned = None;
            return;
        }
        let range = self.views.active().visible_range(&self.model);
        let plan_key = (
            range.start,
            range.end,
            self.model.icons.generation,
            self.shell.accepted,
        );
        if self.shell.planned != Some(plan_key) {
            self.shell.planned = Some(plan_key);
            if let Some(batch) = self.model.icons.plan(
                &listing.entries,
                &self.model.indices,
                range,
                &self.navigation.current,
            ) {
                service.request_batch(self.model.icons.generation, size, batch);
            }
        }
    }
    pub(crate) fn status_info(&self) -> Info {
        let model = if self.in_miller() {
            self.views.miller.active_model(&self.model)
        } else {
            &self.model
        };
        let mut info = Info {
            count: model.listing.as_ref().map(|_| model.indices.len() as u64),
            disk: self.shell.disk,
            message: self.shell.message.clone(),
            view: Some(browse::strings().view_name(self.views.mode)),
            ..Info::default()
        };
        if let Some(listing) = &model.listing {
            info.selected = model.selection.selected.len() as u64;
            info.selected_bytes = model
                .selection
                .selected
                .iter()
                .filter_map(|&id| listing.entries.get(id as usize))
                .filter(|e| !e.is_dir())
                .map(|e| e.size)
                .sum();
        }
        info
    }
    pub(crate) fn prepare_status(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(text) = &*ctx.text else {
            return;
        };
        let segments = status::segments(
            browse::strings(),
            &self.status_info(),
            &self.separator,
            &self.decimal,
        );
        if let Err(e) = self.status.prepare(text, segments) {
            error(ctx.diag, &format!("status text layout: {e}"));
        }
    }
    pub(crate) fn toggle_hidden(&mut self, ctx: &mut PaneContext<'_>) {
        let show = !self.model.show_hidden;
        if self.model.set_show_hidden(show) {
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
        let show = !self.model.show_file_extensions();
        self.model.set_show_file_extensions(show);
        self.sync_miller_options();
        ctx.settings.set_bool("showFileExtensions", show);
        ctx.changed(true);
    }
    /// Browse state written into settings.json together with the placement.
    pub(crate) fn store_browse_settings(&mut self, ctx: &mut PaneContext<'_>) {
        store_sort(ctx.settings, &self.sort);
        self.views.miller.store(ctx.settings);
        if self.persist_view {
            self.prefs.store(ctx.settings);
        }
        ctx.settings
            .set_bool("showHiddenFiles", self.model.show_hidden);
        ctx.settings
            .set_bool("showFileExtensions", self.model.show_file_extensions());
        if self.model.listing.is_some() {
            let current = self.navigation.current.to_string_lossy().into_owned();
            ctx.settings.set_string("lastFolder", &current);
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

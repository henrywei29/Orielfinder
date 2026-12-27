//! Miller commands capture the column path before starting navigation.
mod work;

use super::*;
use crate::pane::{navigation::key, selection::Move};
use crate::views::ViewMode;
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};

pub(crate) const WM_MILLER: u32 = WM_APP + 17;
pub(crate) const TIMER_MILLER_OPEN: usize = 11;

pub(super) enum Activation {
    Spring,
    Open,
    Keyboard,
}

// Archives open as columns without passing through Pane::open_file.
fn note_archive(
    store: Option<&oriel_core::settings::SettingsStore>,
    activation: &Activation,
    path: &Path,
) {
    if !matches!(activation, Activation::Spring) {
        super::shell::note_recent_file(store, path);
    }
}

#[test]
fn recent_archive_only_records_explicit_local_open() {
    use oriel_core::settings::{Settings, SettingsStore};
    let store = SettingsStore::new(&Settings::default(), PathBuf::new());
    let path = Path::new(r"D:\outer.zip");
    note_archive(Some(&store), &Activation::Spring, path);
    note_archive(
        Some(&store),
        &Activation::Open,
        Path::new(r"archive://D:\outer.zip/nested.zip"),
    );
    assert!(store.recent_items().local().is_empty());
    note_archive(Some(&store), &Activation::Keyboard, path);
    assert_eq!(store.recent_items().local()[0].path, path);
}

#[test]
fn nested_archive_only_expands_on_explicit_open() {
    let parent = Path::new(r"archive://D:\outer.zip/sub");
    let path = Path::new(r"archive://D:\outer.zip/sub/inner.7z");
    assert!(super::shell::archive_open(path, false).is_none());
    assert_eq!(
        super::shell::archive_open(path, true),
        Some(super::shell::ArchiveOpen::Folder)
    );
    let columns = crate::views::miller::column_paths(path);
    assert!(columns.ends_with(&[parent.to_owned(), path.to_owned()]));
}

pub(crate) struct State {
    pub(super) work: work::Work,
    pending: Option<(PathBuf, PathBuf, u64)>,
    pub(super) open: Option<Open>,
    pub(super) single_click: bool,
}

pub(super) struct Open {
    pub(super) parent: PathBuf,
    pub(super) focus_child: bool,
    pub(super) focus_password: bool,
    pub(super) keep_suffix: bool,
}

impl State {
    pub(super) fn relocate(&mut self, old: &Path, new: &Path) {
        if let Some((parent, path, _)) = &mut self.pending {
            if let Some(p) = super::rename::relocate(parent, old, new) {
                *parent = p;
            }
            if let Some(p) = super::rename::relocate(path, old, new) {
                *path = p;
            }
        }
        if let Some(open) = &mut self.open {
            if let Some(p) = super::rename::relocate(&open.parent, old, new) {
                open.parent = p;
            }
        }
    }
    pub(super) fn new(wake: crate::workspace::Wake, settings: &Settings) -> Self {
        Self {
            work: work::Work::new(wake),
            pending: None,
            open: None,
            single_click: settings.string_value("millerClickBehavior") != Some("double"),
        }
    }
}

impl Pane<'_> {
    #[cfg(not(feature = "release"))]
    pub(crate) fn settings_feature_state(&self, ctx: &PaneContext<'_>) {
        let model = &self.s.model;
        let (_, thumbs) = model
            .thumbs
            .visible_stats(|pixels| ctx.g.bitmap_cached(pixels));
        record(
            ctx.diag,
            "settings_feature_state",
            &[
                ("pane", &self.s.id.0.to_string()),
                ("view", &self.s.views.mode.value().to_string()),
                ("path", &model.root.to_string_lossy()),
                ("location", self.s.location.address().unwrap_or("folder")),
                ("hidden", &model.show_hidden.to_string()),
                ("extensions", &model.show_file_extensions().to_string()),
                ("items", &model.indices.len().to_string()),
                ("miller_single", &self.s.miller.single_click.to_string()),
                ("undo_limit", &self.w.ops.history.depth().to_string()),
                ("undo_count", &self.w.ops.history.len().to_string()),
                ("thumb_bitmaps", &thumbs.bitmaps.to_string()),
                ("thumb_visible", &thumbs.visible.to_string()),
                ("thumb_generation", &model.thumbs.generation.to_string()),
                (
                    "names",
                    &model
                        .indices
                        .iter()
                        .take(10)
                        .map(|id| {
                            model.entry(*id).map_or_else(String::new, |e| {
                                String::from_utf16_lossy(
                                    e.display_name(model.show_file_extensions()),
                                )
                            })
                        })
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
            ],
        );
    }
    pub(crate) fn apply_miller_preferences(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.miller.single_click =
            ctx.settings.get_string("millerClickBehavior").as_deref() != Some("double");
        self.cancel_miller_open(ctx);
        self.s.views.miller.update_behavior(ctx.settings);
    }
    pub(crate) fn in_miller(&self) -> bool {
        self.s.views.mode == ViewMode::MillerColumns
    }

    pub(super) fn show_miller_path(
        &mut self,
        parent: Option<&Path>,
        focus: bool,
        keep_suffix: bool,
    ) {
        if self.s.search.active() {
            self.s.views.miller.show_search(&self.s.search.scope);
            return;
        }
        self.s.views.miller.show_path(
            &self.s.navigation.current,
            &mut self.s.model,
            parent,
            focus,
            keep_suffix,
        );
    }

    pub(super) fn sync_miller_options(&mut self) {
        if self.in_miller() {
            self.s.views.miller.sync_options(&self.s.model);
            self.s.miller.work.invalidate_counts();
        }
    }

    /// A3 / A4: a smooth horizontal Miller scroll runs on the pane's scroll
    /// timer (shared with wheel scrolling), only while it moves.
    pub(crate) fn arm_miller_scroll(&self, ctx: &PaneContext<'_>) {
        if self.s.views.miller.scrolling_x() {
            platform::set_timer(ctx.hwnd, super::browse::TIMER_SCROLL, 10);
        }
    }
    pub(crate) fn cancel_miller_open(&mut self, ctx: &PaneContext<'_>) {
        if self.s.miller.pending.take().is_some() {
            platform::kill_timer(ctx.hwnd, TIMER_MILLER_OPEN);
        }
    }

    fn miller_selected(&self) -> Option<(PathBuf, PathBuf, bool)> {
        let view = &self.s.views.miller;
        let model = view.active_model(&self.s.model);
        if model.selection.selected.len() != 1 {
            return None;
        }
        let id = *model.selection.selected.iter().next()?;
        let entry = model.entry(id)?;
        let parent = view.path(view.active_index())?.to_path_buf();
        let path = if let Some(l) = oriel_core::location::VirtualLocation::from_path(&parent) {
            l.child_path(&entry.name_string())?
        } else {
            parent.join(OsString::from_wide(entry.name()))
        };
        if let Some(zip) = oriel_core::location::local_zip_root(&path, entry.is_dir()) {
            return Some((parent, zip, true));
        }
        Some((parent, path, entry.is_dir()))
    }

    pub(super) fn cancel_miller_load(&mut self, ctx: &mut PaneContext<'_>, keep: Option<&Path>) {
        if self.s.miller.open.is_none()
            || self
                .s
                .navigation
                .loading
                .as_deref()
                .is_none_or(|loading| keep.is_some_and(|path| key(path) == key(loading)))
        {
            return;
        }
        self.s.load.loader.cancel();
        self.s.load.generation = 0;
        self.s.navigation.fail();
        self.s.miller.open = None;
        self.finish_loading(ctx);
        self.post_path_display(ctx);
        self.schedule_watch(ctx);
    }

    pub(super) fn miller_selection_changed(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.search.active() {
            return;
        }
        self.cancel_miller_open(ctx);
        if self.s.rename.editor.is_some() {
            return;
        }
        let selected = self.miller_selected();
        let matching = selected
            .as_ref()
            .filter(|(_, _, directory)| *directory)
            .map(|(_, path, _)| path.as_path());
        self.cancel_miller_load(ctx, matching);
        let Some((parent, path, directory)) = selected else {
            return;
        };
        if !directory {
            if key(&parent) != key(&self.s.navigation.current) {
                self.open_miller_column(ctx, parent.clone(), parent, true, true);
            }
        } else if (self.s.miller.single_click
            || oriel_core::location::archive_location(&path).is_some_and(|l| l.inner().is_empty()))
            && self.s.views.miller.adjacent_child(&path).is_none()
        {
            self.s.miller.pending = Some((parent, path, self.now_ms(ctx).saturating_add(150)));
            platform::set_timer(ctx.hwnd, TIMER_MILLER_OPEN, 150);
        }
    }

    /// A folder shown as a Miller column was deleted or moved away (a job of ours,
    /// another program): the columns from the first vanished folder on are dropped
    /// and the last remaining column becomes the current folder (06 "Miller 清理后续
    /// 列"). Returns whether columns were dropped. The first column is never dropped
    /// here; a vanished first column is the normal load-error case. Only a column
    /// whose parent column was `touched` (job / watcher) is checked, and never a
    /// UNC path: the existence check runs on the UI thread.
    pub(crate) fn prune_vanished_miller_columns(
        &mut self,
        ctx: &mut PaneContext<'_>,
        touched: &[PathBuf],
    ) -> bool {
        if !self.in_miller() || self.s.location != special::Location::Folder {
            return false;
        }
        let paths = self.s.views.miller.paths();
        let Some(first_gone) = (1..paths.len()).find(|&i| {
            touched.iter().any(|t| key(t) == key(&paths[i - 1]))
                && !paths[i].as_os_str().to_string_lossy().starts_with(r"\\")
                && oriel_core::location::VirtualLocation::from_path(&paths[i]).is_none()
                && !paths[i].is_dir()
        }) else {
            return false;
        };
        let Some(keep) = first_gone.checked_sub(1).map(|i| paths[i].clone()) else {
            return false;
        };
        record(
            ctx.diag,
            "miller_columns_pruned",
            &[
                ("from", &first_gone.to_string()),
                ("columns", &paths.len().to_string()),
            ],
        );
        let parent = keep
            .parent()
            .map_or_else(|| keep.clone(), Path::to_path_buf);
        self.open_miller_column(ctx, parent, keep, true, false);
        true
    }

    pub(crate) fn miller_open_tick(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.rename.editor.is_some() {
            self.cancel_miller_open(ctx);
            return;
        }
        let pending = self.s.miller.pending.take();
        platform::kill_timer(ctx.hwnd, TIMER_MILLER_OPEN);
        if let Some((parent, path, deadline)) = pending {
            let remaining = deadline.saturating_sub(self.now_ms(ctx));
            if remaining > 0 {
                self.s.miller.pending = Some((parent, path, deadline));
                platform::set_timer(ctx.hwnd, TIMER_MILLER_OPEN, remaining as u32);
                return;
            }
            if self.in_miller()
                && self.miller_selected() == Some((parent.clone(), path.clone(), true))
            {
                self.open_miller_column(ctx, parent, path, false, false);
            }
        }
    }

    pub(super) fn open_miller_column(
        &mut self,
        ctx: &mut PaneContext<'_>,
        parent: PathBuf,
        path: PathBuf,
        focus_child: bool,
        keep_suffix: bool,
    ) {
        self.cancel_miller_open(ctx);
        self.finish_marquee(ctx);
        if !self.s.navigation.begin(path.clone(), None) {
            if focus_child {
                if let Some(index) = self.s.views.miller.adjacent_child(&path) {
                    self.s
                        .views
                        .miller
                        .focus_column_animated(index, &mut self.s.model, true);
                    self.arm_miller_scroll(ctx);
                    self.miller_selection_changed(ctx);
                } else if let Some(open) = &mut self.s.miller.open {
                    if self
                        .s
                        .navigation
                        .loading
                        .as_ref()
                        .is_some_and(|p| key(p) == key(&path))
                    {
                        open.focus_child = true;
                    }
                }
            }
            return;
        }
        self.s.miller.open = Some(Open {
            parent,
            focus_child,
            focus_password: false,
            keep_suffix,
        });
        if keep_suffix {
            if let Some(listing) = self.s.views.miller.loaded_listing(&path) {
                self.s.load.loader.cancel();
                self.s.load.generation = 0;
                self.stop_watch(ctx, false);
                self.s.watch.abandoned = None;
                self.accept_listing(ctx, path, listing, true);
                return;
            }
        }
        self.load_requested(ctx, path, false);
    }

    /// Double-click and menu Open only move focus for a password prompt.
    pub(super) fn miller_open_archive(
        &mut self,
        ctx: &mut PaneContext<'_>,
        parent: PathBuf,
        path: PathBuf,
    ) {
        self.open_miller_column(ctx, parent, path.clone(), false, false);
        if let Some(open) = self.s.miller.open.as_mut() {
            open.focus_password = true;
        } else if self.s.model.panel.encrypted() && key(&path) == key(&self.s.navigation.current) {
            self.s.model.panel.password.request_focus = true;
            let index = self.s.views.miller.current_index();
            self.s
                .views
                .miller
                .focus_column_animated(index, &mut self.s.model, true);
            self.arm_miller_scroll(ctx);
            ctx.changed(true);
        }
    }
    pub(super) fn miller_activate_row(
        &mut self,
        ctx: &mut PaneContext<'_>,
        id: u32,
        activation: Activation,
    ) {
        let explicit = !matches!(activation, Activation::Spring);
        if self.s.search.active() {
            if explicit {
                self.open_search_result(ctx, id);
            }
            return;
        }
        let view = &self.s.views.miller;
        let model = view.active_model(&self.s.model);
        let Some(entry) = model.entry(id) else { return };
        let Some(parent) = view.path(view.active_index()) else {
            return;
        };
        let path = if let Some(l) = oriel_core::location::VirtualLocation::from_path(parent) {
            let Some(p) = l.child_path(&entry.name_string()) else {
                return;
            };
            p
        } else {
            parent.join(OsString::from_wide(entry.name()))
        };
        let zip = oriel_core::location::local_zip_root(&path, entry.is_dir());
        if zip.is_some() {
            note_archive(ctx.store, &activation, &path);
        }
        if !matches!(activation, Activation::Keyboard) || model.selection.selected.len() > 1 {
            if let Some(zip) = zip {
                if explicit {
                    self.miller_open_archive(ctx, parent.to_owned(), zip);
                }
                return;
            }
        }
        // Enter and Right use the folder path for both an existing column
        // and a pending open, including a password or load-error page.
        if zip.is_some()
            || entry.is_dir()
            || super::shell::archive_open(&path, explicit)
                == Some(super::shell::ArchiveOpen::Folder)
        {
            let path = zip.unwrap_or(path);
            if let Some(index) = view.adjacent_child(&path) {
                self.cancel_miller_open(ctx);
                if explicit {
                    if self.s.model.panel.encrypted()
                        && index == self.s.views.miller.current_index()
                    {
                        self.s.model.panel.password.request_focus = true;
                        ctx.changed(true);
                    }
                    self.s
                        .views
                        .miller
                        .focus_column_animated(index, &mut self.s.model, true);
                    self.arm_miller_scroll(ctx);
                    self.miller_selection_changed(ctx);
                }
            } else {
                self.open_miller_column(ctx, parent.to_path_buf(), path, explicit, false);
            }
        } else if explicit {
            self.open_file(ctx, entry.name_string(), path);
        }
    }

    pub(crate) fn width_shortcut(&mut self, ctx: &mut PaneContext<'_>, equalize: bool) {
        if !self.in_miller() {
            return;
        }
        let view = &mut self.s.views.miller;
        let strings = self.s.model.strings;
        let message = if equalize {
            view.equalize(&self.s.model);
            strings.columns_equalized()
        } else {
            if let Some(text) = ctx.text.as_ref() {
                if let Err(e) = view.fit_each(&self.s.model, text) {
                    error(ctx.diag, &format!("Miller column autofit: {e}"));
                }
            }
            strings.columns_autofit()
        };
        self.toast(ctx, message, super::toast::ToastKind::Success, None);
        ctx.changed(true);
    }
    pub(super) fn miller_key(&mut self, ctx: &mut PaneContext<'_>, chord: KeyChord) -> bool {
        let view = &mut self.s.views.miller;
        let index = view.active_index();
        match chord.vk {
            0x08 if !chord.ctrl
                && !chord.shift
                && oriel_core::location::archive_location(&self.s.navigation.current).is_some() =>
            {
                self.navigate_parent(ctx);
            }
            0x25 | 0x08 if !chord.ctrl && !chord.shift => {
                self.cancel_miller_open(ctx);
                self.cancel_miller_load(ctx, None);
                if let Some(previous) = index.checked_sub(1) {
                    self.s
                        .views
                        .miller
                        .focus_column_animated(previous, &mut self.s.model, true);
                    self.arm_miller_scroll(ctx);
                }
            }
            0x27 | 0x0d if !chord.ctrl && !chord.shift => {
                let model = view.active_model(&self.s.model);
                if let Some(id) = model.selection.focus {
                    if chord.vk == 0x0d
                        || model.entry(id).is_some_and(|entry| {
                            entry.is_dir()
                                || oriel_core::location::is_browsable_archive_name(
                                    &entry.name_string(),
                                    false,
                                )
                        })
                    {
                        self.miller_activate_row(ctx, id, Activation::Keyboard);
                    }
                }
            }
            0x20 if chord.ctrl || view.checkboxes_enabled() => {
                let m = view.active_model_mut(&mut self.s.model);
                m.typeahead.clear();
                m.selection.space(true);
                self.cancel_miller_open(ctx);
                self.cancel_miller_load(ctx, None);
            }
            vk => {
                let movement = match vk {
                    0x26 => Move::Up,
                    0x28 => Move::Down,
                    0x24 => Move::Home,
                    0x23 => Move::End,
                    0x21 => Move::PageUp,
                    0x22 => Move::PageDown,
                    _ => return false,
                };
                view.key_move(&mut self.s.model, movement, chord.ctrl, chord.shift);
                if chord.ctrl || chord.shift {
                    self.cancel_miller_open(ctx);
                    self.cancel_miller_load(ctx, None);
                } else {
                    self.miller_selection_changed(ctx);
                }
            }
        }
        ctx.ui.input.keyboard_cues = true;
        ctx.changed(true);
        true
    }

    pub(super) fn miller_grip_press(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: [f32; 2],
        ctrl: bool,
        double: bool,
    ) -> bool {
        let view = &mut self.s.views.miller;
        let Some(index) = view.grip_at(point) else {
            return false;
        };
        if double {
            if let Some(engine) = ctx.text.as_ref() {
                if let Err(e) = view.fit(&self.s.model, engine, index, ctrl) {
                    error(ctx.diag, &format!("Miller column autofit: {e}"));
                }
            }
        } else {
            let outer = if !ctrl && view.outer_grip(index) {
                crate::window::placement::miller_resize_bounds(ctx.hwnd, ctx.g.dpi())
            } else {
                None
            };
            view.start_resize(index, point[0], ctrl, outer);
        }
        ctx.changed(true);
        true
    }

    pub(super) fn interaction_model_mut(&mut self) -> &mut FolderModel {
        if self.in_miller() {
            self.s.views.miller.active_model_mut(&mut self.s.model)
        } else {
            &mut self.s.model
        }
    }
    pub(super) fn interaction_model(&self) -> &FolderModel {
        if self.in_miller() {
            self.s.views.miller.active_model(&self.s.model)
        } else {
            &self.s.model
        }
    }

    pub(super) fn miller_list_press(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: POINT,
        keys: usize,
    ) -> bool {
        let p = [point.x as f32, point.y as f32];
        let view = &mut self.s.views.miller;
        if view.column_at(p) != Some(view.active_index())
            || !crate::views::scroll::contains(view.body(), p[0], p[1])
        {
            return false;
        }
        let ctrl = keys & 8 != 0;
        let shift = keys & 4 != 0;
        let model = view.active_model_mut(&mut self.s.model);
        if model.panel.page(model.indices.len()) != crate::pane::state::Page::Rows {
            return false;
        }
        // The marquee borrows the active column model separately from the view.
        let mut detached = view.take_active();
        let model = detached.as_mut().unwrap_or(&mut self.s.model);
        let starting = self.s.marquee.press_in_view(view, model, p, ctrl, shift);
        let mut deferred = None;
        let item = if starting {
            model.typeahead.clear();
            self.s.marquee_cancel_generation = ctx.ui.input.cancel_generation;
            view.item_at(model, p[0], p[1])
        } else {
            // A press on an already selected item keeps a multi-selection until the
            // release (drag source, M4.6).
            let under = view.item_at(model, p[0], p[1]);
            if Self::defer_click(model, under, keys) {
                model.typeahead.clear();
                deferred = under
                    .and_then(crate::views::Item::entry)
                    .map(|id| (id, ctrl));
                under
            } else {
                view.select_pointer(model, p[0], p[1], ctrl, shift)
            }
        };
        let (time, config) = platform::click_config(ctx.g.dpi() as u32);
        let double = model.double_click.press(
            item.map(|i| i.click_key()),
            time,
            [point.x, point.y],
            config,
        );
        view.restore_active(detached);
        if ctrl || shift {
            self.cancel_miller_load(ctx, None);
        }
        if !starting && !double {
            self.arm_drag(point, item, deferred);
        }
        if let Some(crate::views::Item::Entry(id)) = item.filter(|_| !ctrl && !shift) {
            if double {
                let directory = self
                    .interaction_model()
                    .entry(id)
                    .is_some_and(|entry| entry.is_dir());
                if !directory || !self.s.miller.single_click {
                    self.finish_marquee(ctx);
                    self.miller_activate_row(ctx, id, Activation::Open);
                    return false;
                }
            }
            if !starting && deferred.is_none() {
                self.miller_selection_changed(ctx);
            }
        }
        starting
    }

    pub(super) fn miller_press_column(&mut self, ctx: &mut PaneContext<'_>, point: [f32; 2]) {
        self.cancel_miller_open(ctx);
        if let Some(index) = self.s.views.miller.column_at(point) {
            if index != self.s.views.miller.active_index() {
                self.cancel_miller_load(ctx, None);
                self.w.list_utf16 = Default::default();
            }
            self.s
                .views
                .miller
                .activate_column(index, &mut self.s.model);
        }
    }

    pub(super) fn prepare_miller(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.search.active() {
            return;
        }
        if self.in_miller() && ctx.first_frame {
            self.sync_miller_watchers(ctx);
            self.s
                .miller
                .work
                .plan(&mut self.s.views.miller, &self.s.model, ctx.diag);
        }
    }

    pub(crate) fn poll_miller(&mut self, ctx: &mut PaneContext<'_>) {
        if self.in_miller() && self.s.rename.editor.is_some() {
            return;
        }
        let changed = self
            .s
            .miller
            .work
            .poll(&mut self.s.views.miller, &self.s.model);
        if self.in_miller() && changed {
            self.s.views.miller.refresh_path(&self.s.model);
            if !self.frame_driven() {
                ctx.changed(true);
            }
            self.apply_pending_select(ctx);
        }
    }
}

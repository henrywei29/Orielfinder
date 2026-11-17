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

pub(crate) struct State {
    pub(super) work: work::Work,
    pending: Option<(PathBuf, PathBuf, u64)>,
    pub(super) open: Option<Open>,
    single_click: bool,
}

pub(super) struct Open {
    pub(super) parent: PathBuf,
    pub(super) focus_child: bool,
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
    pub(super) fn new(window: Arc<AtomicIsize>, settings: &Settings) -> Self {
        Self {
            work: work::Work::new(window),
            pending: None,
            open: None,
            single_click: settings.string_value("millerClickBehavior") != Some("double"),
        }
    }
}

impl Pane {
    pub(super) fn in_miller(&self) -> bool {
        self.views.mode == ViewMode::MillerColumns
    }

    pub(super) fn show_miller_path(
        &mut self,
        parent: Option<&Path>,
        focus: bool,
        keep_suffix: bool,
    ) {
        self.views.miller.show_path(
            &self.navigation.current,
            &mut self.model,
            parent,
            focus,
            keep_suffix,
        );
    }

    pub(super) fn sync_miller_options(&mut self) {
        if self.in_miller() {
            self.views.miller.sync_options(&self.model);
            self.miller.work.invalidate_counts();
        }
    }

    pub(super) fn cancel_miller_open(&mut self, ctx: &PaneContext<'_>) {
        if self.miller.pending.take().is_some() {
            platform::kill_timer(ctx.hwnd, TIMER_MILLER_OPEN);
        }
    }

    fn miller_selected(&self) -> Option<(PathBuf, PathBuf, bool)> {
        let view = &self.views.miller;
        let model = view.active_model(&self.model);
        if model.selection.selected.len() != 1 {
            return None;
        }
        let id = *model.selection.selected.iter().next()?;
        let entry = model.entry(id)?;
        let parent = view.path(view.active_index())?.to_path_buf();
        let path = parent.join(OsString::from_wide(entry.name()));
        Some((parent, path, entry.is_dir()))
    }

    pub(super) fn cancel_miller_load(&mut self, ctx: &mut PaneContext<'_>, keep: Option<&Path>) {
        if self.miller.open.is_none()
            || self
                .navigation
                .loading
                .as_deref()
                .is_none_or(|loading| keep.is_some_and(|path| key(path) == key(loading)))
        {
            return;
        }
        self.load.loader.cancel();
        self.load.generation = 0;
        self.navigation.fail();
        self.miller.open = None;
        self.finish_loading(ctx);
        self.post_path_display(ctx);
        self.schedule_watch(ctx);
    }

    pub(super) fn miller_selection_changed(&mut self, ctx: &mut PaneContext<'_>) {
        self.cancel_miller_open(ctx);
        if self.rename.editor.is_some() {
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
            if key(&parent) != key(&self.navigation.current) {
                self.open_miller_column(ctx, parent.clone(), parent, true, true);
            }
        } else if self.miller.single_click && self.views.miller.adjacent_child(&path).is_none() {
            self.miller.pending = Some((parent, path, self.now_ms(ctx).saturating_add(150)));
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
        if !self.in_miller() || self.location != special::Location::Folder {
            return false;
        }
        let paths = self.views.miller.paths();
        let Some(first_gone) = (1..paths.len()).find(|&i| {
            touched.iter().any(|t| key(t) == key(&paths[i - 1]))
                && !paths[i].as_os_str().to_string_lossy().starts_with(r"\\")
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
        if self.rename.editor.is_some() {
            self.cancel_miller_open(ctx);
            return;
        }
        let pending = self.miller.pending.take();
        platform::kill_timer(ctx.hwnd, TIMER_MILLER_OPEN);
        if let Some((parent, path, deadline)) = pending {
            let remaining = deadline.saturating_sub(self.now_ms(ctx));
            if remaining > 0 {
                self.miller.pending = Some((parent, path, deadline));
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

    fn open_miller_column(
        &mut self,
        ctx: &mut PaneContext<'_>,
        parent: PathBuf,
        path: PathBuf,
        focus_child: bool,
        keep_suffix: bool,
    ) {
        self.cancel_miller_open(ctx);
        self.finish_marquee(ctx);
        if !self.navigation.begin(path.clone(), None) {
            if focus_child {
                if let Some(index) = self.views.miller.adjacent_child(&path) {
                    self.views.miller.focus_column(index, &mut self.model, true);
                    self.miller_selection_changed(ctx);
                } else if let Some(open) = &mut self.miller.open {
                    if self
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
        self.miller.open = Some(Open {
            parent,
            focus_child,
            keep_suffix,
        });
        if keep_suffix {
            if let Some(listing) = self.views.miller.loaded_listing(&path) {
                self.load.loader.cancel();
                self.load.generation = 0;
                self.stop_watch(ctx, false);
                self.watch.abandoned = None;
                self.accept_listing(ctx, path, listing, true);
                return;
            }
        }
        self.load_requested(ctx, path, false);
    }

    pub(super) fn miller_activate_row(
        &mut self,
        ctx: &mut PaneContext<'_>,
        id: u32,
        explicit: bool,
    ) {
        let view = &self.views.miller;
        let model = view.active_model(&self.model);
        let Some(entry) = model.entry(id) else { return };
        let Some(parent) = view.path(view.active_index()) else {
            return;
        };
        let path = parent.join(OsString::from_wide(entry.name()));
        if entry.is_dir() {
            if let Some(index) = view.adjacent_child(&path) {
                self.cancel_miller_open(ctx);
                if explicit {
                    self.views.miller.focus_column(index, &mut self.model, true);
                    self.miller_selection_changed(ctx);
                }
            } else {
                self.open_miller_column(ctx, parent.to_path_buf(), path, explicit, false);
            }
        } else if explicit {
            self.open_file(ctx, entry.name_string(), path);
        }
    }

    pub(super) fn miller_key(&mut self, ctx: &mut PaneContext<'_>, chord: KeyChord) -> bool {
        let view = &mut self.views.miller;
        let index = view.active_index();
        match chord.vk {
            0x25 | 0x08 if !chord.ctrl && !chord.shift => {
                self.cancel_miller_open(ctx);
                self.cancel_miller_load(ctx, None);
                if let Some(previous) = index.checked_sub(1) {
                    self.views
                        .miller
                        .focus_column(previous, &mut self.model, true);
                }
            }
            0x27 | 0x0d if !chord.ctrl && !chord.shift => {
                let model = view.active_model(&self.model);
                if let Some(id) = model.selection.focus {
                    if chord.vk == 0x0d || model.entry(id).is_some_and(|entry| entry.is_dir()) {
                        self.miller_activate_row(ctx, id, true);
                    }
                }
            }
            0xbb | 0x6b if chord.ctrl && chord.shift => {
                view.equalize(&self.model);
                let text = self.model.strings.columns_equalized();
                self.toast(ctx, text, super::toast::ToastKind::Success, None);
            }
            0xbd | 0x6d if chord.ctrl && chord.shift => {
                if let Some(text) = ctx.text.as_ref() {
                    if let Err(e) = view.fit_each(&self.model, text) {
                        error(ctx.diag, &format!("Miller column autofit: {e}"));
                    }
                }
                let text = self.model.strings.columns_autofit();
                self.toast(ctx, text, super::toast::ToastKind::Success, None);
            }
            0x41 if chord.ctrl && !chord.shift => {
                let m = view.active_model_mut(&mut self.model);
                m.selection.select_all(&m.indices);
                self.cancel_miller_open(ctx);
                self.cancel_miller_load(ctx, None);
            }
            0x20 if chord.ctrl => {
                let m = view.active_model_mut(&mut self.model);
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
                view.key_move(&mut self.model, movement, chord.ctrl, chord.shift);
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
        let view = &mut self.views.miller;
        let Some(index) = view.grip_at(point) else {
            return false;
        };
        if double {
            if let Some(engine) = ctx.text.as_ref() {
                if let Err(e) = view.fit(&self.model, engine, index, ctrl) {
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
            self.views.miller.active_model_mut(&mut self.model)
        } else {
            &mut self.model
        }
    }
    pub(super) fn interaction_model(&self) -> &FolderModel {
        if self.in_miller() {
            self.views.miller.active_model(&self.model)
        } else {
            &self.model
        }
    }

    pub(super) fn miller_list_press(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: POINT,
        keys: usize,
    ) -> bool {
        let p = [point.x as f32, point.y as f32];
        let view = &mut self.views.miller;
        if view.column_at(p) != Some(view.active_index())
            || !crate::views::scroll::contains(view.body(), p[0], p[1])
        {
            return false;
        }
        let ctrl = keys & 8 != 0;
        let shift = keys & 4 != 0;
        let model = view.active_model_mut(&mut self.model);
        if model.panel.page(model.indices.len()) != crate::pane::state::Page::Rows {
            return false;
        }
        // The marquee borrows the active column model separately from the view.
        let mut detached = view.take_active();
        let model = detached.as_mut().unwrap_or(&mut self.model);
        let starting = self.marquee.press_in_view(view, model, p, ctrl, shift);
        let mut deferred = None;
        let item = if starting {
            model.typeahead.clear();
            self.marquee_cancel_generation = ctx.ui.input.cancel_generation;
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
                if !directory || !self.miller.single_click {
                    self.finish_marquee(ctx);
                    self.miller_activate_row(ctx, id, true);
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
        if let Some(index) = self.views.miller.column_at(point) {
            if index != self.views.miller.active_index() {
                self.cancel_miller_load(ctx, None);
                self.list_utf16 = Default::default();
            }
            self.views.miller.activate_column(index, &mut self.model);
        }
    }

    pub(super) fn prepare_miller(&mut self, ctx: &mut PaneContext<'_>) {
        if self.in_miller() && ctx.first_frame {
            self.sync_miller_watchers(ctx);
            self.miller
                .work
                .plan(&mut self.views.miller, &self.model, ctx.diag);
        }
    }

    pub(crate) fn poll_miller(&mut self, ctx: &mut PaneContext<'_>) {
        let changed = self.miller.work.poll(&mut self.views.miller, &self.model);
        if self.in_miller() && changed {
            self.views.miller.refresh_path(&self.model);
            if !self.frame_driven() {
                ctx.changed(true);
            }
            self.apply_pending_select(ctx);
        }
    }
}

//! View switching (Ctrl+1–4, Ctrl+wheel, view menu), sort-slot changes and the
//! density / text-size settings. The model, selection, focus and anchor survive
//! every switch; only the active `View` and (for Details ↔ List) the order change.
use super::menu::{MenuAction, MenuState};
use super::*;
use oriel_core::view_mode::{Density, Metrics, ViewMode, KEY_DENSITY, KEY_ZOOM, MAX_ZOOM};
use oriel_fs::SortColumn;

impl Pane {
    pub(crate) fn view_label(&self) -> String {
        let strings = browse::strings();
        format!(
            "{}: {}",
            strings.view_button(),
            strings.view_name(self.views.mode)
        )
    }
    fn menu_state(&self) -> MenuState {
        MenuState {
            mode: self.views.mode,
            density: self.metrics.density(),
            zoom: self.metrics.zoom,
        }
    }
    /// Switches the active view (`source`: key / wheel / menu). Same mode = no-op.
    pub(crate) fn switch_view(&mut self, ctx: &mut PaneContext<'_>, mode: ViewMode, source: &str) {
        if self.location != special::Location::Folder {
            self.leave_special_view(ctx, mode, source);
            return;
        }
        self.finish_rename(ctx, false, false);
        let from = self.views.mode;
        if from == mode {
            return;
        }
        self.prefs.switch(mode, true);
        self.persist_view = true;
        self.finish_marquee(ctx);
        {
            let view = self.views.active_mut();
            view.clear_hover();
            view.release();
        }
        self.cancel_miller_open(ctx);
        if self.in_miller() || mode == ViewMode::MillerColumns {
            self.model.icons.replan();
            self.model.thumbs.replan();
            self.views.miller.invalidate_asset_plans();
        }
        if mode == ViewMode::MillerColumns {
            // Miller has no filter bar (03 §3.4).
            self.close_filter_bar(ctx);
        }
        self.views.set_mode(mode);
        let order = self.sort.get(self.views.sort_slot());
        self.model.set_order(order);
        self.apply_grouping();
        if self.in_miller() {
            let same = self
                .views
                .miller
                .path(self.views.miller.current_index())
                .is_some_and(|path| {
                    super::navigation::key(path) == super::navigation::key(&self.navigation.current)
                });
            self.show_miller_path(None, true, same);
            self.sync_miller_options();
        } else {
            self.views.miller.release();
            self.miller.work.cancel();
            self.clear_miller_watchers();
        }
        self.sync_tree_watchers(ctx);
        // List's `..` focus never carries over; the shared focus does.
        self.views.active_mut().selection_changed();
        self.layout(ctx);
        self.ensure_focus_visible();
        self.address.view_label = self.view_label();
        self.address.tooltip_visible = false;
        if self.menu.is_open() {
            let state = self.menu_state();
            self.menu.set_state(state);
        }
        record(
            ctx.diag,
            "view_switched",
            &[
                ("from", &from.value().to_string()),
                ("to", &mode.value().to_string()),
                ("source", source),
            ],
        );
        if let Ok(mut d) = ctx.diag.try_borrow_mut() {
            if let Err(e) = d
                .log
                .info(&format!("view: {from:?} -> {mode:?} ({source})"))
            {
                d.error(&format!("view log: {e}"));
            }
        }
        ctx.changed(true);
    }
    /// One Ctrl+wheel notch (03 §15.3); end caps are still handled (no scroll).
    pub(crate) fn ctrl_wheel(&mut self, ctx: &mut PaneContext<'_>, up: bool) {
        self.menu.close();
        let mode = self.views.mode.wheel_step(up);
        self.switch_view(ctx, mode, "wheel");
    }
    /// Grouping applies to the Details view only (03 §8; List / Icon grouping
    /// comes with the toolbar). Keeps selection and focus, scrolls the focus in.
    pub(crate) fn apply_grouping(&mut self) {
        let group = if self.views.mode == crate::views::ViewMode::Details {
            self.views.details.prefs().borrow().prefs.group_by
        } else {
            crate::pane::group::GroupBy::None
        };
        let tree = matches!(
            self.views.mode,
            crate::views::ViewMode::Details | crate::views::ViewMode::List
        );
        if self.model.set_group_by(group) | self.model.set_tree_enabled(tree) {
            self.ensure_focus_visible();
        }
    }
    /// Header click: the active view's sort slot only (fix of 91 #4).
    pub(crate) fn sort_by(&mut self, ctx: &mut PaneContext<'_>, column: SortColumn) {
        if self.model.in_downloads() {
            let mut order = self.model.effective_order();
            crate::pane::model::toggle_sort(&mut order, column);
            if self.model.set_downloads_order(order) {
                self.ensure_focus_visible();
            }
            ctx.changed(true);
            return;
        }
        let order = self.sort.toggle(self.views.sort_slot(), column);
        if self.model.set_order(order) {
            self.sync_miller_options();
            self.ensure_focus_visible();
        }
        ctx.changed(true);
    }
    pub(crate) fn toggle_menu(&mut self, ctx: &mut PaneContext<'_>) {
        if self.menu.is_open() {
            self.menu.close();
            ctx.changed(true);
            return;
        }
        let scale = ctx.g.dpi().max(96.0) / 96.0;
        let dip = |r: crate::geometry::Rect| {
            [
                r.left as f32 / scale,
                r.top as f32 / scale,
                r.right as f32 / scale,
                r.bottom as f32 / scale,
            ]
        };
        let (Some(anchor), Some(content), Some(status)) = (
            ctx.ui.rects.get(ctx.ui.view),
            ctx.ui.rects.get(ctx.ui.content),
            ctx.ui.rects.get(ctx.ui.status),
        ) else {
            return;
        };
        let client = [dip(content)[2], dip(status)[3]];
        self.hide_tooltip(ctx);
        let state = self.menu_state();
        self.menu.open(dip(anchor), client, state);
        ctx.changed(true);
    }
    /// Keys while the menu is open; returns false to let an unrelated key through
    /// (the menu closes first).
    pub(crate) fn menu_key(&mut self, ctx: &mut PaneContext<'_>, chord: KeyChord) -> bool {
        let plain = !chord.ctrl && !chord.alt;
        match chord.vk {
            0x26 if plain => self.menu.step(-1),
            0x28 if plain => self.menu.step(1),
            0x24 if plain => self.menu.step(i32::MIN),
            0x23 if plain => self.menu.step(i32::MAX),
            0x28 if chord.alt => self.menu.close(),
            0x1B => self.menu.close(),
            0x0D | 0x20 if plain => {
                if let Some(action) = self.menu.current() {
                    self.menu_action(ctx, action);
                }
            }
            _ => {
                self.menu.close();
                ctx.changed(true);
                return false;
            }
        }
        ctx.ui.input.keyboard_cues = true;
        ctx.changed(true);
        true
    }
    pub(crate) fn menu_action(&mut self, ctx: &mut PaneContext<'_>, action: MenuAction) {
        match action {
            MenuAction::View(mode) => {
                self.menu.close();
                self.close_action_log(ctx);
                self.switch_view(ctx, mode, "menu");
            }
            MenuAction::Density(density) => {
                self.menu.close();
                self.set_density(ctx, density);
            }
            MenuAction::Column(column) => {
                self.menu.close();
                let changed = {
                    let shared = self.views.details.prefs();
                    let mut shared = shared.borrow_mut();
                    let changed = shared.prefs.toggle(column);
                    shared.generation += u64::from(changed);
                    changed
                };
                if changed {
                    self.views.details.prefs().borrow().prefs.save(ctx.settings);
                    self.layout(ctx);
                }
                ctx.changed(true);
            }
            MenuAction::GroupBy(group) => {
                self.menu.close();
                {
                    let shared = self.views.details.prefs();
                    let mut shared = shared.borrow_mut();
                    shared.prefs.group_by = group;
                    shared.generation += 1;
                }
                self.views.details.prefs().borrow().prefs.save(ctx.settings);
                self.apply_grouping();
                ctx.changed(true);
            }
            MenuAction::Zoom(step) => {
                // Text size stays open so it can be stepped repeatedly.
                let level = (self.metrics.zoom.round() + f32::from(step)).clamp(0.0, MAX_ZOOM);
                self.set_zoom(ctx, level);
                let state = self.menu_state();
                self.menu.set_state(state);
            }
            MenuAction::ActionLog => {
                self.menu.close();
                self.open_action_log(ctx);
            }
            MenuAction::Home => self.execute(ctx, &Command::OpenHome, false),
            MenuAction::RecycleBin => self.execute(ctx, &Command::OpenRecycleBin, false),
            MenuAction::Bin(action) => self.bin_action(ctx, action),
        }
    }
    pub(crate) fn set_density(&mut self, ctx: &mut PaneContext<'_>, density: Density) {
        ctx.settings.set_string(KEY_DENSITY, density.key());
        self.apply_metrics(ctx, Metrics::new(density.spacing(), self.metrics.zoom));
    }
    pub(crate) fn set_zoom(&mut self, ctx: &mut PaneContext<'_>, level: f32) {
        ctx.settings.set_number(KEY_ZOOM, f64::from(level));
        self.apply_metrics(ctx, Metrics::new(self.metrics.spacing, level));
    }
    fn apply_metrics(&mut self, ctx: &mut PaneContext<'_>, metrics: Metrics) {
        if self.metrics == metrics {
            return;
        }
        self.metrics = metrics;
        self.layout(ctx);
        self.ensure_focus_visible();
        record(
            ctx.diag,
            "metrics_changed",
            &[
                ("row", &metrics.row.to_string()),
                ("zoom", &metrics.zoom.to_string()),
            ],
        );
        ctx.changed(true);
    }
}

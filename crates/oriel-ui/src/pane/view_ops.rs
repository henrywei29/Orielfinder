//! View switching (Ctrl+1–4, Ctrl+wheel, view menu), sort-slot changes and the
//! density / text-size settings. The model, selection, focus and anchor survive
//! every switch; only the active `View` and (for Details ↔ List) the order change.
use super::menu::{MenuAction, MenuState};
use super::*;
use oriel_core::view_mode::{Density, Metrics, ViewMode, KEY_DENSITY, KEY_ZOOM, MAX_ZOOM};
use oriel_fs::{SortColumn, SortOrder};

/// A user sort request from a column header, a menu or command with an explicit
/// order, or the Location header in search results.
pub(super) enum UserSort {
    Header(SortColumn),
    Order(SortOrder),
    SearchLocation,
}

#[cfg(test)]
mod sort_tests;

impl Pane<'_> {
    fn menu_state(&self) -> MenuState {
        MenuState {
            mode: self.s.views.mode,
            density: self.s.metrics.density(),
            zoom: self.s.metrics.zoom,
        }
    }
    /// Switches the active view (`source`: key / wheel / menu). Same mode = no-op.
    pub(crate) fn switch_view(&mut self, ctx: &mut PaneContext<'_>, mode: ViewMode, source: &str) {
        if self.s.location != special::Location::Folder {
            self.leave_special_view(ctx, mode, source);
            return;
        }
        self.finish_rename(ctx, false, false);
        let from = self.s.views.mode;
        if from == mode {
            return;
        }
        self.s.prefs.switch(mode, true);
        if let Some(store) = ctx.store {
            if let Err(e) = store.set(
                oriel_core::view_mode::KEY_LAST_FOLDER_VIEW,
                mode.value().into(),
            ) {
                error(ctx.diag, &format!("last folder view: {e}"));
            }
        }
        self.s.persist_view = true;
        self.finish_marquee(ctx);
        {
            let view = self.s.views.active_mut();
            view.clear_hover();
            view.release();
        }
        self.cancel_miller_open(ctx);
        if self.in_miller() || mode == ViewMode::MillerColumns {
            self.s.model.icons.replan();
            self.s.model.thumbs.replan();
            self.s.views.miller.invalidate_asset_plans();
        }
        if mode == ViewMode::MillerColumns {
            // Miller has no filter bar (03 §3.4).
            self.close_filter_bar(ctx);
        }
        self.s.views.set_mode(mode);
        let order = self.s.sort.get(self.s.views.sort_slot());
        self.s.model.set_order(order);
        self.apply_grouping();
        if self.in_miller() {
            let same = self
                .s
                .views
                .miller
                .path(self.s.views.miller.current_index())
                .is_some_and(|path| {
                    super::navigation::key(path)
                        == super::navigation::key(&self.s.navigation.current)
                });
            self.show_miller_path(None, true, same);
            self.sync_miller_options();
        } else {
            self.s.views.miller.release();
            self.s.miller.work.cancel();
            self.clear_miller_watchers();
        }
        self.sync_tree_watchers(ctx);
        // List's `..` focus never carries over; the shared focus does.
        self.s.views.active_mut().selection_changed();
        self.layout(ctx);
        self.ensure_focus_visible();
        self.s.address.tooltip_visible = false;
        if self.s.menu.is_open() {
            let state = self.menu_state();
            self.s.menu.set_state(state);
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
        self.s.menu.close();
        let mode = self.s.views.mode.wheel_step(up);
        self.switch_view(ctx, mode, "wheel");
    }
    /// Details owns its preference; List and Icons share ExplicitViewGroupBy.
    pub(crate) fn apply_grouping(&mut self) {
        let group = if self.s.views.mode == crate::views::ViewMode::Details {
            self.s.views.details.prefs().borrow().prefs.group_by
        } else if self.s.views.mode == ViewMode::List || self.s.views.mode.is_icon() {
            self.s.views.explicit_group_by
        } else {
            crate::pane::group::GroupBy::None
        };
        let tree = !self.s.search.active()
            && matches!(
                self.s.views.mode,
                crate::views::ViewMode::Details | crate::views::ViewMode::List
            );
        let collapsible = matches!(self.s.views.mode, ViewMode::Details | ViewMode::List)
            || self.s.views.mode.is_icon();
        if self.s.model.configure_groups(group, collapsible) | self.s.model.set_tree_enabled(tree) {
            self.ensure_focus_visible();
        }
    }
    /// Explicit user sorting resets the viewport only when the displayed rows move.
    pub(super) fn apply_user_sort(&mut self, ctx: &mut PaneContext<'_>, sort: UserSort) {
        let previous = self.s.model.indices.clone();
        self.sort_rows_from_user(sort);
        if previous != self.s.model.indices {
            self.return_to_top_after_sort(ctx);
        }
        ctx.changed(true);
    }

    fn sort_rows_from_user(&mut self, sort: UserSort) {
        let slot = self.s.views.sort_slot();
        let model = &mut self.s.model;
        match sort {
            UserSort::SearchLocation => self.toggle_search_location_sort(),
            UserSort::Header(column) if model.in_downloads() => {
                let mut order = model.effective_order();
                super::model::toggle_sort(&mut order, column);
                model.set_downloads_order(order);
            }
            UserSort::Order(order) if model.in_downloads() => {
                model.set_downloads_order(order);
            }
            UserSort::Header(column) => {
                let order = self.s.sort.toggle(slot, column);
                self.apply_view_order(order);
            }
            UserSort::Order(order) => {
                self.s.sort.set(slot, order);
                self.apply_view_order(order);
            }
        }
    }

    fn toggle_search_location_sort(&mut self) {
        let model = &mut self.s.model;
        let downloads = model.in_downloads();
        model.search_location_desc = Some(!model.search_location_desc.unwrap_or(true));
        model.search_relevance = false;
        model.resort_order();
        if !downloads {
            self.sync_miller_options();
        }
    }

    fn apply_view_order(&mut self, order: SortOrder) {
        let model = &mut self.s.model;
        let was_search_sort = model.search_paths.is_some()
            && (model.search_relevance || model.search_location_desc.is_some());
        let order_changed = model.set_order(order);
        // The saved column order can match even while results are sorted by relevance or location.
        if was_search_sort && !order_changed {
            model.resort_order();
        }
        if order_changed || was_search_sort {
            self.sync_miller_options();
        }
    }

    fn return_to_top_after_sort(&mut self, ctx: &PaneContext<'_>) {
        let model = &mut self.s.model;
        let view = self.s.views.active_mut();
        if model.selection.selected.is_empty() {
            model.selection.focus = model.indices.first().copied();
            view.selection_changed();
        }
        view.reset_scroll_after_sort(model);
        self.s.user_sort_revision += 1;
        if ctx.active {
            platform::kill_timer(ctx.hwnd, browse::TIMER_SCROLL);
        }
    }
    #[cfg(not(feature = "release"))]
    pub(crate) fn toggle_menu(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.menu.is_open() {
            self.s.menu.close();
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
            ctx.ui.rects.get(ctx.ui.command_bar),
            ctx.ui.rects.get(ctx.ui.content),
            ctx.ui.rects.get(ctx.ui.status),
        ) else {
            return;
        };
        let client = [dip(content)[2], dip(status)[3]];
        self.hide_tooltip(ctx);
        let state = self.menu_state();
        self.s.menu.open(dip(anchor), client, state);
        ctx.changed(true);
    }
    /// Keys while the menu is open; returns false to let an unrelated key through
    /// (the menu closes first).
    pub(crate) fn menu_key(&mut self, ctx: &mut PaneContext<'_>, chord: KeyChord) -> bool {
        let plain = !chord.ctrl && !chord.alt;
        match chord.vk {
            0x26 if plain => self.s.menu.step(-1),
            0x28 if plain => self.s.menu.step(1),
            0x24 if plain => self.s.menu.step(i32::MIN),
            0x23 if plain => self.s.menu.step(i32::MAX),
            0x28 if chord.alt => self.s.menu.close(),
            0x1B => self.s.menu.close(),
            0x0D | 0x20 if plain => {
                if let Some(action) = self.s.menu.current() {
                    self.menu_action(ctx, action);
                }
            }
            _ => {
                self.s.menu.close();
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
                self.s.menu.close();

                self.switch_view(ctx, mode, "menu");
            }
            MenuAction::Density(density) => {
                self.s.menu.close();
                self.set_density(ctx, density);
            }
            MenuAction::Column(column) => {
                self.s.menu.close();
                let changed = {
                    let shared = self.s.views.details.prefs();
                    let mut shared = shared.borrow_mut();
                    let changed = shared.prefs.toggle(column);
                    shared.generation += u64::from(changed);
                    changed
                };
                if changed {
                    self.s
                        .views
                        .details
                        .prefs()
                        .borrow()
                        .prefs
                        .save(ctx.settings);
                    self.layout(ctx);
                }
                ctx.changed(true);
            }
            MenuAction::GroupBy(group) => {
                self.s.menu.close();
                self.set_grouping(ctx, group);
            }
            MenuAction::Zoom(step) => {
                // Text size stays open so it can be stepped repeatedly.
                let level = (self.s.metrics.zoom.round() + f32::from(step)).clamp(0.0, MAX_ZOOM);
                self.set_zoom(ctx, level);
                let state = self.menu_state();
                self.s.menu.set_state(state);
            }
            MenuAction::ActionLog => {
                self.s.menu.close();
                self.open_action_log(ctx);
            }
            MenuAction::Home => self.execute(ctx, &Command::OpenHome, false),
            MenuAction::RecycleBin => self.execute(ctx, &Command::OpenRecycleBin, false),
        }
    }
    pub(crate) fn set_grouping(&mut self, ctx: &mut PaneContext<'_>, group: super::group::GroupBy) {
        let started = std::time::Instant::now();
        let mode = self.s.views.mode;
        if mode != ViewMode::Details && mode != ViewMode::List && !mode.is_icon() {
            return;
        }
        self.finish_marquee(ctx);
        self.finish_rename(ctx, false, false);
        if mode == ViewMode::Details {
            {
                let shared = self.s.views.details.prefs();
                let mut shared = shared.borrow_mut();
                shared.prefs.group_by = group;
                shared.generation += 1;
            }
            self.s
                .views
                .details
                .prefs()
                .borrow()
                .prefs
                .save(ctx.settings);
        } else {
            if let Some(store) = ctx.store {
                if let Err(e) = store.set("ExplicitViewGroupBy", group.id().into()) {
                    error(ctx.diag, &format!("group preference: {e}"));
                    return;
                }
            } else {
                ctx.settings.set_string("ExplicitViewGroupBy", group.id());
            }
            self.s.views.explicit_group_by = group;
        }
        self.apply_grouping();
        self.layout(ctx);
        self.ensure_focus_visible();
        self.s.group_present = Some(started);
        ctx.changed(true);
    }
    pub(crate) fn toggle_group(&mut self, ctx: &mut PaneContext<'_>, index: usize) {
        self.finish_marquee(ctx);
        self.drag_cancel_press();
        if self.s.model.toggle_group(index) {
            self.s.views.active_mut().refresh(&self.s.model);
            self.ensure_focus_visible();
            ctx.changed(true);
        }
    }
    #[cfg(not(feature = "release"))]
    pub(crate) fn test_group(&mut self, ctx: &mut PaneContext<'_>, step: &str) {
        if let Some(by) = step
            .strip_prefix("set:")
            .and_then(super::group::GroupBy::from_id)
        {
            self.set_grouping(ctx, by);
        } else {
            if let Some(index) = step.strip_prefix("toggle:").and_then(|s| s.parse().ok()) {
                self.toggle_group(ctx, index);
            }
            if step == "state" || step.starts_with("toggle:") {
                use oriel_core::json::json;
                let m = &self.s.model;
                let groups:Vec<_>=m.groups.iter().enumerate().map(|(i,g)|json!({"label":g.label,"count":g.count,"collapsed":m.group_collapsed(i)})).collect();
                let data = json!({"view":format!("{:?}",self.s.views.mode),"mode":m.group_by().id(),"groups":groups,"focused":m.selection.focus,"focused_name":m.selection.focus.and_then(|id|m.entry(id)).map(|e|e.name_string()),"selection":m.selection.selected.len(),"total":m.indices.len(),"pane":self.s.id.0});
                record(ctx.diag, "group_state", &[("data", &data.to_string())]);
            }
        }
    }
    pub(crate) fn set_density(&mut self, ctx: &mut PaneContext<'_>, density: Density) {
        ctx.settings.set_string(KEY_DENSITY, density.key());
        if let Some(store) = ctx.store {
            let _ = store.set(KEY_DENSITY, density.key().into());
        }
        self.apply_metrics(ctx, Metrics::new(density.spacing(), self.s.metrics.zoom));
    }
    pub(crate) fn set_zoom(&mut self, ctx: &mut PaneContext<'_>, level: f32) {
        ctx.settings.set_number(KEY_ZOOM, f64::from(level));
        if let Some(store) = ctx.store {
            let _ = store.set(KEY_ZOOM, f64::from(level).into());
        }
        self.apply_metrics(ctx, Metrics::new(self.s.metrics.spacing, level));
    }
    pub(crate) fn apply_metrics(&mut self, ctx: &mut PaneContext<'_>, metrics: Metrics) {
        if self.s.metrics == metrics {
            return;
        }
        self.s.metrics = metrics;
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

//! Window-side multi-pane lifecycle, sharing the classic pane routing and host.
use super::*;
use crate::{
    pane::{special::Location, split::PaneFocus},
    workspace::{
        classic::{LayoutMode, RightStart},
        multi::{self, Edge, PaneDrag, Toggle, LIMIT},
        Arrangement, Layout, PaneId, Workspace,
    },
};
use std::time::Instant;

#[cfg(not(feature = "release"))]
mod test_hook;
#[cfg(not(feature = "release"))]
pub(super) use test_hook::{run_pending_test, WM_TEST_CLICK_DONE};

const MODE_KEY: &str = "MultiPaneLayoutMode";
const ARRANGEMENT_KEY: &str = "MultiPaneTileArrangement";

impl App {
    pub(super) fn stored_layout_mode(&self) -> LayoutMode {
        LayoutMode::from_setting(self.store.snapshot().number_value(MODE_KEY))
    }

    fn stored_arrangement(&self) -> Arrangement {
        Arrangement::from_setting(self.store.snapshot().number_value(ARRANGEMENT_KEY))
    }

    fn save_workspace_number(&self, key: &str, value: u8) {
        let mut settings = self.store.snapshot();
        let value = f64::from(value);
        if settings.number_value(key) == Some(value) {
            return;
        }
        settings.set_number(key, value);
        if let Err(e) = self
            .store
            .save_merged(&mut settings, session::WINDOW_PREFS_SKIP)
        {
            error(&self.diag, &format!("workspace setting {key}: {e}"));
        }
    }

    fn retire_multi_pane(&mut self, id: PaneId) {
        self.on_pane(id, |p, ctx| p.shutdown_pane(ctx));
        self.kill_pane_timers(id);
        self.win.panes.remove(id);
    }

    /// The setting applies to every tab, including parked state. The caller
    /// finishing a tab switch is already about to lay out and activate it.
    pub(super) fn reconcile_layout_setting(&mut self, mode: LayoutMode) -> bool {
        let from = self.split.layout_mode.replace(mode).unwrap_or(mode);
        let count = self.win.panes.tabs.len();
        let active = self.win.panes.active_tab;
        let mut tabs_changed = 0;
        let mut active_changed = false;
        let mut arrangement = None;
        for i in 0..count {
            let tab = &self.win.panes.tabs[i];
            let right = if multi::needs_classic_right(tab, mode) {
                self.create_right_pane()
            } else {
                None
            };
            let tab = &mut self.win.panes.tabs[i];
            let arrangement = if mode.layout().is_some()
                && matches!(tab.workspace, Workspace::Classic { .. })
            {
                *arrangement.get_or_insert_with(|| {
                    Arrangement::from_setting(self.store.snapshot().number_value(ARRANGEMENT_KEY))
                })
            } else {
                Arrangement::Grid
            };
            let Some(retired) =
                multi::apply_mode(tab, mode, arrangement, right.as_ref().map(|r| r.0))
            else {
                continue;
            };
            tabs_changed += 1;
            active_changed |= i == active;
            for id in retired {
                self.retire_multi_pane(id);
            }
            if let Some((id, start)) = right {
                // Hidden tabs start their loader without arming window timers.
                if let Some(pane) = self.win.panes.get_mut(id) {
                    pane.visible = false;
                }
                match start {
                    RightStart::Home => {
                        if let Some(pane) = self.win.panes.get_mut(id) {
                            pane.location = Location::Home;
                        }
                    }
                    RightStart::Folder(path) => self.start_pane(id, Location::Folder, Some(path)),
                }
            }
        }
        if from != mode || tabs_changed != 0 {
            record(
                &self.diag,
                "multi_layout_setting",
                &[
                    ("from", &from.setting().to_string()),
                    ("to", &mode.setting().to_string()),
                    ("tabs_changed", &tabs_changed.to_string()),
                ],
            );
        }
        changed(self, tabs_changed != 0);
        active_changed
    }

    /// Apply an already stored setting (also the entry point for settings UI).
    pub(super) fn apply_layout_setting(&mut self, mode: LayoutMode) {
        let old = self.win.panes.active_id();
        if !self.reconcile_layout_setting(mode) {
            return;
        }
        self.begin_multi_transition();
        self.apply_split_layout();
        for id in self.win.panes.visible() {
            if self.win.panes.get(id).is_some_and(|p| !p.visible) {
                self.show_multi_pane(id);
            }
        }
        self.finish_multi_transition(old);
    }

    fn begin_multi_transition(&mut self) {
        self.split.transition = true;
        self.divider_end(None);
        self.split.hover_pane = None;
        self.split.drop_pane = None;
        self.ui.input.cancel_press();
        self.ui.input.hover(None);
    }

    fn finish_multi_transition(&mut self, old: PaneId) {
        let active = self.win.panes.active_id();
        if old != active && self.win.panes.get(old).is_some_and(|p| p.visible) {
            self.on_pane(old, |p, ctx| p.pane_deactivated(ctx));
        }
        self.on_pane(active, |p, ctx| p.pane_activated(ctx, PaneFocus::Content));
        if active != old {
            self.log_pane_activation(active);
        }
        self.split.transition = false;
        self.sync_service_owners();
        self.after_pane_call();
        self.relayout_command_bar();
        self.layout_tabs(false);
        let _ = platform::post(self.hwnd, split::WM_PANE_SYNC);
        changed(self, true);
    }

    fn show_multi_pane(&mut self, id: PaneId) {
        if let Some(pane) = self.win.panes.get_mut(id) {
            pane.visible = true;
        }
        self.on_pane(id, |p, ctx| p.activate_tab_pane(ctx));
    }

    pub(super) fn toggle_multi(&mut self, layout: Layout) {
        let started = Instant::now();
        let old = self.win.panes.active_id();
        let index = self.win.panes.active_tab;
        let action = multi::toggle(
            self.win.panes.active_tab(),
            self.win.active().location == Location::RecycleBin,
        );
        let mut fresh: Option<(PaneId, RightStart)> = None;
        match action {
            Toggle::Refused => {
                record(&self.diag, "multi_refused", &[("reason", "bin")]);
                return;
            }
            Toggle::Enter { right } => {
                let id = if let Some(id) = right {
                    id
                } else if let Some((id, start)) = self.create_right_pane() {
                    fresh = Some((id, start));
                    id
                } else {
                    return;
                };
                let arrangement = self.stored_arrangement();
                multi::enter(&mut self.win.panes.tabs[index], layout, arrangement, id);
            }
            Toggle::Restore => multi::restore(&mut self.win.panes.tabs[index]),
            Toggle::Leave => {
                for id in self.win.panes.visible().into_iter().filter(|&id| id != old) {
                    self.on_pane(id, |p, ctx| p.deactivate_tab(ctx));
                    self.kill_pane_timers(id);
                }
                multi::leave(&mut self.win.panes.tabs[index]);
            }
        }
        self.begin_multi_transition();
        self.apply_split_layout();
        if let Some((id, start)) = fresh {
            self.start_right_pane(id, start);
            self.show_multi_pane(id);
        }
        for id in self.win.panes.visible() {
            if self.win.panes.get(id).is_some_and(|p| !p.visible) {
                self.show_multi_pane(id);
            }
        }
        self.finish_multi_transition(old);
        record(
            &self.diag,
            "multi_toggled",
            &[
                ("on", &(action != Toggle::Leave).to_string()),
                ("layout", layout_name(layout)),
                (
                    "panes",
                    &self
                        .win
                        .panes
                        .active_tab()
                        .workspace
                        .pane_count()
                        .to_string(),
                ),
                ("ms", &elapsed_ms(started)),
            ],
        );
    }

    pub(super) fn add_multi_pane(&mut self) {
        let index = self.win.panes.active_tab;
        let Workspace::Multi { panes, .. } = &self.win.panes.tabs[index].workspace else {
            return;
        };
        if panes.len() >= LIMIT {
            record(&self.diag, "multi_refused", &[("reason", "limit")]);
            return;
        }
        let started = Instant::now();
        let source = self.win.active();
        let old = source.id;
        let path = if source.location == Location::Folder
            && !source.navigation.current.as_os_str().is_empty()
        {
            Some(source.navigation.current.clone())
        } else {
            split::profile()
        };
        let Some(pane) =
            self.create_pane(path.clone(), Some(crate::views::ViewMode::MillerColumns))
        else {
            return;
        };
        let id = self.win.panes.insert(pane);
        multi::add(&mut self.win.panes.tabs[index].workspace, id);
        self.begin_multi_transition();
        self.apply_split_layout();
        let location = if path.is_some() {
            Location::Folder
        } else {
            Location::Home
        };
        self.start_pane(id, location, path);
        self.show_multi_pane(id);
        self.finish_multi_transition(old);
        record(
            &self.diag,
            "multi_pane_added",
            &[
                (
                    "panes",
                    &self
                        .win
                        .panes
                        .active_tab()
                        .workspace
                        .pane_count()
                        .to_string(),
                ),
                ("ms", &elapsed_ms(started)),
            ],
        );
    }

    pub(super) fn close_multi_pane(&mut self, id: PaneId) {
        let index = self.win.panes.active_tab;
        let old = self.win.panes.active_id();
        if !multi::close(&mut self.win.panes.tabs[index].workspace, id) {
            return;
        }
        self.begin_multi_transition();
        self.retire_multi_pane(id);
        self.apply_split_layout();
        let active = self.win.panes.active_id();
        if active != old {
            self.raise_floating_pane(active);
        }
        self.finish_multi_transition(old);
        record(
            &self.diag,
            "multi_pane_closed",
            &[
                ("pane", &id.0.to_string()),
                (
                    "panes",
                    &self
                        .win
                        .panes
                        .active_tab()
                        .workspace
                        .pane_count()
                        .to_string(),
                ),
            ],
        );
    }

    pub(super) fn arrange_multi(&mut self, arrangement: Arrangement) {
        let index = self.win.panes.active_tab;
        if !multi::arrange(&mut self.win.panes.tabs[index].workspace, arrangement) {
            return;
        }
        self.divider_end(None);
        self.save_workspace_number(ARRANGEMENT_KEY, arrangement.setting());
        self.apply_split_layout();
        record(
            &self.diag,
            "multi_arranged",
            &[("arrangement", arrangement_name(arrangement))],
        );
        changed(self, true);
    }

    pub(super) fn raise_floating_pane(&mut self, id: PaneId) {
        let workspace = &mut self.win.panes.tabs[self.win.panes.active_tab].workspace;
        let Some((z, reordered)) = multi::raise(workspace, id) else {
            return;
        };
        if reordered {
            self.ui.sort_multi_panes(workspace);
            changed(self, true);
        }
        record(
            &self.diag,
            "multi_raised",
            &[("pane", &id.0.to_string()), ("z", &z.to_string())],
        );
    }

    /// Hit the topmost pane first, then give its resize band priority over its grip.
    pub(super) fn pane_drag_at(&self, point: POINT) -> Option<(PaneId, Option<Edge>)> {
        if self.strip_blocked() || (self.ui.is_floating() && self.win.active().menu.is_open()) {
            return None;
        }
        let slot @ crate::demo::Slot::Multi(index) = self.ui.slot_at(point.x, point.y)? else {
            return None;
        };
        let pane = self.win.panes.active_tab().workspace.pane_at_index(index)?;
        if let Some((_, edge)) = self.ui.floating_edge_at(point.x, point.y) {
            return Some((pane, Some(edge)));
        }
        let grip = self.ui.bank(slot).multi?.grip;
        self.ui
            .rects
            .get(grip)?
            .contains(point.x, point.y)
            .then_some((pane, None))
    }

    fn pointer_dip(&self, point: POINT) -> [f64; 2] {
        let to_dip = 96.0 / f64::from(self.ui.dpi().max(96));
        [f64::from(point.x) * to_dip, f64::from(point.y) * to_dip]
    }

    pub(super) fn begin_pane_drag(&mut self, point: POINT) -> bool {
        let Some((id, edge)) = self.pane_drag_at(point) else {
            return false;
        };
        self.split.pane_drag = PaneDrag::begin(
            self.win.panes.active_tab(),
            id,
            edge,
            self.pointer_dip(point),
        );
        if self.split.pane_drag.is_none() {
            return false;
        }
        self.activate_pane(id, false);
        if let Some(hovered) = self.split.hover_pane.take() {
            self.on_pane(hovered, |p, ctx| p.mouse_leave(ctx));
        }
        self.on_pane(id, |p, ctx| {
            p.hide_tooltip(ctx);
            ctx.changed(p.s.address.clear_error());
            ctx.ui
                .input
                .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
        });
        self.ui.input.cancel_press();
        true
    }

    pub(super) fn update_pane_drag(&mut self, point: POINT) {
        let Some(drag) = self.split.pane_drag else {
            return;
        };
        let Some(host) = self.ui.multi_host_size() else {
            return;
        };
        let point = self.pointer_dip(point);
        let tab = &mut self.win.panes.tabs[self.win.panes.active_tab];
        if drag.update(tab, point, host) {
            self.ui.layout_multi(&mut tab.workspace);
            self.on_pane(drag.pane, |p, ctx| {
                p.layout(ctx);
                if drag
                    .floating
                    .is_some_and(|floating| floating.edge.is_some())
                {
                    p.reveal_miller();
                }
            });
            changed(self, true);
        }
    }

    pub(super) fn end_pane_drag(&mut self, point: Option<POINT>) {
        let Some(drag) = self.split.pane_drag.take() else {
            return;
        };
        let target = point.and_then(|p| self.pane_at(p.x, p.y));
        let tab = &mut self.win.panes.tabs[self.win.panes.active_tab];
        if let Some(floating) = drag.floating {
            if tab.id == drag.tab {
                if let Some(rect) = multi::floating_bounds(&tab.workspace, drag.pane) {
                    record(
                        &self.diag,
                        "multi_float",
                        &[
                            ("pane", &drag.pane.0.to_string()),
                            (
                                "kind",
                                if floating.edge.is_some() {
                                    "resize"
                                } else {
                                    "move"
                                },
                            ),
                            ("edge", floating.edge.map_or("-", Edge::name)),
                            ("capture_lost", &point.is_none().to_string()),
                            (
                                "rect",
                                &format!("{:.3},{:.3},{:.3},{:.3}", rect.x, rect.y, rect.w, rect.h),
                            ),
                        ],
                    );
                }
            }
        } else if let Some((from, to)) = drag.reorder(tab, target) {
            let order = tab
                .workspace
                .pane_ids()
                .map(|id| id.0.to_string())
                .collect::<Vec<_>>()
                .join(",");
            // Banks are attached to positions; move the keyboard focus with its pane.
            self.ui.layout_multi(&mut tab.workspace);
            let bank = self.ui.bank(self.slot_of(self.win.panes.active_id()));
            self.ui
                .input
                .focus(&self.ui.tree, Some(bank.content), false);
            layout_visible_panes(self);
            record(
                &self.diag,
                "multi_reordered",
                &[
                    ("from", &from.to_string()),
                    ("to", &to.to_string()),
                    ("order", &order),
                ],
            );
            changed(self, true);
        }
    }
}

pub(super) fn layout_name(layout: Layout) -> &'static str {
    match layout {
        Layout::Tiled => "tiled",
        Layout::Floating => "floating",
    }
}

pub(super) fn arrangement_name(value: Arrangement) -> &'static str {
    match value {
        Arrangement::Horizontal => "horizontal",
        Arrangement::Vertical => "vertical",
        Arrangement::Grid => "grid",
    }
}

fn elapsed_ms(started: Instant) -> String {
    format!("{:.3}", started.elapsed().as_secs_f64() * 1000.0)
}

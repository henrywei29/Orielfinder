//! Classic dual pane in the window (M5.7, spec 05 §经典双窗格, prd decisions 10 /
//! 12): toggle (Ctrl+Shift+E / split button), the active pane (last press /
//! focus / F6), the 1-px divider drag, pointer routing to the pane under the
//! pointer, shared-service owners, and the split chrome (header glyphs, accent
//! bar, divider, drop overlay). `WM_APP+53` re-syncs the hosted EDITs after the
//! active pane changed.
use super::*;
use crate::{
    demo::Slot,
    pane::{special::Location, split::PaneFocus, PaneState},
    theme,
    workspace::{
        classic::{self, DividerDrag, RightStart, Toggle},
        multi::{Edge, PaneDrag},
        PaneId,
    },
};
use oriel_render::{TextLayout, TextStyle};
use std::time::Instant;

pub(super) const WM_PANE_SYNC: u32 = WM_APP + 53;

#[derive(Default)]
pub(super) struct SplitState {
    divider: Option<DividerDrag>,
    capturing: bool,
    /// The pane the pointer hovers (mouse-leave goes to it when it changes).
    pub(super) hover_pane: Option<PaneId>,
    /// The pane an OLE drag hovers (0.05 accent overlay, 05 §窗格间拖放).
    pub(super) drop_pane: Option<PaneId>,
    glyphs: Option<Glyphs>,
    /// While the split opens / closes, focus moves are part of the transition
    /// (the focus rule must not activate a pane meanwhile).
    pub(super) transition: bool,
    pub(super) layout_mode: Option<classic::LayoutMode>,
    pub(super) multi_divider: crate::workspace::multi::DividerDrag,
    pub(super) pane_drag: Option<PaneDrag>,
    #[cfg(not(feature = "release"))]
    pub(super) pending_multi_test: Option<String>,
}

struct Glyphs {
    dpi: u32,
    multi: bool,
    layouts: Vec<(u16, TextLayout)>,
}
impl SplitState {
    pub(super) fn invalidate_text(&mut self) {
        self.glyphs = None;
    }
}
/// Header glyphs: copy path, sort fields, view modes.
const HEADER_GLYPHS: [u16; 11] = [
    0xE8C8,
    0xE8C1,
    0xE787,
    0xE7C6,
    0xE7C3,
    0xF0E2,
    0xE8EF,
    0xE80A,
    0xE91B,
    0xE80F,
    preview::PREVIEW_GLYPH,
];
const MULTI_HEADER_GLYPHS: [u16; 3] = [0xE700, 0xE70D, 0xE711];
fn view_glyph(location: Location, mode: crate::views::ViewMode) -> u16 {
    use crate::views::ViewMode::*;
    match (location, mode) {
        (Location::Home, _) => 0xE80F,
        (_, MillerColumns) => 0xF0E2,
        (_, Details) => 0xE8EF,
        (_, List) => 0xE80A,
        _ => 0xE91B,
    }
}

/// First drive for `Tab2StartupBehavior` 1 (the system drive) and the profile.
fn first_drive() -> Option<PathBuf> {
    std::env::var("SystemDrive")
        .ok()
        .map(|d| PathBuf::from(format!("{}\\", d.trim_end_matches('\\'))))
}
pub(super) fn profile() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from)
}
use std::path::PathBuf;

impl App {
    /// The shown pane under a client point (px).
    pub(super) fn pane_at(&self, x: i32, y: i32) -> Option<PaneId> {
        let slot = self.ui.slot_at(x, y)?;
        self.win
            .panes
            .active_tab()
            .workspace
            .pane_ids()
            .find(|id| self.slot_of(*id) == slot)
    }
    /// The pane pointer input goes to: the active pane while it holds the
    /// capture (a press started there), else the pane under the pointer.
    pub(super) fn pointer_pane(&self, point: POINT) -> Option<PaneId> {
        if !self.ui.has_headers() {
            return None;
        }
        // SAFETY: capture query only.
        if unsafe { GetCapture() } == self.hwnd {
            return None;
        }
        self.pane_at(point.x, point.y)
    }
    /// Mouse-leave for the pane the pointer left (hover moved to another pane).
    pub(super) fn hover_pane(&mut self, pane: Option<PaneId>) {
        let target = pane.unwrap_or_else(|| self.win.panes.active_id());
        if let Some(old) = self.split.hover_pane.replace(target) {
            if old != target {
                self.on_pane(old, |p, ctx| p.mouse_leave(ctx));
            }
        }
    }
    /// Keyboard focus moved into another pane's elements → it becomes active.
    pub(super) fn follow_focus(&mut self) {
        if !self.ui.has_headers() || self.split.transition {
            return;
        }
        let Some(slot) = self.ui.input.focused.and_then(|f| self.ui.slot_of(f)) else {
            return;
        };
        if self.slot_of(self.win.panes.active_id()) == slot {
            return;
        }
        let id = self
            .win
            .panes
            .active_tab()
            .workspace
            .pane_ids()
            .find(|id| self.slot_of(*id) == slot);
        if let Some(id) = id {
            self.activate_pane(id, false);
        }
    }
    /// Makes `id` the tab's active pane ("last pointer press / focus").
    pub(super) fn activate_pane(&mut self, id: PaneId, focus: bool) -> bool {
        let old = self.win.panes.active_id();
        if old != id {
            let closed = self.nav_popup.close();
            changed(self, closed);
        }
        self.raise_floating_pane(id);
        if id == old {
            if focus {
                self.on_pane(id, |p, ctx| p.focus_pane_content(ctx));
            }
            return false;
        }
        // Keyboard focus never stays in the pane that lost "active" (else the
        // focus rule would hand activity straight back to it).
        let old_slot = self.slot_of(old);
        let focus = if focus {
            PaneFocus::Pane
        } else if self
            .ui
            .input
            .focused
            .is_none_or(|f| self.ui.slot_of(f) == Some(old_slot))
        {
            PaneFocus::Content
        } else {
            PaneFocus::Keep
        };
        if !self.win.panes.activate(id) {
            return false;
        }
        self.on_pane(old, |p, ctx| p.pane_deactivated(ctx));
        self.on_pane(id, |p, ctx| p.pane_activated(ctx, focus));
        self.log_pane_activation(id);
        self.sync_toolbar_state();
        let _ = platform::post(self.hwnd, WM_PANE_SYNC);
        changed(self, true);
        true
    }
    pub(super) fn log_pane_activation(&self, id: PaneId) {
        record(
            &self.diag,
            "pane_activated",
            &[
                ("pane", &id.0.to_string()),
                ("slot", &format!("{:?}", self.slot_of(id))),
            ],
        );
    }
    /// A pointer press anywhere in a pane (blank area too) activates it, unless
    /// a modal overlay owns the press.
    pub(super) fn press_activates(&mut self, point: POINT) {
        if !self.ui.has_headers()
            || self.win.active_pane().overlay_modal()
            || (self.ui.is_floating() && self.win.active().menu.is_open())
            || self.ui.multi_divider_hit(point.x, point.y).is_some()
        {
            return;
        }
        if let Some(id) = self.pane_at(point.x, point.y) {
            self.activate_pane(id, false);
        }
    }
    /// F6 / Shift+F6 switches panes, staying in the address boxes during an edit.
    pub(super) fn cycle_pane(&mut self, reverse: bool) -> bool {
        if !self.ui.has_headers() {
            return false;
        }
        if let Some(id) = self.win.panes.cycle_pane(reverse) {
            let editing = self.ui.input.focused == Some(self.ui.path);
            if self.activate_pane(id, !editing) && editing {
                self.on_pane(id, |p, ctx| {
                    ctx.changed(p.s.address.clear_error());
                    p.execute(ctx, &Command::FocusPath, true);
                });
            }
        }
        true
    }
    /// Pane timers of `id` (encoded with its id) — stop them all.
    pub(super) fn kill_pane_timers(&self, id: PaneId) {
        for timer in [
            TIMER_LOADING,
            TIMER_TOOLTIP,
            nav_popup::TIMER_TOOLTIP,
            browse::TIMER_SCROLL,
            crate::pane::marquee::TIMER_MARQUEE,
            crate::pane::miller::TIMER_MILLER_OPEN,
            crate::pane::filter_bar::TIMER_FILTER,
            crate::pane::filter_bar::TIMER_FILTER_NOTICE,
            crate::pane::recycle_view::TIMER_BIN_SCROLL,
            crate::pane::home_view::TIMER_HOME_HOVER,
            crate::pane::rename::TIMER_RENAME_QUIET,
            crate::pane::drag::TIMER_SPRING,
            crate::pane::drag::TIMER_DRAG_SCROLL,
        ] {
            platform::kill_pane_timer(self.hwnd, timer, id);
            platform::kill_timer(self.hwnd, timer);
        }
    }
    /// The shared icon / thumbnail services keep work of visible panes only.
    pub(super) fn sync_service_owners(&mut self) {
        let owners =
            crate::workspace::route::service_owners(&self.win.panes.active_tab().workspace);
        self.win.services.shell.retain_owners(&owners);
        self.win.services.thumbs.retain_owners(&owners);
    }
    /// Layout after the split / ratio changed: the shell rows, then every
    /// visible pane in its own column.
    pub(super) fn apply_split_layout(&mut self) {
        self.ui
            .set_workspace(&mut self.win.panes.tabs[self.win.panes.active_tab].workspace);
        layout_visible_panes(self);
        for id in self.win.panes.visible() {
            self.on_pane(id, |p, _| p.reveal_miller());
        }
        self.relayout_command_bar();
        // The hosted EDITs follow the (moved) active pane header / filter bar.
        let _ = platform::post(self.hwnd, WM_PANE_SYNC);
    }
    /// Ctrl+Shift+E / the split button (05 §ToggleSplitView).
    pub(super) fn toggle_split(&mut self) {
        if self.tool.is_some() || self.closing {
            return;
        }
        let mode = self.stored_layout_mode();
        self.apply_layout_setting(mode);
        if let Some(layout) = mode.layout() {
            self.toggle_multi(layout);
            return;
        }
        let tab = self.win.panes.active_tab();
        let in_bin = self.win.active().location == Location::RecycleBin;
        match classic::toggle(&tab.workspace, tab.parked, in_bin) {
            Toggle::Refused => record(&self.diag, "split_refused", &[]),
            Toggle::Open { left, reuse, ratio } => self.open_split(left, reuse, ratio, mode),
            Toggle::Close { left, right } => self.close_split(left, right),
        }
    }
    fn open_split(
        &mut self,
        left: PaneId,
        reuse: Option<PaneId>,
        ratio: f64,
        mode: classic::LayoutMode,
    ) {
        let started = Instant::now();
        let (right, start) = match reuse {
            Some(id) => (id, None),
            None => {
                let Some((id, start)) = self.create_right_pane() else {
                    return;
                };
                (id, Some(start))
            }
        };
        if !self.win.panes.open_classic(right, ratio) {
            return;
        }
        self.split_preview(left, right, true);
        self.split.transition = true;
        if let Some(pane) = self.win.panes.get_mut(right) {
            pane.visible = true;
        }
        self.apply_split_layout();
        if let Some(start) = start {
            self.start_right_pane(right, start);
        }
        self.on_pane(right, |p, ctx| p.activate_tab_pane(ctx));
        self.on_pane(left, |p, ctx| {
            p.layout(ctx);
            p.sync_navigation_buttons(ctx);
            p.pane_deactivated(ctx);
        });
        self.on_pane(right, |p, ctx| p.pane_activated(ctx, PaneFocus::Pane));
        self.after_split_change(true, started, mode);
    }
    pub(super) fn create_right_pane(&mut self) -> Option<(PaneId, RightStart)> {
        let start = classic::right_start(
            self.settings.number_value("Tab2StartupBehavior"),
            self.settings.string_value("Tab2StartupPath"),
            self.settings.string_value("RightPanePath"),
            |_| true, // The pane loader validates asynchronously; failure goes Home.
            first_drive(),
            profile(),
        );
        let view = classic::right_view(
            self.settings
                .number_value("Tab2StartupViewMode")
                .or_else(|| self.settings.number_value("RightViewMode")),
        );
        let path = match &start {
            RightStart::Folder(p) => Some(p.clone()),
            RightStart::Home => None,
        };
        let state = self.create_pane(path, Some(view))?;
        Some((self.win.panes.insert(state), start))
    }
    pub(super) fn start_right_pane(&mut self, id: PaneId, start: RightStart) {
        match start {
            RightStart::Folder(path) => {
                self.start_pane(id, Location::Folder, Some(path));
                if let Some(p) = self.win.panes.get_mut(id) {
                    p.session_load = Some(p.load.generation);
                }
            }
            RightStart::Home => self.start_pane(id, Location::Home, None),
        }
    }
    fn close_split(&mut self, left: PaneId, right: PaneId) {
        let started = Instant::now();
        self.on_pane(right, |p, ctx| p.deactivate_tab(ctx));
        self.kill_pane_timers(right);
        if self.win.panes.close_classic().is_none() {
            return;
        }
        self.split_preview(left, right, false);
        self.split.transition = true;
        self.apply_split_layout();
        self.on_pane(left, |p, ctx| {
            p.sync_navigation_buttons(ctx);
            p.pane_activated(ctx, PaneFocus::Pane);
        });
        self.after_split_change(false, started, classic::LayoutMode::Classic);
    }
    fn after_split_change(&mut self, on: bool, started: Instant, mode: classic::LayoutMode) {
        self.split.transition = false;
        self.split.hover_pane = None;
        self.split.divider = None;
        self.sync_service_owners();
        self.after_pane_call();
        self.layout_tabs(false);
        let _ = platform::post(self.hwnd, WM_PANE_SYNC);
        record(
            &self.diag,
            "split_toggled",
            &[
                ("on", &on.to_string()),
                ("mode", &format!("{mode:?}")),
                (
                    "ms",
                    &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.0),
                ),
            ],
        );
        changed(self, true);
    }
    /// `RightPanePath` for the session owner's settings save: the active tab's right
    /// pane (shown or parked), else any tab's, when it shows a folder.
    pub(super) fn right_pane_path(&self) -> Option<String> {
        let right_of = |t: &crate::workspace::Tab| match &t.workspace {
            crate::workspace::Workspace::Classic { right, .. } => Some(*right),
            _ => t.parked.map(|p| p.right),
        };
        let active = self.win.panes.active_tab();
        std::iter::once(active)
            .chain(self.win.panes.tabs.iter())
            .filter_map(right_of)
            .filter_map(|id| self.win.panes.get(id))
            .find(|p| p.location == Location::Folder)
            .map(|p| p.navigation.current.to_string_lossy().into_owned())
            .filter(|p| !p.is_empty())
    }

    // ---- divider drag (05 §拖动分隔条) ----
    pub(super) fn divider_press(&mut self, point: POINT) -> bool {
        if self.strip_blocked() {
            return false;
        }
        if let Some(d) = self.ui.multi_divider_hit(point.x, point.y) {
            let Some(host) = self.ui.rects.get(self.ui.host) else {
                return false;
            };
            let scale = f64::from(self.ui.dpi().max(96)) / 96.0;
            let available = d.axis.coordinate(
                f64::from(host.right - host.left),
                f64::from(host.bottom - host.top),
            );
            return self.split.multi_divider.begin(
                self.win.panes.active_tab(),
                d,
                d.axis.coordinate(f64::from(point.x), f64::from(point.y)) / scale,
                available / scale,
            );
        }
        if !self.ui.divider_hit(point.x, point.y) {
            return false;
        }
        let (Some(l), Some(r)) = (
            self.ui.column_rect(Slot::Left),
            self.ui.column_rect(Slot::Right),
        ) else {
            return false;
        };
        let left = f64::from(l.right - l.left);
        let total = left + f64::from(r.right - r.left);
        self.split.divider = DividerDrag::begin(
            self.win.panes.active_tab().id,
            f64::from(point.x),
            left,
            total,
        );
        self.split.divider.is_some()
    }
    pub(super) fn divider_move(&mut self, point: POINT) {
        if self.split.pane_drag.is_some() {
            self.update_pane_drag(point);
            return;
        }
        if let Some(d) = self.split.multi_divider.divider() {
            let scale = f64::from(self.ui.dpi().max(96)) / 96.0;
            let tab = &mut self.win.panes.tabs[self.win.panes.active_tab];
            if self.split.multi_divider.update(
                tab,
                d.axis.coordinate(f64::from(point.x), f64::from(point.y)) / scale,
            ) {
                self.apply_split_layout();
                changed(self, true);
            }
            return;
        }
        let Some(drag) = self.split.divider else {
            return;
        };
        let tab = self.win.panes.active_tab().id;
        let Some(ratio) = drag.ratio_at(tab, f64::from(point.x)) else {
            return;
        };
        if self.win.panes.split_ratio() != Some(ratio) && self.win.panes.set_split_ratio(tab, ratio)
        {
            self.apply_split_layout();
            changed(self, true);
        }
    }
    pub(super) fn divider_end(&mut self, point: Option<POINT>) {
        if let Some(point) = point {
            self.divider_move(point);
        }
        self.end_pane_drag(point);
        if let Some(d) = self.split.multi_divider.end() {
            record(
                &self.diag,
                "multi_divider",
                &[
                    ("axis", d.axis.name()),
                    ("index", &d.index.to_string()),
                    ("capture_lost", &point.is_none().to_string()),
                ],
            );
        }
        if let Some(drag) = self.split.divider.take() {
            record(
                &self.diag,
                "split_divider",
                &[
                    (
                        "ratio",
                        &format!(
                            "{:.4}",
                            self.win
                                .panes
                                .split_ratio()
                                .unwrap_or(classic::DEFAULT_RATIO)
                        ),
                    ),
                    ("tab", &drag.tab.0.to_string()),
                ],
            );
        }
    }
    pub(super) fn split_dragging(&self) -> bool {
        self.split.divider.is_some()
            || self.split.multi_divider.divider().is_some()
            || self.split.pane_drag.is_some()
    }

    // ---- chrome ----
    pub(super) fn prepare_split(&mut self) {
        let dpi = self.ui.dpi();
        let multi = matches!(
            self.win.panes.active_tab().workspace,
            crate::workspace::Workspace::Multi { .. }
        );
        if !self.ui.has_headers()
            || !self.first_frame
            || self
                .split
                .glyphs
                .as_ref()
                .is_some_and(|g| g.dpi == dpi && (!multi || g.multi))
        {
            return;
        }
        let Some(engine) = &self.text else { return };
        let mut layouts = Vec::new();
        for code in HEADER_GLYPHS
            .into_iter()
            .chain(MULTI_HEADER_GLYPHS.into_iter().filter(|_| multi))
        {
            match engine.layout_sized(
                &[code],
                26.0,
                26.0,
                TextStyle::Icon,
                false,
                Some(appearance_assets::chrome_font(12.0)),
            ) {
                Ok(l) => layouts.push((code, l)),
                Err(e) => {
                    error(&self.diag, &format!("pane header glyphs: {e}"));
                    return;
                }
            }
        }
        self.split.glyphs = Some(Glyphs {
            dpi,
            multi,
            layouts,
        });
    }
    /// What the split chrome needs, captured before drawing.
    pub(super) fn split_chrome(&self) -> Option<Chrome> {
        self.ui.split()?;
        let scale = self.ui.dpi().max(96) as f32 / 96.0;
        let dip =
            |r: crate::geometry::Rect| [r.left, r.top, r.right, r.bottom].map(|v| v as f32 / scale);
        let active = self.win.panes.active_id();
        let mut panes = Vec::new();
        for id in self.win.panes.visible() {
            let slot = self.slot_of(id);
            let bank = self.ui.bank(slot);
            let (Some(h), Some(state)) = (bank.header, self.win.panes.get(id)) else {
                continue;
            };
            let rect = |e| self.ui.rects.get(e).map(dip);
            let enabled = |e| self.ui.tree.get(e).is_some_and(|e| e.enabled);
            let ink = |e| {
                if enabled(e)
                    && (self.ui.input.hovered == Some(e) || self.ui.input.pressed == Some(e))
                {
                    theme::palette().text_primary.rgb
                } else {
                    theme::palette().text_secondary.rgb
                }
            };
            panes.push(PaneChrome {
                header: rect(h.row),
                column: self.ui.column_rect(slot).map(dip),
                buttons: [
                    (rect(h.copy), 0xE8C8, enabled(h.copy), ink(h.copy)),
                    (
                        rect(h.sort),
                        crate::command_bar::sort_field_glyph(state.model.effective_order().column),
                        enabled(h.sort),
                        ink(h.sort),
                    ),
                    (
                        rect(h.view),
                        view_glyph(state.location, state.views.mode),
                        enabled(h.view),
                        ink(h.view),
                    ),
                    (
                        rect(h.preview),
                        preview::PREVIEW_GLYPH,
                        enabled(h.preview),
                        if enabled(h.preview) && state.preview.enabled {
                            theme::palette().accent.rgb
                        } else {
                            ink(h.preview)
                        },
                    ),
                ],
                active: id == active,
                drop: self.split.drop_pane == Some(id),
            });
        }
        Some(Chrome {
            divider: self.ui.rects.get(self.ui.divider).map(dip),
            panes,
            px: 1.0 / scale,
        })
    }
}

impl SplitState {
    fn workspace_accent(&self) -> theme::PaintColor {
        theme::palette().accent
    }

    pub(super) fn draw_multi_pane_chrome(
        &self,
        frame: &Frame<'_>,
        ui: &crate::demo::Demo,
        bank: crate::demo::Bank,
        rect: [f32; 4],
        state: &PaneState,
        active: bool,
    ) {
        let Some(h) = bank.multi else { return };
        let accent = self.workspace_accent();
        let [l, t, r, b] = rect;
        let px = 1.0 / frame.dpi_scale();
        if let Some(row) = ui.rects.get(h.row) {
            let [_, _, _, bottom] = ui.dip_rect(row);
            frame.fill([l, bottom - px, r, bottom], theme::palette().border_subtle);
        }
        if let Some(glyphs) = &self.glyphs {
            let draw = |id, code, rect| {
                if let Some((_, layout)) = glyphs.layouts.iter().find(|(c, _)| *c == code) {
                    let opacity = if ui.tree.get(id).is_some_and(|e| e.enabled) {
                        1.0
                    } else {
                        0.3
                    };
                    let hot = ui.input.hovered == Some(id) || ui.input.pressed == Some(id);
                    frame.text_layout(
                        layout,
                        rect,
                        if hot {
                            theme::palette().text_primary.rgb
                        } else {
                            theme::palette().text_secondary.rgb
                        },
                        opacity,
                    );
                }
            };
            for (id, code) in [(h.grip, 0xE700), (h.close, 0xE711)] {
                if let Some(r) = ui.rects.get(id) {
                    draw(id, code, ui.dip_rect(r));
                }
            }
            if let Some(r) = ui.rects.get(h.view) {
                let [l, t, r, b] = ui.dip_rect(r);
                let middle = (l + r) * 0.5;
                if state.location == Location::Folder {
                    draw(
                        h.view,
                        view_glyph(state.location, state.views.mode),
                        [l, t, middle + 3.0, b],
                    );
                }
                draw(h.view, 0xE70D, [middle, t, r, b]);
            }
        }
        if self.drop_pane == Some(state.id) && r - l > 8.0 && b - t > 8.0 {
            frame.rounded_fill_alpha([l + 4.0, t + 4.0, r - 4.0, b - 4.0], 4.0, accent, 0.05);
        }
        let color = if active {
            accent
        } else {
            theme::palette().border_subtle
        };
        for edge in [
            [l, t, r, t + px],
            [l, b - px, r, b],
            [l, t, l + px, b],
            [r - px, t, r, b],
        ] {
            frame.fill(edge, color);
        }
        if ui.is_floating() {
            let grip = crate::workspace::multi::RESIZE_CORNER as f32;
            frame.fill(
                [(r - grip).max(l), b - px, r, b],
                theme::palette().text_tertiary.rgb,
            );
            frame.fill(
                [r - px, (b - grip).max(t), r, b],
                theme::palette().text_tertiary.rgb,
            );
        }
    }

    pub(super) fn draw_multi_dividers(&self, frame: &Frame<'_>, ui: &crate::demo::Demo) {
        let Some(host) = ui.rects.get(ui.host) else {
            return;
        };
        let [l, t, r, b] = ui.dip_rect(host);
        let scale = frame.dpi_scale();
        let px = 1.0 / scale;
        for divider in ui.multi_dividers() {
            let pos = (divider.at as f32 * scale).round() / scale;
            let rect = match divider.axis {
                crate::workspace::multi::Axis::Column => [l + pos, t, l + pos + px, b],
                crate::workspace::multi::Axis::Row => [l, t + pos, r, t + pos + px],
            };
            frame.rounded_fill_alpha(rect, 0.0, self.workspace_accent(), 0.45);
        }
    }

    pub(super) fn draw_chrome(&self, frame: &Frame<'_>, chrome: &Chrome) {
        if let Some(d) = chrome.divider {
            // AccentDim: the accent at reduced opacity over the chrome colour.
            frame.rounded_fill_alpha(d, 0.0, theme::palette().accent, 0.45);
        }
        for p in &chrome.panes {
            if let Some([l, _, r, b]) = p.header {
                frame.fill([l, b - chrome.px, r, b], theme::palette().border_subtle);
            }
            if let Some(glyphs) = &self.glyphs {
                for (rect, code, enabled, color) in p.buttons {
                    if let (Some(rect), Some((_, layout))) =
                        (rect, glyphs.layouts.iter().find(|(c, _)| *c == code))
                    {
                        frame.text_layout(layout, rect, color, if enabled { 1.0 } else { 0.3 });
                    }
                }
            }
            if let (Some([l, t, r, _]), true) = (p.header, p.active) {
                // 1-px accent bar on top of the active pane (opacity 1 / 0).
                frame.fill([l, t, r, t + chrome.px], theme::palette().accent);
            }
            if let (Some([l, t, r, b]), true) = (p.column, p.drop) {
                frame.rounded_fill_alpha(
                    [l + 4.0, t + 4.0, r - 4.0, b - 4.0],
                    4.0,
                    theme::palette().accent,
                    0.05,
                );
            }
        }
    }
}

pub(super) struct PaneChrome {
    header: Option<[f32; 4]>,
    column: Option<[f32; 4]>,
    buttons: [(Option<[f32; 4]>, u16, bool, u32); 4],
    active: bool,
    drop: bool,
}
pub(super) struct Chrome {
    divider: Option<[f32; 4]>,
    panes: Vec<PaneChrome>,
    px: f32,
}

/// Divider pointer messages (before the pane handlers) and the post-activation
/// EDIT re-sync.
pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_PANE_SYNC => {
            let cancelled = with_app(|a| {
                if a.split.capturing && !a.split_dragging() {
                    a.split.capturing = false;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            // SAFETY: a transition ended our gesture; release outside the APP borrow.
            if cancelled && unsafe { GetCapture() } == hwnd {
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            filter::sync();
            sync_focus(false);
            update_edit_layout();
            Some(LRESULT(0))
        }
        WM_SETCURSOR if lp.0 as u16 == HTCLIENT as u16 => {
            let mut p = POINT::default();
            // SAFETY: read-only cursor position of our own window.
            if unsafe { GetCursorPos(&mut p) }.is_err()
                || !unsafe { ScreenToClient(hwnd, &mut p) }.as_bool()
            {
                return None;
            }
            let cursor = with_app(|a| {
                use crate::workspace::multi::Axis;
                let divider_cursor = |axis| match axis {
                    Axis::Column => IDC_SIZEWE,
                    Axis::Row => IDC_SIZENS,
                };
                let resize_cursor = |edge| match edge {
                    Edge::W | Edge::E => IDC_SIZEWE,
                    Edge::N | Edge::S => IDC_SIZENS,
                    Edge::Nw | Edge::Se => IDC_SIZENWSE,
                    Edge::Ne | Edge::Sw => IDC_SIZENESW,
                };
                if let Some(drag) = a.split.pane_drag {
                    return Some(
                        drag.floating
                            .and_then(|f| f.edge)
                            .map_or(IDC_SIZEALL, resize_cursor),
                    );
                }
                if let Some(d) = a.split.multi_divider.divider() {
                    Some(divider_cursor(d.axis))
                } else if a.split.divider.is_some() {
                    Some(IDC_SIZEWE)
                } else if a.strip_blocked() {
                    None
                } else {
                    a.ui.multi_divider_hit(p.x, p.y)
                        .map(|d| divider_cursor(d.axis))
                        .or_else(|| a.ui.divider_hit(p.x, p.y).then_some(IDC_SIZEWE))
                        .or_else(|| {
                            a.pane_drag_at(p)
                                .map(|(_, edge)| edge.map_or(IDC_SIZEALL, resize_cursor))
                        })
                }
            })
            .flatten()?;
            // SAFETY: shared system cursor; no ownership transfer.
            unsafe {
                SetCursor(LoadCursorW(None, cursor).ok()?);
            }
            Some(LRESULT(1))
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let point = screen_point(lp);
            let (divider, pane) = with_app(|a| {
                let divider = a.divider_press(point);
                (divider, !divider && a.pane_drag_at(point).is_some())
            })
            .unwrap_or_default();
            if !divider && !pane {
                return None;
            }
            // Double-click does nothing more (no reset, 05 §拖动分隔条).
            rename::finish(false, false);
            if pane {
                if !with_app(|a| a.begin_pane_drag(point)).unwrap_or(false) {
                    return None;
                }
                sync_focus(false);
            }
            with_app(|a| a.split.capturing = true);
            // SAFETY: capture for our own window, outside the APP borrow.
            unsafe {
                SetCapture(hwnd);
                if GetCapture() != hwnd {
                    with_app(|a| {
                        a.split.capturing = false;
                        a.divider_end(None);
                    });
                }
            }
            Some(LRESULT(0))
        }
        WM_RBUTTONDOWN | WM_XBUTTONDOWN => {
            let point = screen_point(lp);
            if with_app(|a| a.ui.is_floating() && a.pane_at(point.x, point.y).is_some())
                .unwrap_or(false)
            {
                rename::finish(false, false);
                with_app(|a| a.press_activates(point));
            }
            None
        }
        WM_MOUSEMOVE if with_app(|a| a.split_dragging()).unwrap_or(false) => {
            with_app(|a| a.divider_move(screen_point(lp)));
            Some(LRESULT(0))
        }
        WM_LBUTTONUP if with_app(|a| a.split_dragging()).unwrap_or(false) => {
            with_app(|a| {
                a.split.capturing = false;
                a.divider_end(Some(screen_point(lp)));
            });
            // SAFETY: release only our own capture, outside APP.
            unsafe {
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
            Some(LRESULT(0))
        }
        WM_CAPTURECHANGED => {
            let owned = with_app(|a| {
                let owned = a.split.capturing || a.split_dragging();
                a.split.capturing = false;
                a.divider_end(None);
                owned
            })
            .unwrap_or(false);
            owned.then_some(LRESULT(0))
        }
        _ => {
            let _ = wp;
            None
        }
    }
}

#[cfg(not(feature = "release"))]
impl App {
    /// `ORIEL_DEV_SPLIT` (Dev benches): both panes on the start folder and view,
    /// the right (or left) pane active.
    pub(super) fn dev_split_start(&mut self, right_active: bool) {
        let left = self.win.panes.active_id();
        let (path, view) = (
            self.win.active().load.path.clone(),
            self.win.active().views.mode,
        );
        let Some(state) = self.create_pane(Some(path.clone()), Some(view)) else {
            return;
        };
        let right = self.win.panes.insert(state);
        if !self.win.panes.open_classic(right, classic::DEFAULT_RATIO) {
            return;
        }
        self.split_preview(left, right, true);
        self.split.transition = true;
        self.apply_split_layout();
        self.start_pane(right, Location::Folder, Some(path));
        self.on_pane(right, |p, ctx| p.activate_tab_pane(ctx));
        self.split.transition = false;
        if !right_active {
            self.activate_pane(left, true);
        }
        self.sync_service_owners();
        record(
            &self.diag,
            "dev_split_start",
            &[("active", if right_active { "right" } else { "left" })],
        );
    }
    /// Dev hook `split:<step>`: `toggle`, `pane:left|right` (a press), `f6`,
    /// `ratio:<0..1>`, `drag:<dx px>` (a divider drag through the controller),
    /// `go:<D:\codex\…>`, `column:<i>` (Miller), `header:<left|right>:<copy|back|forward|up>`,
    /// `state` (records `split_state`).
    pub(super) fn test_split_step(&mut self, step: &str) {
        let (verb, rest) = step.split_once(':').unwrap_or((step, ""));
        let side = |s: &str, a: &App| {
            let slot = match s {
                "left" => Slot::Left,
                "right" => Slot::Right,
                _ => Slot::Single,
            };
            a.win
                .panes
                .visible()
                .into_iter()
                .find(|id| a.slot_of(*id) == slot)
        };
        match verb {
            "toggle" => self.toggle_split(),
            "pane" => {
                if let Some(id) = side(rest, self) {
                    self.activate_pane(id, true);
                }
            }
            "f6" => {
                self.cycle_pane(rest == "back");
            }
            "ratio" => {
                if let Ok(r) = rest.parse::<f64>() {
                    let tab = self.win.panes.active_tab().id;
                    if self.win.panes.set_split_ratio(tab, r) {
                        self.apply_split_layout();
                    }
                }
            }
            "drag" => {
                if let (Ok(dx), Some(d)) = (rest.parse::<i32>(), self.ui.rects.get(self.ui.divider))
                {
                    let start = POINT {
                        x: d.left,
                        y: (d.top + d.bottom) / 2,
                    };
                    if self.divider_press(start) {
                        self.divider_move(POINT {
                            x: start.x + dx / 2,
                            ..start
                        });
                        self.divider_end(Some(POINT {
                            x: start.x + dx,
                            ..start
                        }));
                    }
                }
            }
            "go" => {
                let ok = rest.len() > 9
                    && rest[..9].eq_ignore_ascii_case(r"D:\codex\")
                    && !rest.contains("..");
                if ok {
                    let path = PathBuf::from(rest);
                    self.with_pane(|p, ctx| p.request_folder(ctx, path, None));
                }
            }
            "column" => {
                // `column:2` = index 2, `column:-2` = second from the right.
                if let Ok(i) = rest.parse::<isize>() {
                    self.focus_test_miller_column(i);
                }
            }
            "header" => {
                let (s, what) = rest.split_once(':').unwrap_or((rest, ""));
                if let Some(id) = side(s, self) {
                    self.activate_pane(id, false);
                    let command = match what {
                        "copy" => Some(Command::PaneCopyPath),
                        "back" => Some(Command::Back),
                        "forward" => Some(Command::Forward),
                        "up" => Some(Command::Up),
                        _ => None,
                    };
                    if let Some(c) = command {
                        self.with_pane(|p, ctx| match c {
                            Command::PaneCopyPath => p.copy_pane_path(ctx),
                            c => p.execute(ctx, &c, false),
                        });
                    }
                }
            }
            "focus" => {
                // `focus:<side>:<back|path|copy|sort|view>`: keyboard focus on a
                // header element (the script then posts Enter / Space).
                let (s, what) = rest.split_once(':').unwrap_or((rest, ""));
                if let Some(id) = side(s, self) {
                    let bank = self.ui.bank(self.slot_of(id));
                    let element = match (what, bank.header) {
                        ("back", _) => Some(bank.back),
                        ("path", _) => Some(bank.path),
                        ("copy", Some(h)) => Some(h.copy),
                        ("sort", Some(h)) => Some(h.sort),
                        ("view", Some(h)) => Some(h.view),
                        _ => None,
                    };
                    if let Some(e) = element {
                        self.ui.input.focus(&self.ui.tree, Some(e), true);
                        self.follow_focus();
                        changed(self, true);
                    }
                }
            }
            "state" => self.log_split_state(),
            _ => {}
        }
        self.log_split_state();
    }
    pub(super) fn focus_test_miller_column(&mut self, index: isize) {
        self.with_pane(|p, ctx| {
            if p.in_miller() {
                let count = p.s.views.miller.column_count() as isize;
                let index = if index < 0 { count + index } else { index }.max(0) as usize;
                p.s.views.miller.focus_column(index, &mut p.s.model, false);
                ctx.ui
                    .input
                    .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
                ctx.changed(true);
            }
        });
    }
    fn log_split_state(&self) {
        let describe = |id: Option<PaneId>| {
            id.and_then(|id| self.win.panes.get(id)).map_or_else(
                || "-".to_owned(),
                |p| {
                    format!(
                        "{}|{:?}|{:?}|back={}|fwd={}|sort={:?}|sel={}",
                        p.navigation.current.display(),
                        p.location,
                        p.views.mode,
                        p.navigation.can_back(),
                        p.navigation.can_forward(),
                        p.model.effective_order().column,
                        p.model.selection.selected.len()
                    )
                },
            )
        };
        let tab = self.win.panes.active_tab();
        let (left, right) = match &tab.workspace {
            crate::workspace::Workspace::Classic { left, right, .. } => (Some(*left), Some(*right)),
            w => (Some(w.active()), None),
        };
        let column = |slot| {
            self.ui.column_rect(slot).map_or_else(
                || "-".to_owned(),
                |r| format!("{},{},{},{}", r.left, r.top, r.right, r.bottom),
            )
        };
        record(
            &self.diag,
            "split_state",
            &[
                ("split", &self.ui.split().is_some().to_string()),
                (
                    "ratio",
                    &self
                        .win
                        .panes
                        .split_ratio()
                        .map_or("-".into(), |r| format!("{r:.4}")),
                ),
                (
                    "active",
                    &format!("{:?}", self.slot_of(self.win.panes.active_id())),
                ),
                (
                    "focus",
                    &format!(
                        "{:?}",
                        self.ui.input.focused.and_then(|f| self.ui.slot_of(f))
                    ),
                ),
                ("left", &describe(left)),
                ("right", &describe(right)),
                ("parked", &tab.parked.is_some().to_string()),
                ("left_rect", &column(Slot::Left)),
                ("right_rect", &column(Slot::Right)),
                ("arena", &self.win.panes.ids().len().to_string()),
            ],
        );
    }
}

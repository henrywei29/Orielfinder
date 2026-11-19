//! Classic dual pane in the window (M5.7, spec 05 §经典双窗格, prd decisions 10 /
//! 12): toggle (Ctrl+Shift+E / split button), the active pane (last press /
//! focus / F6), the 1-px divider drag, pointer routing to the pane under the
//! pointer, shared-service owners, and the split chrome (header glyphs, accent
//! bar, divider, drop overlay). `WM_APP+53` re-syncs the hosted EDITs after the
//! active pane changed.
use super::*;
use crate::{
    demo::Slot,
    pane::{special::Location, split::PaneFocus},
    theme,
    workspace::{
        classic::{self, DividerDrag, RightStart, Toggle},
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
    transition: bool,
}

struct Glyphs {
    dpi: u32,
    layouts: Vec<(u16, TextLayout)>,
}
/// Header glyphs: copy path, sort fields, view modes.
const HEADER_GLYPHS: [u16; 10] = [
    0xE8C8, 0xE8C1, 0xE787, 0xE7C6, 0xE7C3, 0xF0E2, 0xE8EF, 0xE80A, 0xE91B, 0xE80F,
];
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
        .filter(|p| p.is_dir())
}
fn profile() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
}
use std::path::PathBuf;

impl App {
    /// The shown pane under a client point (px).
    pub(super) fn pane_at(&self, x: i32, y: i32) -> Option<PaneId> {
        let slot = self.ui.slot_at(x, y)?;
        self.win
            .panes
            .visible()
            .into_iter()
            .find(|id| self.slot_of(*id) == slot)
    }
    /// The pane pointer input goes to: the active pane while it holds the
    /// capture (a press started there), else the pane under the pointer.
    pub(super) fn pointer_pane(&self, point: POINT) -> Option<PaneId> {
        self.ui.split()?;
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
        if self.ui.split().is_none() || self.split.transition {
            return;
        }
        let Some(slot) = self.ui.input.focused.and_then(|f| self.ui.slot_of(f)) else {
            return;
        };
        if self.slot_of(self.win.panes.active_id()) == slot {
            return;
        }
        if let Some(id) = self
            .win
            .panes
            .visible()
            .into_iter()
            .find(|id| self.slot_of(*id) == slot)
        {
            self.activate_pane(id, false);
        }
    }
    /// Makes `id` the tab's active pane ("last pointer press / focus").
    pub(super) fn activate_pane(&mut self, id: PaneId, focus: bool) -> bool {
        let old = self.win.panes.active_id();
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
        record(
            &self.diag,
            "pane_activated",
            &[
                ("pane", &id.0.to_string()),
                ("slot", &format!("{:?}", self.slot_of(id))),
            ],
        );
        self.sync_toolbar_state();
        let _ = platform::post(self.hwnd, WM_PANE_SYNC);
        changed(self, true);
        true
    }
    /// A pointer press anywhere in a pane (blank area too) activates it, unless
    /// a modal overlay owns the press.
    pub(super) fn press_activates(&mut self, point: POINT) {
        if self.ui.split().is_none() || self.win.active_pane().overlay_modal() {
            return;
        }
        if let Some(id) = self.pane_at(point.x, point.y) {
            self.activate_pane(id, false);
        }
    }
    /// F6 / Shift+F6 in split: the other pane becomes active and focused.
    pub(super) fn cycle_pane(&mut self, reverse: bool) -> bool {
        if self.ui.split().is_none() {
            return false;
        }
        if let Some(id) = self.win.panes.cycle_pane(reverse) {
            self.activate_pane(id, true);
        }
        true
    }
    /// Pane timers of `id` (encoded with its id) — stop them all.
    pub(super) fn kill_pane_timers(&self, id: PaneId) {
        for timer in [
            TIMER_LOADING,
            TIMER_TOOLTIP,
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
        let owners: Vec<u64> = self
            .win
            .panes
            .visible()
            .iter()
            .map(|id| u64::from(id.0))
            .collect();
        self.win.services.shell.retain_owners(&owners);
        self.win.services.thumbs.retain_owners(&owners);
    }
    /// Layout after the split / ratio changed: the shell rows, then every
    /// visible pane in its own column.
    pub(super) fn apply_split_layout(&mut self) {
        self.ui.set_split(self.win.panes.split_ratio());
        relayout(self);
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
        let mode =
            classic::LayoutMode::from_setting(self.settings.number_value("MultiPaneLayoutMode"));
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
                let start = classic::right_start(
                    self.settings.number_value("Tab2StartupBehavior"),
                    self.settings.string_value("Tab2StartupPath"),
                    self.settings.string_value("RightPanePath"),
                    |p| p.is_dir(),
                    first_drive(),
                    profile(),
                );
                let view = classic::right_view(self.settings.number_value("Tab2StartupViewMode"));
                let path = match &start {
                    RightStart::Folder(p) => Some(p.clone()),
                    RightStart::Home => None,
                };
                let Some(state) = self.create_pane(path, Some(view)) else {
                    return;
                };
                (self.win.panes.insert(state), Some(start))
            }
        };
        if !self.win.panes.open_classic(right, ratio) {
            return;
        }
        self.split.transition = true;
        if let Some(pane) = self.win.panes.get_mut(right) {
            pane.visible = true;
        }
        self.apply_split_layout();
        if let Some(start) = start {
            match start {
                RightStart::Folder(path) => self.start_pane(right, Location::Folder, Some(path)),
                RightStart::Home => self.start_pane(right, Location::Home, None),
            }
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
    fn close_split(&mut self, left: PaneId, right: PaneId) {
        let started = Instant::now();
        self.on_pane(right, |p, ctx| p.deactivate_tab(ctx));
        self.kill_pane_timers(right);
        if self.win.panes.close_classic().is_none() {
            return;
        }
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
    /// `RightPanePath` for the primary's settings save: the active tab's right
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
    fn divider_press(&mut self, point: POINT) -> bool {
        if !self.ui.divider_hit(point.x, point.y) || self.strip_blocked() {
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
    fn divider_move(&mut self, x: i32) {
        let Some(drag) = self.split.divider else {
            return;
        };
        let tab = self.win.panes.active_tab().id;
        let Some(ratio) = drag.ratio_at(tab, f64::from(x)) else {
            return;
        };
        if self.win.panes.split_ratio() != Some(ratio) && self.win.panes.set_split_ratio(tab, ratio)
        {
            self.apply_split_layout();
            changed(self, true);
        }
    }
    fn divider_end(&mut self, x: Option<i32>) {
        if let Some(x) = x {
            self.divider_move(x);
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

    // ---- chrome ----
    pub(super) fn prepare_split(&mut self) {
        let dpi = self.ui.dpi();
        if self.ui.split().is_none()
            || !self.first_frame
            || self.split.glyphs.as_ref().is_some_and(|g| g.dpi == dpi)
        {
            return;
        }
        let Some(engine) = &self.text else { return };
        let mut layouts = Vec::new();
        for code in HEADER_GLYPHS {
            match engine.layout_sized(&[code], 26.0, 26.0, TextStyle::Icon, false, Some(12.0)) {
                Ok(l) => layouts.push((code, l)),
                Err(e) => {
                    error(&self.diag, &format!("pane header glyphs: {e}"));
                    return;
                }
            }
        }
        self.split.glyphs = Some(Glyphs { dpi, layouts });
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
            panes.push(PaneChrome {
                header: rect(h.row),
                column: self.ui.column_rect(slot).map(dip),
                buttons: [
                    (rect(h.copy), 0xE8C8, enabled(h.copy)),
                    (
                        rect(h.sort),
                        crate::command_bar::sort_field_glyph(state.model.effective_order().column),
                        enabled(h.sort),
                    ),
                    (
                        rect(h.view),
                        view_glyph(state.location, state.views.mode),
                        enabled(h.view),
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
    pub(super) fn draw_chrome(&self, frame: &Frame<'_>, chrome: &Chrome) {
        if let Some(d) = chrome.divider {
            // AccentDim: the accent at reduced opacity over the chrome colour.
            frame.rounded_fill_alpha(d, 0.0, theme::FOCUS, 0.45);
        }
        for p in &chrome.panes {
            if let Some([l, _, r, b]) = p.header {
                frame.fill([l, b - chrome.px, r, b], theme::BORDER);
            }
            if let Some(glyphs) = &self.glyphs {
                for (rect, code, enabled) in p.buttons {
                    if let (Some(rect), Some((_, layout))) =
                        (rect, glyphs.layouts.iter().find(|(c, _)| *c == code))
                    {
                        frame.text_layout(
                            layout,
                            rect,
                            theme::TEXT,
                            if enabled { 1.0 } else { 0.4 },
                        );
                    }
                }
            }
            if let (Some([l, t, r, _]), true) = (p.header, p.active) {
                // 1-px accent bar on top of the active pane (opacity 1 / 0).
                frame.fill([l, t, r, t + chrome.px], theme::FOCUS);
            }
            if let (Some([l, t, r, b]), true) = (p.column, p.drop) {
                frame.rounded_fill_alpha(
                    [l + 4.0, t + 4.0, r - 4.0, b - 4.0],
                    4.0,
                    theme::FOCUS,
                    0.05,
                );
            }
        }
    }
}

pub(super) struct PaneChrome {
    header: Option<[f32; 4]>,
    column: Option<[f32; 4]>,
    buttons: [(Option<[f32; 4]>, u16, bool); 3],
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
            update_edit_layout();
            filter::sync();
            sync_focus(false);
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
            let over = with_app(|a| {
                a.split.divider.is_some() || (a.ui.divider_hit(p.x, p.y) && !a.strip_blocked())
            })
            .unwrap_or(false);
            if !over {
                return None;
            }
            // SAFETY: shared system cursor; no ownership transfer.
            unsafe {
                SetCursor(LoadCursorW(None, IDC_SIZEWE).ok()?);
            }
            Some(LRESULT(1))
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let point = screen_point(lp);
            let pressed = with_app(|a| a.divider_press(point)).unwrap_or(false);
            if !pressed {
                return None;
            }
            // Double-click does nothing more (no reset, 05 §拖动分隔条).
            rename::finish(false, false);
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
        WM_MOUSEMOVE if with_app(|a| a.split.divider.is_some()).unwrap_or(false) => {
            let x = screen_point(lp).x;
            with_app(|a| a.divider_move(x));
            Some(LRESULT(0))
        }
        WM_LBUTTONUP if with_app(|a| a.split.divider.is_some()).unwrap_or(false) => {
            let x = screen_point(lp).x;
            with_app(|a| {
                a.split.capturing = false;
                a.divider_end(Some(x));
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
                let owned = a.split.capturing || a.split.divider.is_some();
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
                        self.divider_move(start.x + dx / 2);
                        self.divider_end(Some(start.x + dx));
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
                    self.with_pane(|p, ctx| {
                        if p.in_miller() {
                            let n = p.s.views.miller.column_count() as isize;
                            let i = if i < 0 { n + i } else { i }.max(0) as usize;
                            p.s.views.miller.focus_column(i, &mut p.s.model, false);
                            ctx.ui
                                .input
                                .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
                            *ctx.dirty = true;
                        }
                    });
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

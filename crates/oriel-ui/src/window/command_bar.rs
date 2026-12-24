//! Window-level command bar. Pointer capture and popup tracking run outside APP.
mod paint;
#[cfg(not(feature = "release"))]
mod test_hook;
#[cfg(not(feature = "release"))]
pub(super) use test_hook::{run_pending_test, test_bar_step};

use super::*;
use crate::{
    command_bar::{
        contains, toolbar_state, BarHit, BarLayout, OverflowPanel, PanelKey, ToolbarInput,
        ToolbarState,
    },
    pane::{menu::BinAction, menus::Popup},
    views::ViewMode,
    workspace::tabs::TabKind,
};
use std::time::Instant;

const TIMER_BAR_TOOLTIP: usize = 29;
const TOOLTIP_MS: u32 = 600;
/// UIA index of the panel that holds the folded buttons.
const PANEL_ELEMENT: u32 = 1000;

#[cfg(all(test, not(feature = "release")))]
thread_local! {
    pub(super) static BAR_LAYOUTS: Cell<usize> = const { Cell::new(0) };
    pub(super) static BAR_SYNCS: Cell<usize> = const { Cell::new(0) };
    pub(super) static BAR_UPDATES: Cell<usize> = const { Cell::new(0) };
}

pub(super) struct CommandBarState {
    expanded: Option<BarHit>,
    state: ToolbarState,
    /// The panel of folded buttons is open.
    overflow: bool,
    hover: Option<BarHit>,
    /// A15: hover overlay fade (150 ms ease-out in and out); press is instant.
    pub(super) fade: crate::anim::HoverFade<BarHit>,
    press: Option<BarHit>,
    tracking: bool,
    capturing: bool,
    clip_seq: Option<u32>,
    clip_has_files: bool,
    tooltip: Option<paint::Tooltip>,
    glyphs: Option<paint::Glyphs>,
    workspace_labels: Option<paint::WorkspaceLabels>,
    #[cfg(not(feature = "release"))]
    pub(super) pending_test: Option<String>,
}

impl Default for CommandBarState {
    fn default() -> Self {
        Self {
            expanded: None,
            state: toolbar_state(ToolbarInput {
                tab_kind: TabKind::Home,
                view_mode: ViewMode::Home,
                has_target: false,
                selected_count: 0,
                extract: false,
                internal_clip_has_paths: false,
                system_clip_has_files: false,
                sort: Default::default(),
                group_by: Default::default(),
                split: false,
                multi: None,
            }),
            overflow: false,
            hover: None,
            fade: Default::default(),
            press: None,
            tracking: false,
            capturing: false,
            clip_seq: None,
            clip_has_files: false,
            tooltip: None,
            glyphs: None,
            workspace_labels: None,
            #[cfg(not(feature = "release"))]
            pending_test: None,
        }
    }
}

impl App {
    pub(super) fn command_bar_elements(&self) -> Vec<uia::chrome::ElementInfo> {
        use crate::command_bar::ViewHighlight;
        use oriel_core::catalogue::Key;
        use uia::chrome::{ElementInfo, Surface};
        use windows::Win32::UI::Accessibility::{
            UIA_ButtonControlTypeId, UIA_ToolBarControlTypeId,
        };
        let l = self.bar_layout();
        if l.viewport[0] >= l.viewport[2] || l.viewport[1] >= l.viewport[3] {
            return Vec::new();
        }
        let strings = self.win.active().model.strings;
        let mut out = vec![ElementInfo::new(
            Surface::CommandBar,
            0,
            0,
            UIA_ToolBarControlTypeId,
            strings.t(Key::Uia_CommandBar),
            l.viewport,
        )];
        let bindings = hub::bindings();
        let panel = self.overflow_panel();
        for (i, hit) in BarHit::ALL.into_iter().enumerate() {
            let cell = panel.as_ref().and_then(|p| p.cell(hit));
            let Some(rect) = l.rect(hit).or(cell) else {
                continue;
            };
            let (name, shortcut) = paint::accessibility_label(strings, hit);
            let mut e = ElementInfo::new(
                Surface::CommandBar,
                i as u32 + 1,
                0,
                UIA_ButtonControlTypeId,
                name,
                rect,
            )
            .parent(
                Surface::CommandBar,
                if cell.is_some() { PANEL_ELEMENT } else { 0 },
                0,
            );
            e.accel = uia::chrome::accelerator(&bindings, shortcut);
            e.enabled = self.command_bar.state.enabled(hit);
            e.focusable = true;
            e.invoke = true;
            e.expanded = if hit == BarHit::Overflow {
                Some(panel.is_some())
            } else {
                is_dropdown(hit).then_some(self.command_bar.expanded == Some(hit))
            };
            e.toggle = match hit {
                BarHit::DirectMiller => {
                    Some(self.command_bar.state.active_view == Some(ViewHighlight::Miller))
                }
                BarHit::DirectDetails => {
                    Some(self.command_bar.state.active_view == Some(ViewHighlight::Details))
                }
                BarHit::DirectList => {
                    Some(self.command_bar.state.active_view == Some(ViewHighlight::List))
                }
                BarHit::DirectIcons => {
                    Some(self.command_bar.state.active_view == Some(ViewHighlight::Icons))
                }
                BarHit::Preview => Some(self.command_bar.state.preview_on),
                BarHit::Split => Some(self.command_bar.state.split),
                _ => None,
            };
            out.push(e);
        }
        if let Some(panel) = &panel {
            out.push(
                ElementInfo::new(
                    Surface::CommandBar,
                    PANEL_ELEMENT,
                    0,
                    UIA_ToolBarControlTypeId,
                    strings.t(Key::Text_MoreTools),
                    panel.rect,
                )
                .parent(Surface::CommandBar, 0, 0),
            );
        }
        // The palette is a keyboard command with no painted launch button.
        // Give UIA clients the same command through Invoke; a zero rectangle
        // keeps it offscreen and out of the painted/roving toolbar controls.
        let mut palette = ElementInfo::new(
            Surface::CommandBar,
            u32::MAX,
            0,
            UIA_ButtonControlTypeId,
            strings.t(Key::Text_OpenCommandPalette),
            [0.; 4],
        )
        .parent(Surface::CommandBar, 0, 0);
        palette.accel = uia::chrome::accelerator(&bindings, "span.commandPalette.open");
        palette.invoke = true;
        out.push(palette);
        out
    }
    pub(super) fn relocalize_command_bar(&mut self) {
        uia::chrome::invalidate_surface(uia::chrome::Surface::CommandBar);
        self.nav_popup.invalidate_text();
        self.command_bar.glyphs = None;
        self.command_bar.tooltip = None;
        self.command_bar.workspace_labels = None;
    }
    fn bar_scale(&self) -> f32 {
        self.ui.dpi().max(96) as f32 / 96.0
    }
    fn bar_row(&self) -> [f32; 4] {
        self.ui
            .rects
            .get(self.ui.command_bar)
            .map_or([0.; 4], |r| self.ui.dip_rect(r))
    }
    pub(super) fn bar_layout(&self) -> BarLayout {
        let state = &self.command_bar.state;
        BarLayout::for_row(
            self.bar_row(),
            state.mode,
            state.split,
            state.multi,
            self.search.expanded(&self.win.active().search.text),
        )
    }
    pub(super) fn relayout_command_bar(&mut self) {
        #[cfg(all(test, not(feature = "release")))]
        BAR_LAYOUTS.set(BAR_LAYOUTS.get() + 1);
        self.cancel_bar_press();
    }
    pub(super) fn cancel_bar_press(&mut self) {
        self.close_overflow();
        let was_pressed = self.command_bar.press.take().is_some();
        self.clear_bar_hover();
        changed(self, was_pressed);
    }
    pub(super) fn clear_bar_hover(&mut self) {
        self.command_bar.tracking = false;
        self.set_bar_hover(None);
    }
    /// Dev (M9.13 perf): hover command-bar button `index` of `BarHit::ALL`.
    #[cfg(not(feature = "release"))]
    pub(super) fn test_bar_hover(&mut self, index: Option<usize>) {
        self.set_bar_hover(index.and_then(|i| BarHit::ALL.get(i).copied()));
    }
    fn set_bar_hover(&mut self, hit: Option<BarHit>) {
        if self.command_bar.hover == hit {
            return;
        }
        self.command_bar.hover = hit;
        self.command_bar
            .fade
            .set(hit, crate::anim::now_ms(), crate::anim::enabled());
        self.command_bar.tooltip = None;
        platform::kill_timer(self.hwnd, TIMER_BAR_TOOLTIP);
        if self.first_frame && hit.is_some() && !self.command_bar.capturing {
            platform::set_timer(self.hwnd, TIMER_BAR_TOOLTIP, TOOLTIP_MS);
        }
        changed(self, true);
    }
    /// The open panel of folded buttons. Dialogs and menus hide it.
    pub(super) fn overflow_panel(&self) -> Option<OverflowPanel> {
        if !self.command_bar.overflow || self.strip_blocked() || popup::is_open() {
            return None;
        }
        let scale = self.bar_scale();
        OverflowPanel::new(
            &self.bar_layout(),
            [self.geometry.width, self.geometry.height].map(|v| v as f32 / scale),
        )
    }
    /// The button with keyboard focus, if it is in the panel.
    fn overflow_focus(&self) -> Option<BarHit> {
        let (surface, index, _) = uia::chrome::focused()?;
        if surface != uia::chrome::Surface::CommandBar {
            return None;
        }
        let hit = *BarHit::ALL.get(index.checked_sub(1)? as usize)?;
        self.overflow_panel()?.cell(hit).map(|_| hit)
    }
    /// Keyboard focus goes back to the arrow when it was inside the panel.
    pub(super) fn close_overflow(&mut self) {
        if !self.command_bar.overflow {
            return;
        }
        let focused = self.overflow_focus().is_some();
        self.command_bar.overflow = false;
        self.command_bar.press = None;
        self.set_bar_hover(None);
        uia::chrome::invalidate_surface(uia::chrome::Surface::CommandBar);
        if focused {
            self.focus_bar_button(BarHit::Overflow);
        }
        changed(self, true);
    }
    fn open_overflow(&mut self, keyboard: bool) {
        self.set_bar_hover(None);
        self.command_bar.overflow = true;
        uia::chrome::invalidate_surface(uia::chrome::Surface::CommandBar);
        if keyboard {
            let state = self.command_bar.state;
            let first = self
                .overflow_panel()
                .and_then(|p| p.step(None, PanelKey::Home, |h| state.enabled(h)));
            if let Some(hit) = first {
                self.focus_bar_button(hit);
            }
        }
        changed(self, true);
    }
    fn focus_bar_button(&mut self, hit: BarHit) {
        uia::chrome::focus_index(self, uia::chrome::Surface::CommandBar, hit as u32 + 1);
    }
    pub(super) fn sync_toolbar_state(&mut self) {
        #[cfg(all(test, not(feature = "release")))]
        BAR_SYNCS.set(BAR_SYNCS.get() + 1);
        if self.closing || self.tool.is_some() {
            return;
        }
        if self.first_frame {
            let seq = oriel_shell::clipboard::sequence();
            if self.command_bar.clip_seq != Some(seq) {
                self.command_bar.clip_seq = Some(seq);
                self.command_bar.clip_has_files = oriel_shell::clipboard::has_files();
            }
        }
        use crate::workspace::{Layout, Workspace};
        let split = self.ui.has_headers();
        let multi = match &self.win.panes.active_tab().workspace {
            Workspace::Multi {
                panes,
                layout,
                arrangement,
                ..
            } => Some(crate::command_bar::MultiToolbar {
                arrangement: (*layout == Layout::Tiled).then_some(*arrangement),
                add_enabled: panes.len() < crate::workspace::multi::LIMIT,
            }),
            _ => None,
        };
        let mut state = toolbar_state(crate::command_bar::ToolbarInput {
            split,
            multi,
            ..self.win.active_pane().toolbar_input(
                self.command_bar.clip_seq,
                self.command_bar.clip_has_files,
                self.first_frame,
            )
        });
        if self.win.active_pane().category().is_some() {
            state.new_folder = false;
            state.new_dropdown = false;
            state.paste = false;
        }
        state.preview_enabled &= !self.win.active().log_page.open;
        state.preview_on = state.preview_enabled && self.win.active().preview.enabled;
        if state == self.command_bar.state {
            return;
        }
        let mode_changed = state.mode != self.command_bar.state.mode
            || state.split != self.command_bar.state.split
            || state.multi.map(|m| m.arrangement.is_some())
                != self
                    .command_bar
                    .state
                    .multi
                    .map(|m| m.arrangement.is_some());
        #[cfg(all(test, not(feature = "release")))]
        BAR_UPDATES.set(BAR_UPDATES.get() + 1);
        self.command_bar.state = state;
        uia::chrome::invalidate_surface(uia::chrome::Surface::CommandBar);
        if mode_changed {
            self.close_overflow();
            self.command_bar.press = None;
            self.clear_bar_hover();
        } else {
            if self
                .command_bar
                .hover
                .is_some_and(|hit| !state.enabled(hit))
            {
                self.clear_bar_hover();
            }
            if self
                .command_bar
                .press
                .is_some_and(|hit| !state.enabled(hit))
            {
                self.command_bar.press = None;
            }
        }
        changed(self, true);
    }
    fn bar_button_rect(&self, hit: BarHit) -> Option<[f32; 4]> {
        if self.strip_blocked() || popup::is_open() || !self.command_bar.state.enabled(hit) {
            return None;
        }
        self.bar_layout().anchor(hit)
    }
    fn bar_popup(&mut self, hit: BarHit, keyboard: bool) -> Option<Popup> {
        let rect = self.bar_button_rect(hit)?;
        let scale = self.bar_scale();
        let point = [
            (rect[0] * scale).round() as i32,
            (rect[3] * scale).round() as i32,
        ];
        let state = self.command_bar.state;
        self.with_pane(|p, ctx| p.toolbar_popup(ctx, hit, state, point, keyboard))
    }
    fn focus_bar_target(&mut self, keyboard: bool) {
        self.blur_preview();
        if self.ui.input.focused != Some(self.ui.content) {
            let dirty = self
                .ui
                .input
                .focus(&self.ui.tree, Some(self.ui.content), keyboard);
            changed(self, dirty);
        }
    }
}

fn name(hit: BarHit) -> &'static str {
    match hit {
        BarHit::DirectMiller => "miller",
        BarHit::DirectDetails => "details",
        BarHit::DirectList => "list",
        BarHit::DirectIcons => "icons",
        BarHit::ViewDropdown => "view",
        BarHit::Extract => "extract",
        BarHit::NewFolder => "newfolder",
        BarHit::NewDropdown => "new",
        BarHit::Cut => "cut",
        BarHit::Copy => "copy",
        BarHit::Paste => "paste",
        BarHit::Rename => "rename",
        BarHit::Delete => "delete",
        BarHit::SortDropdown => "sort",
        BarHit::Split => "split",
        BarHit::Preview => "preview",
        BarHit::AddPane => "addpane",
        BarHit::Arrangement => "arrangement",
        BarHit::BinRestore => "restore",
        BarHit::BinDeletePermanent => "deleteperm",
        BarHit::BinEmpty => "empty",
        BarHit::BinRefresh => "refresh",
        BarHit::Overflow => "overflow",
    }
}

fn is_dropdown(hit: BarHit) -> bool {
    matches!(
        hit,
        BarHit::ViewDropdown | BarHit::NewDropdown | BarHit::SortDropdown | BarHit::Arrangement
    )
}

fn apply(p: &mut Pane<'_>, ctx: &mut PaneContext<'_>, hit: BarHit) {
    match hit {
        BarHit::DirectMiller => p.switch_view(ctx, ViewMode::MillerColumns, "toolbar"),
        BarHit::DirectDetails => p.switch_view(ctx, ViewMode::Details, "toolbar"),
        BarHit::DirectList => p.switch_view(ctx, ViewMode::List, "toolbar"),
        BarHit::DirectIcons => p.switch_view(ctx, p.s.prefs.icon_size, "toolbar"),
        BarHit::Extract => p.archive_command(ctx, &crate::command::Command::ExtractHere),
        BarHit::NewFolder => p.new_folder(ctx),
        BarHit::Cut => p.clip_copy(ctx, true),
        BarHit::Copy => p.clip_copy(ctx, false),
        BarHit::Paste => p.clip_paste(ctx),
        BarHit::Rename => p.rename_command(ctx),
        BarHit::Delete => p.delete_selection(ctx, false),
        BarHit::BinRestore => p.bin_action(ctx, BinAction::Restore),
        BarHit::BinDeletePermanent => p.bin_action(ctx, BinAction::Delete),
        BarHit::BinEmpty => p.bin_action(ctx, BinAction::Empty),
        BarHit::BinRefresh => p.bin_action(ctx, BinAction::Refresh),
        // Window-level (App::toggle_split), handled in `activate`.
        BarHit::Split | BarHit::Preview | BarHit::AddPane | BarHit::Overflow => {}
        BarHit::ViewDropdown | BarHit::NewDropdown | BarHit::SortDropdown | BarHit::Arrangement => {
        }
    }
}

pub(super) fn activate(hwnd: HWND, hit: BarHit, keyboard: bool) {
    let started = Instant::now();
    if with_app(|a| {
        let open = a.command_bar.overflow;
        a.close_overflow();
        // A second press on the arrow only closes the panel.
        !(open && hit == BarHit::Overflow) && a.bar_button_rect(hit).is_some()
    }) != Some(true)
    {
        return;
    }
    rename::finish(false, false);
    let Some(filter) = with_app(|a| {
        a.focus_bar_target(keyboard);
        a.filter_edit.as_ref().map(|e| e.hwnd)
    }) else {
        return;
    };
    sync_focus(false);
    if let Some(filter) = filter {
        // SAFETY: query current thread's focus, then move it outside APP only
        // when our own filter EDIT owns it.
        if unsafe { GetFocus() } == filter {
            edit::focus(hwnd, false);
        }
    }
    let popup = with_app(|a| {
        a.bar_button_rect(hit)?;
        record(&a.diag, "toolbar_click", &[("button", name(hit))]);
        if is_dropdown(hit) {
            a.clear_bar_hover();
            a.bar_popup(hit, keyboard)
        } else if hit == BarHit::Split {
            a.toggle_split();
            None
        } else if hit == BarHit::Preview {
            a.toggle_preview(a.win.panes.active_id());
            None
        } else if hit == BarHit::AddPane {
            a.add_multi_pane();
            None
        } else if hit == BarHit::Overflow {
            a.open_overflow(keyboard);
            None
        } else {
            a.with_pane(|p, ctx| apply(p, ctx, hit));
            None
        }
    })
    .flatten();
    if let Some(popup) = popup {
        with_app(|a| {
            a.command_bar.expanded = Some(hit);
            uia::chrome::invalidate_surface(uia::chrome::Surface::CommandBar);
        });
        client::show_menu(hwnd, popup, started);
        with_app(|a| {
            a.command_bar.expanded = None;
            uia::chrome::invalidate_surface(uia::chrome::Surface::CommandBar);
        });
    }
}

#[derive(Default)]
struct PointerEffects {
    track: bool,
    capture: bool,
    release: bool,
    click: Option<BarHit>,
}

impl App {
    fn bar_point(&self, point: POINT) -> [f32; 2] {
        [point.x, point.y].map(|v| v as f32 / self.bar_scale())
    }
    /// The mouse while the panel is open. `None`: the panel is hidden right now.
    fn overflow_pointer(&mut self, msg: u32, point: POINT) -> Option<PointerEffects> {
        let panel = self.overflow_panel()?;
        let [x, y] = self.bar_point(point);
        let inside = contains(panel.rect, x, y);
        let hit = panel
            .hit(x, y)
            .filter(|&h| self.command_bar.state.enabled(h));
        let mut effects = PointerEffects::default();
        match msg {
            WM_MOUSEMOVE => {
                self.set_bar_hover(hit);
                if !self.command_bar.tracking {
                    self.command_bar.tracking = true;
                    self.strip_hover(None);
                    self.on_pane(self.win.panes.active_id(), |p, ctx| p.mouse_leave(ctx));
                    effects.track = true;
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if !inside => self.close_overflow(),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if let Some(hit) = hit {
                    self.command_bar.capturing = true;
                    self.command_bar.press = Some(hit);
                    self.set_bar_hover(None);
                    self.set_bar_hover(Some(hit));
                    effects.capture = true;
                    changed(self, true);
                }
            }
            WM_LBUTTONUP if self.command_bar.capturing => {
                let press = self.command_bar.press.take();
                self.command_bar.capturing = false;
                effects.release = true;
                effects.click = press.filter(|&p| Some(p) == hit);
                changed(self, true);
            }
            WM_RBUTTONUP | WM_MBUTTONUP if !inside => self.close_overflow(),
            _ => {}
        }
        Some(effects)
    }
    fn bar_pointer(&mut self, msg: u32, point: POINT, captured: bool) -> Option<PointerEffects> {
        let owns = self.command_bar.capturing;
        let mut effects = PointerEffects::default();
        if msg == WM_CAPTURECHANGED {
            if !owns {
                return None;
            }
            self.command_bar.capturing = false;
            self.command_bar.press = None;
            self.clear_bar_hover();
            changed(self, true);
            return Some(effects);
        }
        if msg == WM_MOUSELEAVE {
            let tracked = self.command_bar.tracking;
            self.clear_bar_hover();
            return (tracked || owns).then_some(effects);
        }
        let blocked = self.strip_blocked() || popup::is_open();
        let [x, y] = [point.x, point.y].map(|v| v as f32 / self.bar_scale());
        // Parent mouse-down releases native focus before dispatch. The search
        // field still covers its last painted area until the next frame.
        let in_row = contains(self.bar_row(), x, y) && !contains(self.search.rect, x, y);
        let bar = in_row.then(|| self.bar_layout());
        let inside = bar.as_ref().is_some_and(|b| contains(b.viewport, x, y));
        if !owns && (captured || !inside || blocked) {
            self.clear_bar_hover();
            return None;
        }
        let hit = if !blocked {
            bar.and_then(|b| b.hit(x, y))
                .filter(|&h| self.command_bar.state.enabled(h))
        } else {
            None
        };
        match msg {
            WM_MOUSEMOVE => {
                self.set_bar_hover(hit);
                if inside && !self.command_bar.tracking {
                    self.command_bar.tracking = true;
                    self.strip_hover(None);
                    self.on_pane(self.win.panes.active_id(), |p, ctx| p.mouse_leave(ctx));
                    effects.track = true;
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if !owns => {
                if let Some(hit) = hit {
                    self.command_bar.capturing = true;
                    self.command_bar.press = Some(hit);
                    self.set_bar_hover(None);
                    self.set_bar_hover(Some(hit));
                    effects.capture = true;
                    changed(self, true);
                }
            }
            WM_LBUTTONUP if owns => {
                let press = self.command_bar.press.take();
                self.command_bar.capturing = false;
                self.set_bar_hover(None);
                self.set_bar_hover(hit);
                effects.release = true;
                effects.click = press.filter(|&p| Some(p) == hit);
                changed(self, true);
            }
            _ => {}
        }
        Some(effects)
    }
}

fn run_effects(hwnd: HWND, effects: PointerEffects, point: POINT) {
    // SAFETY: the target is this live UI window, with APP released
    // before calls that can synchronously deliver capture changes.
    unsafe {
        if effects.track
            && TrackMouseEvent(&mut TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            })
            .is_err()
        {
            with_app(|a| a.command_bar.tracking = false);
        }
        if effects.capture {
            SetCapture(hwnd);
            if GetCapture() != hwnd {
                with_app(|a| a.bar_pointer(WM_CAPTURECHANGED, point, false));
            }
        }
        if effects.release && GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
    }
    if let Some(hit) = effects.click {
        activate(hwnd, hit, false);
    }
}

/// Runs before the content handlers: the open panel lies over the panes and takes
/// every click until it closes.
pub(super) fn overflow_message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if !with_app(|a| a.command_bar.overflow).unwrap_or(false) {
        return None;
    }
    if matches!(
        msg,
        WM_KILLFOCUS
            | WM_SIZE
            | WM_DPICHANGED
            | WM_ENTERSIZEMOVE
            | WM_NCLBUTTONDOWN
            | WM_NCRBUTTONDOWN
            | WM_XBUTTONDOWN
    ) || (msg == WM_ACTIVATE && wp.0 & 0xffff == WA_INACTIVE as usize)
    {
        with_app(App::close_overflow);
        return None;
    }
    let mut point = screen_point(lp);
    match msg {
        WM_SETCURSOR if lp.0 as u16 == HTCLIENT as u16 => {
            // SAFETY: query only, with a live UI window and initialized stack point.
            unsafe {
                GetCursorPos(&mut point).ok()?;
                ScreenToClient(hwnd, &mut point).as_bool().then_some(())?;
            }
            let hand = with_app(|a| {
                let [x, y] = a.bar_point(point);
                let panel = a.overflow_panel()?;
                contains(panel.rect, x, y).then(|| {
                    panel
                        .hit(x, y)
                        .is_some_and(|h| a.command_bar.state.enabled(h))
                })
            })
            .flatten()?;
            // SAFETY: borrow-free use of a shared system cursor.
            unsafe {
                SetCursor(LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW }).ok()?);
            }
            return Some(LRESULT(1));
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {}
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN
        | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP => {
            let effects = with_app(|a| a.overflow_pointer(msg, point)).flatten()?;
            run_effects(hwnd, effects, point);
        }
        _ => return None,
    }
    Some(LRESULT(0))
}

/// Keys while the panel is open. Other keys close it and keep their own meaning.
pub(super) fn overflow_key(hwnd: HWND, chord: crate::command::KeyChord) -> bool {
    enum Then {
        Pass,
        Handled,
        Run(BarHit),
    }
    let then = with_app(|a| {
        // Modifier keys alone: a shortcut may follow.
        if !a.command_bar.overflow || matches!(chord.vk, 16..=18 | 91..=93) {
            return Then::Pass;
        }
        let Some(panel) = a.overflow_panel() else {
            return Then::Pass;
        };
        let focus = a.overflow_focus();
        let key = match chord.vk {
            _ if chord.ctrl || chord.alt => None,
            27 => {
                a.close_overflow();
                return Then::Handled;
            }
            13 | 32 => return focus.map_or(Then::Handled, Then::Run),
            9 if chord.shift => Some(PanelKey::Previous),
            9 => Some(PanelKey::Next),
            35 => Some(PanelKey::End),
            36 => Some(PanelKey::Home),
            37 => Some(PanelKey::Left),
            38 => Some(PanelKey::Up),
            39 => Some(PanelKey::Right),
            40 => Some(PanelKey::Down),
            _ => None,
        };
        let Some(key) = key else {
            a.close_overflow();
            return Then::Pass;
        };
        let state = a.command_bar.state;
        if let Some(hit) = panel.step(focus, key, |h| state.enabled(h)) {
            a.focus_bar_button(hit);
        }
        Then::Handled
    });
    match then {
        None | Some(Then::Pass) => false,
        Some(Then::Handled) => true,
        Some(Then::Run(hit)) => {
            activate(hwnd, hit, true);
            true
        }
    }
}

/// UIA Expand / Collapse of the arrow.
pub(super) fn expand_overflow(hwnd: HWND, open: bool) {
    if with_app(|a| a.command_bar.overflow != open) == Some(true) {
        activate(hwnd, BarHit::Overflow, true);
    }
}

pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_TIMER if wp.0 == TIMER_BAR_TOOLTIP => {
            with_app(App::bar_tooltip_tick);
        }
        WM_SETCURSOR if lp.0 as u16 == HTCLIENT as u16 => {
            let mut point = POINT::default();
            // SAFETY: query only, with a live UI window and initialized stack point.
            let captured = unsafe {
                GetCursorPos(&mut point).ok()?;
                ScreenToClient(hwnd, &mut point).as_bool().then_some(())?;
                GetCapture() == hwnd
            };
            let enabled = with_app(|a| {
                if (captured && !a.command_bar.capturing) || a.strip_blocked() || popup::is_open() {
                    return false;
                }
                let [x, y] = [point.x, point.y].map(|v| v as f32 / a.bar_scale());
                contains(a.bar_row(), x, y)
                    && !contains(a.search.rect, x, y)
                    && a.bar_layout()
                        .hit(x, y)
                        .is_some_and(|h| a.command_bar.state.enabled(h))
            })?;
            if !enabled {
                return None;
            }
            // SAFETY: borrow-free use of the shared system cursor.
            unsafe {
                SetCursor(LoadCursorW(None, IDC_HAND).ok()?);
            }
            return Some(LRESULT(1));
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP
        | WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_CAPTURECHANGED => {
            let mut point = screen_point(lp);
            // SAFETY: capture query and a conversion of an initialized stack point.
            let captured = unsafe {
                if matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
                    ScreenToClient(hwnd, &mut point).as_bool().then_some(())?;
                }
                GetCapture() == hwnd
            };
            let effects = with_app(|a| a.bar_pointer(msg, point, captured)).flatten()?;
            run_effects(hwnd, effects, point);
        }
        _ => return None,
    }
    Some(LRESULT(0))
}

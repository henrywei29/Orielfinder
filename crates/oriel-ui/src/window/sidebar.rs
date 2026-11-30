//! Window-owned sidebar. Pointer capture and hosted EDIT updates run outside APP.
use super::*;
use crate::{
    pane::{menus::Popup, special::Location},
    sidebar::{
        clamp_width, keep_scroll, Debounce, DriveMask, ShellColumns, Show, SideHit, SidebarLayout,
        DEBOUNCE_MS,
    },
};
use oriel_shell::{
    home::{DriveInfo, HomeService},
    recycle::BinTotals,
};
use std::time::Instant;

mod paint;
mod services;
#[cfg(not(feature = "release"))]
mod test_hook;

pub(super) const WM_SIDEBAR: u32 = WM_APP + 49;
// Workers post with WPARAM 0. This payload queues native child repositioning.
const SYNC_HOSTS: usize = 1;
const TIMER_TOOLTIP: usize = 28;
const TOOLTIP_MS: u32 = 600;

struct Press {
    hit: Option<SideHit>,
    middle: bool,
}

struct SplitterDrag {
    start_width: f32,
    start_x: f32,
}

pub(super) struct SidebarState {
    width: f32,
    pub(super) visible: bool,
    expanded: bool,
    show: Show,
    scroll: f32,
    drives: Vec<DriveInfo>,
    mask: DriveMask,
    debounce: Debounce,
    totals: Option<BinTotals>,
    home: Option<HomeService>,
    wake: Option<Arc<services::Wake>>,
    drives_requested: Option<Instant>,
    bin_running: bool,
    bin_again: bool,
    tracking: bool,
    hover: Option<SideHit>,
    press: Option<Press>,
    splitter: Option<SplitterDrag>,
    drop_hot: bool,
    tooltip: Option<paint::Tooltip>,
    text: Option<paint::Text>,
}

impl SidebarState {
    pub(super) fn new(settings: &Settings) -> Self {
        let flag = |key| settings.bool_value(key).unwrap_or(true);
        Self {
            width: clamp_width(
                settings
                    .number_value("CustomSidebarWidth")
                    .unwrap_or(f64::NAN),
            ),
            visible: true,
            expanded: flag("SidebarLocalExpanded"),
            show: Show {
                home: flag("SidebarShowHome"),
                drives: flag("SidebarShowLocalDrives"),
                bin: flag("SidebarShowRecycleBin"),
            },
            scroll: 0.0,
            drives: Vec::new(),
            mask: DriveMask::new(0),
            debounce: Debounce::default(),
            totals: None,
            home: None,
            wake: None,
            drives_requested: None,
            bin_running: false,
            bin_again: false,
            tracking: false,
            hover: None,
            press: None,
            splitter: None,
            drop_hot: false,
            tooltip: None,
            text: None,
        }
    }

    pub(super) fn width(&self) -> Option<f32> {
        self.visible.then_some(self.width)
    }

    pub(super) fn close(&mut self, slot: &AtomicIsize) {
        if let Some(wake) = &self.wake {
            wake.close(slot);
        } else {
            slot.store(0, Ordering::Release);
        }
        if let Some(home) = self.home.take() {
            home.shutdown(Duration::ZERO);
        }
    }

    fn items(&self) -> Option<u64> {
        self.totals.as_ref().map(|totals| totals.items)
    }

    fn layout(&self, height: f32) -> SidebarLayout {
        SidebarLayout::compute(
            self.width,
            height,
            self.scroll,
            self.expanded,
            self.show,
            self.drives.len(),
        )
    }

    fn owns_pointer(&self) -> bool {
        self.press.is_some() || self.splitter.is_some()
    }
}

impl App {
    pub(super) fn sidebar_columns(&self) -> ShellColumns {
        ShellColumns::compute(
            self.geometry.width,
            self.geometry.height,
            self.g.dpi() as u32,
            self.sidebar.width(),
        )
    }

    fn sidebar_layout(&self) -> SidebarLayout {
        self.sidebar
            .layout(self.geometry.height as f32 / self.sidebar_scale())
    }

    fn sidebar_scale(&self) -> f32 {
        self.g.dpi().max(96.0) / 96.0
    }

    pub(super) fn workspace_anchor(&self) -> Option<[i32; 2]> {
        let [left, _, _, bottom] = self.sidebar_layout().visible_rect(SideHit::Workspace)?;
        Some([left, bottom].map(|dip| (dip * self.sidebar_scale()).round() as i32))
    }

    pub(super) fn client_dimensions(&self) -> (i32, i32) {
        (self.geometry.width, self.geometry.height)
    }

    pub(super) fn relayout_shell(&mut self, size: (i32, i32)) {
        let width = self.sidebar.width();
        self.ui.set_sidebar(width);
        self.geometry = update_shell_geometry(size, self.g.dpi() as u32, width);
        relayout(self);
        self.relayout_command_bar();
        self.sidebar.scroll = keep_scroll(self.sidebar.scroll, &self.sidebar_layout());
        if self.sidebar.tooltip.take().is_some() {
            self.clear_sidebar_hover();
        }
    }

    #[cfg(not(feature = "release"))]
    fn defer_sidebar_hosts(&self) {
        let _ = platform::post_with(self.hwnd, WM_SIDEBAR, SYNC_HOSTS);
    }

    pub(super) fn sidebar_drop_hit(&self, px: [f32; 2]) -> Option<bool> {
        let cols = self.sidebar_columns();
        cols.sidebar.contains(px[0] as i32, px[1] as i32).then(|| {
            let scale = self.sidebar_scale();
            self.sidebar_layout().hit(px[0] / scale, px[1] / scale) == Some(SideHit::Bin)
        })
    }

    pub(super) fn sidebar_drop_hot(&mut self, hot: bool) {
        if self.sidebar.drop_hot != hot {
            self.sidebar.drop_hot = hot;
            changed(self, true);
        }
    }

    fn clear_sidebar_hover(&mut self) {
        self.set_sidebar_hover(None);
    }

    fn set_sidebar_hover(&mut self, hit: Option<SideHit>) {
        if self.sidebar.hover != hit {
            self.sidebar.hover = hit;
            self.sidebar.tooltip = None;
            platform::kill_timer(self.hwnd, TIMER_TOOLTIP);
            if matches!(
                hit,
                Some(SideHit::Drive(_) | SideHit::Workspace | SideHit::Help)
            ) && !self.sidebar.owns_pointer()
            {
                platform::set_timer(self.hwnd, TIMER_TOOLTIP, TOOLTIP_MS);
            }
            changed(self, true);
        }
    }

    fn save_sidebar_settings(&mut self) {
        if self.settings.can_save() {
            if let Err(e) = self
                .store
                .save_merged(&mut self.settings, super::session::WINDOW_PREFS_SKIP)
            {
                error(&self.diag, &format!("sidebar settings: {e}"));
            }
        }
    }

    fn start_sidebar_resize(&mut self, x: f32) {
        self.clear_sidebar_hover();
        self.sidebar.splitter = Some(SplitterDrag {
            start_width: self.sidebar.width,
            start_x: x,
        });
    }

    fn move_sidebar_resize(&mut self, x: f32) -> bool {
        let Some(drag) = &self.sidebar.splitter else {
            return false;
        };
        let width = clamp_width(f64::from(drag.start_width + (x - drag.start_x)));
        if width == self.sidebar.width {
            return false;
        }
        self.sidebar.width = width;
        self.sidebar.text = None;
        self.relayout_shell(self.client_dimensions());
        changed(self, true);
        true
    }

    fn finish_sidebar_resize(&mut self) {
        if self.sidebar.splitter.take().is_some() {
            let width = self.sidebar.width;
            self.settings
                .set_number("CustomSidebarWidth", f64::from(width));
            self.save_sidebar_settings();
            record(
                &self.diag,
                "sidebar_width",
                &[("width", &width.to_string())],
            );
        }
    }

    fn scroll_sidebar(&mut self, delta: f32) {
        let scroll = keep_scroll(self.sidebar.scroll + delta, &self.sidebar_layout());
        self.clear_sidebar_hover();
        if scroll != self.sidebar.scroll {
            self.sidebar.scroll = scroll;
            changed(self, true);
        }
    }

    pub(super) fn refresh_sidebar_shortcut(&mut self) {
        let flag = |key| self.settings.bool_value(key).unwrap_or(true);
        self.sidebar.show = Show {
            home: flag("SidebarShowHome"),
            drives: flag("SidebarShowLocalDrives"),
            bin: flag("SidebarShowRecycleBin"),
        };
        self.sidebar.text = None;
        self.sidebar.scroll = keep_scroll(self.sidebar.scroll, &self.sidebar_layout());
        changed(self, true);
    }

    fn sidebar_click(&mut self, hit: SideHit, middle: bool) -> bool {
        if !self.sidebar.visible || self.strip_blocked() {
            return false;
        }
        let target = match hit {
            SideHit::Home | SideHit::Bin => {
                let home = hit == SideHit::Home;
                let location = if home {
                    Location::Home
                } else {
                    Location::RecycleBin
                };
                self.with_pane(|p, ctx| p.enter_special(ctx, location));
                if home { "home" } else { "bin" }.into()
            }
            SideHit::Drive(i) => {
                let Some(drive) = self.sidebar.drives.get(i) else {
                    return false;
                };
                let path = drive.root.clone();
                let letter = drive.letter;
                if middle {
                    self.with_pane(|p, _| p.open_path_tab(path));
                    format!("mid:{letter}")
                } else {
                    self.with_pane(|p, ctx| p.open_sidebar_drive(ctx, path));
                    format!("drive:{letter}")
                }
            }
            SideHit::GroupToggle => {
                self.sidebar.expanded = !self.sidebar.expanded;
                self.sidebar.scroll = keep_scroll(self.sidebar.scroll, &self.sidebar_layout());
                self.settings
                    .set_bool("SidebarLocalExpanded", self.sidebar.expanded);
                self.save_sidebar_settings();
                self.clear_sidebar_hover();
                changed(self, true);
                "toggle".into()
            }
            SideHit::Help => {
                self.open_help();
                "help".into()
            }
            SideHit::Log => {
                tool::request_action_log(self.hwnd);
                "log".into()
            }
            SideHit::Workspace => {
                super::workspaces::request(self.hwnd, super::workspaces::Entry::Sidebar);
                "workspace".into()
            }
        };
        record(&self.diag, "sidebar_click", &[("target", &target)]);
        !middle && matches!(hit, SideHit::Home | SideHit::Bin | SideHit::Drive(_))
    }

    fn sidebar_popup(&mut self, hit: Option<SideHit>, at: [i32; 2]) -> Option<Popup> {
        let Some(SideHit::Drive(i)) = hit else {
            return None;
        };
        let drive = self.sidebar.drives.get(i)?.clone();
        Some(self.with_pane(|p, ctx| p.drive_popup(ctx, &drive, at)))
    }
}

/// Mirror shifted geometry to native children after releasing APP.
pub(super) fn sync_shell_hosts() {
    update_edit_layout();
    batch::sync();
    // Pane::layout schedules filter and rename mirrors when their boxes move.
}

#[derive(Default)]
struct PointerEffects {
    track: bool,
    capture: bool,
    release: bool,
    resize: bool,
    click: Option<(SideHit, bool)>,
    popup: Option<(SideHit, [i32; 2])>,
}

impl App {
    fn sidebar_pointer(
        &mut self,
        msg: u32,
        wp: WPARAM,
        point: POINT,
        captured: bool,
    ) -> Option<PointerEffects> {
        let owns = self.sidebar.owns_pointer();
        let mut effects = PointerEffects::default();
        if msg == WM_CAPTURECHANGED {
            if !owns {
                return None;
            }
            self.finish_sidebar_resize();
            self.sidebar.press = None;
            self.sidebar.tracking = false;
            self.clear_sidebar_hover();
            return Some(effects);
        }
        if msg == WM_MOUSELEAVE {
            let tracked = std::mem::take(&mut self.sidebar.tracking);
            self.clear_sidebar_hover();
            return (tracked || owns).then_some(effects);
        }
        // Other pointer controllers must receive their own capture traffic.
        let blocked = self.strip_blocked();
        if (captured || blocked) && !owns {
            self.clear_sidebar_hover();
            return None;
        }
        let cols = self.sidebar_columns();
        let inside = cols.sidebar.contains(point.x, point.y);
        let splitter = cols.splitter.contains(point.x, point.y);
        if !inside && !splitter && !owns {
            self.sidebar.tracking = false;
            self.clear_sidebar_hover();
            return None;
        }
        let [x, y] = [point.x as f32, point.y as f32].map(|px| px / self.sidebar_scale());
        let layout = self.sidebar_layout();
        let hit = if inside && !blocked {
            layout.hit(x, y)
        } else {
            None
        };
        match msg {
            WM_MOUSEMOVE => {
                if self.sidebar.splitter.is_some() && !blocked && self.sidebar.visible {
                    effects.resize = self.move_sidebar_resize(x);
                } else {
                    self.set_sidebar_hover(hit);
                }
                if (inside || splitter) && !self.sidebar.tracking {
                    self.sidebar.tracking = true;
                    self.clear_bar_hover();
                    self.strip_hover(None);
                    self.on_pane(self.win.panes.active_id(), |p, ctx| p.mouse_leave(ctx));
                    effects.track = true;
                }
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                self.clear_sidebar_hover();
                if !blocked && inside && crate::workspace::tabs::contains(layout.viewport, x, y) {
                    let delta = ((wp.0 >> 16) as u16 as i16) as f32 / 120.0 * 60.0;
                    self.scroll_sidebar(if msg == WM_MOUSEHWHEEL { delta } else { -delta });
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN if !owns && !blocked => {
                let middle = msg == WM_MBUTTONDOWN;
                self.clear_sidebar_hover();
                if splitter && !middle {
                    self.start_sidebar_resize(x);
                    effects.capture = true;
                } else if let Some(hit) = hit.filter(|h| !middle || matches!(h, SideHit::Drive(_)))
                {
                    self.sidebar.press = Some(Press {
                        hit: Some(hit),
                        middle,
                    });
                    self.set_sidebar_hover(Some(hit));
                    effects.capture = true;
                }
            }
            WM_LBUTTONUP if self.sidebar.splitter.is_some() => {
                self.finish_sidebar_resize();
                effects.release = true;
            }
            WM_LBUTTONUP | WM_MBUTTONUP => {
                let middle = msg == WM_MBUTTONUP;
                if self
                    .sidebar
                    .press
                    .as_ref()
                    .is_some_and(|p| p.middle == middle)
                {
                    let press = self.sidebar.press.take().and_then(|p| p.hit);
                    self.clear_sidebar_hover();
                    self.set_sidebar_hover(hit);
                    effects.click = press.filter(|h| Some(*h) == hit).map(|h| (h, middle));
                    effects.release = true;
                    changed(self, true);
                }
            }
            WM_RBUTTONUP if !owns => {
                self.clear_sidebar_hover();
                effects.popup = hit.map(|hit| (hit, [point.x, point.y]));
            }
            _ => {}
        }
        Some(effects)
    }

    fn sidebar_cursor(&self, point: POINT, captured: bool) -> Option<PCWSTR> {
        if self.strip_blocked() || (captured && !self.sidebar.owns_pointer()) {
            return None;
        }
        let cols = self.sidebar_columns();
        if self.sidebar.splitter.is_some() || cols.splitter.contains(point.x, point.y) {
            return Some(IDC_SIZEWE);
        }
        let scale = self.sidebar_scale();
        (cols.sidebar.contains(point.x, point.y)
            && self
                .sidebar_layout()
                .hit(point.x as f32 / scale, point.y as f32 / scale)
                .is_some())
        .then_some(IDC_HAND)
    }
}

pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_SIDEBAR if wp.0 == SYNC_HOSTS => sync_shell_hosts(),
        WM_SIDEBAR => {
            with_app(App::poll_sidebar_services);
        }
        WM_DEVICECHANGE => {
            with_app(App::signal_sidebar_device);
            return None;
        }
        WM_TIMER if wp.0 == services::TIMER_DEVICE => {
            with_app(App::sidebar_device_timer);
        }
        WM_TIMER if wp.0 == services::TIMER_DRIVE_POLL => {
            with_app(App::sidebar_drive_poll);
        }
        WM_TIMER if wp.0 == TIMER_TOOLTIP => {
            with_app(App::sidebar_tooltip_timer);
        }
        WM_SETCURSOR if lp.0 as u16 == HTCLIENT as u16 => {
            let mut point = POINT::default();
            // SAFETY: live HWND and stack point; queries do not alter capture or input.
            let captured = unsafe {
                GetCursorPos(&mut point).ok()?;
                ScreenToClient(hwnd, &mut point).as_bool().then_some(())?;
                GetCapture() == hwnd
            };
            let cursor = with_app(|a| a.sidebar_cursor(point, captured)).flatten()?;
            // SAFETY: shared system cursor resource, no ownership transferred.
            unsafe {
                SetCursor(LoadCursorW(None, cursor).ok()?);
            }
            return Some(LRESULT(1));
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP
        | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_RBUTTONUP | WM_MOUSEWHEEL | WM_MOUSEHWHEEL
        | WM_CAPTURECHANGED => {
            let mut point = screen_point(lp);
            // SAFETY: stack point and live HWND; capture query does not dispatch.
            let captured = unsafe {
                if matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
                    ScreenToClient(hwnd, &mut point).as_bool().then_some(())?;
                }
                GetCapture() == hwnd
            };
            let effects = with_app(|a| a.sidebar_pointer(msg, wp, point, captured)).flatten()?;
            // SAFETY: capture/tracking may dispatch, with no APP borrow held.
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
                    with_app(|a| a.sidebar.tracking = false);
                }
                if effects.capture {
                    SetCapture(hwnd);
                }
                if effects.release && GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
            if effects.resize {
                sync_shell_hosts();
            }
            if let Some((hit, middle)) = effects.click {
                rename::finish(false, false);
                if with_app(|a| a.sidebar_click(hit, middle)).unwrap_or(false) {
                    sync_focus(false);
                }
                if hit == SideHit::Help {
                    help::hide_pending_editors();
                }
            }
            if let Some((hit @ SideHit::Drive(_), at)) = effects.popup {
                let started = Instant::now();
                rename::finish(false, false);
                if let Some(popup) = with_app(|a| a.sidebar_popup(Some(hit), at)).flatten() {
                    client::show_menu(hwnd, popup, started);
                }
            }
        }
        _ => return None,
    }
    Some(LRESULT(0))
}

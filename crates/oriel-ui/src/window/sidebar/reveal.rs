use super::*;
use collapse::{Collapse, Held, Pointer, Zone};
use oriel_core::catalogue::Key;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_MBUTTON, MK_RBUTTON};

pub(super) const TIMER: usize = 61;
pub(super) struct Reveal {
    pub(super) state: Collapse,
    zone: Zone,
    held: Held,
    panel_in_use: bool,
    /// The leave message Windows owes us: `Some(true)` for the non-client one.
    tracking: Option<bool>,
    clip_pending: bool,
    #[cfg(not(feature = "release"))]
    pub(super) test_cursor: Option<TestCursor>,
}

/// Stands in for the user's cursor, which a test must neither move nor read.
#[cfg(not(feature = "release"))]
#[derive(Clone, Copy)]
pub(super) enum TestCursor {
    /// Client coordinates over this window.
    Over(POINT),
    Elsewhere,
}

impl Reveal {
    pub(super) fn new(settings: &Settings) -> Self {
        Self {
            state: Collapse::new(
                settings.get_bool("SidebarCollapsed").unwrap_or(false),
                settings.get_bool("SidebarAutoReveal").unwrap_or(true),
            ),
            zone: Zone::Outside,
            held: Held::Nothing,
            panel_in_use: false,
            tracking: None,
            clip_pending: false,
            #[cfg(not(feature = "release"))]
            test_cursor: None,
        }
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn test_cursor_is_here(&self) -> bool {
        matches!(self.test_cursor, Some(TestCursor::Over(_)))
    }
}

impl SidebarState {
    pub(in crate::window) fn shown(&self) -> bool {
        self.visible && (self.reveal.state.pinned() || self.reveal.state.open())
    }
    pub(in crate::window) fn pinned(&self) -> bool {
        self.visible && self.reveal.state.pinned()
    }
    /// The sidebar is collapsed: it uses the icon-bar layout, with or without slid-out names.
    pub(in crate::window) fn collapsed(&self) -> bool {
        self.visible && !self.reveal.state.pinned()
    }
    /// The collapsed sidebar at rest, with no slid-out names.
    pub(in crate::window) fn icons_only(&self) -> bool {
        self.visible && self.reveal.state.at_rest()
    }
    /// The slid-out names panel floats over the content, also while it slides.
    pub(in crate::window) fn overlay(&self) -> bool {
        self.collapsed() && !self.icons_only()
    }
    pub(in crate::window) fn sliding(&self) -> bool {
        self.visible && self.reveal.state.animating()
    }
    pub(super) fn toggle_label(&self) -> Key {
        if self.reveal.state.pinned() {
            Key::Text_CollapseSidebar
        } else if self.reveal.state.open() {
            Key::Text_PinSidebar
        } else {
            Key::Text_ExpandSidebar
        }
    }
    pub(super) fn hit_columns(&self, w: i32, h: i32, dpi: u32) -> ShellColumns {
        let mut cols = ShellColumns::compute(w, h, dpi, self.width());
        if !self.visible || self.pinned() {
            return cols;
        }
        let rail = cols.main_left_px;
        let mut edge = rail;
        if self.overlay() {
            let full = ShellColumns::compute(w, h, dpi, Some(self.width));
            let progress = self.reveal.state.progress;
            if progress >= 1. {
                return ShellColumns {
                    main_left_px: rail,
                    ..full
                };
            }
            edge += ((full.main_left_px - rail) as f32 * progress).round() as i32;
        }
        cols.sidebar.right = edge;
        cols.splitter.left = edge;
        cols.splitter.right = edge;
        cols
    }
}

impl App {
    pub(in crate::window) fn over_sidebar(&self, p: POINT) -> bool {
        if !self.sidebar.visible {
            return false;
        }
        let cols = self.sidebar_columns();
        cols.sidebar.contains(p.x, p.y) || cols.splitter.contains(p.x, p.y)
    }
    fn sidebar_focused(&self) -> bool {
        self.ui.input.focused == Some(self.ui.sidebar) && self.ui.input.keyboard_cues
            || matches!(
                uia::chrome::focused(),
                Some((uia::chrome::Surface::Sidebar, _, _))
            )
    }
    fn menu_open(&self) -> bool {
        popup::is_open() || self.win.active().menu.is_open()
    }
    /// The open panel must stay even if the pointer is elsewhere.
    fn sidebar_panel_in_use(&self) -> bool {
        self.sidebar.owns_pointer()
            || self.sidebar_focused()
            || self.menu_open()
            || self.win.active().rename.editor.is_some()
            || self.sidebar.reveal.held == Held::Files && self.sidebar.reveal.zone != Zone::Outside
    }
    pub(in crate::window) fn toggle_sidebar(&mut self) {
        if !self.sidebar.visible || self.closing {
            return;
        }
        self.settings
            .set_bool("SidebarCollapsed", self.sidebar.reveal.state.pinned());
        self.apply_collapse(true);
        self.save_sidebar_settings();
    }
    pub(in crate::window) fn apply_collapse(&mut self, clicked: bool) {
        if !self.sidebar.visible {
            return;
        }
        let before = self.sidebar.reveal.state;
        let collapsed = self.settings.get_bool("SidebarCollapsed").unwrap_or(false);
        let auto = self.settings.get_bool("SidebarAutoReveal").unwrap_or(true);
        self.sidebar
            .reveal
            .state
            .configure(collapsed, auto, clicked);
        if before == self.sidebar.reveal.state {
            return;
        }
        if before.pinned() != self.sidebar.reveal.state.pinned() {
            self.sidebar.reveal.tracking = None;
            // The rail icons are only built while the sidebar is collapsed.
            self.sidebar.text = None;
            self.relayout_shell(self.client_dimensions());
            self.defer_sidebar_hosts();
        }
        if !self.sidebar.shown() {
            self.sidebar.tracking = false;
            self.invalidate_sidebar_press();
            self.finish_sidebar_resize();
        }
        if self.sidebar_focused() || self.ui.input.focused == Some(self.ui.sidebar) {
            self.return_to_files();
        }
        self.clear_sidebar_hover();
        self.sync_reveal(before, crate::anim::now_ms());
        // The pointer was not followed while the sidebar was pinned.
        self.recheck_sidebar_cursor();
    }
    fn return_to_files(&mut self) {
        uia::chrome::clear_focus();
        self.sidebar.label_focus = None;
        self.sidebar.favorites.focus = None;
        self.with_pane(|p, ctx| p.focus_pane_content(ctx));
    }
    pub(in crate::window) fn reveal_for_keyboard(&mut self) {
        let before = self.sidebar.reveal.state;
        self.sidebar.reveal.state.keyboard();
        self.sync_reveal(before, crate::anim::now_ms());
    }
    pub(in crate::window) fn escape_sidebar(&mut self) -> bool {
        let before = self.sidebar.reveal.state;
        if !before.open()
            || self.win.active().rename.editor.is_some()
            || self.strip_blocked()
            || popup::is_open()
            || self.sidebar.owns_pointer()
        {
            return false;
        }
        let now = crate::anim::now_ms();
        self.sidebar.reveal.state.escape(now);
        self.sidebar.reveal.state.tick(now, crate::anim::enabled());
        self.return_to_files();
        self.sync_reveal(before, now);
        true
    }
    // Hosted EDITs are native children above the D2D surface. Change their
    // regions after releasing APP. No work or timer while the panel is closed.
    pub(super) fn queue_sidebar_clip(&mut self) {
        if !self.sidebar.reveal.clip_pending {
            self.sidebar.reveal.clip_pending = true;
            let _ = platform::post_with(self.hwnd, WM_SIDEBAR, CLIP_HOSTS);
        }
    }
    pub(super) fn sidebar_clip_edge(&mut self) -> i32 {
        self.sidebar.reveal.clip_pending = false;
        if self.sidebar.overlay() {
            self.sidebar_columns().splitter.right
        } else {
            0
        }
    }
    fn sync_reveal(&mut self, before: Collapse, now: f64) {
        let state = self.sidebar.reveal.state;
        if before.progress != state.progress {
            uia::chrome::invalidate_surface(uia::chrome::Surface::Sidebar);
        }
        if before.progress != state.progress || before.pinned() != state.pinned() {
            self.queue_sidebar_clip();
        }
        if before.deadline() != state.deadline() {
            platform::kill_timer(self.hwnd, TIMER);
            if let Some(at) = state.deadline() {
                platform::set_timer(self.hwnd, TIMER, (at - now).ceil().max(1.) as u32);
            }
        }
        if before.open() != state.open() || before.pinned() != state.pinned() {
            self.clear_sidebar_hover();
            self.sidebar.tooltip = None;
            if state.open() {
                self.clear_bar_hover();
                self.strip_hover(None);
                self.hide_search_tooltip();
                self.on_pane(self.win.panes.active_id(), |p, ctx| p.mouse_leave(ctx));
            }
            uia::chrome::invalidate();
            changed(self, true);
        }
        if !before.at_rest() && self.sidebar.icons_only() {
            self.refresh_rail_hover();
        }
    }
    pub(in crate::window) fn sidebar_tick(&mut self, now: f64, animate: bool) {
        let before = self.sidebar.reveal.state;
        if before.pinned() {
            return;
        }
        let use_changed = self.sidebar.reveal.panel_in_use != self.sidebar_panel_in_use();
        if use_changed || before.deadline().is_some() {
            self.update_reveal(now, self.may_reveal_sidebar());
        }
        self.sidebar.reveal.state.tick(now, animate);
        self.sync_reveal(before, now);
    }
    pub(in crate::window) fn refresh_sidebar_panel_use(&mut self) {
        let r = &self.sidebar.reveal;
        if r.state.open() && r.panel_in_use != self.sidebar_panel_in_use() {
            self.sidebar_tick(crate::anim::now_ms(), crate::anim::enabled());
        }
    }

    /// Tells the state machine where the pointer was last seen.
    fn update_reveal(&mut self, now: f64, may_reveal: bool) {
        let panel_in_use = self.sidebar_panel_in_use();
        let r = &mut self.sidebar.reveal;
        r.panel_in_use = panel_in_use;
        let pointer = Pointer {
            zone: r.zone,
            may_reveal,
            held: r.held,
            panel_in_use,
        };
        r.state.pointer(now, pointer);
    }
    fn sidebar_pointer_moved(&mut self, zone: Zone, held: Held) {
        self.sidebar.reveal.held = held;
        self.sidebar.reveal.zone = zone;
        let may_reveal = self.may_reveal_sidebar();
        self.apply_reveal(may_reveal);
    }
    fn apply_reveal(&mut self, may_reveal: bool) {
        let before = self.sidebar.reveal.state;
        if !self.sidebar.visible || before.pinned() {
            return;
        }
        let now = crate::anim::now_ms();
        self.update_reveal(now, may_reveal);
        self.sidebar.reveal.state.tick(now, crate::anim::enabled());
        self.sync_reveal(before, now);
    }
    /// Nothing else has the user's attention. Files may be dragged in from
    /// another window while this one is inactive.
    fn may_reveal_sidebar(&self) -> bool {
        (self.window_active || self.sidebar.reveal.held == Held::Files)
            && !self.strip_blocked()
            && !self.palette.is_open()
            && self.help.is_none()
            && !self.nav_popup.popup.is_open()
            && self.overflow_panel().is_none()
            && !self.menu_open()
    }
    fn sidebar_zone(&self, p: POINT) -> Zone {
        if p.y < 0 || p.y >= self.geometry.height {
            return Zone::Outside;
        }
        let panel_width = self.sidebar.width + crate::sidebar::SPLITTER;
        Zone::at(p.x as f32 / self.sidebar_scale(), panel_width)
    }
    pub(in crate::window) fn sidebar_files_dragged(&mut self, p: [f32; 2]) {
        self.sidebar_pointer_moved(self.sidebar_zone(client_point(p)), Held::Files);
    }
    pub(in crate::window) fn sidebar_files_dropped(&mut self, p: [f32; 2]) {
        let zone = self.sidebar_zone(client_point(p));
        self.sidebar_pointer_moved(zone, Held::Nothing);
    }
    fn refresh_rail_hover(&mut self) {
        if !self.sidebar.icons_only() || self.sidebar.owns_pointer() || self.strip_blocked() {
            return;
        }
        let hit = self.cursor_over_window().and_then(|point| {
            if !self.sidebar_columns().sidebar.contains(point.x, point.y) {
                return None;
            }
            let scale = self.sidebar_scale();
            self.sidebar_layout()
                .hit(point.x as f32 / scale, point.y as f32 / scale)
        });
        self.set_sidebar_hover(hit);
    }

    /// The cursor in client coordinates while it is over this window.
    fn cursor_over_window(&self) -> Option<POINT> {
        #[cfg(not(feature = "release"))]
        if let Some(cursor) = self.sidebar.reveal.test_cursor {
            return match cursor {
                TestCursor::Over(p) => Some(p),
                TestCursor::Elsewhere => None,
            };
        }
        let mut p = POINT::default();
        // SAFETY: read-only cursor and hit-test queries on the UI thread.
        let over = unsafe {
            GetCursorPos(&mut p).is_ok()
                && WindowFromPoint(p) == self.hwnd
                && ScreenToClient(self.hwnd, &mut p).as_bool()
        };
        over.then_some(p)
    }
    /// Asks where the cursor is when no move message says so: OLE can cancel a
    /// drag over the window, and crossing the resize border sends a leave
    /// message without leaving the window.
    pub(in crate::window) fn recheck_sidebar_cursor(&mut self) {
        let zone = self
            .cursor_over_window()
            .map_or(Zone::Outside, |p| self.sidebar_zone(p));
        self.sidebar_pointer_moved(zone, Held::Nothing);
    }
    pub(super) fn observe_pointer(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) {
        let r = &self.sidebar.reveal;
        if !self.sidebar.visible || r.state.pinned() || r.held == Held::Files {
            return;
        }
        match msg {
            WM_MOUSEMOVE => self.observe_move(false, wp, screen_point(lp)),
            WM_NCMOUSEMOVE => {
                let mut p = screen_point(lp);
                // SAFETY: coordinate conversion for our own HWND; stack point.
                unsafe {
                    let _ = ScreenToClient(self.hwnd, &mut p);
                }
                self.observe_move(true, wp, p);
            }
            WM_MOUSELEAVE | WM_NCMOUSELEAVE => {
                if r.tracking == Some(msg == WM_NCMOUSELEAVE) {
                    self.sidebar.reveal.tracking = None;
                    self.recheck_sidebar_cursor();
                }
            }
            // The window is about to be moved, resized or deactivated. That
            // state is only recorded after this call.
            _ => self.apply_reveal(false),
        }
    }
    /// `p` is in client coordinates.
    fn observe_move(&mut self, non_client: bool, wp: WPARAM, p: POINT) {
        const ANY_BUTTON: usize = (MK_LBUTTON.0 | MK_RBUTTON.0 | MK_MBUTTON.0) as usize;
        self.track_leave(non_client);
        // For non-client moves `wp` is a hit-test code instead of the buttons.
        let button_down = !non_client && wp.0 & ANY_BUTTON != 0;
        let zone = if non_client && wp.0 as u32 == HTLEFT {
            Zone::Rail
        } else {
            self.sidebar_zone(p)
        };
        let held = if button_down {
            Held::Button
        } else {
            Held::Nothing
        };
        self.sidebar_pointer_moved(zone, held);
    }
    fn track_leave(&mut self, non_client: bool) {
        if self.sidebar.reveal.tracking == Some(non_client) {
            return;
        }
        let mut request = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: if non_client {
                TME_LEAVE | TME_NONCLIENT
            } else {
                TME_LEAVE
            },
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        // SAFETY: a leave notification for our own HWND; stack request.
        if unsafe { TrackMouseEvent(&mut request) }.is_ok() {
            self.sidebar.reveal.tracking = Some(non_client);
        }
    }
}

fn client_point(p: [f32; 2]) -> POINT {
    POINT {
        x: p[0] as i32,
        y: p[1] as i32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imp070_sidebar_gaps_follow_the_panel_and_protect_its_controls() {
        use crate::window::caption::Rows;
        let mut side = SidebarState::new(&Settings::default());
        let mut rows = Rows::default();
        rows.update(
            &Demo::new((960, 600), 144),
            crate::command_bar::BarLayout::compute(
                [0.; 4],
                crate::command_bar::BarMode::FolderOrHome,
                false,
            ),
        );
        let mut check = |s: &SidebarState| {
            let cols = s.hit_columns(960, 600, 144);
            let x = cols.sidebar.right - 2;
            let splitter = cols.splitter;
            rows.update_sidebar(s, cols);
            assert_eq!(rows.hit(Hit::Client, x, 13, false), Hit::Caption);
            assert_eq!(rows.hit(Hit::Client, x, 13, true), Hit::Client);
            assert_eq!(rows.hit(Hit::Top, x, 1, false), Hit::Top);
            assert_eq!(rows.hit(Hit::Maximize, x, 13, false), Hit::Maximize);
            assert_eq!(rows.hit(Hit::Client, x, 130, false), Hit::Client);
            if splitter.right > splitter.left {
                assert_eq!(
                    rows.hit(Hit::Caption, splitter.left, 13, false),
                    Hit::Client
                );
            }
            let layout = s.layout(400.);
            for button in [SideHit::Toggle, SideHit::Home, SideHit::TagDot(2)] {
                if let Some([l, t, r, b]) = layout.visible_rect(button) {
                    let x = ((l + r) * 0.75) as i32;
                    let y = ((t + b) * 0.75) as i32;
                    assert_eq!(rows.hit(Hit::Caption, x, y, false), Hit::Client);
                }
            }
        };
        check(&side);
        side.reveal.state.configure(true, true, false);
        check(&side);
        side.reveal.state.keyboard();
        check(&side);
        side.reveal.state.escape(0.);
        side.reveal.state.tick(75., true);
        check(&side);
    }

    #[test]
    fn sidebar_overlay_claims_hits_without_moving_the_file_list() {
        let mut s = SidebarState::new(&Settings::default());
        assert!(s.pinned() && !s.collapsed() && !s.icons_only() && !s.overlay());
        let cols = s.hit_columns(960, 600, 144);
        assert_eq!(cols.main_left_px, cols.splitter.right);

        s.reveal.state.configure(true, true, false);
        let rail = s.hit_columns(960, 600, 144);
        assert_eq!(rail.sidebar, crate::geometry::Rect::new(0, 0, 84, 600));
        assert_eq!(rail.splitter.left, rail.splitter.right, "nothing to resize");
        assert_eq!(rail.main_left_px, 84);
        assert!(!s.pinned() && s.collapsed() && s.icons_only() && !s.overlay());

        s.reveal.state.keyboard();
        let overlay = s.hit_columns(960, 600, 144);
        assert!(overlay.sidebar.contains(50, 50));
        assert_eq!(overlay.sidebar, cols.sidebar);
        assert_eq!(
            overlay.splitter, cols.splitter,
            "right edge stays resizable"
        );
        assert_eq!(overlay.main_left_px, 84);
        assert!(!s.pinned() && s.collapsed() && !s.icons_only() && s.overlay());

        s.reveal.state.escape(0.);
        s.reveal.state.tick(75., true);
        let half = s.hit_columns(960, 600, 144);
        assert!(half.sidebar.contains(100, 50) && !half.sidebar.contains(250, 50));
        assert_eq!(half.main_left_px, 84);
        assert!(s.collapsed() && !s.icons_only() && s.overlay());

        s.reveal.state.tick(150., true);
        assert!(s.collapsed() && s.icons_only() && !s.overlay());
        assert_eq!(s.hit_columns(960, 600, 144).sidebar, rail.sidebar);
    }
}

//! Tab drag across windows (M5.4, 02 §3.8, prd decision 6): tear-off, the
//! single-tab window move, dock back with a ghost tab, and the follower side of a
//! tear-off window.
//!
//! Mechanism (chosen in M5.4, see `m5.4-notes.md`): the window the drag started in
//! keeps the mouse capture for the whole drag (no capture transfer between UI
//! threads, no `AttachThreadInput`); every pointer move stores the dragged
//! window's target origin in a shared [`Follow`] and posts one payload-free
//! `WM_FOLLOW` while none is in flight — the tear-off window then moves **itself**
//! to the latest origin (coalesced: never a backlog of stale positions, never a
//! cross-thread `SetWindowPos` / `SendMessage`). A single-tab window moves itself
//! directly. Dock targets come from the registry's real strip rects (every other
//! move, posted only when the point changed); the ghost tab, the 180-alpha look
//! and the docked tab travel by `PostMessage` + owned hub inbox payloads.
//! Native calls that re-enter the window procedure run outside the `APP` borrow
//! ([`Effect`]s drained by [`run_effects`]).
use super::registry::WindowNo;
use super::tabs::TabRequest;
use super::*;
use crate::workspace::{
    drag::{
        clamp_origin, edge_fade, ghost_slot, tear_off_offset, End, Mode, Motion, TabDrag, LIFT,
    },
    tabs::{contains, StripHit, TabSnapshot},
    Tab,
};
use std::{
    sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicU8},
    time::Instant,
};

/// Source → tear-off window: move to the latest `Follow` origin.
pub(super) const WM_FOLLOW: u32 = WM_APP + 44;
/// Dragging window → dock target: `wParam` bit 0 = show (else hide), bits 8.. =
/// the dragging window's number; `lParam` = screen point (x, y as i16).
pub(super) const WM_DOCK_HOVER: u32 = WM_APP + 45;
/// Source → tear-off window: `wParam` = window alpha (180 over a strip, 255).
pub(super) const WM_DRAG_ALPHA: u32 = WM_APP + 46;
/// Source → tear-off window: `wParam` = [`FINALIZE`] / [`DISCARD`].
pub(super) const WM_DRAG_END: u32 = WM_APP + 47;
/// Dev smoke hook: simulated drag input (`wParam` low byte = op, bits 8.. = tab
/// index for a press; `lParam` = screen point). Never captures the mouse.
#[cfg(not(feature = "release"))]
pub(super) const WM_TEST_DRAG: u32 = WM_APP + 48;
/// Target: drops a ghost whose drag ended without a hide (source gone).
pub(super) const TIMER_DOCK_GHOST: usize = 25;

pub(crate) const DRAGGING: u8 = 0;
pub(crate) const FINALIZE: u8 = 1;
pub(crate) const DISCARD: u8 = 2;

/// The window currently dragging a tab across windows (0 = none). Lets a dock
/// target drop a ghost whose source never sent the hide.
static DRAGGER: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// This (tear-off) window's follow state while the source drags it. Kept
    /// outside `APP` so a move / end message is never lost to a busy borrow.
    static FOLLOWER: std::cell::RefCell<Option<Arc<Follow>>> =
        const { std::cell::RefCell::new(None) };
}
pub(super) fn set_follower(follow: Option<Arc<Follow>>) {
    FOLLOWER.with(|f| *f.borrow_mut() = follow);
}
fn follower() -> Option<Arc<Follow>> {
    FOLLOWER.with(|f| f.borrow().clone())
}
/// This window is a tear-off still following the drag.
pub(super) fn following() -> bool {
    follower().is_some_and(|f| f.state() == DRAGGING)
}

/// Shared between the source (writer) and its tear-off window (reader).
pub(crate) struct Follow {
    x: AtomicI32,
    y: AtomicI32,
    /// A `WM_FOLLOW` is posted and not yet consumed.
    pending: AtomicBool,
    /// The tear-off window's HWND once created (0 before).
    hwnd: AtomicIsize,
    state: AtomicU8,
    epoch: Instant,
    requested_us: AtomicU64,
    requests: AtomicU32,
    applied: AtomicU32,
    lag_sum_us: AtomicU64,
    lag_max_us: AtomicU64,
}

impl Follow {
    pub(crate) fn new(origin: [i32; 2]) -> Self {
        Self {
            x: AtomicI32::new(origin[0]),
            y: AtomicI32::new(origin[1]),
            pending: AtomicBool::new(false),
            hwnd: AtomicIsize::new(0),
            state: AtomicU8::new(DRAGGING),
            epoch: Instant::now(),
            requested_us: AtomicU64::new(0),
            requests: AtomicU32::new(0),
            applied: AtomicU32::new(0),
            lag_sum_us: AtomicU64::new(0),
            lag_max_us: AtomicU64::new(0),
        }
    }
    fn now_us(&self) -> u64 {
        self.epoch.elapsed().as_micros() as u64
    }
    pub(crate) fn origin(&self) -> [i32; 2] {
        [
            self.x.load(Ordering::Acquire),
            self.y.load(Ordering::Acquire),
        ]
    }
    pub(crate) fn state(&self) -> u8 {
        self.state.load(Ordering::Acquire)
    }
    /// Source: the latest origin; `Some(hwnd)` = post one `WM_FOLLOW` now.
    fn request(&self, origin: [i32; 2]) -> Option<HWND> {
        self.x.store(origin[0], Ordering::Release);
        self.y.store(origin[1], Ordering::Release);
        self.requested_us.store(self.now_us(), Ordering::Release);
        self.requests.fetch_add(1, Ordering::Relaxed);
        if self.pending.swap(true, Ordering::AcqRel) {
            return None;
        }
        let hwnd = self.hwnd.load(Ordering::Acquire);
        if hwnd == 0 {
            // Not created yet: it reads the latest origin when it is placed.
            self.pending.store(false, Ordering::Release);
            return None;
        }
        Some(HWND(hwnd as *mut _))
    }
    /// Follower: consume the pending move (cleared before reading, so a newer
    /// origin either is read now or posts again).
    fn take(&self) -> ([i32; 2], u64) {
        self.pending.store(false, Ordering::Release);
        (self.origin(), self.requested_us.load(Ordering::Acquire))
    }
    fn applied(&self, requested_us: u64) {
        let lag = self.now_us().saturating_sub(requested_us);
        self.applied.fetch_add(1, Ordering::Relaxed);
        self.lag_sum_us.fetch_add(lag, Ordering::Relaxed);
        self.lag_max_us.fetch_max(lag, Ordering::Relaxed);
    }
    /// Follower, right after `CreateWindowExW`: returns the drag state then.
    pub(crate) fn set_hwnd(&self, hwnd: HWND) -> u8 {
        self.hwnd.store(hwnd.0 as isize, Ordering::SeqCst);
        self.state.load(Ordering::SeqCst)
    }
    /// Source: the drag ended; `Some(hwnd)` = tell the window now (else it sees
    /// the state when it is created).
    fn end(&self, state: u8) -> Option<HWND> {
        self.state.store(state, Ordering::SeqCst);
        let hwnd = self.hwnd.load(Ordering::SeqCst);
        (hwnd != 0).then_some(HWND(hwnd as *mut _))
    }
}

/// A native call that may re-enter the window procedure (run outside `APP`).
pub(super) enum Effect {
    Post(HWND, u32, usize, isize),
    Foreground(HWND),
    /// Move an own window (no size / z-order / activation change).
    Move(HWND, [i32; 2]),
    /// Alpha of an own window (`WS_EX_LAYERED` only while < 255).
    Alpha(HWND, u8),
    Capture(HWND, bool),
    Close(HWND),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Target {
    pub no: WindowNo,
    pub hwnd: isize,
}

/// A tab detached from the source while its tear-off window follows the cursor.
/// Its panes stay alive (hidden) until the drag ends: Esc and docking back into
/// the source restore it with its full state (history, selection, scroll).
pub(super) struct Torn {
    follow: Arc<Follow>,
    no: WindowNo,
    tab: Tab,
    snapshot: TabSnapshot,
    size: [i32; 2],
}

/// The insertion ghost shown on a dock target's strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Ghost {
    pub index: usize,
    pub width: f32,
}

/// Drag state kept in the tab controller.
pub(super) struct DragState {
    pub drag: Option<TabDrag<Target>>,
    pub torn: Option<Torn>,
    pub ghost: Option<Ghost>,
    pub ghost_source: WindowNo,
    /// Lifted tab alpha / lift while reordering (edge fade).
    pub lift: (f32, f32),
    pub effects: Vec<Effect>,
    hover_x: i32,
}

impl DragState {
    pub(super) fn detached_panes(&self) -> impl Iterator<Item = crate::workspace::PaneId> + '_ {
        self.torn.iter().flat_map(|torn| torn.tab.all_panes())
    }
}
impl Default for DragState {
    fn default() -> Self {
        Self {
            drag: None,
            torn: None,
            ghost: None,
            ghost_source: 0,
            lift: LIFT,
            effects: Vec::new(),
            hover_x: i32::MIN,
        }
    }
}

pub(super) fn pack(p: [i32; 2]) -> isize {
    ((p[1] as u16 as isize) << 16) | p[0] as u16 as isize
}
fn unpack(lp: isize) -> [i32; 2] {
    let p = screen_point(LPARAM(lp));
    [p.x, p.y]
}
/// Screen position of the message being processed (correct while the window
/// itself moves under the cursor, unlike client lParam + ClientToScreen).
pub(super) fn message_screen() -> [i32; 2] {
    // SAFETY: reads the current message's recorded position only.
    let pos = unsafe { GetMessagePos() };
    [pos as u16 as i16 as i32, (pos >> 16) as u16 as i16 as i32]
}
fn window_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: query of an own live window into a stack RECT.
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    r
}
fn work_at(p: [i32; 2]) -> [i32; 4] {
    // SAFETY: monitor query for a point; no window state touched.
    let w = unsafe {
        placement::work(MonitorFromPoint(
            POINT { x: p[0], y: p[1] },
            MONITOR_DEFAULTTONEAREST,
        ))
        .rcWork
    };
    [w.left, w.top, w.right, w.bottom]
}
fn set_transitions(hwnd: HWND, disabled: bool) {
    let value = i32::from(disabled);
    // SAFETY: attribute reads a stack i32 of the specified size synchronously.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &value as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
    }
}
pub(super) fn disable_transitions(hwnd: HWND) {
    set_transitions(hwnd, true);
}
fn set_alpha(hwnd: HWND, alpha: u8) {
    // SAFETY: style change of an own window on its own thread (outside APP);
    // WS_EX_LAYERED is present only while translucent (swap-chain side effects).
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let layered = WS_EX_LAYERED.0 as isize;
        if alpha < 255 {
            if ex & layered == 0 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | layered);
            }
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
        } else if ex & layered != 0 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !layered);
        }
        let _ = InvalidateRect(hwnd, None, false);
    }
}

/// Runs the queued native calls outside the `APP` borrow.
pub(super) fn run_effects() {
    let effects = with_app(|a| std::mem::take(&mut a.tabs.drag.effects)).unwrap_or_default();
    for effect in effects {
        // SAFETY: own / registry HWNDs; posts are payload-free or point-packed;
        // no APP borrow is held while these calls re-enter window procedures.
        unsafe {
            match effect {
                Effect::Post(h, m, w, l) => {
                    let _ = PostMessageW(h, m, WPARAM(w), LPARAM(l));
                }
                Effect::Foreground(h) => {
                    let _ = SetForegroundWindow(h);
                }
                Effect::Move(h, p) if !FULLSCREEN.get() => {
                    let _ = SetWindowPos(
                        h,
                        HWND::default(),
                        p[0],
                        p[1],
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                Effect::Move(_, _) => {}
                Effect::Alpha(h, a) => {
                    set_alpha(h, a);
                    with_app(|app| changed(app, true));
                }
                Effect::Capture(h, on) => {
                    if on {
                        let _ = SetCapture(h);
                    } else if GetCapture() == h {
                        let _ = ReleaseCapture();
                    }
                }
                Effect::Close(h) => post_close(h),
            }
        }
    }
}

impl App {
    fn dip_scale(&self) -> f32 {
        self.g.dpi().max(96.0) / 96.0
    }
    /// Screen px → this window's client DIP.
    pub(super) fn screen_to_dip(&self, p: [i32; 2]) -> [f32; 2] {
        let mut pt = POINT { x: p[0], y: p[1] };
        // SAFETY: coordinate conversion for this live window, stack point.
        unsafe {
            let _ = ScreenToClient(self.hwnd, &mut pt);
        }
        let s = self.dip_scale();
        [pt.x as f32 / s, pt.y as f32 / s]
    }
    fn client_dip(&self) -> [f32; 2] {
        let s = self.dip_scale();
        [
            self.geometry.width as f32 / s,
            self.geometry.height as f32 / s,
        ]
    }
    fn effect(&mut self, e: Effect) {
        self.tabs.drag.effects.push(e);
    }
    /// The window is moved by a drag (no strip publication per move).
    pub(super) fn drag_moving(&self) -> bool {
        following()
            || self
                .tabs
                .drag
                .drag
                .as_ref()
                .is_some_and(|d| d.mode == Mode::Window)
    }

    /// A press on tab `index` (already activated by the caller).
    pub(super) fn drag_press(
        &mut self,
        index: usize,
        p: [f32; 2],
        screen: [i32; 2],
        simulated: bool,
    ) {
        let r = window_rect(self.hwnd);
        // SAFETY: state query of the own window.
        let zoomed = FULLSCREEN.get() || unsafe { IsZoomed(self.hwnd).as_bool() };
        let mut drag = TabDrag::press(
            index,
            self.win.panes.tabs.len(),
            zoomed,
            p,
            screen,
            [r.left, r.top],
        );
        drag.simulated = simulated;
        self.tabs.drag = DragState {
            drag: Some(drag),
            ..Default::default()
        };
        if !simulated {
            self.effect(Effect::Capture(self.hwnd, true));
        }
    }

    pub(super) fn drag_motion(&mut self, p: [f32; 2], screen: [i32; 2]) {
        let size = self.client_dip();
        let inside = contains([0.0, 0.0, size[0], size[1]], p[0], p[1]);
        let Some(mut drag) = self.tabs.drag.drag.take() else {
            return;
        };
        let was = drag.mode;
        let motion = drag.motion(p, screen, inside);
        if was == Mode::Pressed && drag.mode != Mode::Pressed {
            record(
                &self.diag,
                "tab_drag_start",
                &[("mode", &format!("{:?}", drag.mode).to_lowercase())],
            );
            if drag.mode == Mode::Window {
                DRAGGER.store(self.no, Ordering::Release);
            }
        }
        match motion {
            Motion::Idle => {}
            Motion::Reorder => {
                self.tabs.dragging = true;
                self.tabs.drag.lift = edge_fade(p, size);
                let l = &self.tabs.layout;
                if p[0] < l.viewport[0] + 18.0 {
                    self.tabs.scroll -= 12.0;
                } else if p[0] > l.tab_viewport()[2] - 18.0 {
                    self.tabs.scroll += 12.0;
                }
                if let Some(to) = crate::workspace::geometry::tab_index_at(
                    p[0] as f64,
                    (l.viewport[0] - self.tabs.scroll) as f64,
                    l.width as f64,
                    self.win.panes.tabs.len(),
                ) {
                    if to != drag.index {
                        self.tab_request(TabRequest::Move {
                            from: drag.index,
                            to,
                        });
                        drag.index = to;
                    }
                    self.tabs.press = Some(StripHit::Tab(to));
                }
                self.layout_tabs(false);
                changed(self, true);
            }
            Motion::TearOff => {
                self.tabs.drag.drag = Some(drag);
                self.tear_off(screen);
                return;
            }
            Motion::Follow { origin, check } => {
                self.tabs.drag.drag = Some(drag);
                self.follow_to(origin, screen);
                if check {
                    self.dock_lookup(screen);
                }
                return;
            }
        }
        self.tabs.drag.drag = Some(drag);
    }

    /// The cursor left the window while reordering: detach the tab and start a
    /// cloaked window for it under the cursor (02 §3.8 step 4).
    fn tear_off(&mut self, screen: [i32; 2]) {
        let started = Instant::now();
        let Some(index) = self.tabs.drag.drag.as_ref().map(|d| d.index) else {
            return;
        };
        let Some(snapshot) = self.tab_transfer(index) else {
            return;
        };
        if !self.ensure_tab_pane(index) || !self.ensure_tab_after_removal(index) {
            return;
        }
        let r = window_rect(self.hwnd);
        let size = [r.right - r.left, r.bottom - r.top];
        let dpi = self.g.dpi() as u32;
        let offset = tear_off_offset(size[0], dpi);
        let origin = clamp_origin(
            [screen[0] - offset[0], screen[1] - offset[1]],
            size,
            work_at(screen),
            dpi,
        );
        let follow = Arc::new(Follow::new(origin));
        let spec = startup::WindowSpec {
            tab: snapshot.clone(),
            rect: Some(RECT {
                left: origin[0],
                top: origin[1],
                right: origin[0] + size[0],
                bottom: origin[1] + size[1],
            }),
            started,
            follow: Some(follow.clone()),
            transfer: true,
            extract: None,
        };
        let no = match hub::spawn_window(spec) {
            Ok(no) => no,
            Err(e) => {
                error(&self.diag, &format!("tear-off window: {e}"));
                // No window: the drag ends, the tab stays.
                if let Some(d) = self.tabs.drag.drag.take() {
                    if !d.simulated {
                        self.effect(Effect::Capture(self.hwnd, false));
                    }
                }
                self.tabs.dragging = false;
                self.layout_tabs(true);
                changed(self, true);
                return;
            }
        };
        DRAGGER.store(self.no, Ordering::Release);
        self.deactivate_tabs_for_drag();
        let Some(tab) = self.win.panes.remove_tab(index) else {
            return;
        };
        self.cancel_tab_hover();
        self.tabs.press = None;
        self.tabs.dragging = false;
        self.tabs.drag.lift = LIFT;
        self.finish_tab_activation_for_drag();
        self.tabs.drag.torn = Some(Torn {
            follow,
            no,
            tab,
            snapshot,
            size,
        });
        if let Some(d) = &mut self.tabs.drag.drag {
            d.torn(offset);
        }
        record(
            &self.diag,
            "tab_tearoff_start",
            &[
                ("index", &index.to_string()),
                ("new_window", &no.to_string()),
                ("x", &origin[0].to_string()),
                ("y", &origin[1].to_string()),
            ],
        );
    }

    fn follow_to(&mut self, origin: [i32; 2], screen: [i32; 2]) {
        let dpi = self.g.dpi() as u32;
        let work = work_at(screen);
        if let Some(torn) = &self.tabs.drag.torn {
            let origin = clamp_origin(origin, torn.size, work, dpi);
            if let Some(h) = torn.follow.request(origin) {
                self.effect(Effect::Post(h, WM_FOLLOW, 0, 0));
            }
        } else if self
            .tabs
            .drag
            .drag
            .as_ref()
            .is_some_and(|d| d.mode == Mode::Window)
        {
            let r = window_rect(self.hwnd);
            let origin = clamp_origin(origin, [r.right - r.left, r.bottom - r.top], work, dpi);
            self.effect(Effect::Move(self.hwnd, origin));
        }
    }

    /// Dock target under the cursor (registry strip rects); the target shows a
    /// ghost, the dragged window goes 180 alpha. Posts only on a change.
    fn dock_lookup(&mut self, screen: [i32; 2]) {
        let exclude = self.tabs.drag.torn.as_ref().map_or(self.no, |t| t.no);
        let target = hub::window_at(screen, exclude).map(|(no, hwnd)| Target { no, hwnd });
        let Some(drag) = &mut self.tabs.drag.drag else {
            return;
        };
        let old = drag.target;
        if drag.set_target(target) {
            if let Some(o) = old {
                self.effect(Effect::Post(HWND(o.hwnd as *mut _), WM_DOCK_HOVER, 0, 0));
            }
            self.drag_alpha(if target.is_some() { 180 } else { 255 });
            self.tabs.drag.hover_x = i32::MIN;
            record(
                &self.diag,
                "dock_hover",
                &[(
                    "target",
                    &target.map_or_else(|| "none".to_string(), |t| t.no.to_string()),
                )],
            );
        }
        if let Some(t) = target {
            if self.tabs.drag.hover_x != screen[0] {
                self.tabs.drag.hover_x = screen[0];
                let wp = 1 | ((self.no as usize) << 8);
                self.effect(Effect::Post(
                    HWND(t.hwnd as *mut _),
                    WM_DOCK_HOVER,
                    wp,
                    pack(screen),
                ));
            }
        }
    }
    fn drag_alpha(&mut self, alpha: u8) {
        if let Some(torn) = &self.tabs.drag.torn {
            let h = torn.follow.hwnd.load(Ordering::Acquire);
            if h != 0 {
                self.effect(Effect::Post(
                    HWND(h as *mut _),
                    WM_DRAG_ALPHA,
                    alpha as usize,
                    0,
                ));
            }
        } else {
            self.effect(Effect::Alpha(self.hwnd, alpha));
        }
    }

    pub(super) fn drag_release(&mut self, screen: [i32; 2]) {
        if let Some(end) = self.tabs.drag.drag.as_ref().map(TabDrag::release) {
            self.end_drag(end, screen);
        }
    }
    /// Esc: `true` when a (real) drag was cancelled.
    pub(super) fn drag_escape(&mut self, simulated: bool) -> bool {
        match self.tabs.drag.drag.as_ref() {
            Some(d) if d.simulated == simulated => {
                let end = d.escape();
                self.end_drag(end, [0, 0]);
                true
            }
            _ => false,
        }
    }
    pub(super) fn drag_capture_lost(&mut self) {
        if let Some(end) = self.tabs.drag.drag.as_ref().map(TabDrag::capture_lost) {
            self.end_drag(end, [0, 0]);
        }
    }

    fn end_drag(&mut self, end: End<Target>, screen: [i32; 2]) {
        let Some(drag) = self.tabs.drag.drag.take() else {
            return;
        };
        self.tabs.press = None;
        if !drag.simulated {
            self.effect(Effect::Capture(self.hwnd, false));
        }
        let _ = DRAGGER.compare_exchange(self.no, 0, Ordering::AcqRel, Ordering::Acquire);
        let docking = matches!(end, End::Dock(_));
        if !docking {
            if let Some(t) = drag.target {
                self.effect(Effect::Post(HWND(t.hwnd as *mut _), WM_DOCK_HOVER, 0, 0));
            }
        }
        if drag.mode == Mode::Window && drag.target.is_some() {
            self.effect(Effect::Alpha(self.hwnd, 255));
        }
        let result = match end {
            End::Click => "click",
            End::Reordered => "reordered",
            End::Cancel { index } => {
                if drag.mode == Mode::Torn {
                    self.cancel_torn(index);
                } else if drag.index != index {
                    self.tab_request(TabRequest::Move {
                        from: drag.index,
                        to: index,
                    });
                }
                "cancel"
            }
            End::Restore { origin } => {
                self.effect(Effect::Move(self.hwnd, origin));
                "restore"
            }
            End::Finalize => {
                if drag.mode == Mode::Torn {
                    self.finalize_torn();
                }
                "window"
            }
            End::Dock(t) => {
                if drag.mode == Mode::Torn {
                    self.dock_torn(t, screen)
                } else {
                    self.dock_window(t, screen)
                }
            }
        };
        self.tabs.dragging = false;
        self.tabs.drag.lift = LIFT;
        self.layout_tabs(true);
        changed(self, true);
        record(
            &self.diag,
            "tab_drag_end",
            &[
                ("result", result),
                ("mode", &format!("{:?}", drag.mode).to_lowercase()),
            ],
        );
        #[cfg(not(feature = "release"))]
        self.tab_state_event();
    }

    fn shutdown_detached(&mut self, tab: &Tab) {
        for id in tab.all_panes() {
            self.on_pane(id, |p, ctx| p.shutdown_pane(ctx));
            self.win.panes.remove(id);
        }
    }
    fn restore_detached(&mut self, tab: Tab, index: usize) -> usize {
        self.deactivate_tabs_for_drag();
        let index = self.win.panes.restore_tab(index, tab);
        self.finish_tab_activation_for_drag();
        index
    }
    fn finalize_torn(&mut self) {
        let Some(torn) = self.tabs.drag.torn.take() else {
            return;
        };
        self.shutdown_detached(&torn.tab);
        if let Some(h) = torn.follow.end(FINALIZE) {
            self.effect(Effect::Post(h, WM_DRAG_END, FINALIZE as usize, 0));
            self.effect(Effect::Foreground(h));
        }
    }
    fn cancel_torn(&mut self, index: usize) {
        let Some(torn) = self.tabs.drag.torn.take() else {
            return;
        };
        if let Some(h) = torn.follow.end(DISCARD) {
            self.effect(Effect::Post(h, WM_DRAG_END, DISCARD as usize, 0));
        }
        self.restore_detached(torn.tab, index);
    }
    fn dock_torn(&mut self, t: Target, screen: [i32; 2]) -> &'static str {
        let Some(torn) = self.tabs.drag.torn.take() else {
            return "none";
        };
        if t.no == self.no {
            // Back into the source: the detached tab returns with its full state.
            self.tabs.drag.ghost = None;
            let index = self.ghost_slot_at(screen).0;
            if let Some(h) = torn.follow.end(DISCARD) {
                self.effect(Effect::Post(h, WM_DRAG_END, DISCARD as usize, 0));
            }
            let index = self.restore_detached(torn.tab, index);
            record(
                &self.diag,
                "tab_docked",
                &[
                    ("index", &index.to_string()),
                    ("count", &self.win.panes.tabs.len().to_string()),
                    ("self", "true"),
                ],
            );
            return "dock_self";
        }
        let delivered = hub::deliver(
            t.no,
            hub::Forward::Dock {
                tab: torn.snapshot.clone(),
                point: screen,
            },
        );
        if !delivered {
            // The target vanished: keep the tear-off window instead.
            self.tabs.drag.torn = Some(torn);
            self.finalize_torn();
            return "window";
        }
        self.shutdown_detached(&torn.tab);
        if let Some(h) = torn.follow.end(DISCARD) {
            self.effect(Effect::Post(h, WM_DRAG_END, DISCARD as usize, 0));
        }
        self.effect(Effect::Foreground(HWND(t.hwnd as *mut _)));
        "dock"
    }
    /// The single-tab window released over another strip: its tab moves there
    /// and this window closes.
    fn dock_window(&mut self, t: Target, screen: [i32; 2]) -> &'static str {
        let Some(tab) = self.tab_transfer(self.win.panes.active_tab) else {
            return "none";
        };
        if !hub::deliver(t.no, hub::Forward::Dock { tab, point: screen }) {
            return "window";
        }
        self.effect(Effect::Foreground(HWND(t.hwnd as *mut _)));
        self.effect(Effect::Close(self.hwnd));
        "dock"
    }
    fn deactivate_tabs_for_drag(&mut self) {
        self.deactivate_tabs();
    }
    fn finish_tab_activation_for_drag(&mut self) {
        self.finish_tab_activation(false);
    }

    // ---- dock target ----

    /// Insert index and ghost width at a screen point over this window's strip.
    fn ghost_slot_at(&self, screen: [i32; 2]) -> (usize, f32) {
        let x = self.screen_to_dip(screen)[0];
        let l = &self.tabs.layout;
        ghost_slot(
            x,
            l.viewport[0] - l.scroll,
            l.width,
            self.win.panes.tabs.len(),
            l.viewport[2] - l.viewport[0],
        )
    }
    pub(super) fn dock_hover(&mut self, wp: usize, lp: isize) {
        if wp & 1 == 0 {
            self.clear_ghost();
            return;
        }
        let ghost = {
            let (index, width) = self.ghost_slot_at(unpack(lp));
            Ghost { index, width }
        };
        self.tabs.drag.ghost_source = (wp >> 8) as WindowNo;
        if self.tabs.drag.ghost != Some(ghost) {
            self.tabs.drag.ghost = Some(ghost);
            record(
                &self.diag,
                "dock_ghost",
                &[
                    ("index", &ghost.index.to_string()),
                    ("width", &format!("{:.1}", ghost.width)),
                ],
            );
            changed(self, true);
        }
        platform::set_timer(self.hwnd, TIMER_DOCK_GHOST, 500);
    }
    fn clear_ghost(&mut self) {
        platform::kill_timer(self.hwnd, TIMER_DOCK_GHOST);
        if self.tabs.drag.ghost.take().is_some() {
            changed(self, true);
        }
    }
    pub(super) fn ghost_tick(&mut self) {
        if DRAGGER.load(Ordering::Acquire) != self.tabs.drag.ghost_source {
            self.clear_ghost();
        }
    }
    /// A tab released over this window's strip (hub inbox payload).
    pub(super) fn receive_dock(&mut self, tab: TabSnapshot, point: [i32; 2]) {
        let (index, _) = self.ghost_slot_at(point);
        self.clear_ghost();
        if self.closing {
            return;
        }
        let inserted = self.insert_snapshot_tab(&tab, index);
        record(
            &self.diag,
            "tab_docked",
            &[
                ("index", &index.to_string()),
                ("count", &self.win.panes.tabs.len().to_string()),
                ("ok", if inserted { "true" } else { "false" }),
            ],
        );
        #[cfg(not(feature = "release"))]
        self.tab_state_event();
    }

    // ---- tear-off window (follower) ----

    fn follow_ended(&mut self, follow: &Follow, state: u8) {
        let applied = follow.applied.load(Ordering::Relaxed);
        let mean =
            follow.lag_sum_us.load(Ordering::Relaxed) as f64 / applied.max(1) as f64 / 1000.0;
        record(
            &self.diag,
            "tab_follow",
            &[
                (
                    "moves",
                    &follow.requests.load(Ordering::Relaxed).to_string(),
                ),
                ("applied", &applied.to_string()),
                ("lag_mean_ms", &format!("{mean:.3}")),
                (
                    "lag_max_ms",
                    &format!(
                        "{:.3}",
                        follow.lag_max_us.load(Ordering::Relaxed) as f64 / 1000.0
                    ),
                ),
                (
                    "result",
                    if state == DISCARD {
                        "discard"
                    } else {
                        "window"
                    },
                ),
            ],
        );
        if state == DISCARD {
            self.discard = true;
        } else {
            self.publish_strip();
        }
    }
    /// The source closes mid-drag: the tear-off window keeps the tab.
    pub(super) fn drag_window_closing(&mut self) {
        let _ = DRAGGER.compare_exchange(self.no, 0, Ordering::AcqRel, Ordering::Acquire);
        if let Some(torn) = self.tabs.drag.torn.take() {
            if let Some(h) = torn.follow.end(FINALIZE) {
                // SAFETY: payload-free post to the follower window.
                unsafe {
                    let _ = PostMessageW(h, WM_DRAG_END, WPARAM(FINALIZE as usize), LPARAM(0));
                }
            }
        }
        self.tabs.drag.drag = None;
    }
}

/// Window-procedure part (outside `APP` for every native call).
pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_FOLLOW => {
            let follow = follower().filter(|f| f.state() == DRAGGING);
            if let Some(follow) = follow {
                let (p, requested) = follow.take();
                // SAFETY: own window moved on its own thread, no APP borrow.
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND::default(),
                        p[0],
                        p[1],
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                follow.applied(requested);
            }
            Some(LRESULT(0))
        }
        WM_DRAG_ALPHA => {
            set_alpha(hwnd, wp.0.min(255) as u8);
            with_app(|a| changed(a, true));
            Some(LRESULT(0))
        }
        WM_DRAG_END => {
            let state = wp.0 as u8;
            if let Some(follow) = FOLLOWER.with(|f| f.borrow_mut().take()) {
                with_app(|a| a.follow_ended(&follow, state));
                if state == DISCARD {
                    post_close(hwnd);
                } else {
                    set_transitions(hwnd, false);
                    set_alpha(hwnd, 255);
                    with_app(|a| {
                        a.publish_strip();
                        changed(a, true);
                    });
                }
            }
            Some(LRESULT(0))
        }
        WM_DOCK_HOVER => {
            with_app(|a| a.dock_hover(wp.0, lp.0));
            Some(LRESULT(0))
        }
        WM_TIMER if wp.0 == TIMER_DOCK_GHOST => {
            with_app(App::ghost_tick);
            Some(LRESULT(0))
        }
        #[cfg(not(feature = "release"))]
        WM_TEST_DRAG => {
            test_drag(wp.0, lp.0);
            Some(LRESULT(0))
        }
        _ => None,
    }
}

/// Dev hook: the same controller calls as real input, fed with screen points.
#[cfg(not(feature = "release"))]
fn test_drag(wp: usize, lp: isize) {
    let screen = unpack(lp);
    let op = wp & 0xFF;
    with_app(|a| {
        record(
            &a.diag,
            "test_drag",
            &[
                ("op", &op.to_string()),
                ("x", &screen[0].to_string()),
                ("y", &screen[1].to_string()),
            ],
        );
        let p = a.screen_to_dip(screen);
        match op {
            1 => {
                let index = wp >> 8;
                if a.tabs.drag.drag.is_none() && index < a.win.panes.tabs.len() {
                    a.tab_request(TabRequest::Activate(index));
                    a.tabs.press = Some(StripHit::Tab(index));
                    a.tabs.press_at = p;
                    a.drag_press(index, p, screen, true);
                }
            }
            2 if a.tabs.drag.drag.as_ref().is_some_and(|d| d.simulated) => a.drag_motion(p, screen),
            3 if a.tabs.drag.drag.as_ref().is_some_and(|d| d.simulated) => a.drag_release(screen),
            4 => {
                a.drag_escape(true);
            }
            5 if a.tabs.drag.drag.as_ref().is_some_and(|d| d.simulated) => a.drag_capture_lost(),
            _ => {}
        }
    });
    run_effects();
}

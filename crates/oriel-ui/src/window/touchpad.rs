//! Main-window precision touchpad input. Direct Manipulation supplies the
//! motion and inertia. Callbacks queue samples and wake frames without App.
use super::*;
use crate::{
    pane::{progress::Panel, PaneState},
    views::{scroll::contains, ViewMode},
    workspace::{PaneId, TabId},
};
use std::{path::PathBuf, time::Instant};
use windows::Win32::{
    Graphics::DirectManipulation::*,
    System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    UI::Input::Pointer::GetPointerType,
};

pub(super) const TIMER: usize = 58;
/// One-shot start. Creating the viewport takes 5-10 ms, so it waits until the
/// window accepts keys and the GPU frame is up; until then (and whenever it
/// fails) Windows keeps sending the touchpad as wheel messages.
const TIMER_INIT: usize = 59;
const INIT_DELAY_MS: u32 = 1000;
const SIZE: i32 = 1000;
const IDENTITY: [f32; 3] = [1., 0., 0.];

enum Sample {
    Running(bool), // interrupted inertia
    Ready,
    Interaction(bool),
    Transform([f32; 3]), // uniform scale, tx, ty
}

enum Action {
    None,
    Pan([f32; 2]),
    Pinch(i32),
    End(Option<Gesture>, bool), // completed gesture and whether to reset the viewport
}

#[derive(Debug, PartialEq)]
enum Kind {
    Undecided,
    Scroll,
    Pinch,
}

struct Gesture {
    target: Target,
    kind: Kind,
    anchor: f64,
    discarded: bool,
    scrolled: bool,
    #[cfg(not(feature = "release"))]
    start: Instant,
    frames: u32,
    total: [f32; 2],
}

impl Gesture {
    fn motion(&mut self, [previous, x, y]: [f32; 3], [scale, tx, ty]: [f32; 3]) -> Action {
        if self.kind == Kind::Undecided {
            self.kind = if (scale - previous).abs() > 1e-5 * previous {
                Kind::Pinch
            } else if x != tx || y != ty {
                Kind::Scroll
            } else {
                return Action::None;
            };
        }
        self.frames = self.frames.saturating_add(1);
        if self.kind == Kind::Scroll {
            let delta = [tx - x, ty - y];
            self.total[0] += delta[0];
            self.total[1] += delta[1];
            if !self.discarded && delta != [0., 0.] {
                return Action::Pan(delta);
            }
        } else if !self.discarded {
            // Keep the unspent ratio, even when several notches arrive at once.
            let mut steps = 0;
            while f64::from(scale) >= self.anchor * 1.25 {
                self.anchor *= 1.25;
                steps += 1;
            }
            while f64::from(scale) <= self.anchor / 1.25 + self.anchor * 1e-7 {
                self.anchor /= 1.25;
                steps -= 1;
            }
            if steps != 0 {
                return Action::Pinch(steps);
            }
        }
        Action::None
    }
}

struct Stream {
    pending: Option<Target>,
    active: Option<Gesture>,
    last: [f32; 3],
    interacting: bool,
    touched: Option<Instant>,
    resetting: bool,
}
impl Default for Stream {
    fn default() -> Self {
        Self {
            pending: None,
            active: None,
            last: IDENTITY,
            interacting: false,
            touched: None,
            resetting: false,
        }
    }
}

impl Stream {
    fn contact(&mut self, target: Target) {
        self.touched = Some(Instant::now());
        self.pending = Some(target);
    }
    fn needs_frames(&self, now: Instant) -> bool {
        self.interacting
            || self
                .touched
                .is_some_and(|t| now.duration_since(t) < Duration::from_millis(300))
    }
    fn discard(&mut self) {
        self.pending = None;
        if let Some(g) = &mut self.active {
            g.discarded = true;
        }
    }
    fn begin(&mut self) {
        if self.active.is_none() {
            self.active = self.pending.take().map(|target| Gesture {
                target,
                kind: Kind::Undecided,
                anchor: self.last[0].into(),
                discarded: false,
                scrolled: false,
                #[cfg(not(feature = "release"))]
                start: Instant::now(),
                frames: 0,
                total: [0., 0.],
            });
        }
    }
    fn feed(&mut self, sample: Sample) -> Action {
        match sample {
            Sample::Interaction(active) => self.interacting = active,
            Sample::Running(interrupted) if !self.resetting => {
                // A new contact can arrive while the old inertia is still moving.
                let old = if interrupted {
                    self.active.take()
                } else {
                    None
                };
                self.begin();
                if old.is_some() {
                    return Action::End(old, false);
                }
            }
            Sample::Ready => {
                let reset = !self.resetting && self.last != IDENTITY;
                self.resetting = reset;
                self.last = IDENTITY;
                if self.pending.is_none() {
                    self.touched = None;
                }
                return Action::End(self.active.take(), reset);
            }
            Sample::Transform(next)
                if !self.resetting
                    && next != self.last
                    && next[0] > 0.
                    && next.iter().all(|v| v.is_finite()) =>
            {
                self.begin();
                let last = std::mem::replace(&mut self.last, next);
                if let Some(g) = &mut self.active {
                    return g.motion(last, next);
                }
            }
            _ => {}
        }
        Action::None
    }
}

fn mode(p: &PaneState) -> ViewMode {
    if p.log_page.open {
        ViewMode::ActionLog
    } else {
        p.location.mode().unwrap_or(p.views.mode)
    }
}

fn accepts(p: &PaneState, panel: &Panel, [x, y]: [f32; 2], scale: f32, modified: bool) -> bool {
    let (u, v) = (x / scale, y / scale);
    if modified
        || p.menu.is_open()
        || p.git_bar.open
        || p.rename.editor.is_some()
        || panel.hit(u, v).is_some()
    {
        return false;
    }
    match mode(p) {
        ViewMode::ActionLog => contains(p.log_page.list_rect(), u, v),
        ViewMode::Home => contains(p.home_page.rect, u, v),
        ViewMode::RecycleBin => contains(p.recycle.body(), u, v),
        // Pane::layout already removed Git bar, preview, splitter and filter.
        ViewMode::Details | ViewMode::List | ViewMode::MillerColumns => {
            p.views.active().in_body(x, y)
        }
        m => m.is_icon() && p.views.active().in_body(x, y),
    }
}

struct Target {
    pane: PaneId,
    tab: TabId,
    mode: ViewMode,
    folder: PathBuf,
    loading: Option<PathBuf>,
    column: Option<usize>,
    user_sort_revision: u64,
}
impl Target {
    fn new(p: &PaneState, tab: TabId, point: [f32; 2]) -> Self {
        let mode = mode(p);
        let column = if mode == ViewMode::MillerColumns {
            p.views.miller.touchpad_column(&p.model, point)
        } else {
            None
        };
        Self {
            pane: p.id,
            tab,
            mode,
            folder: p.navigation.current.clone(),
            loading: p.navigation.loading.clone(),
            column,
            user_sort_revision: p.user_sort_revision,
        }
    }
    fn matches(&self, p: &PaneState, tab: TabId) -> bool {
        self.pane == p.id
            && self.tab == tab
            && self.user_sort_revision == p.user_sort_revision
            && self.mode == mode(p)
            && self.folder == p.navigation.current
            && p.navigation
                .loading
                .as_ref()
                .is_none_or(|path| path == &self.folder || Some(path) == self.loading.as_ref())
            && self
                .column
                .is_none_or(|i| i < p.views.miller.column_count())
    }
}

impl App {
    fn touchpad_target(&self, point: POINT, modified: bool) -> Option<Target> {
        let xy = [point.x as f32, point.y as f32];
        let tab = self.win.panes.active_tab();
        if self.tool.is_some()
            || self.over_sidebar(point)
            || self.strip_blocked()
            || self.help.is_some()
            || self.palette.is_open()
            || self.nav_popup.popup.is_open()
            || popup::is_open()
            || workspaces::modal_open()
            || dialogs::hwnd().is_some()
            || self.remote_dialog_open()
            || self.over_shelf(xy)
            || tab.workspace.pane_ids().any(|id| {
                self.win
                    .panes
                    .get(id)
                    .is_some_and(|p| p.menu.is_open() || p.git_bar.open || p.bin.dialog_open)
            })
        {
            return None;
        }
        let p = self.win.panes.get(self.pane_at(point.x, point.y)?)?;
        accepts(
            p,
            &self.win.services.ops.panel,
            xy,
            self.g.dpi().max(96.) / 96.,
            modified,
        )
        .then(|| Target::new(p, tab.id, xy))
    }

    fn apply_touchpad(&mut self, gesture: &mut Gesture, action: Action) -> bool {
        let target = &mut gesture.target;
        let tab = self.win.panes.active_tab();
        if !tab.workspace.pane_ids().any(|id| id == target.pane)
            || !self
                .win
                .panes
                .get(target.pane)
                .is_some_and(|p| target.matches(p, tab.id))
        {
            return false;
        }
        self.with_pane_id(target.pane, |p, ctx| {
            match action {
                Action::Pan(delta) => {
                    if !p.touchpad_pan(ctx, target, delta) || gesture.scrolled {
                        return;
                    }
                    gesture.scrolled = true;
                    p.hide_tooltip(ctx);
                    p.clear_rename_error(ctx);
                }
                Action::Pinch(steps)
                    if p.s.location == crate::pane::special::Location::Folder
                        && !p.s.log_page.open =>
                {
                    p.hide_tooltip(ctx);
                    for _ in 0..steps.unsigned_abs() {
                        p.ctrl_wheel(ctx, steps > 0);
                    }
                    // Our own pinch may legitimately change view several times.
                    target.mode = p.s.views.mode;
                    target.column = None;
                }
                _ => {}
            }
        })
        .is_some()
    }
}

impl Pane<'_> {
    fn touchpad_pan(
        &mut self,
        ctx: &mut PaneContext<'_>,
        target: &Target,
        [dx, dy]: [f32; 2],
    ) -> bool {
        // Only these three special pages store offsets in DIPs.
        let step = if dy.abs() >= dx.abs() {
            dy * 96. / ctx.g.dpi().max(96.)
        } else {
            0.
        };
        match target.mode {
            ViewMode::ActionLog => {
                let page = &mut self.s.log_page;
                let before = page.scroll;
                page.scroll -= step;
                page.clamp_scroll();
                if page.scroll == before {
                    return false;
                }
                page.hover = None;
            }
            ViewMode::Home => {
                let page = &mut self.s.home_page;
                let before = page.scroll;
                page.scroll -= step;
                page.clamp_scroll();
                if page.scroll == before {
                    return false;
                }
                page.hover.clear();
                self.sync_home_timer(ctx);
            }
            ViewMode::RecycleBin => {
                let horizontal = dx.abs() > dy.abs();
                let step = if horizontal {
                    dx * 96. / ctx.g.dpi().max(96.)
                } else {
                    step
                };
                if !self.s.recycle.scroll_by(horizontal, -step) {
                    return false;
                }
            }
            _ => {
                if self.s.views.active().animating() {
                    platform::kill_timer(ctx.hwnd, browse::TIMER_SCROLL);
                }
                if !self
                    .s
                    .views
                    .touchpad(&self.s.model, target.column, [dx, dy])
                {
                    return false;
                }
                if self.s.marquee.phase() == crate::views::marquee::Phase::Active {
                    self.move_marquee(ctx, self.s.marquee.pointer);
                }
            }
        }
        ctx.changed(true);
        true
    }
}

// BEGIN / RUNNING can arrive outside Update after contact pacing expired.
// Even synchronous notifications during SetContact / ZoomToRect avoid App.
#[implement(
    IDirectManipulationViewportEventHandler,
    IDirectManipulationInteractionEventHandler
)]
struct Sink {
    hwnd: HWND,
    tx: mpsc::Sender<Sample>,
}
impl Sink {
    fn wake(&self, sample: Sample) {
        if self.tx.send(sample).is_ok() {
            platform::set_timer(self.hwnd, TIMER, 10);
        }
    }
}
impl IDirectManipulationViewportEventHandler_Impl for Sink_Impl {
    fn OnViewportStatusChanged(
        &self,
        _: Option<&IDirectManipulationViewport>,
        current: DIRECTMANIPULATION_STATUS,
        previous: DIRECTMANIPULATION_STATUS,
    ) -> Result<()> {
        if current != previous {
            match current {
                DIRECTMANIPULATION_RUNNING => {
                    self.wake(Sample::Running(previous == DIRECTMANIPULATION_INERTIA));
                }
                DIRECTMANIPULATION_READY => {
                    let _ = self.tx.send(Sample::Ready);
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn OnViewportUpdated(&self, _: Option<&IDirectManipulationViewport>) -> Result<()> {
        Ok(())
    }
    fn OnContentUpdated(
        &self,
        _: Option<&IDirectManipulationViewport>,
        content: Option<&IDirectManipulationContent>,
    ) -> Result<()> {
        if let Some(content) = content {
            let mut matrix = [0f32; 6];
            // SAFETY: callback owns a live content reference for this call and
            // the destination is the entire six-element affine transform.
            unsafe { content.GetContentTransform(&mut matrix)? };
            let _ = self
                .tx
                .send(Sample::Transform([matrix[0], matrix[4], matrix[5]]));
        }
        Ok(())
    }
}

impl IDirectManipulationInteractionEventHandler_Impl for Sink_Impl {
    fn OnInteraction(
        &self,
        _: Option<&IDirectManipulationViewport2>,
        kind: DIRECTMANIPULATION_INTERACTION_TYPE,
    ) -> Result<()> {
        match kind {
            DIRECTMANIPULATION_INTERACTION_BEGIN => self.wake(Sample::Interaction(true)),
            DIRECTMANIPULATION_INTERACTION_END => {
                let _ = self.tx.send(Sample::Interaction(false));
            }
            _ => {}
        }
        Ok(())
    }
}

struct Device {
    hwnd: HWND,
    manager: IDirectManipulationManager,
    updates: IDirectManipulationUpdateManager,
    viewport: IDirectManipulationViewport,
    cookie: Option<u32>,
    rx: mpsc::Receiver<Sample>,
    stream: RefCell<Stream>,
    updating: Cell<bool>,
}

impl Device {
    fn new(hwnd: HWND) -> Result<Self> {
        // SAFETY: the main HWND belongs to this OLE-initialized UI thread.
        // All three COM references stay on that thread until WM_DESTROY.
        let (manager, updates, viewport) = unsafe {
            let manager: IDirectManipulationManager =
                CoCreateInstance(&DirectManipulationManager, None, CLSCTX_INPROC_SERVER)?;
            let updates = manager.GetUpdateManager()?;
            let viewport = manager.CreateViewport(None, hwnd)?;
            (manager, updates, viewport)
        };
        let (tx, rx) = mpsc::channel();
        let sink: IDirectManipulationViewportEventHandler = Sink { hwnd, tx }.into();
        let mut device = Self {
            hwnd,
            manager,
            updates,
            viewport,
            cookie: None,
            rx,
            stream: RefCell::default(),
            updating: Cell::new(false),
        };
        let config = DIRECTMANIPULATION_CONFIGURATION_INTERACTION
            | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_X
            | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_Y
            | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_INERTIA
            | DIRECTMANIPULATION_CONFIGURATION_RAILS_X
            | DIRECTMANIPULATION_CONFIGURATION_RAILS_Y
            | DIRECTMANIPULATION_CONFIGURATION_SCALING;
        let options = DIRECTMANIPULATION_VIEWPORT_OPTIONS_MANUALUPDATE
            | DIRECTMANIPULATION_VIEWPORT_OPTIONS_DISABLEPIXELSNAPPING;
        // SAFETY: live apartment-local objects, fixed rectangle copied by the
        // viewport. AddEventHandler retains the sink until cookie removal.
        unsafe {
            device.viewport.ActivateConfiguration(config)?;
            device.viewport.SetViewportOptions(options)?;
            device.viewport.SetViewportRect(&RECT {
                right: SIZE,
                bottom: SIZE,
                ..Default::default()
            })?;
            device.manager.Activate(hwnd)?;
            device.viewport.Enable()?;
            device.cookie = Some(device.viewport.AddEventHandler(hwnd, &sink)?);
        }
        device.update()?;
        // Initial READY describes the empty viewport, before the first contact.
        for _ in device.rx.try_iter() {}
        Ok(device)
    }
    fn update(&self) -> Result<()> {
        // SAFETY: manual viewport on its owning thread, no App borrow.
        unsafe { self.updates.Update(None) }
    }
    fn moving(&self) -> Result<bool> {
        // SAFETY: the viewport is live on this UI thread.
        let status = unsafe { self.viewport.GetStatus()? };
        Ok(matches!(
            status,
            DIRECTMANIPULATION_RUNNING | DIRECTMANIPULATION_INERTIA
        ))
    }
    fn reset(&self) -> Result<()> {
        // SAFETY: same live viewport and bounds as initialization. Notifications
        // from the non-animated reset go to the queue, outside App.
        unsafe {
            self.viewport
                .ZoomToRect(0., 0., SIZE as f32, SIZE as f32, false)
        }
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: teardown on initialization failure or before the owning
        // HWND leaves WM_DESTROY. No callback has a reference to this object.
        unsafe {
            if let Some(cookie) = self.cookie.take() {
                let _ = self.viewport.RemoveEventHandler(cookie);
            }
            let _ = self.viewport.Stop();
            let _ = self.viewport.Abandon();
            let _ = self.manager.Deactivate(self.hwnd);
        }
    }
}

// One main window per UI thread. Clone the Rc before any COM call so a
// synchronous window message never encounters a borrowed device slot.
thread_local! {
    static DEVICE: RefCell<Option<Rc<Device>>> = const { RefCell::new(None) };
}

fn device() -> Option<Rc<Device>> {
    DEVICE.with(|slot| slot.try_borrow().ok()?.clone())
}

#[cfg(not(feature = "release"))]
fn log(message: &str) {
    with_app(|app| {
        if let Ok(mut d) = app.diag.try_borrow_mut() {
            let _ = d.log.info(message);
        }
    });
}

fn ended(g: Gesture) {
    #[cfg(not(feature = "release"))]
    log(&format!(
        "touchpad {:?} dx={:.2} dy={:.2} frames={} ms={} discarded={}",
        g.kind,
        g.total[0],
        g.total[1],
        g.frames,
        g.start.elapsed().as_millis(),
        g.discarded
    ));
    #[cfg(feature = "release")]
    let _ = g;
}

pub(super) fn schedule(hwnd: HWND) {
    if platform::set_timer(hwnd, TIMER_INIT, INIT_DELAY_MS) == 0 {
        init(hwnd);
    }
}

/// `WM_TIMER`: true when the id belongs to this module.
pub(super) fn timer(hwnd: HWND, id: usize) -> bool {
    match id {
        TIMER => tick(hwnd),
        TIMER_INIT => {
            platform::kill_timer(hwnd, TIMER_INIT);
            if device().is_none() {
                init(hwnd);
            }
        }
        _ => return false,
    }
    true
}

fn init(hwnd: HWND) {
    #[cfg(not(feature = "release"))]
    let start = Instant::now();
    match Device::new(hwnd) {
        Ok(d) => {
            DEVICE.with(|slot| slot.replace(Some(Rc::new(d))));
            #[cfg(not(feature = "release"))]
            log(&format!(
                "touchpad created ms={:.2}",
                start.elapsed().as_secs_f64() * 1000.
            ));
        }
        Err(e) => {
            // A callback can arm pacing during a failed initial Update.
            platform::kill_timer(hwnd, TIMER);
            with_app(|app| error(&app.diag, &format!("touchpad create: {e}"))).unwrap_or_default()
        }
    }
}

pub(super) fn discard() {
    if let Some(d) = device() {
        if let Ok(mut stream) = d.stream.try_borrow_mut() {
            stream.discard();
        }
    }
}

pub(super) fn destroy(hwnd: HWND) {
    platform::kill_timer(hwnd, TIMER_INIT);
    let removed = DEVICE.with(|slot| slot.take());
    if let Some(d) = removed {
        platform::kill_timer(hwnd, TIMER);
        if let Ok(mut stream) = d.stream.try_borrow_mut() {
            stream.discard();
            if let Some(g) = stream.active.take() {
                ended(g);
            }
        }
    }
}

pub(super) fn hit_test(hwnd: HWND, wp: WPARAM) {
    let Some(d) = device() else { return };
    let id = (wp.0 & 0xffff) as u32;
    let mut kind = POINTER_INPUT_TYPE::default();
    let mut point = POINT::default();
    // SAFETY: query this message's pointer and the cursor without moving it.
    // Touchpad contacts use the cursor location, in client physical pixels.
    let modified = unsafe {
        if GetPointerType(id, &mut kind).is_err()
            || kind != PT_TOUCHPAD
            || !IsWindowEnabled(hwnd).as_bool()
            || GetCursorPos(&mut point).is_err()
            || !ScreenToClient(hwnd, &mut point).as_bool()
        {
            return;
        }
        [VK_CONTROL, VK_MENU, VK_SHIFT]
            .iter()
            .any(|k| GetKeyState(k.0 as i32) < 0)
    };
    let Some(target) = with_app(|app| app.touchpad_target(point, modified)).flatten() else {
        return;
    };
    // Arm before claiming the pointer. If both pacing and SetTimer fail,
    // leave Windows free to synthesize wheel messages.
    if platform::set_timer(hwnd, TIMER, 10) == 0 {
        return;
    }
    // SAFETY: verified touchpad pointer for this viewport's HWND, no App borrow.
    if unsafe { d.viewport.SetContact(id) }.is_ok() {
        if let Ok(mut stream) = d.stream.try_borrow_mut() {
            stream.contact(target);
        }
    }
}

impl Device {
    fn frame(&self) -> Result<bool> {
        self.update()?;
        for sample in self.rx.try_iter() {
            let Ok(mut stream) = self.stream.try_borrow_mut() else {
                continue;
            };
            match stream.feed(sample) {
                Action::End(gesture, reset) => {
                    drop(stream);
                    if let Some(g) = gesture {
                        ended(g);
                    }
                    if reset {
                        self.reset()?;
                        self.update()?;
                    }
                }
                Action::None => {}
                action => {
                    if let Some(g) = &mut stream.active {
                        if with_app(|app| app.apply_touchpad(g, action)) != Some(true) {
                            g.discarded = true;
                        }
                    }
                }
            }
        }
        let moving = self.moving()?;
        let Ok(mut stream) = self.stream.try_borrow_mut() else {
            return Ok(true);
        };
        if !moving {
            // A nonanimated identity reset can finish without another callback.
            stream.resetting = false;
        }
        Ok(moving || stream.needs_frames(Instant::now()))
    }
}

fn tick(hwnd: HWND) {
    let Some(d) = device() else { return };
    if APP.with(|slot| slot.try_borrow().is_err()) || d.updating.replace(true) {
        return;
    }
    let result = d.frame();
    d.updating.set(false);
    match result {
        Ok(true) => {}
        Ok(false) => platform::kill_timer(hwnd, TIMER),
        Err(e) => {
            destroy(hwnd);
            with_app(|app| error(&app.diag, &format!("touchpad update: {e}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: u32) -> Target {
        Target {
            pane: PaneId(id),
            tab: TabId(1),
            mode: ViewMode::Details,
            folder: "D:/test".into(),
            loading: None,
            column: None,
            user_sort_revision: 0,
        }
    }

    fn started() -> Stream {
        let mut s = Stream::default();
        s.contact(target(1));
        s.feed(Sample::Running(false));
        s
    }

    #[test]
    fn raw_pixels_lock_scroll_and_ready_reset_cannot_scroll_back() {
        let mut s = started();
        assert!(matches!(
            s.feed(Sample::Transform([1., -0.25, 2.])),
            Action::Pan([-0.25, 2.])
        ));
        assert!(matches!(
            s.feed(Sample::Transform([1.5, -7., 4.])),
            Action::Pan([-6.75, 2.])
        ));
        assert!(matches!(s.feed(Sample::Ready), Action::End(Some(_), true)));
        s.feed(Sample::Running(false));
        assert!(matches!(s.feed(Sample::Transform(IDENTITY)), Action::None));
        assert!(matches!(s.feed(Sample::Ready), Action::End(None, false)));
        assert!(!s.needs_frames(Instant::now()));
    }

    #[test]
    fn pinch_uses_cumulative_ratio_and_ignores_center_translation() {
        let mut s = started();
        assert!(matches!(
            s.feed(Sample::Transform([1.1, 8., 9.])),
            Action::None
        ));
        assert!(matches!(
            s.feed(Sample::Transform([1.25, 10., 9.])),
            Action::Pinch(1)
        ));
        assert!(matches!(
            s.feed(Sample::Transform([1.953125, 11., 9.])),
            Action::Pinch(2)
        ));
        assert!(matches!(
            s.feed(Sample::Transform([1., 50., 40.])),
            Action::Pinch(-3)
        ));
        assert!(matches!(
            s.feed(Sample::Transform([0.8, 0., 0.])),
            Action::Pinch(-1)
        ));
    }

    #[test]
    fn inertia_keeps_old_target_until_running_and_discards_without_losing_baseline() {
        let mut s = started();
        s.feed(Sample::Transform([1., 2., 5.]));
        s.discard();
        assert!(matches!(
            s.feed(Sample::Transform([1., 2., 9.])),
            Action::None
        ));
        s.contact(target(2));
        assert_eq!(s.active.as_ref().unwrap().target.pane, PaneId(1));
        let Action::End(Some(old), false) = s.feed(Sample::Running(true)) else {
            panic!()
        };
        assert!(old.discarded);
        assert_eq!(s.active.as_ref().unwrap().target.pane, PaneId(2));
        assert!(matches!(
            s.feed(Sample::Transform([1., 2., 8.])),
            Action::Pan([0., -1.])
        ));
    }

    #[test]
    fn contact_starts_frames_before_running_and_interaction_keeps_them_alive() {
        let mut s = Stream::default();
        s.contact(target(1));
        assert!(s.needs_frames(Instant::now()));
        let later = Instant::now() + Duration::from_millis(301);
        assert!(!s.needs_frames(later));
        s.feed(Sample::Interaction(true));
        assert!(s.needs_frames(later));
        s.feed(Sample::Interaction(false));
        assert!(!s.needs_frames(later));
    }

    #[cfg(not(feature = "release"))]
    fn details_pane() -> PaneState {
        let load = browse::StartupLoad {
            loader: oriel_fs::FolderLoader::new(|_| {}).unwrap(),
            results: mpsc::channel().1,
            wake: browse::Wake::default(),
            generation: 0,
            path: "D:/test".into(),
            initial_error: None,
            fallback: None,
        };
        startup::make_pane(
            Some(ViewMode::Details),
            &Settings::default(),
            load,
            Arc::default(),
        )
    }

    #[cfg(not(feature = "release"))]
    #[test]
    fn target_survives_refresh_and_existing_load_but_not_new_navigation() {
        use crate::pane::navigation::NavigationKind;
        let mut p = details_pane();
        let tab = TabId(1);
        let locked = Target::new(&p, tab, [0.; 2]);
        let folder = p.navigation.current.clone();
        assert!(p
            .navigation
            .request(folder.clone(), NavigationKind::Refresh, None));
        assert!(locked.matches(&p, tab));
        let refreshing = Target::new(&p, tab, [0.; 2]);
        assert!(p.navigation.commit(folder).is_some());
        assert!(refreshing.matches(&p, tab));
        let other = PathBuf::from("D:/other");
        assert!(p
            .navigation
            .request(other.clone(), NavigationKind::New, None));
        assert!(!locked.matches(&p, tab));
        let pending = Target::new(&p, tab, [0.; 2]);
        assert!(pending.matches(&p, tab));
        assert!(p
            .navigation
            .request("D:/third".into(), NavigationKind::New, None));
        assert!(!pending.matches(&p, tab));
        p.navigation.fail();
        assert!(pending.matches(&p, tab));
        assert!(p
            .navigation
            .request(other.clone(), NavigationKind::New, None));
        assert!(p.navigation.commit(other).is_some());
        assert!(!pending.matches(&p, tab));
    }

    #[cfg(not(feature = "release"))]
    #[test]
    fn target_rejects_inertia_after_a_user_sort_only_for_its_pane() {
        let mut p = details_pane();
        let tab = TabId(1);
        let target = Target::new(&p, tab, [0.; 2]);
        p.model.resort();
        assert!(target.matches(&p, tab));
        p.user_sort_revision += 1;
        assert!(!target.matches(&p, tab));
        assert!(Target::new(&p, tab, [0.; 2]).matches(&p, tab));
    }

    #[cfg(not(feature = "release"))]
    #[test]
    fn content_only_excludes_modifiers_menu_preview_and_progress() {
        let mut p = details_pane();
        let mut panel = Panel::default();
        // The area to the right of the list (x >= 900) belongs to the preview.
        let body = [100., 80., 900., 600.];
        p.views.active_mut().layout(&p.model, body, 96, p.metrics);
        let point = [200., 200.];
        assert!(accepts(&p, &panel, point, 1., false));
        assert!(!accepts(&p, &panel, point, 1., true));
        assert!(!accepts(&p, &panel, [960., 200.], 1., false));
        let locked = Target::new(&p, TabId(1), point);
        assert!(locked.matches(&p, TabId(1)));
        assert!(!locked.matches(&p, TabId(2)));
        p.menu
            .open_header(point, [1200., 640.], &[], crate::pane::group::GroupBy::None);
        assert!(!accepts(&p, &panel, point, 1., false));
        p.menu.close();
        panel.show_demo(&crate::strings::EN);
        panel.area = body;
        let [_, _, r, b] = panel.rect().unwrap();
        assert!(!accepts(&p, &panel, [r - 10., b - 10.], 1., false));
        p.views.set_mode(ViewMode::List);
        assert!(!locked.matches(&p, TabId(1)));
        p.views.set_mode(ViewMode::Details);
        p.navigation.current.push("another");
        assert!(!locked.matches(&p, TabId(1)));
    }

    fn hidden_window() -> HWND {
        // SAFETY: this test thread owns the STA until all interfaces are released.
        unsafe { OleInitialize(None).unwrap() };
        // SAFETY: system class, no parent, never shown or activated.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("DM test"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                400,
                400,
                HWND::default(),
                HMENU::default(),
                HINSTANCE::default(),
                None,
            )
            .unwrap()
        }
    }

    #[test]
    fn deferred_start_creates_one_viewport_and_destroy_cancels_it() {
        let hwnd = hidden_window();
        schedule(hwnd);
        assert!(device().is_none(), "window creation does not pay for it");
        destroy(hwnd);
        // SAFETY: KillTimer on this test's own window; an error means none is set.
        assert!(unsafe { KillTimer(hwnd, TIMER_INIT) }.is_err());

        schedule(hwnd);
        assert!(timer(hwnd, TIMER_INIT));
        let first = device().unwrap();
        // SAFETY: as above, the start timer is one-shot.
        assert!(unsafe { KillTimer(hwnd, TIMER_INIT) }.is_err());
        assert!(timer(hwnd, TIMER_INIT));
        assert!(Rc::ptr_eq(&first, &device().unwrap()));
        assert!(!timer(hwnd, browse::TIMER_SCROLL));
        drop(first);
        destroy(hwnd);
        assert!(device().is_none());
        frame_pump::forget(hwnd);
        // SAFETY: this test owns the hidden window and initialized OLE.
        unsafe {
            DestroyWindow(hwnd).unwrap();
            OleUninitialize();
        }
    }

    #[test]
    fn late_begin_and_running_restart_frames_and_end_returns_to_idle() {
        let hwnd = hidden_window();
        let mut d = Device::new(hwnd).unwrap();
        let (tx, rx) = mpsc::channel();
        d.rx = rx;
        let sink: IDirectManipulationInteractionEventHandler = Sink { hwnd, tx }.into();
        let status: IDirectManipulationViewportEventHandler = sink.cast().unwrap();
        DEVICE.with(|slot| slot.replace(Some(Rc::new(d))));
        platform::kill_timer(hwnd, TIMER);
        assert!(frame_pump::due(hwnd).as_slice().is_empty());
        // SAFETY: call our local sink on the owning STA. Neither callback
        // dereferences the optional viewport or injects pointer input.
        unsafe {
            sink.OnInteraction(None, DIRECTMANIPULATION_INTERACTION_BEGIN)
                .unwrap();
            assert_eq!(frame_pump::due(hwnd).as_slice(), &[TIMER]);
            tick(hwnd);
            assert_eq!(frame_pump::due(hwnd).as_slice(), &[TIMER]);
            sink.OnInteraction(None, DIRECTMANIPULATION_INTERACTION_END)
                .unwrap();
            tick(hwnd);
            assert!(frame_pump::due(hwnd).as_slice().is_empty());
            status
                .OnViewportStatusChanged(None, DIRECTMANIPULATION_RUNNING, DIRECTMANIPULATION_READY)
                .unwrap();
            assert_eq!(frame_pump::due(hwnd).as_slice(), &[TIMER]);
            status
                .OnViewportStatusChanged(None, DIRECTMANIPULATION_READY, DIRECTMANIPULATION_RUNNING)
                .unwrap();
        }
        tick(hwnd);
        assert!(frame_pump::due(hwnd).as_slice().is_empty());
        destroy(hwnd);
        frame_pump::forget(hwnd);
        drop((status, sink));
        // SAFETY: this test owns the hidden window and initialized OLE.
        unsafe {
            DestroyWindow(hwnd).unwrap();
            OleUninitialize();
        }
    }

    #[test]
    fn hidden_window_manual_update_and_teardown() {
        let hwnd = hidden_window();
        let device = Device::new(hwnd).unwrap();
        device.update().unwrap();
        // SAFETY: drive only this hidden test viewport, without injecting input.
        unsafe {
            device
                .viewport
                .ZoomToRect(100., 100., 900., 900., true)
                .unwrap()
        };
        let start = Instant::now();
        let mut transformed = None;
        while start.elapsed() < Duration::from_secs(2) {
            // SAFETY: pump only the test STA's queue, including notifications
            // posted by Direct Manipulation to its private message window.
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            device.update().unwrap();
            transformed = device.rx.try_iter().find_map(|sample| match sample {
                Sample::Transform(matrix) if matrix != IDENTITY => Some(matrix),
                _ => None,
            });
            if transformed.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(device);
        platform::kill_timer(hwnd, TIMER);
        frame_pump::forget(hwnd);
        // SAFETY: release this test's own hidden HWND and balance OleInitialize.
        unsafe {
            DestroyWindow(hwnd).unwrap();
            OleUninitialize();
        }
        assert!(
            transformed.is_some_and(|[scale, x, y]| scale > 1. && x < 0. && y < 0.),
            "unexpected animated transform: {transformed:?}"
        );
    }
}

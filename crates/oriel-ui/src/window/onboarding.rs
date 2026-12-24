//! M9.11 native onboarding. WM_APP + 93 wakes owned hub inboxes on the
//! tool threads; timer 49 runs only during
//! finite page/demo animations. WS_POPUP, independent thread, no native owner/child ids.
#[path = "uia/onboarding.rs"]
mod accessibility;
mod animation;
#[cfg(not(feature = "release"))]
mod hooks;
mod model;
mod pages;
use super::*;
use crate::controls::Key;
pub(super) use accessibility::{accessibility_access, accessibility_busy, accessibility_ready};
#[cfg(not(feature = "release"))]
pub(super) use hooks::test_hook;
use model::{Action, Navigation, Outcome, Transition, PAGES};
use oriel_core::{json::Value, settings::SettingsStore};
use pages::{Scene, Target};
use std::time::Instant;

pub(super) const WM_ONBOARDING: u32 = WM_APP + 93;
const TIMER_TRANSITION: usize = 49;
const NAV_HEIGHT: f32 = 72.;
/// Longest the opening demo waits for the GPU target / product icon before it
/// starts anyway (software frames of the full popup cost 25-35 ms at 150 %).
const DEMO_HOLD_CAP: std::time::Duration = std::time::Duration::from_millis(250);
thread_local! {
    pub(super) static THREAD: Cell<bool> = const { Cell::new(false) };
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy)]
pub(super) enum Reason {
    FirstRun,
    Replay,
    #[cfg(not(feature = "release"))]
    Hook,
}
impl Reason {
    fn name(self) -> &'static str {
        match self {
            Self::FirstRun => "first_run",
            Self::Replay => "replay",
            #[cfg(not(feature = "release"))]
            Self::Hook => "hook",
        }
    }
}
pub(super) enum Message {
    Open {
        reason: Reason,
        started: Instant,
    },
    LegacyDetected(bool),
    Artwork(Option<crate::controls::ControlImage>),
    Prepare,
    AnimationsChanged,
    #[cfg(not(feature = "release"))]
    Hook(hooks::Op),
}

// Set once, only by the eligible first-run primary. Never wait on a UI thread.
use std::sync::{Condvar, Mutex, OnceLock};
static FIRST_RENDERER: OnceLock<(Mutex<bool>, Condvar)> = OnceLock::new();

pub(super) fn cancel_renderer_wait() {
    if let Some((ready, signal)) = FIRST_RENDERER.get() {
        let _guard = ready.lock().unwrap_or_else(|e| e.into_inner());
        signal.notify_one();
    }
}

pub(super) fn wait_for_renderer(frame: Instant, window: &AtomicIsize) -> bool {
    let Some((ready, signal)) = FIRST_RENDERER.get() else {
        return true;
    };
    let remaining = Duration::from_millis(150).saturating_sub(frame.elapsed());
    let (ready, _) = signal
        .wait_timeout_while(
            ready.lock().unwrap_or_else(|e| e.into_inner()),
            remaining,
            |ready| !*ready && window.load(Ordering::Acquire) != 0,
        )
        .unwrap_or_else(|e| e.into_inner());
    *ready
}

/// Called after the primary's successful first frame and ShowWindow. Eligibility
/// uses the existing snapshot; the hub starts the tool without another UI turn.
pub(super) fn schedule_first_run(hwnd: HWND, started: Instant) {
    let eligible = with_app(|a| {
        let kind = a.tool.map_or(registry::Kind::Main, registry::Kind::Tool);
        !a.closing
            && a.first_frame
            && model::should_open(
                a.no == 1,
                kind,
                a.settings.get_bool("OnboardingCompleted").unwrap_or(false),
                a.settings.get_bool("OnboardingDisabled").unwrap_or(false),
            )
            && !suppressed()
    })
    .unwrap_or(false);
    if eligible {
        #[cfg(not(feature = "release"))]
        with_app(|a| {
            record(
                &a.diag,
                "onboarding_request",
                &[
                    ("reason", "first_run"),
                    (
                        "queue_ms",
                        &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.),
                    ),
                ],
            )
        });
        FIRST_RENDERER.get_or_init(|| (Mutex::new(false), Condvar::new()));
        hub::open_onboarding(hwnd, Reason::FirstRun, started);
    }
}
fn suppressed() -> bool {
    #[cfg(not(feature = "release"))]
    {
        std::env::var("ORIEL_NO_ONBOARDING").as_deref() == Ok("1")
    }
    #[cfg(feature = "release")]
    {
        false
    }
}
pub(super) fn animations_changed() {
    if let Some(entry) = hub::tool_entry(registry::ToolKind::Onboarding) {
        hub::onboarding_message(entry.no, Message::AnimationsChanged);
    }
}
fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut s| s.as_mut().map(f))
    })
}

struct FrameTimes {
    samples: [f64; 512],
    frames: usize,
    max: f64,
    first: f64,
    software: usize,
}
impl Default for FrameTimes {
    fn default() -> Self {
        Self {
            samples: [0.; 512],
            frames: 0,
            max: 0.,
            first: 0.,
            software: 0,
        }
    }
}
impl FrameTimes {
    fn push(&mut self, ms: f64) {
        if self.frames == 0 {
            self.first = ms;
        }
        self.samples[self.frames % self.samples.len()] = ms;
        self.frames += 1;
        self.max = self.max.max(ms);
    }
    fn p95(&mut self) -> f64 {
        let n = self.frames.min(self.samples.len());
        if n == 0 {
            return 0.;
        }
        self.samples[..n].sort_unstable_by(f64::total_cmp);
        self.samples[(n * 95).div_ceil(100).saturating_sub(1)]
    }
}
struct State {
    hwnd: HWND,
    no: registry::WindowNo,
    requested_by: isize,
    main_thread: u32,
    g: Gfx,
    engine: TextEngine,
    diag: SharedDiagnostics,
    store: SettingsStore,
    settings: Settings,
    palette: Arc<crate::theme::PaletteSnapshot>,
    font_generation: u64,
    icons: appearance_assets::ProductIcons,
    image: Option<crate::controls::ControlImage>,
    gpu: Option<GpuReceiver>,
    /// GPU init was requested and has not answered yet (cleared on WM_APP_GPU
    /// or when the request could not be spawned).
    gpu_pending: bool,
    artwork_ready: bool,
    legacy: bool,
    /// The opening demo is held at its first frame until the GPU target and the
    /// product icon are ready (cap `DEMO_HOLD_CAP`).
    hold: Option<Instant>,
    /// Pages already drawn once on the current GPU device (glyph / geometry
    /// realisation done), so their first transition frame is not cold.
    warmed: [bool; PAGES],
    /// Open breakdown (ms since the request): thread start, window, renderer, page 0.
    open_marks: [f64; 4],
    /// Whether the current transition's target page was warm when it started.
    transition_warm: bool,
    slot: Arc<AtomicIsize>,
    nav: Navigation,
    transition: Transition,
    transition_event: Option<(usize, usize, Instant)>,
    frame_times: FrameTimes,
    demos: [animation::Demo; PAGES],
    demo_times: [FrameTimes; PAGES],
    demo_pending: [bool; PAGES],
    timer_running: bool,
    pages: Vec<Scene>,
    prepared: [bool; PAGES],
    prepare_pending: bool,
    bar: Scene,
    width: f32,
    height: f32,
    scroll: [f32; PAGES],
    focus: Option<Target>,
    keyboard: bool,
    hover: Option<Target>,
    pressed: Option<Target>,
    default_fm: bool,
    pending_open: Vec<(Reason, Instant)>,
    painted: bool,
    dirty: bool,
    closing: bool,
    hidden_for_exit: bool,
    epoch: Instant,
}
impl State {
    fn now(&self) -> u64 {
        self.epoch.elapsed().as_millis().min(u64::MAX as u128) as u64
    }
    fn viewport(&self) -> f32 {
        (self.height - NAV_HEIGHT).max(1.)
    }
    fn rebuild(&mut self) -> Result<()> {
        language::initialize(&self.settings);
        let assets = appearance_assets::prepare_tool(
            &self.settings,
            &mut self.engine,
            self.font_generation,
        )?;
        self.font_generation = assets.font_generation;
        if self.painted {
            self.icons.apply(self.hwnd, assets.product);
        }
        let size = client_size(self.hwnd);
        let scale = self.g.dpi().max(96.) / 96.;
        self.width = (size.0 as f32 / scale).max(1.);
        self.height = (size.1 as f32 / scale).max(1.);
        self.pages = (0..PAGES).map(|_| Scene::default()).collect();
        self.prepared = [false; PAGES];
        self.warmed = [false; PAGES];
        self.prepare_page(self.nav.page, "current")?;
        for page in 0..PAGES {
            if self.transition.poses[page].opacity > 0. {
                self.prepare_page(page, "visible")?;
            }
        }
        self.rebuild_bar();
        if self.painted {
            self.queue_prepare();
        }
        self.dirty = true;
        Ok(())
    }
    fn prepare_page(&mut self, page: usize, via: &str) -> Result<()> {
        if self.prepared[page] {
            return Ok(());
        }
        let started = Instant::now();
        let level = oriel_core::view_mode::Metrics::from_settings(&self.settings).level() as f32;
        // Only the shortcuts page needs disk-backed binding conversion.
        let bindings = if page == 5 {
            crate::command::Bindings::load(&mut self.settings.clone()).0
        } else {
            crate::command::Bindings::default()
        };
        self.pages[page] = pages::build(
            &self.engine,
            page,
            [self.width, self.viewport()],
            level,
            self.palette.palette,
            &self.settings,
            &bindings,
            self.legacy,
        )?;
        self.prepared[page] = true;
        if let Some(widget) = self
            .pages
            .get_mut(4)
            .and_then(|p| p.widgets.iter_mut().find(|w| w.target == Target::DefaultFM))
        {
            widget.control.kind = crate::controls::Kind::Toggle(self.default_fm);
        }
        self.scroll[page] =
            self.scroll[page].clamp(0., self.pages[page].max_scroll(self.viewport()));
        record(
            &self.diag,
            "onboarding_build",
            &[
                ("page", &page.to_string()),
                ("via", via),
                (
                    "ms",
                    &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.),
                ),
            ],
        );
        Ok(())
    }
    fn queue_prepare(&mut self) {
        if !self.prepare_pending && self.prepared.contains(&false) && !self.closing {
            self.prepare_pending = true;
            hub::onboarding_message(self.no, Message::Prepare);
        }
    }
    fn rebuild_bar(&mut self) {
        let level = oriel_core::view_mode::Metrics::from_settings(&self.settings).level() as f32;
        match pages::navigation(
            &self.engine,
            self.width,
            self.viewport(),
            self.nav.page,
            level,
        ) {
            Ok(bar) => self.bar = bar,
            Err(e) => error(&self.diag, &format!("onboarding navigation: {e}")),
        }
    }
    fn timer(&mut self) {
        let running =
            (self.transition.running || self.demos[self.nav.page].running) && !self.closing;
        if running == self.timer_running {
            return;
        }
        self.timer_running = running;
        // SAFETY: only this UI thread owns timer 49; no periodic idle timer.
        unsafe {
            if running {
                SetTimer(self.hwnd, TIMER_TRANSITION, 16, None);
            } else {
                let _ = KillTimer(self.hwnd, TIMER_TRANSITION);
            }
        }
    }
    /// Animating = a page transition or the current page's demo is still running.
    fn animating(&self) -> bool {
        self.transition.running || self.demos[self.nav.page].running
    }
    /// Idle, on the GPU target, every timing report flushed: the next prepared
    /// page that has never been drawn on this device.
    fn warm_candidate(&self) -> Option<usize> {
        if self.closing
            || !self.g.is_gpu()
            || self.hold.is_some()
            || self.animating()
            || self.transition_event.is_some()
            || self.demo_pending[self.nav.page]
        {
            return None;
        }
        (0..PAGES).find(|&p| p != self.nav.page && self.prepared[p] && !self.warmed[p])
    }
    fn animate(&mut self) {
        let now = self.now();
        let enabled = appearance::animations_enabled(&self.settings);
        if let Some(since) = self.hold {
            let waiting = (self.gpu_pending && !self.g.is_gpu()) || !self.artwork_ready;
            let page = self.nav.page;
            if enabled && waiting && since.elapsed() < DEMO_HOLD_CAP {
                // Keep the first frame (already presented); no repaint while held.
                self.demos[page].rebase(now);
                self.timer();
                return;
            }
            self.hold = None;
            self.demos[page].rebase(now);
            // The held frame was the opening Present (`onboarding_open`), not a
            // demo frame: time only the frames of the animation itself.
            self.demo_times[page] = FrameTimes::default();
        }
        self.transition.tick(now, enabled);
        for (page, demo) in self.demos.iter_mut().enumerate() {
            if page == self.nav.page || self.transition.poses[page].opacity > 0. {
                demo.tick(now, enabled);
            }
        }
        self.timer();
        self.dirty = true;
    }
    fn report_demo(&mut self, page: usize, settled: bool) {
        if !self.demo_pending[page] {
            return;
        }
        self.demo_pending[page] = false;
        let stats = &mut self.demo_times[page];
        let p95 = stats.p95();
        record(
            &self.diag,
            "onboarding_anim",
            &[
                ("page", &page.to_string()),
                ("frames", &stats.frames.to_string()),
                ("max_ms", &format!("{:.3}", stats.max)),
                ("p95_ms", &format!("{p95:.3}")),
                ("first_ms", &format!("{:.3}", stats.first)),
                ("software_frames", &stats.software.to_string()),
                ("settled", &settled.to_string()),
            ],
        );
    }
    fn navigate(&mut self, action: Action) {
        match self.nav.apply(action) {
            Outcome::None => (),
            Outcome::Finish => self.finish(if action == Action::Escape {
                "esc"
            } else {
                "done"
            }),
            Outcome::Page { from, to } => {
                if let Err(e) = self.prepare_page(to, "navigation") {
                    self.nav.page = from;
                    error(&self.diag, &format!("onboarding page: {e}"));
                    return;
                }
                self.hold = None;
                self.report_demo(from, !self.demos[from].running);
                self.demos[to] = animation::Demo::enter(
                    to,
                    self.now(),
                    appearance::animations_enabled(&self.settings),
                );
                self.demo_times[to] = FrameTimes::default();
                self.demo_pending[to] = true;
                self.transition.navigate(
                    from,
                    to,
                    self.now(),
                    appearance::animations_enabled(&self.settings),
                );
                self.transition_event = Some((from, to, Instant::now()));
                self.transition_warm = self.warmed[to];
                self.frame_times = FrameTimes::default();
                self.focus = None;
                self.hover = None;
                self.pressed = None;
                self.rebuild_bar();
                self.timer();
                self.dirty = true;
            }
        }
    }
    fn finish(&mut self, via: &'static str) {
        if self.closing {
            return;
        }
        self.closing = true;
        self.timer();
        if let Err(e) = self.store.set("OnboardingCompleted", true.into()) {
            error(&self.diag, &format!("onboarding completion: {e}"));
        }
        record(
            &self.diag,
            "onboarding_finish",
            &[("page", &self.nav.page.to_string()), ("via", via)],
        );
        #[cfg(feature = "release")]
        if model::default_fm_enabled() && self.default_fm {
            use oriel_core::catalogue::Key as TextKey;
            use oriel_shell::{
                archive_assoc::{self, Action},
                default_fm::{self, SettingsAction},
                file_dialog_reg,
            };
            if let Err(e) = self.store.set("ExplorerTakeover", true.into()) {
                error(&self.diag, &format!("onboarding takeover: {e}"));
            }
            let s = language::strings();
            let label = s.t(TextKey::Text_Archive);
            let description = s.t(TextKey::Settings_ArchiveAssoc);
            if let Err(e) = std::thread::Builder::new()
                .name("oriel-onboarding-dfm".into())
                .spawn(move || {
                    let exe = match std::env::current_exe() {
                        Ok(exe) => exe,
                        Err(e) => {
                            hub::hub_event("onboarding_dfm_error", &[("error", &e.to_string())]);
                            return;
                        }
                    };
                    if let Err(e) = default_fm::settings_action(SettingsAction::Enable, &exe) {
                        hub::hub_event("onboarding_dfm_error", &[("error", &e.to_string())]);
                    }
                    let dialog = file_dialog_reg::query_current(&exe).and_then(|state| {
                        if state.is_enabled
                            || state.has_foreign_conflict
                            || state.sibling_owner.is_some()
                        {
                            Ok(state)
                        } else {
                            file_dialog_reg::set_current(&exe, true)
                        }
                    });
                    if let Err(e) = dialog {
                        hub::hub_event("onboarding_dialog_error", &[("error", &e.to_string())]);
                    }
                    let archive =
                        |action| archive_assoc::settings_action(action, &exe, label, description);
                    let result = archive(Action::Query).and_then(|(registered, launch)| {
                        if registered {
                            Ok((registered, launch))
                        } else {
                            archive(Action::Register)
                        }
                    });
                    match result {
                        Ok((_, Ok(()))) => {}
                        Ok((_, Err(e))) => hub::hub_event(
                            "onboarding_defaults_error",
                            &[("error", &e.to_string())],
                        ),
                        Err(e) => {
                            hub::hub_event("onboarding_archive_error", &[("error", &e.to_string())])
                        }
                    }
                })
            {
                error(&self.diag, &format!("onboarding default file manager: {e}"));
            }
        }
        post_close(self.hwnd);
    }
    fn widgets(&self) -> impl Iterator<Item = &pages::Widget> {
        self.pages
            .get(self.nav.page)
            .into_iter()
            .flat_map(|page| page.widgets.iter())
            .chain(self.bar.widgets.iter())
    }
    fn activate(&mut self, target: Target) -> bool {
        if !self
            .widgets()
            .any(|w| w.target == target && w.control.enabled)
        {
            return false;
        }
        match target {
            Target::Dot(page) => self.navigate(Action::Jump(page)),
            Target::Next => self.navigate(Action::Next),
            Target::Done => self.finish("done"),
            Target::LegacyImport => {
                hub::open_settings(
                    HWND(self.requested_by as _),
                    Some(crate::controls::Page::General),
                );
                hub::settings_message(settings_window::Message::ImportSettings);
            }
            Target::Theme(i) => {
                let Some(theme) = ["system", "light", "dark"].get(i) else {
                    return false;
                };
                if let Err(e) = self.store.set("Theme", Value::from(*theme)) {
                    error(&self.diag, &format!("onboarding theme: {e}"));
                }
            }
            Target::DefaultFM => {
                if !model::default_fm_enabled() {
                    return false;
                }
                self.default_fm = !self.default_fm;
                if let Some(widget) = self
                    .pages
                    .get_mut(4)
                    .and_then(|p| p.widgets.iter_mut().find(|w| w.target == Target::DefaultFM))
                {
                    widget.control.kind = crate::controls::Kind::Toggle(self.default_fm);
                }
            }
        }
        self.dirty = true;
        true
    }
    fn key(&mut self, key: Key) {
        self.keyboard = true;
        match key {
            Key::Esc => self.navigate(Action::Escape),
            Key::Left => self.navigate(Action::Back),
            Key::Right => self.navigate(Action::Next),
            Key::Enter => {
                if let Some(target) = self.focus {
                    self.activate(target);
                } else {
                    self.navigate(Action::Next);
                }
            }
            Key::Space => {
                if let Some(target) = self.focus {
                    self.activate(target);
                }
            }
            Key::Tab(reverse) => {
                let targets: Vec<_> = self
                    .widgets()
                    .filter(|w| w.control.enabled)
                    .map(|w| w.target)
                    .collect();
                if targets.is_empty() {
                    return;
                }
                let index = self
                    .focus
                    .and_then(|id| targets.iter().position(|t| *t == id));
                let next = match (index, reverse) {
                    (Some(0) | None, true) => targets.len() - 1,
                    (Some(i), true) => i - 1,
                    (Some(i), false) => (i + 1) % targets.len(),
                    (None, false) => 0,
                };
                self.focus = targets.get(next).copied();
                if let Some(widget) = self
                    .pages
                    .get(self.nav.page)
                    .and_then(|p| p.widgets.iter().find(|w| Some(w.target) == self.focus))
                {
                    let scene = &self.pages[self.nav.page];
                    let top = widget.rect[1] + scene.origin;
                    let bottom = widget.rect[3] + scene.origin;
                    let viewport = self.viewport();
                    let scroll = &mut self.scroll[self.nav.page];
                    if top < *scroll {
                        *scroll = top.max(0.);
                    } else if bottom > *scroll + viewport {
                        *scroll = bottom - viewport;
                    }
                }
            }
            _ => {}
        }
        self.dirty = true;
    }
    fn hit(&self, p: [f32; 2]) -> Option<Target> {
        if p[1] >= self.viewport() {
            self.bar.hit(p, 0., model::Pose { x: 0., opacity: 1. })
        } else {
            self.pages.get(self.nav.page).and_then(|s| {
                s.hit_animated(
                    p,
                    self.scroll[self.nav.page],
                    self.transition.poses[self.nav.page],
                    &self.demos[self.nav.page],
                )
            })
        }
    }
    fn paint(&mut self) {
        if self.closing || !self.dirty || self.pages.len() != PAGES {
            return;
        }
        self.dirty = false;
        let p = self.palette.palette;
        let viewport = self.viewport();
        let focus = if self.keyboard { self.focus } else { None };
        let paint = pages::Paint {
            palette: p,
            hover: self.hover,
            pressed: self.pressed,
            focus,
            image: self.image.as_ref(),
        };
        appearance::palette_frame(&self.diag, "onboarding");
        let warm = self.warm_candidate();
        let gpu = self.g.is_gpu();
        let result = self.g.draw(
            |frame| {
                if let Some(w) = warm {
                    // Realise this page's glyphs / geometry once while idle; the
                    // opaque background below covers it in the same frame.
                    self.pages[w].draw(
                        frame,
                        &paint,
                        model::Pose { x: 0., opacity: 1. },
                        0.,
                        &animation::Demo::default(),
                    );
                }
                frame.fill([0., 0., self.width, self.height], p.bg_mica);
                frame.clip([0., 0., self.width, viewport]);
                for (i, scene) in self.pages.iter().enumerate() {
                    if self.transition.poses[i].opacity > 0. {
                        scene.draw(
                            frame,
                            &paint,
                            self.transition.poses[i],
                            self.scroll[i],
                            &self.demos[i],
                        );
                    }
                }
                frame.unclip();
                frame.fill([0., viewport, self.width, self.height], p.bg_mica);
                self.bar.draw(
                    frame,
                    &paint,
                    model::Pose { x: 0., opacity: 1. },
                    0.,
                    &animation::Demo::default(),
                );
                self.bar.draw_tip(frame, p, self.hover);
            },
            false,
        );
        if let Err(e) = result {
            error(
                &self.diag,
                &format!("onboarding draw {}: {}", e.source, e.error),
            );
            // SAFETY: renderer recovery and monitor query stay on the owner UI thread.
            let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
            if let Err(e) = self.g.recover(monitor) {
                error(&self.diag, &format!("onboarding recovery: {e}"));
            }
            self.dirty = true;
            invalidate(self.hwnd);
            return;
        }
        let frame_ms = self.g.submission_cpu.as_secs_f64() * 1000.;
        if let Some(w) = warm {
            self.warmed[w] = true;
            record(
                &self.diag,
                "onboarding_warm",
                &[("page", &w.to_string()), ("ms", &format!("{frame_ms:.3}"))],
            );
        }
        if gpu {
            self.warmed[self.nav.page] = true;
        }
        if self.transition_event.is_some() {
            self.frame_times.push(frame_ms);
            if !gpu {
                self.frame_times.software += 1;
            }
        }
        let page = self.nav.page;
        if self.demo_pending[page] {
            self.demo_times[page].push(frame_ms);
            if !gpu {
                self.demo_times[page].software += 1;
            }
            if !self.demos[page].running {
                self.report_demo(page, true);
            }
        }
        for (reason, started) in self.pending_open.drain(..) {
            let ms = format!("{:.3}", started.elapsed().as_secs_f64() * 1000.);
            // SAFETY: a read of this popup's owning UI thread id; never waits on a main window.
            let thread = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
            record(
                &self.diag,
                "onboarding_open",
                &[
                    ("ms", &ms),
                    ("reason", reason.name()),
                    ("owner", "0"),
                    (
                        "prepared_pages",
                        &self.prepared.iter().filter(|v| **v).count().to_string(),
                    ),
                    ("requested_by", &self.requested_by.to_string()),
                    (
                        "thread_id_differs_from_main",
                        &(thread != self.main_thread).to_string(),
                    ),
                    ("thread_ms", &format!("{:.3}", self.open_marks[0])),
                    ("window_ms", &format!("{:.3}", self.open_marks[1])),
                    ("renderer_ms", &format!("{:.3}", self.open_marks[2])),
                    ("build_ms", &format!("{:.3}", self.open_marks[3])),
                    ("present_ms", &format!("{frame_ms:.3}")),
                ],
            );
        }
        self.painted = true;
        // Idle-only page builds: a text-layout build between two animation
        // frames would delay the next frame (navigation builds on demand).
        if !self.animating() && self.hold.is_none() {
            self.queue_prepare();
        }
        if self.warm_candidate().is_some() {
            self.dirty = true;
            invalidate(self.hwnd);
        }
        if !self.transition.running {
            if let Some((from, to, started)) = self.transition_event.take() {
                record(
                    &self.diag,
                    "onboarding_page",
                    &[
                        ("from", &from.to_string()),
                        ("to", &to.to_string()),
                        (
                            "ms",
                            &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.),
                        ),
                    ],
                );
                let p95 = self.frame_times.p95();
                record(
                    &self.diag,
                    "onboarding_transition",
                    &[
                        ("frames", &self.frame_times.frames.to_string()),
                        ("max_ms", &format!("{:.3}", self.frame_times.max)),
                        ("p95_ms", &format!("{p95:.3}")),
                        ("first_ms", &format!("{:.3}", self.frame_times.first)),
                        ("software_frames", &self.frame_times.software.to_string()),
                        ("target_warm", &self.transition_warm.to_string()),
                    ],
                );
            }
        }
        appearance::acknowledge(self.no, self.palette.generation);
    }
}

fn popup_dwm(hwnd: HWND, p: crate::theme::Palette) {
    appearance::apply_window_dwm(hwnd, &p);
    let corner = DWMWCP_ROUND;
    // DWM's COLOR_NONE sentinel is an attribute value, never a drawing colour.
    let border = u32::MAX - 1;
    let margins = windows::Win32::UI::Controls::MARGINS::default();
    // SAFETY: borrowed live popup; documented fixed-size attributes, no retained pointers.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            std::mem::size_of_val(&corner) as u32,
        );
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, (&border as *const u32).cast(), 4);
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}
pub(super) fn run(
    no: registry::WindowNo,
    spec: tool::ToolSpec,
    shared: hub::Shared,
    diag: SharedDiagnostics,
    kept_hwnd: &mut bool,
) -> Result<()> {
    THREAD.set(true);
    let since = |at: Instant| at.saturating_duration_since(spec.started).as_secs_f64() * 1000.;
    let mut marks = [since(Instant::now()), 0., 0., 0.];
    let settings = shared.store.snapshot();
    language::initialize(&settings);
    let palette = appearance::current().unwrap_or_else(|| appearance::initialize(&settings, &diag));
    crate::theme::apply(palette.palette, palette.generation);
    startup::register_class()?;
    let rect = spec.placement(&settings).map(|p| p.0).unwrap_or(RECT {
        left: 0,
        top: 0,
        right: 1200,
        bottom: 780,
    });
    let class: Vec<_> = CURRENT.window_class.encode_utf16().chain(Some(0)).collect();
    let title = language::strings().t(oriel_core::catalogue::Key::Settings_OnboardingTitle);
    #[cfg(not(feature = "release"))]
    let mut tick = Instant::now();
    // SAFETY: this UI thread owns the independent, non-resizable popup and its message loop.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            PCWSTR(class.as_ptr()),
            &HSTRING::from(title),
            WS_POPUP | WS_SYSMENU,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            GetModuleHandleW(None)?,
            None,
        )?
    };
    marks[1] = since(Instant::now());
    let result = (|| -> Result<()> {
        #[cfg(not(feature = "release"))]
        let (g, engine) = {
            let mut trace = |step: &str| {
                let ms = tick.elapsed().as_secs_f64() * 1000.;
                diagnostics::record_buffered(
                    &diag,
                    "onboarding_init",
                    &[("step", step), ("ms", &format!("{ms:.3}"))],
                );
                tick = Instant::now();
            };
            trace("create_window");
            // SAFETY: live popup and renderer are owned by this thread.
            let g = unsafe {
                Gfx::new_quick_look_traced(hwnd, GetDpiForWindow(hwnd).max(96), &mut trace)?
            };
            let engine = TextEngine::new_traced(&mut trace)?;
            trace("text_engine_ready");
            (g, engine)
        };
        #[cfg(feature = "release")]
        // SAFETY: live UI-owned HWND; independent threaded D2D target, matching Settings.
        let (g, engine) = (
            unsafe { Gfx::new_quick_look(hwnd, GetDpiForWindow(hwnd).max(96))? },
            TextEngine::new()?,
        );
        marks[2] = since(Instant::now());
        if let Some((ready, signal)) = FIRST_RENDERER.get() {
            *ready.lock().unwrap_or_else(|e| e.into_inner()) = true;
            signal.notify_one();
        }
        let mut state = State {
            hwnd,
            no,
            requested_by: spec.opener,
            main_thread: spec.main_thread,
            g,
            engine,
            diag: diag.clone(),
            store: shared.store.clone(),
            settings,
            palette,
            font_generation: 0,
            icons: Default::default(),
            image: None,
            gpu: None,
            gpu_pending: true,
            artwork_ready: false,
            legacy: false,
            hold: None,
            warmed: [false; PAGES],
            open_marks: marks,
            transition_warm: false,
            slot: Arc::new(AtomicIsize::new(hwnd.0 as isize)),
            nav: Navigation::default(),
            transition: Transition::default(),
            transition_event: None,
            frame_times: Default::default(),
            demos: [animation::Demo::default(); PAGES],
            demo_times: std::array::from_fn(|_| FrameTimes::default()),
            demo_pending: [false; PAGES],
            timer_running: false,
            pages: Vec::new(),
            prepared: [false; PAGES],
            prepare_pending: false,
            bar: Scene::default(),
            width: 0.,
            height: 0.,
            scroll: [0.; PAGES],
            focus: None,
            keyboard: false,
            hover: None,
            pressed: None,
            default_fm: false,
            pending_open: Vec::new(),
            painted: false,
            dirty: true,
            closing: false,
            hidden_for_exit: false,
            epoch: Instant::now(),
        };
        state.rebuild()?;
        state.open_marks[3] = since(Instant::now());
        let enabled = appearance::animations_enabled(&state.settings);
        state.demos[0] = animation::Demo::enter(0, state.now(), enabled);
        state.demo_pending[0] = true;
        state.hold = enabled.then(Instant::now);
        state.timer();
        STATE.with(|cell| *cell.borrow_mut() = Some(state));
        if !hub::register(
            no,
            hwnd,
            false,
            registry::Kind::Tool(registry::ToolKind::Onboarding),
        ) {
            return Ok(());
        }
        popup_dwm(hwnd, crate::theme::palette());
        drain(hwnd);
        // SAFETY: show the owned HWND only after state is installed; no RefCell borrow.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        with(State::paint);
        if let Err(e) = shared.store.set("OnboardingCompleted", true.into()) {
            error(&diag, &format!("onboarding open flag: {e}"));
        }
        bring_to_front(hwnd);
        // SAFETY: this popup owns keyboard focus after activation; no injected input.
        unsafe {
            let _ = SetFocus(hwnd);
        }
        with(|s| {
            // SAFETY: read monitor for lazy GPU initialization after the first software Present.
            let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
            s.gpu = spawn_gpu_init(monitor.0 as isize, s.slot.clone()).ok();
            s.gpu_pending = s.gpu.is_some();
        });
        if let Err(e) = std::thread::Builder::new()
            .name("oriel-onboarding-icon".into())
            .spawn(move || {
                let image = settings_window::appearance_page::product_preview(
                    oriel_core::product_icon::ProductIconId::Blue,
                );
                hub::onboarding_message(no, Message::Artwork(image));
                hub::onboarding_message(no, Message::LegacyDetected(legacy_installed()));
            })
        {
            error(&diag, &format!("onboarding icon: {e}"));
            with(|s| s.artwork_ready = true);
        }
        let mut msg = MSG::default();
        loop {
            // SAFETY: blocks on this UI thread's queue, with one live stack MSG.
            let got = unsafe { GetMessageW(&mut msg, None, 0, 0) }.0;
            if got == 0 {
                break;
            }
            if got < 0 {
                return Err(Error::from_win32());
            }
            // SAFETY: this thread retrieved the message from Windows.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if with(|s| s.hidden_for_exit).unwrap_or(false) {
                break;
            }
            with(|s| {
                if s.dirty {
                    s.paint();
                }
            });
        }
        Ok(())
    })();
    let skip_destroy = with(|s| s.hidden_for_exit).unwrap_or(false) || hub::process_exiting();
    if skip_destroy {
        // Whole-process exit: hide and leave HWND teardown to OS process exit.
        // SAFETY: hide our own tool HWND in case startup exited before WM_CLOSE.
        unsafe {
            if IsWindow(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_HIDE);
                *kept_hwnd = true;
            }
        }
    } else {
        // SAFETY: destroy before dropping TLS/graphics; no state borrow crosses destruction.
        unsafe {
            if IsWindow(hwnd).as_bool() {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
    #[cfg(not(feature = "release"))]
    let mut step = shutdown_trace(Some(diag.clone()));
    #[cfg(not(feature = "release"))]
    step(if skip_destroy {
        "tool_exit_loop_done"
    } else {
        "onboarding_loop_done"
    });
    let state = STATE.with(|cell| cell.borrow_mut().take());
    if let Some(mut s) = state {
        s.slot.store(0, Ordering::Release);
        if skip_destroy {
            std::mem::forget(s.icons);
        } else {
            s.icons.detach(hwnd);
        }
        #[cfg(not(feature = "release"))]
        step("tool_icons");
        drop(s.pages);
        drop(s.bar);
        #[cfg(not(feature = "release"))]
        step("onboarding_pages_drop");
        drop(s.engine);
        #[cfg(not(feature = "release"))]
        step("onboarding_engine_drop");
        shutdown_tool_graphics(
            s.g,
            s.gpu.take(),
            #[cfg(not(feature = "release"))]
            &mut step,
        );
        #[cfg(not(feature = "release"))]
        step("onboarding_gfx_drop");
    }
    #[cfg(not(feature = "release"))]
    step("onboarding_state_drop");
    hub::closed(no);
    #[cfg(not(feature = "release"))]
    step("onboarding_closed");
    result
}
// Called after the first paint on the existing artwork worker. Never enter a package.
fn legacy_installed() -> bool {
    let Ok(paths) = oriel_core::paths::AppPaths::new() else {
        return false;
    };
    let Some(base) = paths.data.parent() else {
        return false;
    };
    let prefix = if cfg!(feature = "release") {
        "OrielFolder.Desktop_"
    } else {
        "LocalDevelopment.OrielFolderDev_"
    };
    std::fs::read_dir(base.join("Packages")).is_ok_and(|mut entries| {
        entries.any(|entry| {
            entry.is_ok_and(|e| {
                e.file_name()
                    .to_string_lossy()
                    .get(..prefix.len())
                    .is_some_and(|name| name.eq_ignore_ascii_case(prefix))
                    && e.file_type().is_ok_and(|ty| ty.is_dir())
            })
        })
    })
}

fn drain(hwnd: HWND) {
    let Some(no) = with(|s| s.no) else {
        return;
    };
    let mut activate = false;
    for message in hub::take_onboarding_messages(no) {
        match message {
            Message::Open { reason, started } => {
                activate |= with(|s| {
                    s.pending_open.push((reason, started));
                    s.dirty = true;
                    s.painted
                })
                .unwrap_or(false);
            }
            Message::LegacyDetected(found) => {
                with(|s| {
                    if found {
                        s.legacy = true;
                        let last = PAGES - 1;
                        if s.prepared[last] {
                            s.prepared[last] = false;
                            s.warmed[last] = false;
                            if let Err(e) = s.prepare_page(last, "legacy") {
                                error(&s.diag, &e.to_string());
                            }
                            uia::auxiliary::invalidate();
                            s.dirty = true;
                        }
                    }
                    #[cfg(not(feature = "release"))]
                    record(
                        &s.diag,
                        "onboarding_legacy_checked",
                        &[("found", &found.to_string())],
                    );
                });
            }
            Message::Artwork(image) => {
                with(|s| {
                    s.artwork_ready = true;
                    s.image = image;
                    s.dirty = true;
                });
            }
            Message::Prepare => {
                with(|s| {
                    s.prepare_pending = false;
                    if !s.animating() && s.hold.is_none() {
                        s.icons.apply(s.hwnd, appearance_assets::snapshot().product);
                        if let Some(page) = s.prepared.iter().position(|v| !v) {
                            if let Err(e) = s.prepare_page(page, "idle") {
                                error(&s.diag, &format!("onboarding prepare: {e}"));
                                return;
                            }
                        }
                        s.queue_prepare();
                        if s.warm_candidate().is_some() {
                            s.dirty = true;
                        }
                    }
                });
            }
            Message::AnimationsChanged => {
                with(State::animate);
            }
            #[cfg(not(feature = "release"))]
            Message::Hook(op) => {
                with(|s| s.hook(op));
            }
        }
    }
    if activate {
        bring_to_front(hwnd);
    }
}
fn receive_settings(hwnd: HWND) {
    let Some(no) = with(|s| s.no) else {
        return;
    };
    let changes = settings::take(no);
    let started = Instant::now();
    with(|s| {
        let mut keys = Vec::new();
        for change in &changes {
            for key in &change.keys {
                if !keys.contains(key) {
                    keys.push(key.clone());
                }
            }
        }
        s.settings = s.store.snapshot();
        if keys.iter().any(|key| {
            matches!(
                key.as_str(),
                "Theme" | "UseCustomAccent" | "CustomAccentColor"
            )
        }) {
            appearance::settings_changed(
                hwnd,
                &s.settings,
                &keys,
                changes.iter().map(|c| c.generation).max().unwrap_or(0),
            );
        }
        if keys.iter().any(|key| {
            matches!(
                key.as_str(),
                "Language"
                    | "Theme"
                    | "FontFamily"
                    | "iconFontScale"
                    | "ProductIcon"
                    | "KeyBindingsJson"
            )
        }) {
            if let Err(e) = s.rebuild() {
                error(&s.diag, &format!("onboarding settings: {e}"));
            }
        }
        if keys.iter().any(|k| k == "AnimationsEnabled") {
            s.animate();
        }
    });
    for change in changes {
        settings::acknowledge(
            no,
            change.generation,
            started.elapsed().as_secs_f64() * 1000.,
        );
    }
    let title = language::strings().t(oriel_core::catalogue::Key::Settings_OnboardingTitle);
    // SAFETY: synchronous title copy, UI-owned popup, all state borrows released.
    unsafe {
        let _ = SetWindowTextW(hwnd, &HSTRING::from(title));
    }
}
pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(result) = uia::message_for(hwnd, msg, wp, lp, uia::Owner::Onboarding) {
        return result;
    }
    if matches!(
        msg,
        WM_KEYDOWN
            | WM_LBUTTONUP
            | WM_MOUSEWHEEL
            | WM_SIZE
            | WM_DPICHANGED
            | WM_SETTINGCHANGE
            | WM_SYSCOLORCHANGE
            | WM_THEMECHANGED
            | WM_ONBOARDING
    ) || msg == appearance::WM_PALETTE_CHANGED
        || msg == shortcuts::WM_BINDINGS_CHANGED
        || msg == settings::WM_SETTINGS_CHANGED
        || (msg == WM_TIMER && wp.0 == TIMER_TRANSITION)
    {
        uia::auxiliary::changed(hwnd);
    }
    match msg {
        WM_ONBOARDING => drain(hwnd),
        settings::WM_SETTINGS_CHANGED => receive_settings(hwnd),
        appearance::WM_PALETTE_CHANGED => {
            if let Some(p) = appearance::current() {
                crate::theme::apply(p.palette, p.generation);
                popup_dwm(hwnd, p.palette);
                with(|s| {
                    s.palette = p;
                    if let Err(e) = s.rebuild() {
                        error(&s.diag, &format!("onboarding palette: {e}"));
                    }
                    s.animate();
                });
            }
        }
        appearance_assets::WM_APPEARANCE_ASSET_READY | shortcuts::WM_BINDINGS_CHANGED => {
            with(|s| {
                s.settings = s.store.snapshot();
                if let Err(e) = s.rebuild() {
                    error(&s.diag, &format!("onboarding assets: {e}"));
                }
            });
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
            appearance::debounce(hwnd)
        }
        WM_TIMER if wp.0 == appearance::TIMER_THEME_DEBOUNCE => appearance::tick(hwnd),
        WM_TIMER if wp.0 == appearance::TIMER_ACCENT_FRAME => appearance::flush_accent(hwnd),
        WM_TIMER if wp.0 == TIMER_TRANSITION => {
            with(State::animate);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: paired validation for this HWND; Gfx owns its own draw target.
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
            }
            with(|s| {
                s.dirty = true;
                s.paint();
            });
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_NCCALCSIZE => return LRESULT(0),
        WM_NCHITTEST => return LRESULT(HTCLIENT as isize),
        WM_SYSCOMMAND if matches!(wp.0 as u32 & 0xfff0, SC_SIZE | SC_MAXIMIZE | SC_MINIMIZE) => {}
        WM_SIZE if wp.0 as u32 != SIZE_MINIMIZED => {
            with(|s| {
                let size = client_size(hwnd);
                if size.0 > 0 && size.1 > 0 {
                    if let Err(e) = s.g.resize(size.0 as u32, size.1 as u32) {
                        error(&s.diag, &e.to_string());
                    }
                    if let Err(e) = s.rebuild() {
                        error(&s.diag, &e.to_string());
                    }
                }
            });
        }
        WM_DPICHANGED => {
            with(|s| s.g.set_dpi((wp.0 & 0xffff) as u32));
            // Centre/clamp to the new monitor work area using the same ToolSpec policy.
            let rect = tool::ToolSpec::new(registry::ToolKind::Onboarding, hwnd, Instant::now())
                .placement(&Settings::default())
                .map(|r| r.0);
            if let Some(r) = rect {
                // SAFETY: own popup; no borrow across reentrant resize messages.
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            with(|s| {
                if let Err(e) = s.rebuild() {
                    error(&s.diag, &e.to_string());
                }
            });
        }
        WM_APP_GPU => {
            with(|s| {
                if let Some(result) = s.gpu.as_ref().and_then(|rx| rx.try_recv().ok()) {
                    if let Ok(device) = result {
                        if let Err(e) = s.g.upgrade(device) {
                            error(&s.diag, &e.to_string());
                        }
                    }
                    s.gpu = None;
                    s.gpu_pending = false;
                    // New device: nothing is realised on it yet.
                    s.warmed = [false; PAGES];
                    s.dirty = true;
                }
            });
        }
        WM_KEYDOWN => {
            // SAFETY: read-only modifier query, never synthesizes user input.
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            let key = match wp.0 as u16 {
                0x25 => Some(Key::Left),
                0x27 => Some(Key::Right),
                0x0d => Some(Key::Enter),
                0x1b => Some(Key::Esc),
                0x20 => Some(Key::Space),
                0x09 => Some(Key::Tab(shift)),
                _ => None,
            };
            if let Some(key) = key {
                with(|s| s.key(key));
            } else {
                return default_proc(hwnd, msg, wp, lp);
            }
        }
        WM_CHAR => {}
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEWHEEL
        | WM_CANCELMODE | WM_CAPTURECHANGED => pointer(hwnd, msg, wp, lp),
        WM_ACTIVATE => {
            if wp.0 & 0xffff != WA_INACTIVE as usize {
                if let Some(no) = with(|s| s.no) {
                    hub::activated(no);
                }
            }
        }
        WM_CLOSE => {
            if hub::process_exiting() {
                #[cfg(not(feature = "release"))]
                let mut step = shutdown_trace(with(|s| s.diag.clone()));
                with(|s| {
                    s.finish("close");
                    s.hidden_for_exit = true;
                    s.slot.store(0, Ordering::Release);
                });
                #[cfg(not(feature = "release"))]
                step("tool_exit_commit");
                with(|s| s.g.detach_window_target_for_exit(s.no, exit_gpu_log));
                #[cfg(not(feature = "release"))]
                step("detach_target");
                // SAFETY: hide our own onboarding window; skip DestroyWindow on process exit.
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                #[cfg(not(feature = "release"))]
                step("tool_exit_hide");
                uia::destroy(hwnd);
                uia::forget_hwnd(hwnd);
                if let Some(no) = with(|s| s.no) {
                    hub::closed(no);
                }
                // SAFETY: stop this tool's queue; no joins or waits on a main UI thread.
                unsafe {
                    PostQuitMessage(0);
                }
                return LRESULT(0);
            }
            with(|s| s.finish("close"));
            diagnostics::destroy_window(
                hwnd,
                #[cfg(not(feature = "release"))]
                with(|s| s.diag.clone()),
            );
        }
        WM_DESTROY => {
            uia::destroy(hwnd);
            if let Some(no) = with(|s| s.no) {
                hub::closed(no);
            }
            // SAFETY: stop this tool's queue; no joins or waits on a main UI thread.
            unsafe {
                PostQuitMessage(0);
            }
        }
        WM_NCDESTROY => {
            uia::forget_hwnd(hwnd);
            return default_proc(hwnd, msg, wp, lp);
        }
        _ => return default_proc(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}
fn pointer(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) {
    let raw = screen_point(lp);
    with(|s| {
        let scale = s.g.dpi().max(96.) / 96.;
        let point = [raw.x as f32 / scale, raw.y as f32 / scale];
        let hit = s.hit(point);
        match msg {
            WM_MOUSEMOVE => {
                if s.hover != hit || s.keyboard {
                    s.hover = hit;
                    s.dirty = true;
                }
                s.keyboard = false;
            }
            WM_MOUSELEAVE => {
                if s.hover.take().is_some() {
                    s.dirty = true;
                }
            }
            WM_LBUTTONDOWN => {
                s.pressed = hit;
                s.focus = hit;
                s.keyboard = false;
                s.dirty = true;
            }
            WM_LBUTTONUP => {
                let pressed = s.pressed.take();
                if pressed.is_some() && pressed == hit {
                    if let Some(target) = hit {
                        s.activate(target);
                    }
                }
                s.dirty = true;
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp.0 >> 16) as u16 as i16) as f32;
                let viewport = s.viewport();
                if let Some(scene) = s.pages.get(s.nav.page) {
                    s.scroll[s.nav.page] = (s.scroll[s.nav.page] - delta / 120. * 60.)
                        .clamp(0., scene.max_scroll(viewport));
                    s.dirty = true;
                }
            }
            WM_CANCELMODE | WM_CAPTURECHANGED if s.pressed.take().is_some() => {
                s.dirty = true;
            }
            _ => {}
        }
    });
    // SAFETY: capture/focus transitions occur only after releasing the state borrow.
    unsafe {
        if msg == WM_LBUTTONDOWN {
            let _ = SetFocus(hwnd);
            SetCapture(hwnd);
        } else if matches!(msg, WM_LBUTTONUP | WM_CANCELMODE) {
            let _ = ReleaseCapture();
        }
        if msg == WM_MOUSEMOVE {
            let mut event = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut event);
        }
    }
}

#[cfg(test)]
mod tests;

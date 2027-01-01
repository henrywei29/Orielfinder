//! M9.6: WM_APP + 90 (`WM_SETTINGS_WINDOW`), owned hub inbox only; no raw payloads.
//! One nonmodal tool UI thread, no browsing App, panes, loaders or browser services.
//! The last main window closes this tool through the hub; shutdown never joins or
//! waits for workers. Closing this tool leaves main windows running. M9.8 recording
//! cleanup hooks into `closed()`; the process recording flag is reset there today.
//! Exit contract: closing the last main window also closes Settings, with process
//! exit code 0 within 200 ms; no tool join/wait is added to that exit path.
//! Timer 46 = smooth scroll / Appearance slider writes (only while pending); tooltip 35. Native
//! EDIT ids start at 300 (reserved through 349). M9.8 borrows unused timer 47
//! for one-shot shortcut category animation frames; accent frames use 48.
//! M9.7 startup path EDITs: 310 (left), 311 (right); no additional WM_APP/timer ids.
use super::*;
use crate::controls::{
    self, Binding, Control, ControlText, Key, Kind, NavRow, Navigation, Page, Scroll, Visual,
    NAV_ROWS,
};
use oriel_core::json::Value;
use oriel_core::{catalogue::Key as TextKey, settings::SettingsStore};
use oriel_render::{TextLayout, TextStyle};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    time::Instant,
};
mod about_page;
mod accessibility;
pub(super) use accessibility::{accessibility_access, accessibility_busy};
mod accent_picker;
mod actions;
mod advanced_actions;
#[cfg(not(feature = "release"))]
mod advanced_hooks;
mod advanced_page;
#[cfg(not(feature = "release"))]
mod appearance_hooks;
pub(super) mod appearance_page;
mod command_rows;
pub(super) mod download_page;
pub(super) mod edit_faces;
mod filter_rows;
#[cfg(not(feature = "release"))]
mod gallery;
mod native_edit;
mod opensource_page;
mod pages;
mod pair_list;
mod recommended;
mod search_window_card;
mod shortcuts_model;
mod shortcuts_page;
mod sidebar_page;
mod tag_names;
mod web_search_rows;

pub(super) const WM_SETTINGS_WINDOW: u32 = WM_APP + 90;
pub(super) const TIMER_SCROLL: usize = 46;
const TIMER_TOOLTIP: usize = 35;
const TOOLTIP_MS: u32 = 600;
fn clear_tooltip(tooltip: &mut Option<TextLayout>, dirty: &mut bool) {
    *dirty |= tooltip.take().is_some();
}

fn control_tooltip<'a>(
    control: &'a Control,
    layout: Option<&ControlText>,
    keyboard: bool,
) -> Option<&'a str> {
    if let Some(full) = layout.and_then(|text| text.overflow_tooltip(control)) {
        return Some(full);
    }
    if matches!(&control.kind, Kind::Combo(combo) if combo.open) {
        return None;
    }
    let text = control.tooltip_text();
    if keyboard
        && matches!(control.kind, Kind::Info { .. })
        && text == control.description
        // A space at a wrap boundary can extend past the visible text.
        && layout.is_some_and(|t| t.description.bounds()[2] <= t.description.max_width())
    {
        return None;
    }
    (!text.is_empty()).then_some(text)
}

fn apply_wheel(
    scroll: &mut Scroll,
    delta: i16,
    animate: bool,
    now_ms: f64,
    dirty: &mut bool,
    edit_sync: Option<&mut bool>,
) -> bool {
    let old_offset = scroll.offset;
    let was_animating = scroll.animating();
    if !scroll.wheel_at(delta, animate, now_ms) {
        // Reduced motion can cancel a curve exactly at its visible position.
        return was_animating != scroll.animating();
    }
    if scroll.offset != old_offset {
        *dirty = true;
        if let Some(sync) = edit_sync {
            *sync = true;
        }
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScrollDriver {
    Idle,
    Pump,
    Timer,
}
impl ScrollDriver {
    fn start(paced: bool, fallback: impl FnOnce() -> usize) -> Self {
        if paced {
            Self::Pump
        } else if fallback() != 0 {
            Self::Timer
        } else {
            Self::Idle
        }
    }
}

// No timestamp means settle immediately, including when both wake sources failed.
fn step_scroll(scroll: &mut Scroll, now_ms: Option<f64>) -> bool {
    if !scroll.animating() {
        return false;
    }
    if let Some(ms) = now_ms {
        scroll.tick_at(ms)
    } else {
        scroll.jump(scroll.target);
        true
    }
}

fn validate_direct_paint(hwnd: HWND) {
    // SAFETY: consume only existing damage on the Settings thread's own HWND.
    unsafe {
        let _ = ValidateRect(hwnd, None);
    }
}

fn finish_recovery(hwnd: HWND, dirty: &mut bool, recovered: bool) {
    *dirty = recovered;
    if recovered {
        invalidate(hwnd);
    }
}

fn pointer_takes_tooltip(
    keyboard: bool,
    previous: Option<[f32; 2]>,
    point: Option<[f32; 2]>,
) -> bool {
    // Queued move/leave messages must not cancel a keyboard-focus tooltip.
    // Transfer it to hover only when the pointer actually moves.
    !keyboard || previous.zip(point).is_some_and(|(a, b)| a != b)
}

thread_local! {
    pub(super) static THREAD: Cell<bool> = const { Cell::new(false) };
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static CAPTION_HEIGHT: Cell<f32> = const { Cell::new(46.) };
}
pub(super) enum Message {
    DownloadSite(String),
    BrowserSetup,
    Download(registry::WindowNo, download_page::Update),
    DownloadProgramOpen(Option<PathBuf>),
    DownloadProgramAction,
    CheckAutostart,
    Refresh,
    BackupRefresh,
    ImportSettings,
    Open {
        section: Option<Page>,
        started: Instant,
    },
    OwnerChanged,
    IndexChanged,
    SearchShortcutChanged,
    /// The user wants to change the shortcut of the search window.
    ShowSearchShortcut,
    AnimationsChanged,
    Advanced {
        no: registry::WindowNo,
        update: advanced_page::Update,
    },
    About {
        no: registry::WindowNo,
        update: about_page::Update,
    },
    UpdaterChanged,
    OpenSource {
        no: registry::WindowNo,
        update: opensource_page::Update,
    },
    LicenseTab(bool),
    ProductPreviews {
        no: registry::WindowNo,
        images: Vec<Option<controls::ControlImage>>,
    },
    TagNameSaved {
        failed: bool,
    },
    KeysSaved {
        no: registry::WindowNo,
        bindings: crate::command::Bindings,
        success: bool,
        ms: f64,
    },
    ProgramsMissing {
        no: registry::WindowNo,
        missing: Vec<String>,
    },
    AutostartDone {
        no: registry::WindowNo,
        state: oriel_core::autostart::State,
        mode: oriel_core::autostart::Mode,
        failed: Option<String>,
        ms: f64,
    },
    PickPath {
        no: registry::WindowNo,
        id: String,
    },
    Close {
        force: bool,
    },
    #[cfg(not(feature = "release"))]
    Hook(String),
    EditCommit {
        page: Page,
        index: usize,
        text: String,
    },
    EditCancel(Page, usize),
    EditTab(Page, bool),
    EditFocus(Page, usize, bool),
}
#[derive(Default)]
pub(super) struct Inbox {
    pub owner: Option<registry::WindowNo>,
    pub messages: HashMap<registry::WindowNo, VecDeque<Message>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Nav,
    Control(usize),
    Shortcut(usize),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    License(usize),
    Nav(Page),
    Control(usize),
    Popup(usize),
    PopupDismiss,
    Scrollbar,
    Shortcut(usize),
}
struct PageState {
    controls: Vec<Control>,
    text: Vec<ControlText>,
    layout: controls::PageLayout,
    scroll: Scroll,
}
struct NavText {
    label: TextLayout,
    icon: Option<TextLayout>,
}
struct Text {
    title: TextLayout,
    gear: TextLayout,
    rows: Vec<NavText>,
    page: TextLayout,
    #[cfg(not(feature = "release"))]
    placeholder: TextLayout,
}
#[cfg(not(feature = "release"))]
#[derive(Default)]
struct PageTiming {
    model: Duration,
    layout: Duration,
    edits: Duration,
    hook_edit: Duration,
    hook_license: Duration,
    license_name: Duration,
    license_resolve: Duration,
    license_font: Duration,
    license_move: Duration,
    license_text: Duration,
    license_show: Duration,
    license_focus: Duration,
    license_moves: u32,
    title: Duration,
    queue: Duration,
}

pub(super) struct State {
    #[cfg(not(feature = "release"))]
    timing: PageTiming,
    hwnd: HWND,
    no: registry::WindowNo,
    g: Gfx,
    engine: TextEngine,
    diag: SharedDiagnostics,
    store: SettingsStore,
    settings: Settings,
    navigation: Navigation,
    pages: [Option<PageState>; Page::COUNT],
    binding: Binding,
    text: Option<Text>,
    focus: Focus,
    keyboard: bool,
    hover: Option<Target>,
    pressed: Option<Target>,
    dragging: bool,
    scrollbar_drag: Option<(f32, f32)>,
    last_pointer: Option<[f32; 2]>,
    scroll_driver: ScrollDriver,
    pub(super) hover_caption: Option<Hit>,
    pub(super) pressed_caption: Option<Hit>,
    active: bool,
    pub(super) dirty: bool,
    closing: bool,
    hidden_for_exit: bool,
    painted: bool,
    title: &'static str,
    width: f32,
    height: f32,
    level: f32,
    font_generation: u64,
    applied_generation: u64,
    palette: Arc<crate::theme::PaletteSnapshot>,
    icons: appearance_assets::ProductIcons,
    pending_open: Vec<Instant>,
    pending_page: Option<(Page, Instant, bool)>,
    refresh_pending: bool,
    palette_pending: bool,
    refresh_posted: bool,
    slot: Arc<AtomicIsize>,
    gpu: Option<GpuReceiver>,
    tooltip: Option<TextLayout>,
    tooltip_pending: Option<usize>,
    editors: Vec<native_edit::Editor>,
    edit_sync: bool,
    com_ready: bool,
    autostart_state: oriel_core::autostart::State,
    autostart_busy: bool,
    autostart_loaded: bool,
    autostart_mode: oriel_core::autostart::Mode,
    /// Why the last change failed, in the user's language.
    autostart_failed: Option<String>,
    path_error: Option<String>,
    picker_error: Option<String>,
    appearance_assets: appearance_page::Assets,
    accent: accent_picker::Picker,
    tag_error: Option<TextKey>,
    slider_pending: controls::color::FrameCoalescer<(Page, usize)>,
    slider_flushing: bool,
    shortcuts: Option<shortcuts_page::View>,
    force_close: bool,
    advanced: advanced_page::Model,
    /// The sidebar page asks whether to restore the standard order.
    sidebar_confirming: bool,
    /// While the user chooses another shortcut for the search window.
    search_shortcut: Option<search_window_card::Recorder>,
    downloads: download_page::Model,
    web_searches: pair_list::Editing<oriel_core::web_search::WebSearch>,
    commands: pair_list::Editing<oriel_core::custom_command::CustomCommand>,
    custom_actions: pair_list::Editing<oriel_core::custom_action::CustomAction>,
    search_filters: pair_list::Editing<oriel_core::search_filter::SearchFilter>,
    /// Of the commands and the actions.
    programs: command_rows::Programs,
    about: about_page::Model,
    opensource: opensource_page::View,
}
pub(super) fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|cell| {
        cell.try_borrow_mut().ok().and_then(|mut state| {
            state.as_mut().map(|state| {
                let result = f(state);
                if uia::active() {
                    uia::auxiliary::observe_settings(state);
                }
                result
            })
        })
    })
}
pub(super) fn frame_geometry(width: i32, height: i32, dpi: u32) -> CaptionGeometry {
    let mut g = caption_geometry(width, height, dpi, 0);
    let bottom = (CAPTION_HEIGHT.get() * dpi as f32 / 96.).round() as i32;
    g.caption.bottom = bottom.min(height);
    for button in &mut g.buttons {
        button.bottom = g.caption.bottom;
    }
    g
}
fn dispatch_message(msg: &MSG) -> bool {
    if dialogs::pre_translate(msg) {
        return true;
    }
    // WM_QUIT bypasses the input and timer filters in PeekMessageW.
    if msg.message == WM_QUIT {
        return false;
    }
    // SAFETY: queued message on this UI thread, no Settings borrow across dispatch.
    unsafe {
        let _ = TranslateMessage(msg);
        DispatchMessageW(msg);
    }
    true
}

pub(super) fn run(
    no: registry::WindowNo,
    spec: tool::ToolSpec,
    shared: hub::Shared,
    diag: SharedDiagnostics,
    com_ready: bool,
    kept_hwnd: &mut bool,
) -> Result<()> {
    THREAD.set(true);
    let settings = shared.store.snapshot();
    language::initialize(&settings);
    let palette = appearance::current().unwrap_or_else(|| appearance::initialize(&settings, &diag));
    crate::theme::apply(palette.palette, palette.generation);
    startup::register_class()?;
    let rect = spec.placement(&settings).map(|p| p.0).unwrap_or(RECT {
        left: 0,
        top: 0,
        right: 1000,
        bottom: 760,
    });
    let title = language::strings().t(TextKey::Settings_Title);
    let class: Vec<_> = CURRENT.window_class.encode_utf16().chain(Some(0)).collect();
    // SAFETY: class/title buffers live through synchronous creation; this thread
    // owns the HWND and its renderer for the entire loop and explicit shutdown.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            PCWSTR(class.as_ptr()),
            &HSTRING::from(title),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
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
    let result = (|| -> Result<()> {
        // SAFETY: creation finished, no state borrow across frame recalculation.
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )?;
        }
        // SAFETY: live, UI-owned window; software resources stay on this thread.
        let g = unsafe { Gfx::new_quick_look(hwnd, GetDpiForWindow(hwnd).max(96))? };
        let mut engine = TextEngine::new()?;
        let assets = appearance_assets::prepare_tool(&settings, &mut engine, 0)?;
        let mut state = State {
            hwnd,
            no,
            g,
            engine,
            diag: diag.clone(),
            advanced: advanced_page::Model::new(shared.paths.clone()),
            sidebar_confirming: false,
            search_shortcut: None,
            downloads: Default::default(),
            web_searches: Default::default(),
            commands: Default::default(),
            custom_actions: Default::default(),
            search_filters: Default::default(),
            programs: Default::default(),
            about: Default::default(),
            opensource: Default::default(),
            store: shared.store,
            settings,
            navigation: Navigation::default(),
            pages: std::array::from_fn(|_| None),
            binding: Binding::default(),
            text: None,
            focus: Focus::Nav,
            keyboard: false,
            hover: None,
            pressed: None,
            dragging: false,
            scrollbar_drag: None,
            last_pointer: None,
            scroll_driver: ScrollDriver::Idle,
            hover_caption: None,
            pressed_caption: None,
            active: true,
            dirty: true,
            closing: false,
            hidden_for_exit: false,
            painted: false,
            title,
            width: 0.,
            height: 0.,
            level: 0.,
            font_generation: assets.font_generation,
            applied_generation: 0,
            palette,
            icons: Default::default(),
            pending_open: Vec::new(),
            pending_page: None,
            #[cfg(not(feature = "release"))]
            timing: PageTiming::default(),
            refresh_pending: false,
            palette_pending: false,
            refresh_posted: false,
            slot: Arc::new(AtomicIsize::new(hwnd.0 as isize)),
            gpu: None,
            tooltip: None,
            tooltip_pending: None,
            editors: Vec::new(),
            edit_sync: true,
            com_ready,
            autostart_state: oriel_core::autostart::State::Unavailable,
            autostart_busy: false,
            autostart_loaded: false,
            autostart_mode: oriel_core::autostart::Mode::Off,
            autostart_failed: None,
            path_error: None,
            picker_error: None,
            appearance_assets: Default::default(),
            accent: Default::default(),
            tag_error: None,
            slider_pending: Default::default(),
            slider_flushing: false,
            shortcuts: None,
            force_close: false,
        };
        state.icons.apply(hwnd, assets.product);
        state.resize();
        STATE.with(|cell| *cell.borrow_mut() = Some(state));
        if !hub::register(
            no,
            hwnd,
            false,
            registry::Kind::Tool(registry::ToolKind::Settings),
        ) {
            return Ok(());
        }
        appearance::apply_window_dwm(hwnd, &crate::theme::palette());
        #[cfg(not(feature = "release"))]
        record(
            &diag,
            "settings_window_created",
            &[("hwnd", &(hwnd.0 as isize).to_string())],
        );
        drain(hwnd);
        with(|s| {
            if s.pages[s.navigation.page as usize].is_none() {
                s.visit(Page::General);
            }
        });
        // SAFETY: own window, no state borrow; show without taking test input focus.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        with(|s| s.paint());
        bring_to_front(hwnd);
        with(|s| {
            // SAFETY: read monitor only, renderer publishes payload-free GPU wakes.
            let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
            s.gpu = spawn_gpu_init(monitor.0 as isize, s.slot.clone()).ok();
        });
        let mut msg = MSG::default();
        let mut prefetch = with(|s| !s.opensource.requested).unwrap_or(false);
        loop {
            // Give opening, input and close messages priority over the hidden
            // multiline EDIT. A direct visit starts the worker immediately.
            if prefetch {
                // SAFETY: wait only on this thread's queue, without a state borrow.
                let wake = unsafe {
                    MsgWaitForMultipleObjectsEx(None, 250, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
                };
                if wake == WAIT_TIMEOUT {
                    if !hub::process_exiting() {
                        with(|s| {
                            if !s.closing && !s.hidden_for_exit && !s.force_close {
                                s.visit_opensource();
                            }
                        });
                    }
                    prefetch = false;
                } else if wake == WAIT_OBJECT_0 {
                    // SAFETY: service sent messages too. A send alone leaves no
                    // posted message for GetMessageW and would strand prefetch.
                    if !unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE) }.as_bool() {
                        continue;
                    }
                }
            }
            // SAFETY: thread-owned queue and live stack MSG; blocks when idle.
            let got = unsafe { GetMessageW(&mut msg, None, 0, 0) }.0;
            if got == 0 {
                break;
            }
            if got < 0 {
                return Err(Error::from_win32());
            }
            if !dispatch_message(&msg) || with(|s| s.hidden_for_exit).unwrap_or(false) {
                break;
            }
            let frame = matches!(msg.message, frame_pump::WM_FRAME_PUMP | WM_MOUSEWHEEL);
            if !startup::finish_turn(hwnd, frame, false, dispatch_message, || {
                #[cfg(not(feature = "release"))]
                let sync = with(|s| s.pending_page.map(|_| Instant::now())).flatten();
                native_edit::sync();
                opensource_page::sync();
                with(|s| {
                    prefetch &= !s.opensource.requested && !s.closing;
                    #[cfg(not(feature = "release"))]
                    if let Some(start) = sync {
                        s.timing.edits += start.elapsed();
                    }
                    if s.dirty {
                        s.paint();
                    }
                });
            }) {
                break;
            }
        }
        Ok(())
    })();
    if download_page::program::active() {
        dialogs::close(false);
    }
    let skip_destroy = with(|s| s.hidden_for_exit).unwrap_or(false) || hub::process_exiting();
    if skip_destroy {
        with(State::stop_scroll_timer);
        frame_pump::forget(hwnd);
        // Whole-process exit: keep the hidden HWND and its child EDITs for OS
        // teardown instead of paying DestroyWindow's user32/IME cost.
        // SAFETY: hide our own tool HWND in case startup exited before WM_CLOSE.
        unsafe {
            if IsWindow(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_HIDE);
                *kept_hwnd = true;
            }
        }
    } else {
        // SAFETY: destroy the owned HWND before taking COM/native state out of TLS.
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
        "settings_loop_done"
    });
    let state = STATE.with(|cell| cell.borrow_mut().take());
    if let Some(mut s) = state {
        s.slot.store(0, Ordering::Release);
        if skip_destroy {
            // Do not send WM_SETICON or DeleteObject(HFONT) against live hidden
            // HWNDs; OS process termination reclaims them.
            std::mem::forget(s.icons);
        } else {
            s.icons.detach(hwnd);
        }
        #[cfg(not(feature = "release"))]
        step("tool_icons");
        if skip_destroy {
            std::mem::forget(s.editors);
            std::mem::forget(s.opensource.native.take());
        } else {
            drop(s.editors);
            drop(s.opensource.native.take());
        }
        #[cfg(not(feature = "release"))]
        step("settings_edit_drop");
        drop(s.pages);
        drop(s.text);
        drop(s.opensource);
        #[cfg(not(feature = "release"))]
        step("settings_pages_drop");
        drop(s.engine);
        #[cfg(not(feature = "release"))]
        step("settings_engine_drop");
        shutdown_tool_graphics(
            s.g,
            s.gpu.take(),
            #[cfg(not(feature = "release"))]
            &mut step,
        );
        #[cfg(not(feature = "release"))]
        step("settings_gfx_drop");
    }
    #[cfg(not(feature = "release"))]
    step("settings_state_drop");
    closed();
    hub::closed(no);
    #[cfg(not(feature = "release"))]
    step("settings_closed");
    result
}
fn closed() {
    with(|s| {
        s.stop_scroll_timer();
        frame_pump::forget(s.hwnd);
        if let Some(view) = &mut s.shortcuts {
            view.editor.cancel_recording();
        }
        s.search_shortcut = None;
    });
    hub::set_recording_shortcut(false);
}

impl State {
    pub(super) fn number(&self) -> registry::WindowNo {
        self.no
    }
    fn page(&self) -> &PageState {
        self.pages[self.navigation.page as usize]
            .as_ref()
            .expect("visited page")
    }
    fn page_mut(&mut self) -> &mut PageState {
        self.pages[self.navigation.page as usize]
            .as_mut()
            .expect("visited page")
    }
    /// Every key belongs to the shortcut that the user is choosing.
    fn is_recording(&self) -> bool {
        let page = self.shortcuts.as_ref();
        page.is_some_and(|page| page.editor.recording()) || self.is_recording_search_shortcut()
    }
    fn returning_to_general(&self) -> bool {
        matches!(self.pending_page, Some((Page::General, _, false)))
    }
    fn visit(&mut self, page: Page) {
        let started = Instant::now();
        #[cfg(not(feature = "release"))]
        {
            self.timing = PageTiming::default();
        }
        if self.navigation.page == page && self.pages[page as usize].is_some() {
            self.pending_page = Some((page, started, false));
            self.dirty = true;
            return;
        }
        uia::auxiliary::invalidate();
        if !self.shortcuts_visit(page) {
            return;
        }
        self.settle_scroll();
        self.stop_recording_search_shortcut();
        let first = self.navigation.visit(page);
        self.visit_browsers(page);
        self.forget_sidebar_prompt();
        if first {
            let mut controls = match page {
                Page::Downloads => self.downloads.build(&self.settings),
                Page::Sidebar => sidebar_page::build(&self.settings, self.sidebar_confirming),
                Page::Appearance => {
                    self.appearance_assets
                        .cache_previews(self.palette.generation);
                    appearance_page::build(&self.settings, self.appearance_assets.previews.clone())
                }
                Page::Recommended => recommended::build(),
                Page::Advanced => advanced_page::build(&self.advanced),
                Page::About => about_page::build(&self.about),
                Page::Shortcuts => {
                    self.shortcuts = Some(shortcuts_page::View::new());
                    Vec::new()
                }
                #[cfg(not(feature = "release"))]
                Page::Gallery => gallery::build(),
                _ => pages::build(page, &self.settings),
            };
            self.binding.load(&mut controls, &self.settings);
            if matches!(page, Page::Advanced | Page::Recommended) {
                self.advanced.decorate_takeover(
                    &mut controls,
                    CURRENT,
                    self.settings.get_bool("ExplorerTakeover") == Some(true),
                );
            }
            pages::dependencies(&mut controls, &self.settings);
            self.pages[page as usize] = Some(PageState {
                controls,
                text: Vec::new(),
                layout: controls::PageLayout::default(),
                scroll: Scroll::default(),
            });
        }
        if matches!(page, Page::General | Page::Recommended) {
            if first && self.autostart_busy {
                self.decorate_pages();
            } else if first {
                self.start_autostart(None);
            } else if !self.autostart_busy {
                // Retain the last state for this frame, then recheck external changes.
                hub::settings_message(Message::CheckAutostart);
            }
        }
        if page == Page::Appearance {
            if self.settings.get_bool("UseCustomAccent") == Some(true) {
                self.seed_accent();
            }
            self.request_product_previews();
            self.decorate_appearance();
            self.refresh_tag_names(true);
        }
        if page == Page::Advanced {
            self.visit_advanced();
        } else if page == Page::Recommended {
            self.query_associations();
        }
        if page == Page::About {
            self.visit_about();
        }
        if page == Page::OpenSource {
            self.visit_opensource();
        }
        self.opensource.native_sync = true;
        if page == Page::Downloads {
            self.visit_download_programs();
            downloads::history();
            self.sync_downloads();
        }
        if first && page == Page::Search {
            self.decorate_pages();
        }
        self.focus = Focus::Nav;
        #[cfg(not(feature = "release"))]
        if page == Page::Gallery {
            self.focus = Focus::Control(0);
        }
        self.edit_sync = true;
        if self.text.is_some() {
            match self.page_title() {
                Ok(title) => {
                    if let Some(text) = &mut self.text {
                        text.page = title;
                    }
                }
                Err(_) => self.text = None,
            }
        }
        self.hover = None;
        self.pressed = None;
        self.request_tooltip(None);
        self.pending_page = Some((page, started, first));
        // General/Recommended/Search initialization and Appearance tag sync already lay out.
        if !(first && matches!(page, Page::General | Page::Recommended | Page::Search))
            && page != Page::Appearance
        {
            self.layout_scroll();
        }
        #[cfg(not(feature = "release"))]
        {
            self.timing.model = started.elapsed().saturating_sub(self.timing.layout);
        }
        self.dirty = true;
    }
    #[cfg_attr(not(feature = "release"), track_caller)]
    fn refresh(&mut self) -> Result<()> {
        // A rebuilt Search row may have the same ordinal but a different path.
        if self.navigation.page == Page::Search {
            self.pressed = None;
        }
        self.refresh_pending = false;
        self.palette_pending = false;
        #[cfg(not(feature = "release"))]
        let started = Instant::now();
        uia::auxiliary::invalidate();
        self.flush_slider();
        self.settings = self.store.snapshot();
        if self.navigation.page == Page::Appearance
            && self.settings.get_bool("UseCustomAccent") == Some(true)
            && self
                .settings
                .get_string("CustomAccentColor")
                .is_none_or(|s| s.is_empty())
        {
            self.seed_accent();
            self.settings = self.store.snapshot();
        }
        language::initialize(&self.settings);
        let assets = appearance_assets::prepare_tool(
            &self.settings,
            &mut self.engine,
            self.font_generation,
        )?;
        self.font_generation = assets.font_generation;
        #[cfg(not(feature = "release"))]
        let assets_ms = started.elapsed().as_secs_f64() * 1000.;
        self.icons.apply(self.hwnd, assets.product);
        let strings = language::strings();
        self.title = strings.t(TextKey::Settings_Title);
        self.shortcuts_refresh();
        self.opensource.relocalize();
        for (i, page) in self.pages.iter_mut().enumerate() {
            if let Some(page) = page {
                #[cfg(not(feature = "release"))]
                if i == Page::Gallery as usize {
                    gallery::relocalize(&mut page.controls);
                }
                if i == Page::Downloads as usize {
                    self.downloads.preserve(&page.controls);
                    self.downloads.rebuild(
                        &mut page.controls,
                        &self.settings,
                        (self.navigation.page == Page::Downloads)
                            .then_some((&mut self.focus, &mut self.pressed)),
                    );
                }
                if i == Page::Sidebar as usize {
                    page.controls = sidebar_page::build(&self.settings, self.sidebar_confirming);
                }
                if i == Page::Appearance as usize {
                    let mut controls = appearance_page::build(
                        &self.settings,
                        self.appearance_assets.previews.clone(),
                    );
                    for c in &mut controls {
                        if let Some(old) = page.controls.iter().find(|old| old.id == c.id) {
                            match (&mut c.kind, &old.kind) {
                                (Kind::Radio(new), Kind::Radio(old)) => new.inherit_geometry(old),
                                (Kind::TextBox(new), Kind::TextBox(old))
                                    if old.text != old.committed =>
                                {
                                    new.text.clone_from(&old.text);
                                    new.committed.clone_from(&old.committed);
                                }
                                (
                                    Kind::ColorBox(new) | Kind::Hue(new),
                                    Kind::ColorBox(old) | Kind::Hue(old),
                                ) => {
                                    let rgb = new.rgb();
                                    *new = *old;
                                    new.sync_rgb(rgb);
                                }
                                _ => {}
                            }
                        }
                    }
                    page.controls = controls;
                }
                if let Some(p @ (Page::General | Page::Browsing | Page::Search | Page::Tools)) =
                    Page::from_index(i)
                {
                    let mut old =
                        std::mem::replace(&mut page.controls, pages::build(p, &self.settings));
                    if p == Page::Search {
                        self.web_searches.keep_boxes(&mut page.controls, &mut old);
                        self.commands.keep_boxes(&mut page.controls, &mut old);
                        self.custom_actions.keep_boxes(&mut page.controls, &mut old);
                        self.search_filters.keep_boxes(&mut page.controls, &mut old);
                    }
                }
                if i == Page::Recommended as usize {
                    page.controls = recommended::build();
                }
                if i == Page::Advanced as usize {
                    page.controls = advanced_page::build(&self.advanced);
                }
                if i == Page::About as usize {
                    self.about.update = updater::snapshot();
                    page.controls = about_page::build(&self.about);
                }
                self.binding.load(&mut page.controls, &self.settings);
                if matches!(
                    Page::from_index(i),
                    Some(Page::Advanced | Page::Recommended)
                ) {
                    self.advanced.decorate_takeover(
                        &mut page.controls,
                        CURRENT,
                        self.settings.get_bool("ExplorerTakeover") == Some(true),
                    );
                }
                pages::dependencies(&mut page.controls, &self.settings);
                page.text.clear();
            }
        }
        self.decorate_pages();
        self.decorate_appearance();
        self.refresh_tag_names(false);
        self.accent.clear_text();
        self.opensource.invalidate();
        self.text = None;
        self.request_tooltip(None);
        #[cfg(not(feature = "release"))]
        let model_ms = started.elapsed().as_secs_f64() * 1000. - assets_ms;
        self.resize();
        self.dirty = true;
        #[cfg(not(feature = "release"))]
        record(
            &self.diag,
            "settings_refresh",
            &[
                (
                    "source_line",
                    &std::panic::Location::caller().line().to_string(),
                ),
                ("assets_ms", &format!("{assets_ms:.3}")),
                ("model_ms", &format!("{model_ms:.3}")),
                (
                    "layout_ms",
                    &format!(
                        "{:.3}",
                        started.elapsed().as_secs_f64() * 1000. - assets_ms - model_ms
                    ),
                ),
            ],
        );
        Ok(())
    }
    fn resize(&mut self) {
        uia::auxiliary::invalidate();
        self.request_tooltip(None);
        self.last_pointer = None;
        self.edit_sync = true;
        let size = client_size(self.hwnd);
        let scale = 96. / self.g.dpi();
        self.width = size.0 as f32 * scale;
        self.height = size.1 as f32 * scale;
        self.level = oriel_core::view_mode::Metrics::from_settings(&self.settings).level() as f32;
        CAPTION_HEIGHT.set(46. + self.level);
        self.text = None;
        self.accent.clear_text();
        for page in self.pages.iter_mut().flatten() {
            page.text.clear();
            page.layout = controls::PageLayout::default();
        }
        if self.pages[self.navigation.page as usize].is_some() {
            self.layout_scroll();
        }
    }
    fn nav_width(&self) -> f32 {
        200. + 6. * self.level
    }
    fn layout_scroll(&mut self) {
        #[cfg(not(feature = "release"))]
        let start = Instant::now();
        self.layout_page();
        #[cfg(not(feature = "release"))]
        {
            self.timing.layout += start.elapsed();
        }
    }
    fn layout_page(&mut self) {
        if self.navigation.page == Page::OpenSource {
            self.opensource_layout();
            return;
        }
        if self.navigation.page == Page::Shortcuts {
            self.shortcuts_layout();
            return;
        }
        let view = (self.height - CAPTION_HEIGHT.get() - 80.).max(0.);
        if let Err(e) = self.prepare_controls() {
            error(&self.diag, &format!("settings text: {e}"));
        }
        let groups = if self.navigation.page == Page::Appearance {
            appearance_page::cards(&self.page().controls)
        } else if self.navigation.page == Page::Advanced {
            advanced_page::cards(&self.page().controls)
        } else if self.navigation.page == Page::About {
            about_page::cards(&self.page().controls)
        } else if self.navigation.page == Page::Sidebar {
            sidebar_page::cards(&self.page().controls)
        } else {
            pages::cards(self.navigation.page, &self.page().controls)
        };
        let widths: Vec<_> = self
            .page()
            .text
            .iter()
            .map(|t| controls::button_width(t.value.width(), f32::MAX))
            .collect();
        let width = (self.width - self.nav_width() - 44.).max(1.);
        let level = self.level;
        let density = oriel_core::view_mode::Metrics::from_settings(&self.settings).spacing;
        let download_page = self.navigation.page == Page::Downloads;
        let recommended_page = self.navigation.page == Page::Recommended;
        let arrange = |page: &PageState| {
            if download_page {
                return download_page::layout(
                    &page.controls,
                    &page.text,
                    &widths,
                    width,
                    level,
                    density,
                );
            }
            if recommended_page {
                return recommended::layout(&page.controls, &page.text, width, level, density);
            }
            controls::PageLayout::with_text(
                &page.controls,
                &groups,
                &widths,
                &page.text,
                width,
                level,
                density,
            )
        };
        let mut layout = arrange(self.page());
        let mut reflow = false;
        // Shape every control for its allocated slot, including paired buttons
        // and path pickers, so captions and secondary text respect that width.
        for (i, slot) in layout
            .slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.visible)
        {
            let width = (slot.rect[2] - slot.rect[0]).max(1.);
            if self.page().text.get(i).is_some_and(|t| t.width != width) {
                match advanced_page::prepare_text(
                    &self.engine,
                    &self.page().controls[i],
                    width,
                    self.level,
                ) {
                    Ok(text) => {
                        reflow |= slot.style.description
                            && !self.page().controls[i].description.is_empty();
                        self.page_mut().text[i] = text;
                    }
                    Err(e) => error(&self.diag, &format!("settings text: {e}")),
                }
            }
        }
        // Slot widths depend on button captions, never on the resulting row heights.
        if reflow {
            layout = arrange(self.page());
        }
        self.page_mut().scroll.layout(layout.height, view);
        self.page_mut().layout = layout;
        self.edit_sync = true;
        let height = self.height;
        for control in &mut self.page_mut().controls {
            if let Kind::Combo(combo) = &mut control.kind {
                combo.layout(height);
            }
        }
        let widths: Vec<_> = self
            .page()
            .layout
            .slots
            .iter()
            .map(|s| s.rect[2] - s.rect[0])
            .collect();
        for (control, width) in self.page_mut().controls.iter_mut().zip(widths) {
            if let Kind::Radio(radio) = &mut control.kind {
                radio.layout(width);
            }
        }
        self.sync_scroll_timer();
    }
    fn nav_rect(&self, page: Page) -> [f32; 4] {
        let mut y = CAPTION_HEIGHT.get() + 12.;
        for row in NAV_ROWS {
            if let NavRow::Page(p) = row {
                let rect = [8., y, self.nav_width() - 8., y + 32. + self.level];
                if p == page {
                    return rect;
                }
            }
            y += row.height(self.level);
        }
        [0.; 4]
    }
    fn card_rect(&self, index: usize) -> [f32; 4] {
        let r = self
            .page()
            .layout
            .slots
            .get(index)
            .map_or([0.; 4], |slot| slot.rect);
        let origin = CAPTION_HEIGHT.get() + 80. - self.page().scroll.offset;
        [
            self.nav_width() + 20. + r[0],
            origin + r[1],
            self.nav_width() + 20. + r[2],
            origin + r[3],
        ]
    }
    fn combo_anchor(&self, index: usize) -> [f32; 4] {
        controls::control_box_rect(&self.page().controls[index], self.card_rect(index))
    }
    fn request_tooltip(&mut self, index: Option<usize>) {
        if let Some(view) = &mut self.shortcuts {
            view.clear_tip();
        }
        clear_tooltip(&mut self.tooltip, &mut self.dirty);
        self.tooltip_pending = index.filter(|i| {
            self.page()
                .controls
                .get(*i)
                .is_some_and(|c| c.enabled && self.control_tooltip(*i).is_some())
        });
        // SAFETY: window-owned one-shot timer with no reentrant callback. No timer
        // remains active after it fires or when there is no tooltip to display.
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_TOOLTIP);
            if self.tooltip_pending.is_some() {
                SetTimer(self.hwnd, TIMER_TOOLTIP, TOOLTIP_MS, None);
            }
        }
    }
    fn control_tooltip(&self, index: usize) -> Option<&str> {
        let page = self.page();
        control_tooltip(
            page.controls.get(index)?,
            page.text.get(index),
            self.keyboard,
        )
    }
    fn page_title(&self) -> Result<TextLayout> {
        let title = language::strings().t(self.navigation.page.title());
        self.engine.layout_sized(
            &title.encode_utf16().collect::<Vec<_>>(),
            (self.width - self.nav_width() - 40.).max(1.),
            46. + self.level,
            TextStyle::Strong,
            false,
            Some(22. + self.level),
        )
    }
    fn prepare_text(&mut self) -> Result<()> {
        if self.text.is_none() {
            let engine = &self.engine;
            let strings = language::strings();
            let level = self.level;
            let layout = |s: &str, size, width, style| {
                engine.layout_sized(
                    &s.encode_utf16().collect::<Vec<_>>(),
                    width,
                    46. + level,
                    style,
                    false,
                    Some(size),
                )
            };
            let rows = NAV_ROWS
                .iter()
                .map(|row| {
                    let (key, glyph) = match row {
                        NavRow::Header(key) => (*key, None),
                        NavRow::Page(page) => (page.title(), Some(page.glyph())),
                        NavRow::Separator => (TextKey::Settings_Title, None),
                    };
                    Ok(NavText {
                        label: layout(
                            strings.t(key),
                            if matches!(row, NavRow::Header(_)) {
                                12. + level
                            } else {
                                13. + level
                            },
                            self.nav_width() - 54.,
                            TextStyle::Name,
                        )?,
                        icon: glyph
                            .map(|g| {
                                engine.layout_sized(
                                    &[g],
                                    22. + level,
                                    32. + level,
                                    TextStyle::Icon,
                                    false,
                                    Some(16. + level),
                                )
                            })
                            .transpose()?,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            self.text = Some(Text {
                title: layout(self.title, 13. + level, 240., TextStyle::Strong)?,
                gear: engine.layout_sized(
                    &[0xe713],
                    24. + level,
                    46. + level,
                    TextStyle::Icon,
                    false,
                    Some(14. + level),
                )?,
                rows,
                page: self.page_title()?,
                #[cfg(not(feature = "release"))]
                placeholder: layout(
                    strings.t(TextKey::Settings_LaterStep),
                    13. + level,
                    500.,
                    TextStyle::Name,
                )?,
            });
        }
        self.prepare_controls()?;
        if self.navigation.page == Page::Downloads {
            let page = self.pages[Page::Downloads as usize].as_mut().unwrap();
            self.downloads
                .prepare_visible(page, &self.engine, self.level)?;
        }
        Ok(())
    }
    /// Shape once before positioning native EDITs. Paint and hit-testing then use
    /// the same cached card layout, including measured side-by-side buttons.
    fn prepare_controls(&mut self) -> Result<()> {
        if self.navigation.page == Page::OpenSource {
            return self.opensource_prepare();
        }
        if self.navigation.page == Page::Shortcuts {
            return self.shortcuts_prepare();
        }
        if self.navigation.page == Page::Appearance {
            self.accent.prepare(&self.engine, self.level)?;
        }
        let index = self.navigation.page as usize;
        let page = self.pages[index].as_ref().unwrap();
        if page.text.len() != page.controls.len() {
            if self.navigation.page == Page::Downloads {
                let width = (self.width - self.nav_width() - 44.).max(1.);
                let page = self.pages[index].as_mut().unwrap();
                return self
                    .downloads
                    .prepare(page, &self.engine, width, self.level);
            }
            let text = page
                .controls
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let width = page
                        .layout
                        .slots
                        .get(i)
                        .filter(|slot| slot.visible)
                        .map_or((self.width - self.nav_width() - 44.).max(1.), |slot| {
                            (slot.rect[2] - slot.rect[0]).max(1.)
                        });
                    advanced_page::prepare_text(&self.engine, c, width, self.level)
                })
                .collect::<Result<Vec<_>>>()?;
            self.pages[index].as_mut().unwrap().text = text;
        }
        Ok(())
    }
    pub(super) fn paint(&mut self) {
        if self.closing || !self.dirty {
            return;
        }
        validate_direct_paint(self.hwnd);
        self.paint_validated();
    }
    fn paint_validated(&mut self) {
        if self.closing {
            return;
        }
        #[cfg(not(feature = "release"))]
        let dispatch = self.pending_page.map(|(_, start, _)| {
            let t = &self.timing;
            start.elapsed().saturating_sub(
                t.model + t.layout + t.edits + t.hook_edit + t.hook_license + t.title,
            )
        });
        #[cfg(not(feature = "release"))]
        let shape = self.pending_page.map(|_| Instant::now());
        if let Err(e) = self.prepare_text() {
            error(&self.diag, &format!("settings text: {e}"));
            return;
        }
        let p = self.palette.palette;
        appearance::palette_frame(&self.diag, "settings");
        let geometry = geometry(self.hwnd);
        // SAFETY: only a synchronous zoom-state query on this thread's HWND.
        let zoomed = unsafe { IsZoomed(self.hwnd).as_bool() };
        let text = self.text.as_ref().unwrap();
        let page = self.pages[self.navigation.page as usize].as_ref().unwrap();
        let nav_width = self.nav_width();
        let title_height = CAPTION_HEIGHT.get();
        let width = self.width;
        let height = self.height;
        let level = self.level;
        let hover_caption = self.hover_caption;
        let pressed_caption = self.pressed_caption;
        let active = self.active;
        let dpi = self.g.dpi();
        let selected = self.navigation.page;
        let hover = self.hover;
        let pressed = self.pressed;
        let keyboard = self.keyboard;
        let focus = self.focus;
        let tooltip = &self.tooltip;
        let tooltip_pending = self.tooltip_pending;
        let accent = &self.accent;
        let shortcuts = &self.shortcuts;
        let about = &self.about;
        let opensource = &self.opensource;
        let header_text = p.settings_header_text();
        let scrollbar = self.scrollbar();
        let offset = page.scroll.offset;
        let translated = |r: [f32; 4]| {
            let origin = title_height + 80. - offset;
            [
                nav_width + 20. + r[0],
                origin + r[1],
                nav_width + 20. + r[2],
                origin + r[3],
            ]
        };
        let card_rect =
            |i: usize| translated(page.layout.slots.get(i).map_or([0.; 4], |slot| slot.rect));
        let combo_anchor = |i| controls::control_box_rect(&page.controls[i], card_rect(i));
        #[cfg(not(feature = "release"))]
        let draw = shape.map(|start| {
            self.timing.layout += start.elapsed();
            Instant::now()
        });
        let drawn = self.g.draw(
            |frame| {
                frame.fill([0., 0., width, height], p.bg_mica);
                frame.fill([0., title_height, nav_width, height], p.chrome);
                paint_caption(
                    frame,
                    &geometry,
                    hover_caption,
                    pressed_caption,
                    zoomed,
                    dpi,
                    active,
                );
                frame.text_layout(&text.gear, [12., 0., 40., title_height], p.accent.rgb, 1.);
                frame.text_layout(
                    &text.title,
                    [40., 0., width - 160., title_height],
                    p.text_primary.rgb,
                    1.,
                );
                frame.line([0., title_height], [width, title_height], p.border_subtle);
                frame.line(
                    [nav_width, title_height],
                    [nav_width, height],
                    p.border_subtle,
                );
                let mut y = title_height + 12.;
                for (row, t) in NAV_ROWS.iter().zip(&text.rows) {
                    match row {
                        NavRow::Header(_) => {
                            frame.text_layout(
                                &t.label,
                                controls::nav_text_rect(
                                    [16., y, nav_width - 12., y + 28. + level],
                                    t.label.bounds(),
                                ),
                                header_text,
                                1.,
                            );
                        }
                        NavRow::Separator => {
                            frame.line([16., y + 10.], [nav_width - 16., y + 10.], p.border_subtle);
                        }
                        NavRow::Page(id) => {
                            let r = [8., y, nav_width - 8., y + 32. + level];
                            let (bg, fg) = controls::nav_colors(
                                p,
                                selected == *id,
                                hover == Some(Target::Nav(*id)),
                            );
                            frame.rounded_fill(r, crate::theme::metrics::ROW_RADIUS, bg);
                            if let Some(icon) = &t.icon {
                                frame.text_layout(
                                    icon,
                                    controls::nav_text_rect(
                                        [18., y, 42. + level, y + 32. + level],
                                        icon.bounds(),
                                    ),
                                    fg,
                                    1.,
                                );
                            }
                            frame.text_layout(
                                &t.label,
                                controls::nav_text_rect(
                                    [50. + level, y, nav_width - 16., y + 32. + level],
                                    t.label.bounds(),
                                ),
                                fg,
                                1.,
                            );
                            if *id == Page::About && updater::has_available_update() {
                                frame.disc(
                                    [nav_width - 20., y + (32. + level) * 0.5],
                                    3.5,
                                    p.accent.rgb,
                                );
                            }
                            if keyboard && focus == Focus::Nav && *id == selected {
                                let focus = if p.is_high_contrast {
                                    fg
                                } else {
                                    p.focus_visual
                                };
                                frame.rounded_outline(
                                    [r[0] + 2., r[1] + 2., r[2] - 2., r[3] - 2.],
                                    crate::theme::metrics::ROW_RADIUS,
                                    p.focus_stroke_width,
                                    focus,
                                );
                            }
                        }
                    }
                    y += row.height(level);
                }
                frame.text_layout(
                    &text.page,
                    [
                        nav_width + 20.,
                        title_height + 18.,
                        width - 24.,
                        title_height + 66.,
                    ],
                    p.text_primary.rgb,
                    1.,
                );
                frame.clip([nav_width + 1., title_height + 76., width, height]);
                #[cfg(not(feature = "release"))]
                if page.controls.is_empty()
                    && !matches!(selected, Page::Shortcuts | Page::OpenSource)
                {
                    frame.text_layout(
                        &text.placeholder,
                        [nav_width + 20., title_height + 84., width - 24., height],
                        p.text_secondary.rgb,
                        1.,
                    );
                }
                if selected == Page::Shortcuts {
                    if let Some(view) = shortcuts {
                        view.draw(
                            frame,
                            p,
                            if let Some(Target::Shortcut(i)) = hover {
                                Some(i)
                            } else {
                                None
                            },
                            if let Some(Target::Shortcut(i)) = pressed {
                                Some(i)
                            } else {
                                None
                            },
                            if let Focus::Shortcut(i) = focus {
                                keyboard.then_some(i)
                            } else {
                                None
                            },
                            level,
                        );
                    }
                }
                if selected == Page::OpenSource {
                    opensource.draw(
                        frame,
                        p,
                        keyboard && matches!(focus, Focus::Control(_)),
                        &page.scroll,
                    );
                }
                for card in page.layout.cards.iter().filter(|c| c.grouped) {
                    let r = translated(card.rect);
                    if r[3] > title_height + 76. && r[1] < height {
                        frame.rounded_fill(r, crate::theme::metrics::CARD_RADIUS, p.card);
                        frame.rounded_outline(
                            r,
                            crate::theme::metrics::CARD_RADIUS,
                            1.,
                            p.border_subtle,
                        );
                    }
                }
                for divider in &page.layout.dividers {
                    let mut r = translated(*divider);
                    r[3] = r[1] + 1. / frame.dpi_scale();
                    if r[3] > title_height + 76. && r[1] < height {
                        frame.fill(r, p.border_subtle);
                    }
                }
                for (i, (control, t)) in page.controls.iter().zip(&page.text).enumerate() {
                    let Some(slot) = page.layout.slots.get(i).filter(|slot| slot.visible) else {
                        continue;
                    };
                    let r = card_rect(i);
                    if r[3] > title_height + 76. && r[1] < height {
                        if selected == Page::About && control.id == "about.product" {
                            about_page::draw_product(frame, r, t, about, p);
                            continue;
                        }
                        t.draw_row(
                            frame,
                            control,
                            r,
                            &p,
                            Visual {
                                hover: hover == Some(Target::Control(i)),
                                pressed: pressed == Some(Target::Control(i)),
                                focused: focus == Focus::Control(i)
                                    && !uia::auxiliary::has_focus_override()
                                    && (keyboard || matches!(control.kind, Kind::TextBox(_))),
                            },
                            slot.style,
                            [title_height + 76., height],
                        );
                        if selected == Page::Appearance {
                            accent.draw(
                                frame,
                                control,
                                r,
                                &p,
                                &self.settings,
                                focus == Focus::Control(i) && keyboard,
                            );
                            if let Some(color) = tag_names::color(&control.id) {
                                frame.disc(
                                    [r[0] + 24., (r[1] + r[3]) * 0.5],
                                    5.,
                                    crate::theme::badges::tag(color),
                                );
                            }
                        }
                    }
                }
                frame.unclip();
                if selected != Page::OpenSource && page.scroll.max > 0. {
                    frame.rounded_fill(scrollbar, 2., p.scrollbar_thumb);
                }
                for (i, (control, t)) in page.controls.iter().zip(&page.text).enumerate() {
                    if let Kind::Combo(combo) = &control.kind {
                        t.popup(frame, combo, combo_anchor(i), [width, height], &p);
                    }
                }
                if let (Some(t), Some(i)) = (&tooltip, tooltip_pending) {
                    let anchor = if let Kind::Combo(combo) = &page.controls[i].kind {
                        if combo.open {
                            let r = combo.popup(combo_anchor(i), [width, height]);
                            let y = r[1] + combo.highlight as f32 * combo.row_height
                                - combo.scroll.offset;
                            [r[0], y, r[2], y + combo.row_height]
                        } else {
                            card_rect(i)
                        }
                    } else {
                        card_rect(i)
                    };
                    tooltip::draw(frame, t, anchor, [width, height], true);
                } else if selected == Page::Shortcuts {
                    if let (Some(t), Some(r)) =
                        (&tooltip, shortcuts.as_ref().and_then(|v| v.tooltip_rect()))
                    {
                        tooltip::draw(frame, t, r, [width, height], true);
                    }
                }
                uia::auxiliary::draw_focus(frame);
            },
            false,
        );
        if let Err(e) = drawn {
            error(
                &self.diag,
                &format!("settings draw {}: {}", e.source, e.error),
            );
            // SAFETY: recovery stays on the owning UI thread.
            let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
            let recovery = self.g.recover(monitor);
            finish_recovery(self.hwnd, &mut self.dirty, recovery.is_ok());
            if let Err(e) = recovery {
                error(&self.diag, &format!("settings recovery: {e}"));
            }
            return;
        }
        #[cfg(not(feature = "release"))]
        let present = draw.map(|start| start.elapsed().saturating_sub(self.g.submission_cpu));
        #[cfg(not(feature = "release"))]
        let open_events = Instant::now();
        let cold = !self.painted;
        #[cfg(feature = "release")]
        let _ = cold;
        for started in self.pending_open.drain(..) {
            #[cfg(feature = "release")]
            let _ = started;
            #[cfg(not(feature = "release"))]
            record(
                &self.diag,
                "settings_window_open",
                &[
                    ("cold", if cold { "1" } else { "0" }),
                    (
                        "ms",
                        &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.),
                    ),
                ],
            );
        }
        if let Some((page, start, first)) = self.pending_page.take() {
            if page == Page::OpenSource && first && self.opensource.native_sync {
                // Wake the normal EDIT pass after paint. No child handle or
                // show command is queued: navigation and close still win.
                let _ = platform::post(self.hwnd, WM_NULL);
            }
            #[cfg(feature = "release")]
            let _ = start;
            #[cfg(not(feature = "release"))]
            let ms = |d: Duration| format!("{:.3}", d.as_secs_f64() * 1000.);
            #[cfg(not(feature = "release"))]
            record(
                &self.diag,
                "settings_page",
                &[
                    ("page", page.id()),
                    ("first", if first { "1" } else { "0" }),
                    (
                        "queue_ms",
                        &format!("{:.3}", self.timing.queue.as_secs_f64() * 1000.),
                    ),
                    (
                        "model_ms",
                        &format!("{:.3}", self.timing.model.as_secs_f64() * 1000.),
                    ),
                    (
                        "layout_ms",
                        &format!("{:.3}", self.timing.layout.as_secs_f64() * 1000.),
                    ),
                    (
                        "edit_ms",
                        &format!("{:.3}", self.timing.edits.as_secs_f64() * 1000.),
                    ),
                    (
                        "hook_edit_ms",
                        &format!("{:.3}", self.timing.hook_edit.as_secs_f64() * 1000.),
                    ),
                    (
                        "hook_license_ms",
                        &format!("{:.3}", self.timing.hook_license.as_secs_f64() * 1000.),
                    ),
                    ("license_name_ms", &ms(self.timing.license_name)),
                    ("license_resolve_ms", &ms(self.timing.license_resolve)),
                    ("license_font_ms", &ms(self.timing.license_font)),
                    ("license_move_ms", &ms(self.timing.license_move)),
                    ("license_text_ms", &ms(self.timing.license_text)),
                    ("license_show_ms", &ms(self.timing.license_show)),
                    ("license_focus_ms", &ms(self.timing.license_focus)),
                    ("license_moves", &self.timing.license_moves.to_string()),
                    (
                        "title_ms",
                        &format!("{:.3}", self.timing.title.as_secs_f64() * 1000.),
                    ),
                    (
                        "dispatch_ms",
                        &format!("{:.3}", dispatch.unwrap_or_default().as_secs_f64() * 1000.),
                    ),
                    (
                        "open_event_ms",
                        &format!("{:.3}", open_events.elapsed().as_secs_f64() * 1000.),
                    ),
                    (
                        "draw_ms",
                        &format!("{:.3}", self.g.submission_cpu.as_secs_f64() * 1000.),
                    ),
                    (
                        "present_ms",
                        &format!("{:.3}", present.unwrap_or_default().as_secs_f64() * 1000.),
                    ),
                    (
                        "ms",
                        &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.),
                    ),
                ],
            );
        }
        if !self.painted {
            uia::auxiliary::first_frame(self.hwnd);
        }
        self.painted = true;
        self.dirty = false;
        appearance::acknowledge(self.no, self.palette.generation);
        // A queued palette must be presented before page rebuilding. Coalesce
        // imported keys and palette decoration into one existing inbox turn.
        if (self.refresh_pending || self.palette_pending)
            && !self.refresh_posted
            && appearance::current().is_none_or(|p| p.generation == self.palette.generation)
        {
            self.refresh_posted = true;
            hub::settings_message(Message::Refresh);
        }
    }
    fn scrollbar(&self) -> [f32; 4] {
        let scroll = &self.page().scroll;
        let top = CAPTION_HEIGHT.get() + 80.;
        let view = (self.height - top).max(1.);
        let h = (view * view / (view + scroll.max)).max(24.).min(view);
        let y = top + (view - h) * scroll.offset / scroll.max.max(1.);
        [self.width - 9., y, self.width - 5., y + h]
    }
    fn changed(&mut self, i: usize, start: Instant) {
        self.changed_page(self.navigation.page, i, start);
    }
    fn commit_edit(&mut self, page: Page, index: usize, text: String) {
        let start = Instant::now();
        if page == Page::Downloads {
            let id = self.pages[page as usize]
                .as_ref()
                .and_then(|p| p.controls.get(index))
                .map(|c| c.id.as_str());
            if let Some(id @ (download_page::PROGRAM_PORT | download_page::PROGRAM_SECRET)) = id {
                let id = id.to_owned();
                self.edit_program(&id, text);
                return;
            }
        }
        if let Some(c) = self.pages[page as usize]
            .as_mut()
            .and_then(|p| p.controls.get_mut(index))
        {
            if let Kind::TextBox(t) = &mut c.kind {
                t.text = text;
                if t.commit() {
                    self.changed_page(page, index, start);
                }
            }
        }
    }
    fn changed_page(&mut self, page: Page, i: usize, start: Instant) {
        uia::auxiliary::invalidate();
        let slider = page == Page::Appearance
            && matches!(
                self.pages[page as usize].as_ref().unwrap().controls[i].kind,
                Kind::Slider(_)
            );
        if slider && !self.slider_flushing {
            if self
                .slider_pending
                .pending()
                .is_some_and(|p| *p != (page, i))
            {
                self.flush_slider();
            }
            self.slider_pending.push((page, i));
            self.refresh_control_text(page, i);
            self.sync_scroll_timer();
            self.dirty = true;
            #[cfg(not(feature = "release"))]
            record(
                &self.diag,
                "slider_step",
                &[
                    (
                        "id",
                        &self.pages[page as usize].as_ref().unwrap().controls[i].id,
                    ),
                    (
                        "ms",
                        &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.),
                    ),
                ],
            );
            return;
        }
        let picker = matches!(
            self.pages[page as usize].as_ref().unwrap().controls[i].kind,
            Kind::ColorBox(_) | Kind::Hue(_)
        );
        self.edit_sync |= !picker;
        #[cfg(feature = "release")]
        let _ = start;
        if self.page_action(page, i) {
            #[cfg(not(feature = "release"))]
            // The action may have rebuilt the page with fewer controls.
            if self.pages[page as usize]
                .as_ref()
                .and_then(|p| p.controls.get(i))
                .is_some_and(|c| c.id == "appearance.accent.reset")
            {
                record(
                    &self.diag,
                    "settings_control_changed",
                    &[
                        ("id", "appearance.accent.reset"),
                        ("key", "UseCustomAccent"),
                        (
                            "ms",
                            &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.),
                        ),
                    ],
                );
            }
            return;
        }
        let c = &self.pages[page as usize]
            .as_ref()
            .expect("built page")
            .controls[i];
        if let Some((key, value)) = self.binding.change(c) {
            if key == "ExplorerTakeover" {
                #[cfg(not(feature = "release"))]
                let id = c.id.clone();
                self.apply_takeover(value.as_bool());
                #[cfg(not(feature = "release"))]
                record(
                    &self.diag,
                    "settings_control_changed",
                    &[
                        ("id", &id),
                        ("key", key),
                        (
                            "ms",
                            &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.),
                        ),
                    ],
                );
                self.dirty = true;
                return;
            }
            if let Err(e) = self.store.set(key, value) {
                error(&self.diag, &format!("settings control: {e}"));
            }
            #[cfg(not(feature = "release"))]
            record(
                &self.diag,
                "settings_control_changed",
                &[
                    ("id", &c.id),
                    ("key", key),
                    (
                        "ms",
                        &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.),
                    ),
                ],
            );
        }
        if picker {
            self.dirty = true;
            return;
        }
        if slider {
            self.refresh_control_text(page, i);
            self.dirty = true;
            return;
        }
        #[cfg(not(feature = "release"))]
        if page == Page::Gallery && c.enabled && !self.binding.loading {
            record(
                &self.diag,
                "settings_control_changed",
                &[
                    ("id", &c.id),
                    ("key", ""),
                    (
                        "ms",
                        &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.),
                    ),
                ],
            );
            if matches!(c.kind, Kind::Hyperlink | Kind::Button(_)) {
                record(
                    &self.diag,
                    "settings_gallery_action",
                    &[("id", &c.id), ("role", &format!("{:?}", c.data().role))],
                );
            }
        }
        self.pages[page as usize]
            .as_mut()
            .expect("built page")
            .text
            .clear();
        self.dirty = true;
    }
    #[cfg(not(feature = "release"))]
    fn activate(&mut self, id: &str) {
        if let Some(page) = id.strip_prefix("nav.").and_then(Page::parse) {
            if Page::ALL.contains(&page) {
                self.visit(page);
            }
            return;
        }
        let Some(i) = self
            .page()
            .controls
            .iter()
            .position(|c| c.id == id && c.enabled && c.visible)
        else {
            return;
        };
        self.focus = Focus::Control(i);
        self.reveal_control(i);
        self.edit_sync = true;
        let start = Instant::now();
        if self.page_mut().controls[i].key(Key::Space, now_ms()) {
            self.changed(i, start);
        }
        self.sync_scroll_timer();
        self.dirty = true;
    }
    fn key(&mut self, key: Key) {
        uia::auxiliary::invalidate();
        if let Some((index, sub)) = uia::auxiliary::take_focus() {
            if let Some(Kind::Radio(radio)) = index
                .checked_sub(4)
                .and_then(|i| self.page().controls.get(i as usize))
                .map(|c| &c.kind)
            {
                let child = sub.saturating_sub(1) as usize;
                let target = match key {
                    Key::Enter | Key::Space => Some(child),
                    Key::Left | Key::Up => Some(child.saturating_sub(1)),
                    Key::Right | Key::Down => {
                        Some((child + 1).min(radio.items.len().saturating_sub(1)))
                    }
                    Key::Home => Some(0),
                    Key::End => Some(radio.items.len().saturating_sub(1)),
                    _ => None,
                };
                if let Some(target) = target {
                    let _ = self.accessibility_action(
                        index,
                        target as u32 + 1,
                        uia::auxiliary::Action::Select,
                    );
                    return;
                }
            }
        }
        if self.opensource_key(key) {
            return;
        }
        if self.shortcuts_key(key) {
            self.sync_scroll_timer();
            return;
        }
        if self.accent_key(key, false) {
            return;
        }
        self.edit_sync = true;
        self.keyboard = true;
        self.request_tooltip(None);
        self.dirty = true;
        let key = if self.navigation.page == Page::Recommended
            && matches!(self.focus, Focus::Control(_))
            && self.open_combo().is_none()
            && matches!(key, Key::Up | Key::Down | Key::Left | Key::Right)
        {
            Key::Tab(matches!(key, Key::Up | Key::Left))
        } else {
            key
        };
        if let Key::Tab(reverse) = key {
            self.focus = match self.focus {
                Focus::Nav => {
                    let next = controls::next_focus(&self.page().controls, None, reverse);
                    next.map_or(Focus::Nav, Focus::Control)
                }
                Focus::Control(i) => {
                    let next = controls::next_focus(&self.page().controls, Some(i), reverse);
                    if next.is_none_or(|n| if reverse { n >= i } else { n <= i }) {
                        Focus::Nav
                    } else {
                        Focus::Control(next.unwrap())
                    }
                }
                Focus::Shortcut(_) => Focus::Nav,
            };
            for c in &mut self.page_mut().controls {
                if let Kind::Combo(c) = &mut c.kind {
                    c.open = false;
                }
            }
            if self.navigation.page == Page::Downloads {
                let target = match self.focus {
                    Focus::Control(i) => Some(Target::Control(i)),
                    _ => None,
                };
                self.leave_inline(target);
            }
        } else {
            match self.focus {
                Focus::Nav if matches!(key, Key::Down | Key::Up) => {
                    let previous = self.navigation.page;
                    let page = self
                        .navigation
                        .move_by(if key == Key::Down { 1 } else { -1 });
                    self.navigation.page = previous;
                    self.visit(page);
                }
                Focus::Control(i) => {
                    let consume = match &self.page().controls[i].kind {
                        Kind::Combo(c) => {
                            c.open
                                || matches!(key, Key::Enter | Key::Space | Key::F4 | Key::AltDown)
                        }
                        Kind::Slider(_) | Kind::Radio(_) => true,
                        Kind::TextBox(_) => matches!(key, Key::Enter | Key::Esc | Key::Char(_)),
                        _ => matches!(key, Key::Space | Key::Enter | Key::Esc),
                    };
                    if consume {
                        let start = Instant::now();
                        if self.page_mut().controls[i].key(key, now_ms()) {
                            self.changed(i, start);
                        }
                    } else {
                        self.page_mut().scroll.key(key);
                    }
                }
                _ => {
                    self.page_mut().scroll.key(key);
                }
            }
        }
        if let Focus::Control(i) = self.focus {
            self.reveal_control(i);
            self.request_tooltip(Some(i));
        }
        self.sync_scroll_timer();
    }
    fn reveal_control(&mut self, i: usize) {
        let r = self.card_rect(i);
        let origin = CAPTION_HEIGHT.get() + 80. - self.page().scroll.offset;
        self.page_mut().scroll.reveal(r[1] - origin, r[3] - origin);
    }
    fn open_combo(&self) -> Option<usize> {
        self.page()
            .controls
            .iter()
            .position(|c| matches!(&c.kind, Kind::Combo(combo) if combo.open))
    }
    fn hover_popup(&mut self) {
        let (Some(point), Some(i)) = (self.last_pointer, self.open_combo()) else {
            return;
        };
        let Kind::Combo(combo) = &self.page().controls[i].kind else {
            return;
        };
        let r = combo.popup(self.combo_anchor(i), [self.width, self.height]);
        if point[0] < r[0] || point[0] >= r[2] || point[1] < r[1] || point[1] >= r[3] {
            return;
        }
        if let Kind::Combo(combo) = &mut self.page_mut().controls[i].kind {
            let changed = combo.hover(point[1] - r[1]);
            let highlight = combo.highlight;
            self.dirty |= changed;
            self.hover = Some(Target::Popup(highlight));
            if changed || self.tooltip_pending != Some(i) {
                self.request_tooltip(Some(i));
            }
        }
    }
    fn wheel(&mut self, point: [f32; 2], delta: i16) {
        self.last_pointer = Some(point);
        self.request_tooltip(None);
        let animate = appearance::animations_enabled(&self.settings);
        let popup = self.open_combo();
        let page = self.pages[self.navigation.page as usize]
            .as_mut()
            .expect("visited page");
        let scroll = if let Some(i) = popup {
            let Kind::Combo(combo) = &mut page.controls[i].kind else {
                return;
            };
            &mut combo.scroll
        } else {
            &mut page.scroll
        };
        let old_offset = scroll.offset;
        if !apply_wheel(
            scroll,
            delta,
            animate,
            crate::anim::now_ms(),
            &mut self.dirty,
            (popup.is_none() && self.navigation.page != Page::OpenSource)
                .then_some(&mut self.edit_sync),
        ) {
            return;
        }
        if scroll.offset != old_offset {
            uia::auxiliary::invalidate();
            if popup.is_some() {
                self.hover_popup();
            }
        }
        self.sync_scroll_timer();
    }
    fn mouse_move(&mut self, point: [f32; 2]) {
        if self.open_combo().is_some() {
            uia::auxiliary::invalidate();
        }
        let pointer_tooltip = pointer_takes_tooltip(self.keyboard, self.last_pointer, Some(point));
        let take_pointer = self.keyboard && pointer_tooltip;
        self.last_pointer = Some(point);
        if pointer_tooltip {
            self.keyboard = false;
        }
        if self.dragging {
            if let Some(Target::Control(i)) = self.pressed {
                let r = self.card_rect(i);
                let start = Instant::now();
                if let Kind::Slider(slider) = &mut self.page_mut().controls[i].kind {
                    if slider.drag(point[0], r[2] - 220., 155.) {
                        self.changed(i, start);
                    }
                }
                self.accent_pointer(i, point);
            }
        }
        if let Some((start, offset)) = self.scrollbar_drag {
            self.edit_sync = true;
            let view = (self.height - CAPTION_HEIGHT.get() - 80.).max(1.);
            let thumb = self.scrollbar();
            let scroll = &mut self.page_mut().scroll;
            scroll.jump(
                offset + (point[1] - start) * scroll.max / (view - (thumb[3] - thumb[1])).max(1.),
            );
            self.dirty = true;
        }
        let hit = self.hit(point);
        if hit != self.hover || take_pointer {
            self.hover = hit;
            if pointer_tooltip {
                self.request_tooltip(match hit {
                    Some(Target::Control(i)) => Some(i),
                    Some(Target::Popup(_)) => self.open_combo(),
                    _ => None,
                });
                if let Some(Target::Shortcut(i)) = hit {
                    self.shortcuts_tip(i);
                }
            }
        }
        if pointer_tooltip {
            self.hover_popup();
        }
        self.sync_scroll_timer();
    }
    fn tick_scroll(&mut self, now_ms: f64) {
        self.advance_scroll(Some(now_ms));
        self.sync_scroll_timer();
    }

    fn advance_scroll(&mut self, now_ms: Option<f64>) {
        let moved = step_scroll(&mut self.page_mut().scroll, now_ms);
        let mut popup_moved = false;
        for control in &mut self.page_mut().controls {
            if let Kind::Combo(combo) = &mut control.kind {
                if combo.open {
                    popup_moved |= step_scroll(&mut combo.scroll, now_ms);
                }
            }
        }
        if moved || popup_moved {
            uia::auxiliary::invalidate();
            self.edit_sync |= moved && self.navigation.page != Page::OpenSource;
            self.dirty = true;
        }
        if popup_moved {
            self.hover_popup();
        }
    }
    fn scrolling(&self) -> bool {
        self.pages[self.navigation.page as usize]
            .as_ref()
            .is_some_and(|page| {
                page.scroll.animating()
                    || page.controls.iter().any(|c| {
                        matches!(&c.kind, Kind::Combo(combo) if combo.open && combo.scroll.animating())
                    })
            })
    }
    fn sync_scroll_timer(&mut self) {
        if self.closing
            || self.hidden_for_exit
            || !(self.scrolling() || self.slider_pending.is_pending())
        {
            self.stop_scroll_timer();
            return;
        }
        if self.scroll_driver != ScrollDriver::Idle {
            return;
        }
        // SAFETY: read-only queries on our own HWND. Late input must not rearm a hidden tool.
        if unsafe { IsWindowVisible(self.hwnd).as_bool() && !IsIconic(self.hwnd).as_bool() } {
            self.scroll_driver =
                ScrollDriver::start(frame_pump::start(self.hwnd, TIMER_SCROLL), || {
                    // SAFETY: window-owned fallback timer, no callback.
                    unsafe { SetTimer(self.hwnd, TIMER_SCROLL, 16, None) }
                });
        }
        if self.scroll_driver == ScrollDriver::Idle {
            self.settle_scroll();
        }
    }
    fn stop_scroll_timer(&mut self) {
        match self.scroll_driver {
            ScrollDriver::Idle => return,
            ScrollDriver::Pump => frame_pump::stop(self.hwnd, TIMER_SCROLL),
            ScrollDriver::Timer => {
                // SAFETY: stop only the fallback timer we armed on this Settings HWND.
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_SCROLL);
                }
            }
        }
        self.scroll_driver = ScrollDriver::Idle;
    }
    fn settle_scroll(&mut self) {
        self.stop_scroll_timer();
        if !self.closing && self.scrolling() {
            self.advance_scroll(None);
        }
        self.flush_slider();
    }
    fn scroll_frame(&mut self, driver: ScrollDriver) {
        if self.scroll_driver == driver {
            self.flush_slider();
            self.tick_scroll(crate::anim::now_ms());
        }
    }
    fn flush_slider(&mut self) {
        if let Some((page, index)) = self.slider_pending.take() {
            self.slider_flushing = true;
            self.changed_page(page, index, Instant::now());
            self.slider_flushing = false;
        }
    }
    fn refresh_control_text(&mut self, page: Page, index: usize) {
        let p = self.pages[page as usize].as_ref().unwrap();
        if p.text.len() != p.controls.len() {
            return;
        }
        let width = p
            .layout
            .slots
            .get(index)
            .map_or((self.width - self.nav_width() - 44.).max(1.), |s| {
                s.rect[2] - s.rect[0]
            });
        if let Ok(text) =
            advanced_page::prepare_text(&self.engine, &p.controls[index], width, self.level)
        {
            self.pages[page as usize].as_mut().unwrap().text[index] = text;
        }
    }
    fn hit(&self, point: [f32; 2]) -> Option<Target> {
        if self.navigation.page == Page::OpenSource {
            if let Some(hit) = self.opensource_hit(point) {
                return Some(hit);
            }
        }
        let inside = |r: [f32; 4]| {
            point[0] >= r[0] && point[0] < r[2] && point[1] >= r[1] && point[1] < r[3]
        };
        if self.navigation.page == Page::Shortcuts {
            if let Some(view) = &self.shortcuts {
                if let Some(i) = view.hit(point) {
                    return Some(Target::Shortcut(i));
                }
            }
        }
        for (i, c) in self.page().controls.iter().enumerate() {
            if let Kind::Combo(combo) = &c.kind {
                if combo.open {
                    let r = combo.popup(self.combo_anchor(i), [self.width, self.height]);
                    if inside(r) {
                        return combo.hit_row(point[1] - r[1]).map(Target::Popup);
                    }
                    return Some(if inside(self.combo_anchor(i)) {
                        Target::Control(i)
                    } else {
                        Target::PopupDismiss
                    });
                }
            }
        }
        if self.navigation.page != Page::OpenSource
            && self.page().scroll.max > 0.
            && point[0] >= self.width - 14.
            && point[1] > CAPTION_HEIGHT.get() + 80.
        {
            return Some(Target::Scrollbar);
        }
        for page in Page::ALL {
            if inside(self.nav_rect(page)) {
                return Some(Target::Nav(page));
            }
        }
        if point[1] < CAPTION_HEIGHT.get() + 76. {
            return None;
        }
        let origin = CAPTION_HEIGHT.get() + 80. - self.page().scroll.offset;
        self.page()
            .layout
            .hit(
                &self.page().controls,
                [point[0] - self.nav_width() - 20., point[1] - origin],
            )
            .map(Target::Control)
    }
}
fn now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn drain(hwnd: HWND) {
    let Some((no, previous_title)) = with(|s| (s.no, s.title)) else {
        return;
    };
    let messages = hub::take_settings_messages(no);
    let activating = messages.iter().any(|m| matches!(m, Message::Open { .. }));
    for message in messages {
        if !matches!(&message, Message::Open { .. }) {
            uia::auxiliary::invalidate();
        }
        match message {
            Message::Refresh => {
                with(|s| {
                    s.refresh_posted = false;
                    if activating
                        || appearance::current()
                            .is_some_and(|p| p.generation != s.palette.generation)
                    {
                        s.dirty = true;
                        return;
                    }
                    if s.refresh_pending {
                        if let Err(e) = s.refresh() {
                            error(&s.diag, &e.to_string());
                        }
                    } else if std::mem::take(&mut s.palette_pending) {
                        s.decorate_appearance();
                        s.dirty = true;
                    }
                });
            }
            Message::CheckAutostart => {
                with(|s| {
                    if matches!(s.navigation.page, Page::General | Page::Recommended) && !s.closing
                    {
                        s.start_autostart(None);
                    }
                });
            }
            Message::ImportSettings => {
                with(|s| {
                    if !s.closing && !hub::process_exiting() {
                        config_backup::pick(s.no, s.store.clone(), config_backup::Op::Import);
                    }
                });
            }
            Message::BackupRefresh => {
                with(|s| s.decorate_pages());
            }
            Message::About { no, update } => {
                with(|s| {
                    if s.no == no {
                        s.about_result(update);
                    }
                });
            }
            Message::UpdaterChanged => {
                with(|s| s.about_updater_changed());
            }
            Message::OpenSource { no, update } => {
                with(|s| {
                    if s.no == no && !s.closing && !s.force_close && !hub::process_exiting() {
                        s.opensource_result(update);
                    }
                });
            }
            Message::LicenseTab(reverse) => {
                with(|s| s.opensource_tab(reverse));
                // SAFETY: native child requested focus back on this owner thread.
                unsafe {
                    let _ = SetFocus(hwnd);
                }
            }
            Message::Advanced { no, update } => {
                with(|s| {
                    if s.no == no {
                        s.advanced_result(update);
                    }
                });
            }
            Message::Open { section, started } => {
                #[cfg(not(feature = "release"))]
                let queue = started.elapsed();
                let painted = with(|s| {
                    let page = section.unwrap_or(s.navigation.page);
                    if section.is_some() || s.pages[page as usize].is_none() {
                        s.visit(page);
                    }
                    #[cfg(not(feature = "release"))]
                    {
                        s.timing.queue = queue;
                    }
                    s.pending_open.push(started);
                    s.dirty = true;
                    s.painted
                })
                .unwrap_or(false);
                if painted {
                    bring_to_front(hwnd);
                }
            }
            Message::OwnerChanged => {
                with(|s| s.dirty = true);
            }
            Message::IndexChanged | Message::SearchShortcutChanged => {
                with(|s| s.decorate_pages());
            }
            Message::ShowSearchShortcut => {
                with(|s| s.show_search_shortcut());
            }
            Message::AnimationsChanged => {
                with(|s| {
                    if !appearance::animations_enabled(&s.settings) {
                        s.settle_scroll();
                    }
                    s.shortcuts_animations_changed();
                });
            }
            Message::ProductPreviews { no, images } => {
                with(|s| {
                    if s.no == no {
                        s.appearance_assets.images = images;
                        s.decorate_appearance();
                        s.dirty = true;
                    }
                });
            }
            Message::TagNameSaved { failed } => {
                with(|s| {
                    s.tag_error = failed.then_some(TextKey::Settings_TagNameFailed);
                    s.refresh_tag_names(true);
                });
            }
            Message::KeysSaved {
                no,
                bindings,
                success,
                ms,
            } => {
                with(|s| {
                    if s.no == no {
                        s.shortcuts_saved(bindings, success, ms);
                    }
                });
            }
            Message::ProgramsMissing { no, missing } => {
                with(|s| {
                    if s.no == no {
                        s.programs.accept(missing);
                        s.decorate_pages();
                    }
                });
            }
            Message::AutostartDone {
                no,
                state,
                mode,
                failed,
                ms,
            } => {
                with(|s| {
                    if s.no == no {
                        s.autostart_state = state;
                        s.autostart_mode = mode;
                        s.autostart_busy = false;
                        s.autostart_loaded = true;
                        let refused = failed.is_some();
                        let reason = failed.clone().unwrap_or_default();
                        s.autostart_failed = failed;
                        s.decorate_pages();
                        record(
                            &s.diag,
                            "settings_autostart",
                            &[
                                ("state", &format!("{state:?}")),
                                ("ms", &format!("{ms:.3}")),
                                ("failed", &refused.to_string()),
                                ("mode", mode.id()),
                                ("reason", &reason),
                            ],
                        );
                    }
                });
            }
            Message::BrowserSetup => {
                with(State::show_browser_setup);
            }
            Message::DownloadSite(host) => {
                with(|s| s.show_download_site(host));
            }
            Message::Download(no, update) => {
                with(|s| {
                    if s.no == no {
                        s.download_update(update)
                    }
                });
            }
            Message::DownloadProgramOpen(path) => download_page::program::open(hwnd, path),
            Message::DownloadProgramAction => download_page::program::receive(),
            Message::PickPath { no, id } => actions::pick_path(hwnd, no, &id),
            Message::Close { force } => {
                with(|s| s.force_close = force);
                post_close(hwnd);
            }
            Message::EditCommit { page, index, text } => {
                with(|s| s.commit_edit(page, index, text));
            }
            Message::EditCancel(page, index) => {
                with(|s| {
                    if let Some(c) = s.pages[page as usize]
                        .as_mut()
                        .and_then(|p| p.controls.get_mut(index))
                    {
                        if let Kind::TextBox(t) = &mut c.kind {
                            t.revert();
                        }
                    }
                    s.edit_sync = true;
                    s.dirty = true;
                });
            }
            Message::EditTab(page, reverse) => {
                with(|s| {
                    if s.navigation.page == page {
                        s.key(Key::Tab(reverse));
                    }
                });
            }
            Message::EditFocus(page, index, pointer) => {
                with(|s| {
                    if s.navigation.page == page && native_edit::focused(&s.editors, page, index) {
                        s.focus = Focus::Control(index);
                        if pointer {
                            s.keyboard = false;
                        }
                        s.request_tooltip(None);
                        s.dirty = true;
                    }
                });
            }
            #[cfg(not(feature = "release"))]
            Message::Hook(op) => {
                opensource_page::sync();
                native_edit::read_drafts();
                if !native_edit::tag_hook(&op) {
                    with(|s| s.hook(&op));
                }
                // Hooks also synchronize inside dispatch, before the loop's
                // measured EDIT pass. Attribute those native calls separately.
                let start = Instant::now();
                native_edit::sync();
                let edit = start.elapsed();
                let start = Instant::now();
                opensource_page::sync();
                with(|s| {
                    if s.pending_page.is_some() {
                        s.timing.hook_edit += edit;
                        s.timing.hook_license += start.elapsed();
                    }
                });
            }
        }
    }
    #[cfg(not(feature = "release"))]
    let start = Instant::now();
    sync_title(hwnd, Some(previous_title));
    #[cfg(not(feature = "release"))]
    with(|s| {
        if s.pending_page.is_some() {
            s.timing.title += start.elapsed();
        }
    });
}
fn sync_title(hwnd: HWND, previous: Option<&str>) {
    if let Some((title, returning)) = with(|s| (s.title, s.returning_to_general())) {
        if returning && previous == Some(title) {
            return;
        }
        // SAFETY: own window, borrowed title is static, no state borrow across reentry.
        unsafe {
            let _ = SetWindowTextW(hwnd, &HSTRING::from(title));
        }
    }
}
fn receive_settings(hwnd: HWND) {
    let Some(no) = with(|s| s.no) else {
        return;
    };
    native_edit::read_drafts();
    let changes = settings::take(no);
    let start = Instant::now();
    with(|s| {
        let mut keys = Vec::new();
        for change in &changes {
            if change.generation > s.applied_generation {
                s.store.apply_change(&mut s.settings, change);
                for key in &change.keys {
                    if !keys.contains(key) {
                        keys.push(key.clone());
                    }
                }
                s.applied_generation = change.generation;
            }
        }
        if keys.is_empty() {
            return;
        }
        if keys.iter().any(|k| {
            matches!(
                k.as_str(),
                "Theme" | "UseCustomAccent" | "CustomAccentColor"
            )
        }) {
            appearance::settings_changed(hwnd, &s.store.snapshot(), &keys, s.applied_generation);
        }
        if keys.iter().all(|k| k == "CustomAccentColor") {
            if let Some(page) = s.pages[Page::Appearance as usize].as_mut() {
                s.binding.loading = true;
                for control in &mut page.controls {
                    if control.binding == Some("CustomAccentColor") {
                        control.set_value(&s.settings.get("CustomAccentColor").unwrap_or_default());
                    }
                }
                s.binding.loading = false;
            }
            s.dirty = true;
        } else if keys
            .iter()
            .any(|k| matches!(k.as_str(), "Language" | "FontFamily"))
        {
            if let Err(e) = s.refresh() {
                error(&s.diag, &e.to_string());
            }
        } else {
            s.refresh_pending = true;
            s.dirty = true;
        }
    });
    for change in changes {
        settings::acknowledge(no, change.generation, start.elapsed().as_secs_f64() * 1000.);
    }
    sync_title(hwnd, None);
}
pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(result) = uia::message_for(hwnd, msg, wp, lp, uia::Owner::Settings) {
        return result;
    }
    if let Some(result) = frame::message(hwnd, msg, wp, lp) {
        return result;
    }
    match msg {
        downloads::UPDATE => {
            with(State::sync_downloads);
        }
        WM_SETTINGS_WINDOW => drain(hwnd),
        config_backup::WM_BACKUP_DONE => {
            if let Some(no) = with(|s| s.no) {
                config_backup::receive(hwnd, no);
            }
        }
        settings::WM_SETTINGS_CHANGED => receive_settings(hwnd),
        appearance::WM_PALETTE_CHANGED => {
            if let Some(p) = appearance::current() {
                crate::theme::apply(p.palette, p.generation);
                appearance::apply_window_dwm(hwnd, &p.palette);
                with(|s| {
                    if s.palette.generation != p.generation {
                        appearance::note_rebuild();
                    }
                    s.palette = p;
                    if !appearance::animations_enabled(&s.settings) {
                        s.settle_scroll();
                        if let Some(view) = &mut s.shortcuts {
                            view.settle();
                        }
                        if s.navigation.page == Page::Shortcuts {
                            s.shortcuts_layout();
                        }
                        s.shortcuts_timer();
                    }
                    s.palette_pending = true;
                    s.dirty = true;
                });
                appearance::refresh_edits(hwnd);
            }
        }
        appearance_assets::WM_APPEARANCE_ASSET_READY
            if wp.0 == appearance_assets::EDIT_FONT_READY =>
        {
            // Reposition the live EDITs without rebuilding pages or replacing drafts.
            with(|s| s.edit_sync = true);
        }
        appearance_assets::WM_APPEARANCE_ASSET_READY => {
            with(|s| {
                s.refresh_pending = true;
                s.dirty = true;
            });
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
            appearance::debounce(hwnd)
        }
        WM_TIMER if wp.0 == appearance::TIMER_THEME_DEBOUNCE => appearance::tick(hwnd),
        WM_TIMER if wp.0 == appearance::TIMER_ACCENT_FRAME => appearance::flush_accent(hwnd),
        tags::WM_TAGS_CHANGED => {
            with(|s| s.refresh_tag_names(true));
        }
        frame_pump::WM_FRAME_PUMP => {
            if frame_pump::due(hwnd).as_slice().contains(&TIMER_SCROLL) {
                with(|s| s.scroll_frame(ScrollDriver::Pump));
            }
        }
        WM_TIMER if wp.0 == download_page::BROWSER_TIMER => {
            with(State::poll_browsers);
        }
        WM_TIMER if wp.0 == TIMER_SCROLL => {
            with(|s| s.scroll_frame(ScrollDriver::Timer));
        }
        WM_TIMER if wp.0 == shortcuts_page::TIMER => {
            with(State::shortcuts_tick);
        }
        WM_TIMER if wp.0 == TIMER_TOOLTIP => {
            // SAFETY: one-shot tooltip timer belongs to this window.
            unsafe {
                let _ = KillTimer(hwnd, TIMER_TOOLTIP);
            }
            with(|s| {
                if s.shortcuts_tip_tick() {
                    return;
                }
                if let Some(label) = s.tooltip_pending.and_then(|i| s.control_tooltip(i)) {
                    s.tooltip = s
                        .engine
                        .layout_wrapped(
                            &label.encode_utf16().collect::<Vec<_>>(),
                            400_f32.min((s.width - 32.).max(1.)),
                            (12. + s.level) * 1.2 * 4.,
                            12. + s.level,
                            4,
                            false,
                        )
                        .ok();
                    s.dirty = true;
                }
            });
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: paired validation; renderer owns its own draw target.
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
            }
            with(|s| {
                s.dirty = true;
                s.paint_validated();
            });
        }
        WM_SIZE if wp.0 as u32 == SIZE_MINIMIZED => {
            with(State::settle_scroll);
        }
        WM_SIZE => {
            with(|s| {
                s.resize();
                let size = client_size(hwnd);
                if size.0 > 0 && size.1 > 0 {
                    if let Err(e) = s.g.resize(size.0 as u32, size.1 as u32) {
                        error(&s.diag, &e.to_string());
                    }
                }
                s.dirty = true;
            });
        }
        WM_DPICHANGED => {
            // SAFETY: Windows owns suggested RECT for this callback; copied before reentry.
            let rect = unsafe { *(lp.0 as *const RECT) };
            with(|s| {
                s.g.set_dpi((wp.0 & 0xffff) as u32);
                s.resize();
                s.dirty = true;
            });
            // SAFETY: our own window; state borrow has ended.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }
        WM_ACTIVATE => {
            let _ = uia::auxiliary::take_focus();
            uia::auxiliary::invalidate();
            with(|s| {
                s.active = wp.0 & 0xffff != WA_INACTIVE as usize;
                if s.active && s.navigation.page == Page::Advanced {
                    s.refresh_key_helper(None);
                }
                if !s.active {
                    s.stop_recording_search_shortcut();
                }
                if s.active
                    && matches!(s.navigation.page, Page::General | Page::Recommended)
                    && !s.autostart_busy
                {
                    s.start_autostart(None);
                }
                s.dirty = true;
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
                    s.dirty = true;
                }
            });
        }
        WM_COMMAND => native_edit::download_changed(wp, lp),
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            return appearance::edit_brush_background(wp, crate::theme::palette().bg_layer2)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP
            if with(|s| s.record_search_shortcut(msg, wp, lp)).unwrap_or(false) => {}
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let chord = host::recording_chord(wp, lp);
            if with(|s| s.shortcuts_record(chord)).unwrap_or(false) {
                return LRESULT(0);
            }
            // SAFETY: read modifier state only; no injected keyboard input.
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            // SAFETY: read modifier state only.
            let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
            if wp.0 == VK_F2.0 as usize && !alt && with(State::inline_f2) == Some(true) {
                return LRESULT(0);
            }
            if let Some(key) = native_key(wp.0 as u16, shift, alt) {
                with(|s| {
                    if !s.accent_key(key, shift) {
                        s.key(key);
                    }
                });
            } else {
                return default_proc(hwnd, msg, wp, lp);
            }
        }
        WM_CHAR => {
            if with(|s| s.is_recording()).unwrap_or(false) {
                return LRESULT(0);
            }
            if let Some(ch) = char::from_u32(wp.0 as u32).filter(|c| !c.is_control() && *c != ' ') {
                with(|s| s.key(Key::Char(ch)));
            }
        }
        WM_SYSCHAR => return LRESULT(0),
        WM_SHOWWINDOW if wp.0 == 0 => {
            with(|s| {
                s.settle_scroll();
                s.shortcuts_hidden();
                s.stop_recording_search_shortcut();
            });
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEWHEEL
        | WM_CANCELMODE | WM_CAPTURECHANGED | WM_SETCURSOR => return pointer(hwnd, msg, wp, lp),
        WM_CLOSE => {
            let exiting = hub::process_exiting();
            if exiting {
                with(|s| s.force_close = true);
            }
            if !with(State::shortcuts_close).unwrap_or(true) {
                return LRESULT(0);
            }
            #[cfg(not(feature = "release"))]
            let mut step = shutdown_trace(with(|s| s.diag.clone()));
            if exiting {
                native_edit::commit_all();
            }
            with(State::flush_slider);
            appearance::flush_accent(hwnd);
            with(|s| {
                s.closing = true;
                s.hidden_for_exit = exiting;
                s.slot.store(0, Ordering::Release);
                #[cfg(not(feature = "release"))]
                record(&s.diag, "settings_window_closed", &[]);
            });
            closed();
            if exiting {
                #[cfg(not(feature = "release"))]
                step("tool_exit_commit");
                with(|s| s.g.detach_window_target_for_exit(s.no, exit_gpu_log));
                #[cfg(not(feature = "release"))]
                step("detach_target");
                // SAFETY: hide our own tool window; skip DestroyWindow on whole-process exit.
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
                // SAFETY: quit only this tool thread's message loop.
                unsafe {
                    PostQuitMessage(0);
                }
                return LRESULT(0);
            }
            #[cfg(not(feature = "release"))]
            step("settings_shortcuts_close");
            diagnostics::destroy_window(
                hwnd,
                #[cfg(not(feature = "release"))]
                with(|s| s.diag.clone()),
            );
        }
        WM_DESTROY => {
            platform::kill_timer(hwnd, download_page::BROWSER_TIMER);
            with(State::stop_scroll_timer);
            frame_pump::forget(hwnd);
            uia::destroy(hwnd);
            if let Some(no) = with(|s| s.no) {
                hub::closed(no);
            }
            // SAFETY: quit only this tool thread's message loop.
            unsafe {
                PostQuitMessage(0);
            }
        }
        _ => return default_proc(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}
fn native_key(vk: u16, shift: bool, alt: bool) -> Option<Key> {
    Some(match vk {
        9 => Key::Tab(shift),
        13 if !alt => Key::Enter,
        27 => Key::Esc,
        32 if !alt => Key::Space,
        33 => Key::PageUp,
        34 => Key::PageDown,
        35 => Key::End,
        36 => Key::Home,
        37 => Key::Left,
        38 => Key::Up,
        39 => Key::Right,
        40 if alt => Key::AltDown,
        40 => Key::Down,
        115 if !alt => Key::F4,
        _ => return None,
    })
}
fn pointer(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP) {
        let _ = uia::auxiliary::take_focus();
        uia::auxiliary::invalidate();
    }
    let mut pt = screen_point(lp);
    if msg == WM_MOUSEWHEEL {
        // SAFETY: WM_MOUSEWHEEL supplies screen pixels, unlike client mouse
        // messages. Convert a stack point for our window before mapping to DIP.
        unsafe {
            let _ = ScreenToClient(hwnd, &mut pt);
        }
    }
    let mut capture = false;
    let mut release = false;
    if msg == WM_SETCURSOR {
        let cursor_id = with(|s| {
            if let Some(Target::Control(i)) = s.hover {
                if s.page()
                    .controls
                    .get(i)
                    .is_some_and(|c| download_page::editable(&c.id))
                {
                    return Some(IDC_IBEAM);
                }
            }
            (s.hover.is_some() && !s.disabled_shortcut(s.hover)).then_some(IDC_HAND)
        })
        .flatten();
        if let Some(id) = cursor_id.filter(|_| lp.0 as u16 as u32 == HTCLIENT) {
            // SAFETY: load shared system cursor without changing physical pointer position.
            unsafe {
                if let Ok(cursor) = LoadCursorW(None, id) {
                    SetCursor(cursor);
                }
            }
            return LRESULT(1);
        }
        return default_proc(hwnd, msg, wp, lp);
    }
    with(|s| {
        let point = [pt.x as f32 * 96. / s.g.dpi(), pt.y as f32 * 96. / s.g.dpi()];
        match msg {
            WM_MOUSEWHEEL => {
                s.wheel(point, (wp.0 >> 16) as i16);
            }
            WM_MOUSEMOVE => {
                s.mouse_move(point);
            }
            WM_MOUSELEAVE => {
                let pointer_tooltip = pointer_takes_tooltip(s.keyboard, s.last_pointer, None);
                s.last_pointer = None;
                s.hover = None;
                if pointer_tooltip {
                    s.request_tooltip(None);
                }
                s.dirty = true;
            }
            WM_LBUTTONDOWN => {
                s.stop_recording_search_shortcut();
                let hit = s.hit(point);
                if s.disabled_shortcut(hit) {
                    return;
                }
                s.last_pointer = Some(point);
                s.edit_sync = true;
                s.keyboard = false;
                s.request_tooltip(None);
                s.pressed = hit;
                if s.navigation.page == Page::Downloads {
                    // A blur can remove an error row. Keep the pressed id so
                    // a different button moving under the pointer cannot fire.
                    s.leave_inline(hit);
                }
                capture = true;
                if let Some(Target::Control(i)) = s.pressed {
                    s.focus = Focus::Control(i);
                    s.dragging = matches!(
                        s.page().controls[i].kind,
                        Kind::Slider(_) | Kind::ColorBox(_) | Kind::Hue(_)
                    );
                    if s.dragging {
                        let rect = s.card_rect(i);
                        let start = Instant::now();
                        if s.page_mut().controls[i].click(point, rect, now_ms()) {
                            s.changed(i, start);
                        }
                        s.accent_pointer(i, point);
                    }
                }
                if let Some(Target::Shortcut(i)) = s.pressed {
                    s.focus = Focus::Shortcut(i);
                }
                if s.pressed == Some(Target::Scrollbar) {
                    let offset = s.page().scroll.offset;
                    s.page_mut().scroll.jump(offset);
                    s.scrollbar_drag = Some((point[1], offset));
                    s.sync_scroll_timer();
                }
                s.dirty = true;
            }
            WM_LBUTTONUP => {
                s.edit_sync = true;
                let hit = s.hit(point);
                let pressed = s.pressed.take();
                release = true;
                if pressed == hit && !s.dragging {
                    match hit {
                        Some(Target::Nav(p)) => s.visit(p),
                        Some(Target::Shortcut(i)) => s.shortcuts_action(i),
                        Some(Target::License(i)) => {
                            s.focus = Focus::Control(i);
                            s.opensource_select(i);
                        }
                        Some(Target::Control(i)) => {
                            let r = s.card_rect(i);
                            let start = Instant::now();
                            if s.page_mut().controls[i].click(point, r, now_ms()) {
                                s.changed(i, start);
                            }
                        }
                        Some(Target::Popup(index)) => {
                            if let Some(i) = s
                                .page()
                                .controls
                                .iter()
                                .position(|c| matches!(&c.kind,Kind::Combo(c) if c.open))
                            {
                                let start = Instant::now();
                                if let Kind::Combo(combo) = &mut s.page_mut().controls[i].kind {
                                    combo.highlight =
                                        index.min(combo.items.len().saturating_sub(1));
                                    if combo.key(Key::Enter, now_ms()) {
                                        s.changed(i, start);
                                    }
                                }
                            }
                        }
                        Some(Target::PopupDismiss) => {
                            for control in &mut s.page_mut().controls {
                                if let Kind::Combo(combo) = &mut control.kind {
                                    combo.key(Key::Esc, now_ms());
                                }
                            }
                        }
                        _ => {}
                    }
                }
                s.dragging = false;
                s.scrollbar_drag = None;
                s.sync_scroll_timer();
                s.dirty = true;
            }
            WM_CANCELMODE | WM_CAPTURECHANGED => {
                s.pressed = None;
                s.dragging = false;
                s.scrollbar_drag = None;
                s.hover_caption = None;
                s.pressed_caption = None;
                release = msg == WM_CANCELMODE;
                s.dirty = true;
            }
            _ => {}
        }
    });
    // SAFETY: capture/tracking/timers affect only our window; borrows have ended.
    unsafe {
        if capture {
            let _ = SetFocus(hwnd);
            SetCapture(hwnd);
        }
        if release {
            let _ = ReleaseCapture();
        }
        if msg == WM_MOUSEMOVE {
            let mut t = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                ..Default::default()
            };
            let _ = TrackMouseEvent(&mut t);
        }
    }
    LRESULT(0)
}

#[cfg(not(feature = "release"))]
pub(super) fn test_hook(opener: HWND, op: &str, diag: &SharedDiagnostics) -> bool {
    if op == "open" || op.starts_with("open:") {
        let section = op.strip_prefix("open:").and_then(Page::parse);
        hub::open_settings(opener, section);
        return true;
    }
    if op == "close" {
        hub::settings_message(Message::Close { force: false });
        return true;
    }
    if op == "ui-state"
        || op.starts_with("click:")
        || op.starts_with("set-control:")
        || op.starts_with("key:")
        || op.starts_with("mouse-move:")
        || op.starts_with("wheel:")
        || op.starts_with("scroll:")
        || op.starts_with("pick-folder:")
        || op.starts_with("accent-drag:")
        || op == "accent-drag-end"
        || op.starts_with("tag-name:")
        || op.starts_with("tag-name-draft:")
        || op.starts_with("tag-name-key:")
        || op.starts_with("keys:")
    {
        if hub::tool_entry(registry::ToolKind::Settings).is_none() {
            record(diag, "settings_ui_state", &[("open", "false")]);
        } else {
            hub::settings_message(Message::Hook(op.into()));
        }
        return true;
    }
    false
}
#[cfg(not(feature = "release"))]
impl State {
    fn hook(&mut self, op: &str) {
        if self.opensource_hook(op) {
            return;
        }
        if self.shortcuts_hook(op) {
            return;
        }
        if self.appearance_hook(op) {
            return;
        }
        if op == "ui-state" {
            self.paint();
            let mut controls = NAV_ROWS
                .into_iter()
                .filter_map(|row| {
                    let (id, key) = match row {
                        NavRow::Header(key) => (format!("nav.group.{}", key.name()), key),
                        NavRow::Page(page) => (format!("nav.{}", page.id()), page.title()),
                        NavRow::Separator => return None,
                    };
                    let a = row.data(language::strings().t(key), self.navigation.page);
                    Some(format!(
                        "{id}|{:?}|{}|{}|{}",
                        a.role, a.name, a.value, a.enabled
                    ))
                })
                .collect::<Vec<_>>();
            controls.extend(self.page().controls.iter().map(|c| {
                let a = c.data();
                format!("{}|{:?}|{}|{}|{}", c.id, a.role, a.name, a.value, a.enabled)
            }));
            if self.navigation.page == Page::OpenSource {
                controls.extend(self.opensource_accessibility());
            }
            if self.navigation.page == Page::Shortcuts {
                if let Some(view) = &self.shortcuts {
                    controls.extend(view.accessibility().into_iter().map(|(id, a)| {
                        format!("{id}|{:?}|{}|{}|{}", a.role, a.name, a.value, a.enabled)
                    }));
                }
            }
            let focused = match self.focus {
                Focus::Control(i) if self.navigation.page == Page::OpenSource => {
                    format!("opensource.entry:{i}")
                }
                Focus::Nav => format!("nav.{}", self.navigation.page.id()),
                Focus::Control(i) => self
                    .page()
                    .controls
                    .get(i)
                    .map_or_else(String::new, |c| c.id.clone()),
                Focus::Shortcut(i) => self
                    .shortcuts
                    .as_ref()
                    .map_or_else(String::new, |v| v.focused_id(i)),
            };
            let built = self
                .navigation
                .built
                .iter()
                .enumerate()
                .filter(|(_, built)| **built)
                .filter_map(|(i, _)| Page::from_index(i))
                .map(Page::id)
                .collect::<Vec<_>>()
                .join(",");
            let details=self.page().controls.iter().enumerate().map(|(i,c)| {
                use oriel_core::json::json;
                let mut detail = match &c.kind {
                    Kind::Combo(combo)=>json!({"id":c.id,"value":c.value(),"open":combo.open,"selected":combo.selected,"highlighted":combo.highlight,"highlighted_text":combo.items.get(combo.highlight),"first_visible":combo.first_visible(),"scroll_offset":combo.scroll.offset,"popup_rect":combo.popup(self.combo_anchor(i),[self.width,self.height]),"items":combo.items.len()}),
                    Kind::Slider(slider)=>json!({"id":c.id,"value":slider.value}),
                    Kind::Radio(radio)=>json!({"id":c.id,"selected":radio.selected,"text":radio.items.get(radio.selected),"value":c.value()}),
                    Kind::TextBox(edit)=>json!({"id":c.id,"text":edit.text,"committed":edit.committed,"native_id":native_edit::control_id(self.navigation.page, i, &c.id),"hosted":native_edit::editor_hosted(&self.editors,self.navigation.page,i),"font_face":native_edit::editor_face(&self.editors,self.navigation.page,i)}),
                    _=>json!({"id":c.id,"value":c.data().value}),
                };
                if let Some(slot) = self.page().layout.slots.get(i) {
                    detail["group"] = self.page().controls.get(slot.group).map_or("", |c| c.id.as_str()).into();
                }
                detail["visible"] = c.visible.into();
                detail["enabled"] = c.enabled.into();
                detail
            }).collect::<Vec<_>>();
            record(
                &self.diag,
                "settings_ui_state",
                &[
                    ("open", "true"),
                    ("page", self.navigation.page.id()),
                    ("accent_panel", &self.accent_state().to_string()),
                    ("advanced", &self.advanced_state().to_string()),
                    ("about", &self.about_state().to_string()),
                    ("opensource", &self.opensource_state().to_string()),
                    ("tag_names", &self.tag_names_state().to_string()),
                    (
                        "theme_selection",
                        &self.settings.get_string("Theme").unwrap_or_default(),
                    ),
                    (
                        "product_previews",
                        &self
                            .appearance_assets
                            .images
                            .iter()
                            .flatten()
                            .count()
                            .to_string(),
                    ),
                    ("autostart", &format!("{:?}", self.autostart_state)),
                    ("autostart_mode", self.autostart_mode.id()),
                    ("autostart_busy", &self.autostart_busy.to_string()),
                    ("backup_busy", &config_backup::state()["busy"].to_string()),
                    ("backup", &config_backup::state().to_string()),
                    ("com_ready", &self.com_ready.to_string()),
                    ("index_status", index::status_line().state),
                    ("index_env_override", &pages::env_roots_active().to_string()),
                    ("pages_built", &built),
                    (
                        "owner",
                        &hub::settings_owner().map_or(0, |o| o.0).to_string(),
                    ),
                    ("focused", &focused),
                    (
                        "tooltip",
                        self.tooltip_pending
                            .filter(|_| self.tooltip.is_some())
                            .map_or("", |i| self.page().controls[i].id.as_str()),
                    ),
                    ("controls", &controls.join("\n")),
                    (
                        "control_details",
                        &oriel_core::json::to_string(&details).unwrap_or_default(),
                    ),
                    ("scroll", &self.page().scroll.offset.to_string()),
                    ("palette", self.palette.name),
                    ("theme", self.palette.base),
                    ("palette_generation", &self.palette.generation.to_string()),
                    ("font_generation", &self.font_generation.to_string()),
                    ("scale_level", &self.level.to_string()),
                    (
                        "high_contrast",
                        &self.palette.palette.is_high_contrast.to_string(),
                    ),
                    (
                        "focus_stroke_width",
                        &self.palette.palette.focus_stroke_width.to_string(),
                    ),
                    ("language", language::strings().lang().code()),
                    ("window_title", self.title),
                ],
            );
        } else if let Some(id) = op.strip_prefix("click:") {
            if matches!(id, "general.autostart" | "recommended.autostart")
                && std::env::var_os("ORIEL_AUTOSTART_TEST_ROOT").is_none()
            {
                return;
            }
            self.activate(id);
        } else if let Some((id, path)) = op
            .strip_prefix("pick-folder:")
            .and_then(|s| s.split_once('='))
        {
            self.picked(id, path.into());
        } else if let Some((id, value)) = op
            .strip_prefix("set-control:")
            .and_then(|s| s.split_once('='))
        {
            if matches!(id, "general.autostart" | "recommended.autostart")
                && std::env::var_os("ORIEL_AUTOSTART_TEST_ROOT").is_none()
            {
                return;
            }
            self.edit_sync = true;
            if let Some(i) = self
                .page()
                .controls
                .iter()
                .position(|c| c.id == id && c.enabled && c.visible)
            {
                let value = oriel_core::json::from_str(value)
                    .unwrap_or_else(|_| Value::String(value.into()));
                let start = Instant::now();
                if self.page_mut().controls[i].set_value(&value) {
                    self.changed(i, start);
                }
            }
        } else if let Some(coords) = op.strip_prefix("mouse-move:") {
            if let Ok(values) = coords
                .split(',')
                .map(str::parse::<f32>)
                .collect::<std::result::Result<Vec<_>, _>>()
            {
                if let [x, y] = values.as_slice() {
                    if x.is_finite() && y.is_finite() {
                        self.mouse_move([*x, *y]);
                    }
                }
            }
        } else if let Some(value) = op
            .strip_prefix("scroll:")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|v| v.is_finite())
        {
            // Dev-only page scroll is independent of a native EDIT's focus.
            self.page_mut().scroll.jump(value);
            self.edit_sync = true;
            self.dirty = true;
            self.request_tooltip(None);
            self.sync_scroll_timer();
        } else if let Some(coords) = op.strip_prefix("wheel:") {
            if let Ok(values) = coords
                .split(',')
                .map(str::parse::<f32>)
                .collect::<std::result::Result<Vec<_>, _>>()
            {
                if let [x, y, delta] = values.as_slice() {
                    if x.is_finite() && y.is_finite() && delta.is_finite() {
                        self.wheel([*x, *y], *delta as i16);
                    }
                }
            }
        } else if let Some(name) = op.strip_prefix("key:") {
            let key = match name {
                "Tab" => Some(Key::Tab(false)),
                "Shift+Tab" => Some(Key::Tab(true)),
                "Up" => Some(Key::Up),
                "Down" => Some(Key::Down),
                "Left" => Some(Key::Left),
                "Right" => Some(Key::Right),
                "Space" => Some(Key::Space),
                "Enter" => Some(Key::Enter),
                "PageUp" => Some(Key::PageUp),
                "PageDown" => Some(Key::PageDown),
                "Home" => Some(Key::Home),
                "End" => Some(Key::End),
                "Esc" | "Escape" => Some(Key::Esc),
                "F4" => Some(Key::F4),
                "Alt+Down" => Some(Key::AltDown),
                _ => name
                    .chars()
                    .next()
                    .filter(|_| name.chars().count() == 1)
                    .map(Key::Char),
            };
            if let Some(key) = key {
                self.key(key);
            }
        }
    }
}

#[cfg(test)]
mod scroll_tests {
    use super::*;

    #[test]
    fn wheel_only_schedules_changed_targets_and_repaints_moved_offsets() {
        for popup in [false, true] {
            let mut scroll = Scroll::default();
            let (mut dirty, mut edits) = (false, false);
            let mut wheel = |scroll: &mut Scroll, delta, animate| {
                let sync_timer = apply_wheel(
                    scroll,
                    delta,
                    animate,
                    0.,
                    &mut dirty,
                    (!popup).then_some(&mut edits),
                );
                (
                    sync_timer,
                    std::mem::take(&mut dirty),
                    std::mem::take(&mut edits),
                )
            };
            let idle = (false, false, false);
            assert_eq!(wheel(&mut scroll, -120, true), idle);
            scroll.layout(300., 100.);
            assert_eq!(wheel(&mut scroll, 120, true), idle);
            assert_eq!(wheel(&mut scroll, -120, true), (true, false, false));
            assert_eq!((scroll.offset, scroll.target), (0., 96.));
            assert_eq!(wheel(&mut scroll, -240, false), (true, true, !popup));
            assert_eq!(scroll.offset, 200.);
            assert_eq!(wheel(&mut scroll, -120, false), idle);
            assert_eq!(wheel(&mut scroll, -120, true), idle);
            assert_eq!(wheel(&mut scroll, 120, false), (true, true, !popup));
            assert_eq!(scroll.offset, 104.);
        }
    }

    #[test]
    fn clamped_notch_does_not_snap_or_restart_the_pending_frame() {
        let mut scroll = Scroll::default();
        scroll.layout(196., 100.);
        let mut dirty = false;
        assert!(apply_wheel(&mut scroll, -120, true, 0., &mut dirty, None));
        assert!(!apply_wheel(&mut scroll, -120, true, 90., &mut dirty, None));
        assert!(!dirty && scroll.animating());
        assert_eq!(scroll.offset, 0.);
        assert!(step_scroll(&mut scroll, Some(180.)));
        assert_eq!(scroll.offset, 96.);
        assert!(!scroll.animating());
    }

    #[test]
    fn quit_during_frame_drain_skips_dispatch() {
        assert!(!dispatch_message(&MSG {
            message: WM_QUIT,
            ..Default::default()
        }));
    }

    #[test]
    fn precision_wheel_syncs_the_page_on_the_same_turn() {
        let mut scroll = Scroll::default();
        scroll.layout(300., 100.);
        let (mut dirty, mut edits) = (false, false);
        assert!(apply_wheel(
            &mut scroll,
            -12,
            true,
            0.,
            &mut dirty,
            Some(&mut edits),
        ));
        assert!(dirty && edits && !scroll.animating());
        assert_eq!(scroll.offset, 9.6);
    }

    #[test]
    fn scroll_driver_prefers_pump_and_only_arms_timer_as_fallback() {
        assert_eq!(ScrollDriver::start(true, || panic!()), ScrollDriver::Pump);
        assert_eq!(ScrollDriver::start(false, || 46), ScrollDriver::Timer);
        assert_eq!(ScrollDriver::start(false, || 0), ScrollDriver::Idle);
    }

    #[test]
    fn failed_timer_settles_the_pending_target_once() {
        let mut scroll = Scroll::default();
        scroll.layout(300., 100.);
        scroll.wheel(-96., true);
        assert!(step_scroll(&mut scroll, None));
        assert_eq!(scroll.offset, 96.);
        assert!(!scroll.animating());
        assert!(!step_scroll(&mut scroll, None));
    }

    #[test]
    fn dismiss_only_repaints_a_visible_tooltip() {
        let mut dirty = false;
        let mut tip = None;
        clear_tooltip(&mut tip, &mut dirty);
        assert!(!dirty);
        tip = Some(
            TextEngine::new()
                .unwrap()
                .layout_wrapped(&[65], 80., 30., 12., 1, false)
                .unwrap(),
        );
        clear_tooltip(&mut tip, &mut dirty);
        assert!(dirty && tip.is_none());
    }

    #[test]
    fn direct_paint_preserves_new_damage_and_only_retries_successful_recovery() {
        // SAFETY: inactive off-screen STATIC owned and destroyed by this test thread.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP | WS_VISIBLE,
                -32000,
                -32000,
                8,
                8,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        // SAFETY: read the update region of our live test popup without erasing it.
        let pending = || unsafe { GetUpdateRect(hwnd, None, false).as_bool() };
        invalidate(hwnd);
        assert!(pending());
        validate_direct_paint(hwnd);
        assert!(!pending());
        invalidate(hwnd);
        assert!(pending());
        validate_direct_paint(hwnd);
        let mut dirty = true;
        finish_recovery(hwnd, &mut dirty, false);
        assert!(!dirty && !pending());
        finish_recovery(hwnd, &mut dirty, true);
        assert!(dirty && pending());
        // SAFETY: this test owns the popup on the calling thread.
        unsafe { DestroyWindow(hwnd).unwrap() };
    }
}

#[cfg(test)]
mod tooltip_tests {
    use super::pointer_takes_tooltip;

    #[cfg(not(feature = "release"))]
    #[test]
    fn info_focus_skips_only_visible_duplicate_descriptions() {
        use super::{control_tooltip, gallery, ControlText};
        let engine = oriel_render::TextEngine::new().unwrap();
        let mut controls = gallery::build();
        for id in ["gallery.info", "gallery.warning"] {
            let c = controls.iter_mut().find(|c| c.id == id).unwrap();
            assert!(c.focusable());
            let wide = ControlText::new(&engine, c, 1200., 0.).unwrap();
            let narrow = ControlText::new(&engine, c, 160., 4.).unwrap();
            let description = Some(c.description.as_str());
            assert_eq!(control_tooltip(c, Some(&narrow), true), None);
            // A box narrowed after shaping still needs the fallback tooltip.
            narrow.description.set_width(1.).unwrap();
            assert_eq!(control_tooltip(c, Some(&narrow), true), description);
            assert_eq!(control_tooltip(c, Some(&wide), false), description);
            assert_eq!(control_tooltip(c, Some(&wide), true), None);
            assert_eq!(c.data().name, c.name);
            assert_eq!(c.tooltip_text(), c.description);
            c.tooltip = c.description.clone();
            assert_eq!(control_tooltip(c, Some(&wide), true), None);
            c.tooltip = "More details".into();
            assert_eq!(control_tooltip(c, Some(&wide), true), Some("More details"));
        }
    }

    #[test]
    fn keyboard_tooltip_survives_stationary_pointer_messages_and_mouse_leave() {
        let point = Some([40., 50.]);
        assert!(!pointer_takes_tooltip(true, point, point));
        assert!(!pointer_takes_tooltip(true, None, point));
        assert!(!pointer_takes_tooltip(true, point, None));
    }

    #[test]
    fn actual_pointer_motion_hands_keyboard_tooltip_back_to_hover() {
        assert!(pointer_takes_tooltip(
            true,
            Some([40., 50.]),
            Some([41., 50.])
        ));
        assert!(pointer_takes_tooltip(false, None, Some([40., 50.])));
        assert!(pointer_takes_tooltip(false, Some([40., 50.]), None));
    }
}

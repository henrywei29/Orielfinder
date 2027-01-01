//! Win32 shell; WM_APP+2 = GPU ready, WM_APP+3 = retention done,
//! WM_APP+4 = deferred monitor/topology re-evaluation, +5 = deferred EDIT creation,
//! +96 = display-paced frame (M9.13, `frame_pump`),
//! +95 = UIA calls, deferred events and Invoke (M9.14, `uia`); no timer (54 unused).
//! +13 = coalesced watcher events, +14 = deferred watcher start, +15 = nav bench step.
//! +30 = file-operation job events (pane::ops); timers 19 feedback, 20 Dev ops hook.
//! +33..35 = batch-rename dialog (sync, EDIT keys, folder names; pane::batch).
//! +36..38 = context menus (Shell STA events, ShellNew results, close; pane::menus);
//! timer 21 = idle ShellNew scan.
//! M5.1: wakes of pane-owned workers (+8, +13, +14, +17, +18, +21, +25, +27, +28)
//! carry the pane id in WPARAM and run on that pane (dropped when it is gone);
//! shared services sort results by pane (`window::state`).
//! +61 = preview results, timer 30 = preview debounce/progress (window-wide).
//! +62 = media state/frame/release wake, paced on the player thread (no HWND timer).
//! +68 = Dev-only inline PDF page editor test hook.
//! +72 = folder tags changed (0), lookup (1), or category result (2).
//! Timers 31/32 = Dev hold benchmark keys/frames; 33 = preview hash copy and OCR feedback.

mod address_commands;
mod anim_clock;
mod appearance;
pub(crate) mod appearance_assets;
mod autostart_hook;
mod batch;
mod caption;
pub(crate) mod cloud;
mod dialogs;
pub(crate) mod folder_icons;
pub(crate) mod git;
mod nav_completion;
pub(crate) mod nav_popup;
pub(crate) mod network;
mod onboarding;
pub(crate) mod remote;
#[cfg(not(feature = "release"))]
pub use autostart_hook::run_autostart_action;
mod config_backup;
mod crash;
mod crash_notice;
pub use crate::pane::browse;
pub use crash::install as install_crash_hooks;
pub use crash::run_helper as run_crash_dump_helper;
mod client;
mod command_bar;
mod diagnostics;
mod drag;
pub(crate) mod explorer;
mod file_dialog_picker;
pub use file_dialog_picker::run_file_dialog_picker;
pub(crate) mod downloads;
mod filter;
mod forwarding;
mod frame;
mod frame_pump;
mod fullscreen;
mod gpu_start;
mod help;
#[cfg(not(feature = "release"))]
mod hold_bench;
mod host;
pub mod hub;
mod icon_picker;
#[cfg(test)]
pub(crate) mod icon_position;
pub(crate) mod index;
mod jump_list;
#[cfg(test)]
mod jump_list_tests;
mod key_helper;
pub use key_helper::control::uninstall_key_helper;
mod language;
#[cfg(test)]
pub(crate) mod marquee_tests;
mod multi;
mod overlay;
mod palette;
pub(crate) mod password;
mod path_display;
pub(crate) mod platform;
mod popup;
pub(crate) mod preview;
mod recycle;
pub(crate) use recycle::defer_close;
pub(crate) mod registry;
mod rename;
mod render;
pub(crate) mod search;
mod search_window;
mod session;
mod settings;
mod settings_window;
mod shelf;
mod shortcuts;
pub use shortcuts::execute_command;
pub(crate) mod favorites;
mod sidebar;
mod split;
mod stall_watch;
mod startup;
mod state;
mod tab_strip;
pub(crate) mod tabs;
pub mod tags;
mod tear;
pub(crate) mod tool;
pub(crate) mod tooltip;
mod touchpad;
mod tray;
#[cfg(test)]
mod tray_tests;
pub(crate) mod uia;
mod updater;
pub(crate) use updater::Transfer;
mod win_e;
mod workspaces;
pub(crate) use platform::{close_pane_forced, invalidate_pane};
use state::WindowState;
pub(crate) mod edit;
pub mod instance;
pub(crate) mod placement;
use crate::{
    command::{Command, KeyChord},
    demo::Demo,
    input,
    pane::{Pane, PaneContext},
};
pub use diagnostics::{debug_error, Diagnostics};
pub(crate) use diagnostics::{error, record, record_at, SharedDiagnostics};
use forwarding::*;
use host::*;
pub use startup::{run, set_app_user_model_id, terminate_current_process};

use crate::geometry::{
    caption_geometry, caption_geometry_with, hit_test, CaptionGeometry, Hit, Rect,
};
#[cfg(not(feature = "release"))]
use crate::pane::TIMER_TEST_HOOK;
use crate::pane::{nav_bench, navigate, shell, watch, TIMER_LOADING, TIMER_TOOLTIP};
use browse::TIMER_GPU_CAP;
use oriel_core::{
    cli::Cli,
    identity::CURRENT,
    ipc,
    log::{retain_logs, Logger},
    paths::AppPaths,
    perf::{PerfWriter, ProcessClock},
    settings::Settings,
};
use oriel_render::{
    adapter_luid, spawn_gpu_init, DrawError, Frame, Gfx, GpuReceiver, TextEngine, WM_APP_GPU,
};
use std::{
    cell::{Cell, RefCell},
    io,
    os::windows::ffi::OsStrExt,
    rc::Rc,
    sync::{
        atomic::{AtomicIsize, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};
#[cfg(not(feature = "release"))]
use windows::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{LibraryLoader::GetModuleHandleW, Ole::*},
        UI::{
            Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*,
        },
    },
};

const WM_RETENTION: u32 = WM_APP + 3;
const WM_MONITOR: u32 = WM_APP + 4;
const WM_CREATE_EDIT: u32 = WM_APP + 5;
// +8/+9 = browse, +10 = path display, +11 = Shell, +12 = deferred EDIT blur.
const WM_EDIT_BLUR: u32 = WM_APP + 12;
// +6 = owned forwarding queue; +7 = explicit Dev crash trigger.
const WM_FORWARD: u32 = WM_APP + 6;
const CLOSE_LAST_TAB: usize = 1;
const CLOSE_FORCED: usize = 2;
pub(crate) const WM_ARCHIVE_BATCH: u32 = WM_APP + 98;
pub(crate) const WM_ARCHIVE_OUT: u32 = WM_APP + 78;
#[cfg(not(feature = "release"))]
const WM_CRASH: u32 = WM_APP + 7;
const TIMER_EXIT: usize = 1;

struct App {
    hwnd: HWND,
    /// Window number in the process registry (1 = primary, M5.3).
    no: registry::WindowNo,
    /// The cold-start window: the only one that saves placement (and, in M5.9,
    /// the session). Secondary windows never write them (fixes 01 #1).
    primary: bool,
    tool: Option<registry::ToolKind>,
    tool_caption: Option<tool::Caption>,
    store: oriel_core::settings::SettingsStore,
    g: Gfx,
    diag: SharedDiagnostics,
    geometry: CaptionGeometry,
    ui: Demo,
    shortcuts: Option<(Arc<crate::command::Bindings>, crate::command::ShortcutIndex)>,
    help: Option<Box<help::Overlay>>,
    palette: palette::State,
    icon_picker: Option<Box<icon_picker::Picker>>,
    nav_popup: nav_popup::State,
    /// M9.13: the window's animation clock (timer 52).
    anim: anim_clock::State,
    /// Services, pane arena and tabs (M5.1).
    win: WindowState,
    tabs: tabs::Controller,
    sidebar: sidebar::SidebarState,
    shelf: shelf::ShelfState,
    settings_live: settings::LiveApply,
    language: Arc<language::Snapshot>,
    lang_painted_generation: u64,
    appearance: Arc<crate::theme::PaletteSnapshot>,
    theme_painted_generation: u64,
    assets: appearance_assets::WindowAssets,
    window_active: bool,
    command_bar: command_bar::CommandBarState,
    /// Classic split (M5.7): divider drag, hover / drop pane, header glyphs.
    split: split::SplitState,
    fullscreen: crate::command_bar::FullscreenState,
    fullscreen_placement: Option<WINDOWPLACEMENT>,
    text: Option<TextEngine>,
    edit: Option<edit::EditHost>,
    edit_owner: Option<crate::workspace::PaneId>,
    /// Filter bar EDIT (03 §3.4), created on first use.
    filter_edit: Option<edit::EditHost>,
    password: password::Host,
    search: search::State,
    rename_edit: Option<edit::EditHost>,
    /// The batch-rename dialog's EDITs (one per field) while it is open.
    batch_edits: Vec<edit::EditHost>,
    initial_path: Vec<u16>,
    pending_path: Option<Vec<u16>>,
    pending_activate: bool,
    folder_text: HWND,
    folder_text_last: Option<String>,
    folder_message: u32,
    settings: Settings,
    cloud: cloud::State,
    git: git::State,
    remote: remote::State,
    network: network::State,
    paths: AppPaths,
    suppressed_char: input::CharSuppression,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    dirty: bool,
    closing: bool,
    startup_pending: bool,
    tray_placement: Option<oriel_core::settings::Placement>,
    first_frame: bool,
    first_frame_at: Option<std::time::Instant>,
    gpu_waiting: bool,
    first_gpu_frame: bool,
    prewarm_quick_look: bool,
    parked_quick_look: Option<preview::quicklook::ParkedQuickLook>,
    quick_look_requested: Option<preview::quicklook::OpenRequest>,
    exit_after_first_frame: bool,
    monitor: HMONITOR,
    monitor_posted: bool,
    monitor_dirty: bool,
    topology_changed: bool,
    in_size_move: bool,
    window_slot: Arc<AtomicIsize>,
    gpu_rx: Option<GpuReceiver>,
    gpu_finished: bool,
    retention_rx: Option<mpsc::Receiver<io::Result<()>>>,
    recovery_pending: bool,
    render_suspended: bool,
    /// Closed without saving settings (a discarded tear-off window).
    discard: bool,
    #[cfg(not(feature = "release"))]
    inject_loss: bool,
    #[cfg(not(feature = "release"))]
    hold_bench: Option<hold_bench::Run>,
    #[cfg(not(feature = "release"))]
    media_scroll: Option<preview::MediaScroll>,
}
// PE TLS is copied into every new thread, including the loader and font worker.
thread_local! { static APP: RefCell<Option<Box<App>>> = const { RefCell::new(None) }; }
// Separate from APP: NC hit tests can arrive while a pane/menu borrows it.
thread_local! {
    static TAB_CLIENT: RefCell<Vec<Rect>> = const { RefCell::new(Vec::new()) };
    static SHELL_LEFT: Cell<i32> = const { Cell::new(0) };
    static FULLSCREEN: Cell<bool> = const { Cell::new(false) };
}
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        cell.try_borrow_mut().ok().and_then(|mut a| {
            a.as_deref_mut().map(|app| {
                caption::begin_update();
                let result = f(app);
                if uia::active() {
                    uia::observe(app);
                }
                caption::sync(app);
                result
            })
        })
    })
}

fn changed(app: &mut App, dirty: bool) {
    if dirty {
        app.dirty = true;
        invalidate(app.hwnd);
    }
}
fn relayout(app: &mut App) {
    uia::chrome::invalidate();
    app.ui.resize(
        (app.geometry.width, app.geometry.height),
        app.g.dpi() as u32,
    );
    app.ui
        .layout_multi(&mut app.win.panes.tabs[app.win.panes.active_tab].workspace);
    layout_visible_panes(app);
}

fn layout_visible_panes(app: &mut App) {
    // Every visible pane lays out in its own column (M5.7).
    for id in app.win.panes.visible() {
        app.on_pane(id, |p, ctx| p.layout(ctx));
    }
    app.after_pane_call();
    app.layout_tabs(true);
}

fn capture_for_save(hwnd: HWND) -> Option<oriel_core::settings::Placement> {
    if FULLSCREEN.get() || !with_app(|a| a.settings.can_save()).unwrap_or(false) {
        return None;
    }
    match placement::capture(hwnd) {
        Ok(p) => Some(p),
        Err(e) => {
            with_app(|a| error(&a.diag, &format!("capture placement: {e}")));
            None
        }
    }
}

#[cfg(not(feature = "release"))]
pub(crate) fn shutdown_trace(diag: Option<SharedDiagnostics>) -> impl FnMut(&str) {
    let mut tick = std::time::Instant::now();
    move |step| {
        let ms = format!("{:.3}", tick.elapsed().as_secs_f64() * 1000.);
        let fields = [("step", step), ("ms", ms.as_str())];
        if let Some(diag) = &diag {
            diagnostics::record_buffered(diag, "shutdown_step", &fields);
        } else {
            hub::hub_event("shutdown_step", &fields);
        }
        tick = std::time::Instant::now();
    }
}

fn exit_gpu_log(event: &str, fields: &[(&str, &str)]) {
    #[cfg(not(feature = "release"))]
    hub::hub_event(event, fields);
    #[cfg(feature = "release")]
    let _ = (event, fields);
}

fn shutdown_tool_graphics(
    g: Gfx,
    gpu: Option<GpuReceiver>,
    #[cfg(not(feature = "release"))] step: &mut impl FnMut(&str),
) {
    if hub::process_exiting() {
        // No new driver cleanup thread during process rundown. Use the same
        // final-device release policy as the main window, on the owning STA.
        drop(gpu);
        #[cfg(not(feature = "release"))]
        step("tool_gpu_receiver");
        g.shutdown_window(
            true,
            #[cfg(not(feature = "release"))]
            step,
            #[cfg(feature = "release")]
            |_| {},
        );
    } else {
        g.shutdown_quick_look(gpu);
    }
}

fn save_placement(hwnd: HWND) {
    let current = with_app(|a| a.tray_placement)
        .flatten()
        .or_else(|| capture_for_save(hwnd));
    with_app(|a| {
        if a.settings.can_save() {
            a.merge_window_settings(current);
        }
    });
}

fn hide_to_tray(hwnd: HWND, replace_last_tab: bool) -> bool {
    preview::pdf_edit::cancel(hwnd);
    // Capture before hiding, so a maximized window's placement is retained.
    let current = capture_for_save(hwnd);
    // SAFETY: own HWND and no app borrow across ShowWindow.
    if unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
        IsWindowVisible(hwnd).as_bool()
    } {
        return false;
    }
    with_app(|a| {
        a.stop_preview_media();
        let keep = !replace_last_tab && a.keep_tabs_on_close();
        if !a.prepare_tray_home(keep) {
            return false;
        }
        a.tray_placement = current;
        a.shelf_tray(true);
        let saved = hub::is_session_owner(a.no)
            && a.settings.can_save()
            && a.merge_window_settings(current);
        // Diagnostics automatically tags secondary windows.
        let primary = a.primary.to_string();
        let saved = saved.to_string();
        if a.primary {
            record(
                &a.diag,
                "close_to_tray",
                &[("window", "1"), ("primary", &primary), ("saved", &saved)],
            );
        } else {
            record(
                &a.diag,
                "close_to_tray",
                &[("primary", &primary), ("saved", &saved)],
            );
        }
        true
    })
    .unwrap_or(false)
}

fn paint_caption(
    frame: &Frame<'_>,
    g: &CaptionGeometry,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    zoomed: bool,
    dpi: f32,
    active: bool,
) {
    let palette = crate::theme::palette();
    let scale = 96.0 / dpi;
    let r = |r: Rect| {
        [
            r.left as f32 * scale,
            r.top as f32 * scale,
            r.right as f32 * scale,
            r.bottom as f32 * scale,
        ]
    };
    frame.fill(r(g.caption), palette.chrome);
    for (rect, hit) in g
        .buttons
        .iter()
        .zip([Hit::Minimize, Hit::Maximize, Hit::Close])
    {
        if rect.left >= rect.right {
            continue;
        }
        let hot = hover == Some(hit);
        let down = pressed == Some(hit);
        let bg = if hit == Hit::Close {
            if down {
                palette.danger_caption_close_pressed
            } else {
                palette.danger_caption_close
            }
        } else if down {
            palette.caption.pressed_bg
        } else {
            palette.caption.hover_bg
        };
        if hot || down {
            frame.rounded_fill(r(*rect), crate::theme::metrics::CONTROL_RADIUS, bg);
        }
        let color = if hit == Hit::Close && (hot || down) {
            palette.danger_caption_close_fg
        } else if down {
            palette.caption.pressed_fg
        } else if hot {
            palette.caption.hover_fg
        } else if !active {
            palette.caption.inactive_fg
        } else {
            palette.caption.fg
        };
        let cx = (rect.left as f32 + rect.right as f32) * 0.5 * scale;
        let cy = (rect.top as f32 + rect.bottom as f32) * 0.5 * scale;
        match hit {
            Hit::Minimize => frame.line([cx - 5.0, cy], [cx + 5.0, cy], color),
            Hit::Maximize => {
                if zoomed {
                    frame.outline([cx - 3.0, cy - 5.0, cx + 5.0, cy + 3.0], color);
                    frame.fill(
                        [cx - 5.0, cy - 3.0, cx + 3.0, cy + 5.0],
                        crate::theme::PaintColor::opaque(if hot || down {
                            bg.blend_over(palette.chrome.rgb)
                        } else {
                            palette.chrome.rgb
                        }),
                    );
                    frame.outline([cx - 5.0, cy - 3.0, cx + 3.0, cy + 5.0], color);
                } else {
                    frame.outline([cx - 5.0, cy - 5.0, cx + 5.0, cy + 5.0], color);
                }
            }
            Hit::Close => {
                frame.line([cx - 5.0, cy - 5.0], [cx + 5.0, cy + 5.0], color);
                frame.line([cx + 5.0, cy - 5.0], [cx - 5.0, cy + 5.0], color);
            }
            _ => {}
        }
    }
}

fn client_size(hwnd: HWND) -> (i32, i32) {
    let mut rc = RECT::default();
    // SAFETY: called only for our UI-owned window, output points to a stack RECT.
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    (rc.right, rc.bottom)
}
fn geometry(hwnd: HWND) -> CaptionGeometry {
    let (width, height) = client_size(hwnd);
    // SAFETY: read DPI for the live UI-owned window.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if settings_window::THREAD.get() {
        settings_window::frame_geometry(width, height, dpi)
    } else if file_dialog_picker::THREAD.get() {
        file_dialog_picker::frame_geometry(width, height, dpi)
    } else {
        caption_geometry_with(width, height, dpi, SHELL_LEFT.get(), FULLSCREEN.get())
    }
}
fn update_shell_geometry(
    (width, height): (i32, i32),
    dpi: u32,
    sidebar: Option<f32>,
) -> CaptionGeometry {
    let left = crate::sidebar::ShellColumns::compute(width, height, dpi, sidebar).main_left_px;
    SHELL_LEFT.set(left);
    caption_geometry_with(width, height, dpi, left, FULLSCREEN.get())
}
fn invalidate(hwnd: HWND) {
    // SAFETY: only schedules painting for our window; no retained pointers.
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
    }
}
fn post_close(hwnd: HWND) {
    // SAFETY: asynchronous normal shutdown, no borrowed app state is re-entered.
    unsafe {
        let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}
fn post_close_forced(hwnd: HWND) {
    // SAFETY: asynchronous forced shutdown (bypasses minimize-to-tray), no borrowed app state is re-entered.
    unsafe {
        let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(CLOSE_FORCED), LPARAM(0));
    }
}
fn default_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: unchanged arguments from our window callback on the owning UI thread.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
fn native_hit(hit: Hit) -> u32 {
    match hit {
        Hit::Outside => HTNOWHERE,
        Hit::Client => HTCLIENT,
        Hit::Caption => HTCAPTION,
        Hit::Minimize => HTMINBUTTON,
        Hit::Maximize => HTMAXBUTTON,
        Hit::Close => HTCLOSE,
        Hit::Left => HTLEFT,
        Hit::Right => HTRIGHT,
        Hit::Top => HTTOP,
        Hit::Bottom => HTBOTTOM,
        Hit::TopLeft => HTTOPLEFT,
        Hit::TopRight => HTTOPRIGHT,
        Hit::BottomLeft => HTBOTTOMLEFT,
        Hit::BottomRight => HTBOTTOMRIGHT,
    }
}
fn hit_from_native(hit: usize) -> Option<Hit> {
    match hit as u32 {
        HTMINBUTTON => Some(Hit::Minimize),
        HTMAXBUTTON => Some(Hit::Maximize),
        HTCLOSE => Some(Hit::Close),
        _ => None,
    }
}
fn screen_point(lp: LPARAM) -> POINT {
    POINT {
        x: (lp.0 & 0xFFFF) as i16 as i32,
        y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
    }
}

fn nc_hit(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if !FULLSCREEN.get() {
        let def = default_proc(hwnd, WM_NCHITTEST, wp, lp);
        if matches!(
            def.0 as u32,
            HTLEFT | HTRIGHT | HTBOTTOM | HTBOTTOMLEFT | HTBOTTOMRIGHT
        ) {
            return def;
        }
    }
    let mut pt = screen_point(lp);
    // SAFETY: coordinate conversion for this window, stack point. No state borrow.
    unsafe {
        let _ = ScreenToClient(hwnd, &mut pt);
        let geometry = geometry(hwnd);
        let maximized = IsZoomed(hwnd).as_bool();
        let hit = TAB_CLIENT.with(|rects| match rects.try_borrow() {
            Ok(rects) => hit_test(&geometry, pt.x, pt.y, maximized, &rects),
            Err(_) => hit_test(&geometry, pt.x, pt.y, maximized, &[]),
        });
        let hit = caption::resolve(hit, pt.x, pt.y);
        LRESULT(native_hit(hit) as isize)
    }
}

fn system_menu(hwnd: HWND, point: POINT) {
    // SAFETY: Windows owns GetSystemMenu's borrowed menu; we do not DestroyMenu it.
    // No RefCell borrow is held while TrackPopupMenu pumps nested messages.
    unsafe {
        let menu = GetSystemMenu(hwnd, false);
        if menu.is_invalid() {
            return;
        }
        let zoomed = IsZoomed(hwnd).as_bool();
        let iconic = IsIconic(hwnd).as_bool();
        for (command, enabled) in [
            (SC_RESTORE, zoomed || iconic),
            (SC_MAXIMIZE, !zoomed),
            (SC_MOVE, !zoomed && !iconic),
            (SC_SIZE, !zoomed && !iconic),
            (SC_MINIMIZE, !iconic),
            (SC_CLOSE, true),
        ] {
            let _ = EnableMenuItem(
                menu,
                command,
                MF_BYCOMMAND | if enabled { MF_ENABLED } else { MF_GRAYED },
            );
        }
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            None,
        );
        if command.0 != 0 {
            let _ = PostMessageW(hwnd, WM_SYSCOMMAND, WPARAM(command.0 as usize), LPARAM(0));
        }
    }
}

#[cfg(feature = "release")]
use dispatch_window_message as wndproc;

#[cfg(not(feature = "release"))]
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let _span = diagnostics::MessageSpan::begin(hwnd, msg, wp);
    // SAFETY: unchanged window-procedure arguments from Win32.
    unsafe { dispatch_window_message(hwnd, msg, wp, lp) }
}

unsafe extern "system" fn dispatch_window_message(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if onboarding::THREAD.get() {
        return onboarding::message(hwnd, msg, wp, lp);
    }
    if settings_window::THREAD.get() {
        return settings_window::message(hwnd, msg, wp, lp);
    }
    if matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN) && wp.0 == 27 && sidebar::cancel_reorder() {
        return LRESULT(0);
    }
    if host::mouse_down(msg)
        || matches!(
            msg,
            WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL
                | WM_KEYDOWN
                | WM_SYSKEYDOWN
                | WM_CHAR
                | WM_ENTERMENULOOP
        )
        || (msg == WM_ACTIVATE && wp.0 & 0xffff == WA_INACTIVE as usize)
    {
        touchpad::discard();
    }
    if msg == DM_POINTERHITTEST {
        touchpad::hit_test(hwnd, wp);
        return default_proc(hwnd, msg, wp, lp);
    }
    if msg == WM_TIMER && touchpad::timer(hwnd, wp.0) {
        return LRESULT(0);
    }
    if let Some(result) = uia::message(hwnd, msg, wp, lp) {
        return result;
    }
    sidebar::observe(msg, wp, lp);
    match msg {
        WM_ENTERMENULOOP => caption::IN_MENU.set(true),
        WM_EXITMENULOOP => caption::IN_MENU.set(false),
        _ => {}
    }
    if let Some(result) = frame::message(hwnd, msg, wp, lp) {
        return result;
    }
    if matches!(msg, WM_RBUTTONUP | WM_CONTEXTMENU)
        && with_app(|a| a.settings.get_bool("ShowContextMenu") == Some(false)).unwrap_or(false)
    {
        return LRESULT(0);
    }
    if msg == frame_pump::WM_FRAME_PUMP {
        // M9.13: a display-paced frame runs the armed timers' handlers.
        for id in frame_pump::due(hwnd).as_slice() {
            // SAFETY: same-thread re-dispatch as the WM_TIMER the pump replaces.
            unsafe { dispatch_window_message(hwnd, WM_TIMER, WPARAM(*id), LPARAM(0)) };
        }
        return LRESULT(0);
    }
    if msg == WM_TIMER {
        // M5.7: a pane timer carries the pane that armed it; it runs on that
        // pane (dropped when the pane is gone or hidden).
        if let (base, Some(pane)) = platform::decode_timer(wp.0) {
            let live = with_app(|a| a.win.panes.visible().contains(&pane));
            if live != Some(true) {
                if live == Some(false) {
                    frame_pump::stop(hwnd, wp.0);
                    // SAFETY: stops only this window's own (encoded) timer.
                    let _ = unsafe { KillTimer(hwnd, wp.0) };
                } else {
                    // The App is busy (nested loop): try again on the next tick.
                    return LRESULT(0);
                }
                return LRESULT(0);
            }
            // SAFETY: re-dispatch of the same message with the base timer id, on
            // this window's UI thread, before any App borrow.
            return state::routed(Some(pane), || unsafe {
                dispatch_window_message(hwnd, msg, WPARAM(base), lp)
            });
        }
    }
    match msg {
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP if help::dismiss() => return LRESULT(0),
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
            if with_app(|a| a.help.is_some()).unwrap_or(false) =>
        {
            return LRESULT(0)
        }
        _ => {}
    }
    if host::mouse_down(msg) && uia::chrome::focused().is_some() {
        uia::chrome::clear_focus();
    }
    if !tool::TOOL_THREAD.get() {
        let answer =
            palette::pointer(hwnd, msg, wp, lp).or_else(|| icon_picker::pointer(hwnd, msg, wp, lp));
        if let Some(result) = answer {
            return result;
        }
    }
    let sidebar_first = sidebar::pointer_priority(hwnd, msg, lp);
    // The search icon and padding belong to the focused EDIT too. Releasing
    // focus here would interrupt composition and uncover buttons mid-click.
    if !sidebar_first
        && matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK)
        && search::keep_edit_focus(screen_point(lp))
    {
        return LRESULT(0);
    }
    // A native EDIT does not lose focus when a painted control is clicked.
    // Run before sidebar/tab/preview interceptors, outside any APP borrow.
    if host::mouse_down(msg)
        && (sidebar_first || !nav_completion::keep_edit_focus(screen_point(lp)))
        && !(matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK)
            && with_app(|a| a.over_tag_dot(screen_point(lp))).unwrap_or(false))
    {
        host::release_native_edit_focus(hwnd);
    }
    if sidebar_first {
        if let Some(result) = sidebar::message(hwnd, msg, wp, lp) {
            return result;
        }
    }
    if !tool::TOOL_THREAD.get() {
        if let Some(result) = nav_popup::message(hwnd, msg, wp, lp) {
            return result;
        }
        if let Some(result) = command_bar::overflow_message(hwnd, msg, wp, lp) {
            return result;
        }
    }
    if matches!(msg, WM_MOUSEMOVE | WM_MOUSELEAVE) {
        search::pointer(msg, lp);
    }
    if matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR) {
        with_app(App::hide_search_tooltip);
    }
    if crate::pane::menus::input_ends_loading(msg, wp.0) {
        with_app(|a| {
            if a.win.active_pane().waits_for_shell_menu() {
                a.with_pane(|p, ctx| p.give_up_loading_shell_menu(ctx));
            }
        });
    }
    if msg == tags::WM_TAGS_CHANGED {
        sidebar::tags_changed(hwnd, wp);
        return LRESULT(0);
    }
    if msg == folder_icons::WM_FOLDER_ICONS {
        folder_icons::changed(hwnd);
        return LRESULT(0);
    }
    if !tool::TOOL_THREAD.get() {
        if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP)
            && crash_notice::toast_pointer(hwnd, msg, lp)
        {
            return LRESULT(0);
        }
        if shelf::message(hwnd, msg, wp, lp) {
            return LRESULT(0);
        }
        if let Some(result) = sidebar::message(hwnd, msg, wp, lp) {
            return result;
        }
        if let Some(result) = tab_strip::message(hwnd, msg, wp, lp) {
            return result;
        }
        if let Some(result) = tear::message(hwnd, msg, wp, lp) {
            return result;
        }
        if let Some(result) = command_bar::message(hwnd, msg, wp, lp) {
            return result;
        }
        if let Some(result) = split::message(hwnd, msg, wp, lp) {
            return result;
        }
        if let Some(result) = preview::message(hwnd, msg, lp) {
            return result;
        }
        if msg >= 0xc000 {
            if let Some(reply) = current_folder_reply(msg) {
                return reply;
            }
        }
    }
    #[cfg(not(feature = "release"))]
    if msg == WM_MENUCHAR {
        if let Some(result) = workspaces::menu_char(wp, lp) {
            return result;
        }
    }
    match msg {
        workspaces::WM_WORKSPACES => {
            workspaces::handle(hwnd, wp);
            return LRESULT(0);
        }
        tool::WM_OPEN_ACTION_LOG => {
            if with_app(|a| a.tool.is_none() && !a.closing).unwrap_or(false) {
                hub::open_tool(registry::ToolKind::ActionLog, hwnd);
            }
            return LRESULT(0);
        }
        tool::WM_TOOL_ACTIVATE => {
            tool::activate(hwnd);
            return LRESULT(0);
        }
        tool::WM_ACTION_LOG_CHANGED if tool::TOOL_THREAD.get() => {
            let delivered = with_app(|a| {
                if a.tool == Some(registry::ToolKind::ActionLog) && !a.closing {
                    a.with_pane(|p, ctx| {
                        if wp.0 == tool::LOG_CLEAR_WRITTEN {
                            p.action_log_clear_written(ctx);
                        } else {
                            p.reload_action_log(ctx);
                        }
                    });
                }
            });
            if delivered.is_none() {
                let _ = platform::post_with(hwnd, msg, wp.0);
            }
            return LRESULT(0);
        }
        tray::WM_TRAY_SHOW => {
            if !tool::TOOL_THREAD.get() {
                show_main(hwnd, wp.0 != 0);
                hub::request_tray(None);
            }
            return LRESULT(0);
        }
        tray::WM_TRAY_STARTUP => {
            tray::finish_startup(hwnd, wp.0 != 0);
            return LRESULT(0);
        }
        WM_FORWARD => {
            if !tool::TOOL_THREAD.get() {
                drain_forwarded(hwnd);
            }
            return LRESULT(0);
        }
        WM_CURRENT_FOLDER_PERF => {
            current_folder_perf(wp, lp);
            return LRESULT(0);
        }
        // Dev test hook (M2 integration tests): a version-1 path sent straight to
        // a main window navigates its active pane. Second processes target the
        // hub (new tabs); this path is not part of single-instance forwarding.
        #[cfg(not(feature = "release"))]
        WM_COPYDATA => return test_navigate::receive(hwnd, lp),
        #[cfg(not(feature = "release"))]
        test_navigate::WM_TEST_NAVIGATE => {
            test_navigate::drain(hwnd);
            return LRESULT(0);
        }
        #[cfg(not(feature = "release"))]
        WM_CRASH => {
            crash::trigger(if wp.0 == 0 { "panic" } else { "av" });
            return LRESULT(0);
        }
        WM_CANCELMODE => {
            with_app(|a| {
                a.cancel_bar_press();
                a.ui.input.cancel_press();
                a.pressed = None;
                a.hover = None;
                a.dirty = true;
                invalidate(hwnd);
            });
        }
        shortcuts::WM_BINDINGS_CHANGED => {
            with_app(|a| {
                a.rebuild_shortcut_index();
                a.refresh_help();
                changed(a, true);
            });
            return LRESULT(0);
        }
        settings::WM_SETTINGS_CHANGED => {
            settings::receive(hwnd);
            return LRESULT(0);
        }
        config_backup::WM_BACKUP_DONE => {
            if let Some(no) = with_app(|a| a.no) {
                config_backup::receive(hwnd, no);
            }
            return LRESULT(0);
        }
        crash_notice::WM_CRASH_NOTICE => {
            if wp.0 == 1 {
                stall_watch::ack(lp.0 as u64);
            } else {
                crash_notice::receive(hwnd, wp);
            }
            return LRESULT(0);
        }
        WM_CREATE_EDIT => {
            if with_app(|a| a.tool.is_some()).unwrap_or(false) {
                return LRESULT(0);
            }
            with_app(|a| index::start(a));
            create_edit();
            hub::preload_bindings();
            // After the first frame: another program's clipboard write clears our
            // cut state (`WM_CLIPBOARDUPDATE`, M4.3). Removed with the window.
            // SAFETY: own live window on its UI thread.
            if let Err(e) =
                unsafe { windows::Win32::System::DataExchange::AddClipboardFormatListener(hwnd) }
            {
                with_app(|a| error(&a.diag, &format!("AddClipboardFormatListener: {e}")));
            }
            // After the first frame too: the OLE drop target (M4.6).
            drag::register(hwnd);
            touchpad::schedule(hwnd);
            with_app(|a| {
                a.start_shelf();
                a.start_sidebar_services();
                a.start_cloud();
                a.sync_git_inputs();
                a.start_remote();
                a.start_network();
                a.prepare_command_bar();
                a.sync_toolbar_state();
                changed(a, true);
            });
            return LRESULT(0);
        }
        cloud::WM_CLOUD => {
            with_app(App::poll_cloud);
            return LRESULT(0);
        }
        git::WM_STATUS => {
            with_app(|a| {
                if wp.0 == 0 {
                    a.poll_git();
                } else {
                    a.git_changed(wp.0 == 1);
                }
            });
            return LRESULT(0);
        }
        git::WM_BAR => {
            with_app(App::poll_git);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == git::TIMER_BAR || wp.0 == git::TIMER_COMMIT => {
            with_app(|a| a.git_timer(wp.0 == git::TIMER_COMMIT));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == remote::TIMER_CONNECT => {
            remote::prepare_connect(hwnd);
            return LRESULT(0);
        }
        #[cfg(not(feature = "release"))]
        WM_TIMER if wp.0 == popup::TIMER_TEST_PICK => {
            popup::test_pick(hwnd);
            return LRESULT(0);
        }
        remote::WM_REMOTE => {
            remote::dispatch();
            return LRESULT(0);
        }
        network::WM_NETWORK => {
            if wp.0 == 1 {
                with_app(App::refresh_network_shortcuts);
            }
            network::dispatch();
            return LRESULT(0);
        }
        WM_ARCHIVE_BATCH => return password::batch(),
        password::WM_READY => return password::ready(wp),
        password::WM_SYNC => return password::sync(),
        password::WM_SUBMIT => return password::submit(),
        password::WM_INBOX => return password::inbox(),
        WM_COMMAND if password::is_change(wp) => return password::changed_text(),
        WM_ARCHIVE_OUT => {
            let dialog = with_app(|a| a.with_wake(wp, |p, ctx| p.archive_ready(ctx)))
                .flatten()
                .flatten();
            if let Some((title, text)) = dialog {
                let wide = |s: String| s.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
                let (title, text) = (wide(title), wide(text));
                // SAFETY: the owner HWND is on this STA and both terminated buffers live through the modal call. No App borrow is held.
                unsafe {
                    MessageBoxW(
                        hwnd,
                        PCWSTR(text.as_ptr()),
                        PCWSTR(title.as_ptr()),
                        MB_OK | MB_ICONINFORMATION,
                    );
                }
            }
            return LRESULT(0);
        }
        shell::WM_ZIP => {
            #[cfg(not(feature = "release"))]
            if wp.0 == 0 {
                with_app(|a| a.zip_codepage_changed());
                return LRESULT(0);
            }
            with_app(|a| a.with_wake(wp, |p, ctx| p.shortcut_ready(ctx)));
            return LRESULT(0);
        }
        shell::WM_SHELL => {
            with_app(|a| {
                a.poll_shared(
                    |p, ctx| p.poll_shell(ctx),
                    |s| s.shell.waiting(),
                    |s, id| s.shell.discard(id),
                )
            });
            return LRESULT(0);
        }
        crate::pane::thumbs_service::WM_THUMBS => {
            with_app(|a| {
                a.poll_shared(
                    |p, ctx| p.poll_thumbs(ctx),
                    |s| s.thumbs.waiting(),
                    |s, id| s.thumbs.discard(id),
                )
            });
            return LRESULT(0);
        }
        browse::WM_LOADED => {
            with_app(|a| a.with_wake(wp, |p, ctx| p.poll_folder(ctx)));
            return LRESULT(0);
        }
        preview::WM_PREVIEW_READY => {
            if with_app(|a| a.preview_ready()).is_none() {
                let _ = platform::post(hwnd, msg);
            }
            return LRESULT(0);
        }
        preview::pdf::WM_PDF_READY => {
            if with_app(|a| a.preview_pdf_ready()).is_none() {
                let _ = platform::post(hwnd, msg);
            }
            return LRESULT(0);
        }
        preview::WM_PREVIEW_MEDIA => {
            if with_app(|a| a.preview_media_ready()).is_none() {
                let _ = platform::post(hwnd, msg);
            }
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == preview::TIMER_HASH_COPY => {
            with_app(|a| a.preview_hash_tick());
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == preview::TIMER_PREVIEW => {
            with_app(|a| a.preview_tick());
            return LRESULT(0);
        }
        crate::pane::miller::WM_MILLER => {
            with_app(|a| a.with_wake(wp, |p, ctx| p.poll_miller(ctx)));
            return LRESULT(0);
        }
        watch::WM_WATCH => {
            with_app(|a| a.with_wake(wp, |p, ctx| p.poll_watch(ctx)));
            return LRESULT(0);
        }
        filter::WM_FILTER_SYNC => return filter::sync(),
        search::WM_SEARCH => return search::message(wp),
        palette::WM_PALETTE => return palette::message(wp),
        icon_picker::WM_ICON_PICKER => {
            icon_picker::message(hwnd, wp.0);
            return LRESULT(0);
        }
        WM_CTLCOLORSTATIC if password::disabled_edit(lp) => return appearance::edit_brush(wp),
        WM_CTLCOLOREDIT => return appearance::edit_brush(wp),
        WM_COMMAND if search::is_change(wp) => return search::changed_text(),
        WM_COMMAND if palette::is_change(wp) => return palette::changed_text(),
        WM_COMMAND if icon_picker::is_typing(wp) => {
            icon_picker::typed(hwnd);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == search::TIMER_TOOLTIP => {
            search::tooltip();
            return LRESULT(0);
        }
        rename::WM_RENAME_SYNC => return rename::sync(),
        batch::WM_BATCH_SYNC => return batch::sync(),
        batch::WM_BATCH_KEY => return batch::key(wp, lp),
        batch::WM_BATCH_SIBLINGS => return batch::names(),
        rename::WM_RENAME_KEY => return rename::key(wp, lp),
        rename::WM_RENAME_DONE => return rename::done(wp),
        rename::WM_ACTION_LOG => return rename::action_log(hwnd),
        crate::pane::edit_ops::WM_CLIPBOARD_DONE => {
            with_app(|a| a.with_pane(|p, ctx| p.poll_clipboard(ctx)));
            return LRESULT(0);
        }
        crate::pane::edit_ops::WM_CLIPBOARDUPDATE => {
            with_app(|a| a.with_pane(|p, ctx| p.clipboard_changed(ctx)));
            return LRESULT(0);
        }
        crate::pane::edit_ops::WM_EDIT_CONFIRM => return recycle::confirm_delete(hwnd, wp),
        crate::pane::menus::WM_SHELL_MENU | crate::pane::menus::WM_SHELLNEW => {
            return client::shell_menu_events(hwnd, msg);
        }
        crate::pane::menus::WM_MENU_CLOSE => {
            popup::close();
            with_app(|a| a.win.active_pane().cancel_shell_menus());
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == crate::pane::menus::TIMER_SHELL_MENU_NOTICE => {
            with_app(|a| a.with_pane(|p, ctx| p.shell_menu_notice_tick(ctx)));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == crate::pane::menus::TIMER_PREWARM => {
            with_app(|a| a.with_pane(|p, ctx| p.prewarm_tick(ctx)));
            return LRESULT(0);
        }
        WM_ENTERIDLE => popup::idle(hwnd, wp),
        WM_INITMENUPOPUP if popup::is_new_menu(wp) => {
            with_app(|a| a.with_pane(|p, ctx| p.shellnew_opened(ctx)));
        }
        crate::pane::drag::WM_DROP_RUN => return drag::message(hwnd, msg, wp).unwrap_or_default(),
        WM_TIMER
            if wp.0 == crate::pane::drag::TIMER_SPRING
                || wp.0 == crate::pane::drag::TIMER_DRAG_SCROLL =>
        {
            return drag::message(hwnd, msg, wp).unwrap_or_default();
        }
        #[cfg(not(feature = "release"))]
        crate::pane::drag::WM_DND_TEST => return drag::message(hwnd, msg, wp).unwrap_or_default(),
        crate::pane::ops::WM_OPS => {
            with_app(|a| {
                a.with_pane(|p, ctx| p.poll_ops(ctx));
                a.finish_shelf_jobs();
            });
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == crate::pane::ops::TIMER_FEEDBACK => {
            with_app(|a| a.with_pane(|p, ctx| p.feedback_tick(ctx)));
            return LRESULT(0);
        }
        #[cfg(not(feature = "release"))]
        WM_TIMER if wp.0 == crate::pane::ops::TIMER_TEST_OPS => {
            if workspaces::modal_open()
                || popup::test_pick_pending()
                || with_app(|a| a.preview_waiting() || a.quick_look_waiting()).unwrap_or(true)
            {
                return LRESULT(0);
            }
            with_app(|a| a.with_pane(|p, ctx| p.test_ops_tick(ctx)));
            shortcuts::run_pending_test(hwnd);
            help::hide_pending_editors();
            workspaces::run_pending_test(hwnd);
            command_bar::run_pending_test(hwnd);
            remote::run_pending_test(hwnd);
            search::run_pending_test();
            multi::run_pending_test(hwnd);
            palette::run_pending_test(hwnd);
            return LRESULT(0);
        }
        #[cfg(not(feature = "release"))]
        multi::WM_TEST_CLICK_DONE => {
            with_app(|a| a.log_multi_state());
            return LRESULT(0);
        }
        downloads::UPDATE => {
            downloads::receive(wp.0, lp.0);
            return LRESULT(0);
        }
        hub::WM_RECENT => {
            with_app(|a| {
                #[cfg(not(feature = "release"))]
                if let Some(count) = wp.0.checked_sub(1) {
                    record(
                        &a.diag,
                        "recent_home_cards",
                        &[("count", &count.to_string())],
                    );
                    return;
                }
                for id in a.win.panes.visible() {
                    a.on_pane(id, |p, ctx| p.refresh_recent(ctx));
                }
            });
            return LRESULT(0);
        }
        crate::pane::home_view::WM_HOME => {
            with_app(|a| a.with_wake(wp, |p, ctx| p.poll_home(ctx)));
            return LRESULT(0);
        }
        crate::pane::disk_view::WM_DISK_USAGE => {
            with_app(|a| a.with_wake(wp, |p, ctx| p.poll_disk(ctx)));
            return LRESULT(0);
        }
        crate::pane::recycle_view::WM_RECYCLE => {
            with_app(|a| a.poll_recycle(wp));
            return LRESULT(0);
        }
        recycle::WM_BIN_CHANGED => {
            with_app(|a| a.other_window_bin_changed(wp.0));
            return LRESULT(0);
        }
        crate::pane::recycle_view::WM_RECYCLE_CONFIRM => return recycle::confirm(hwnd, wp),
        WM_TIMER if wp.0 == crate::pane::recycle_view::TIMER_BIN_SCROLL => {
            with_app(|a| a.with_pane(|p, ctx| p.bin_scroll_tick(ctx)));
            return LRESULT(0);
        }
        WM_COMMAND if wp.0 == usize::from(preview::pdf_edit::PDF_PAGE_EDIT_ID) => {
            preview::pdf_edit::finish(hwnd, HWND(lp.0 as *mut _), false);
            return LRESULT(0);
        }
        #[cfg(not(feature = "release"))]
        preview::pdf_edit::WM_TEST_PDF_PAGE_EDIT => {
            preview::pdf_edit::test_step(hwnd, wp.0, crate::workspace::PaneId(lp.0 as u32));
            return LRESULT(0);
        }
        WM_COMMAND if rename::is_change(wp) => return rename::changed_text(),
        WM_COMMAND if batch::is_change(wp) => return batch::changed(wp, lp),
        WM_TIMER if wp.0 == crate::pane::rename::TIMER_RENAME_QUIET => return rename::quiet_tick(),
        WM_KEYUP | WM_SYSKEYUP if wp.0 == 13 => {
            // Observe only: the key-up still reaches default processing.
            rename::key_up(wp);
        }
        filter::WM_FILTER_KEY => return filter::key(wp),
        WM_COMMAND if filter::is_change(wp) => return filter::changed(),
        WM_TIMER if wp.0 == crate::pane::filter_bar::TIMER_FILTER => return filter::apply(),
        WM_TIMER if wp.0 == crate::pane::filter_bar::TIMER_FILTER_NOTICE => {
            with_app(|a| a.with_pane(|p, ctx| p.filter_notice_tick(ctx)));
            return LRESULT(0);
        }
        crate::pane::known::WM_KNOWN_FOLDERS => {
            with_app(|a| a.each_pane(|p, ctx| p.known_folders_ready(ctx)));
            return LRESULT(0);
        }
        crate::pane::tree_load::WM_TREE => {
            with_app(|a| a.with_wake(wp, |p, ctx| p.poll_tree(ctx)));
            return LRESULT(0);
        }
        crate::pane::sizes::WM_FOLDER_SIZES => {
            with_app(|a| a.with_wake(wp, |p, ctx| p.poll_folder_sizes(ctx)));
            return LRESULT(0);
        }
        watch::WM_START_WATCH => {
            with_app(|a| a.with_wake(wp, |p, ctx| p.start_watch(ctx)));
            return LRESULT(0);
        }
        nav_bench::WM_NAV => {
            with_app(|a| a.with_pane(|p, ctx| p.nav_step(ctx)));
            return LRESULT(0);
        }
        browse::WM_BENCH => {
            #[cfg(not(feature = "release"))]
            if wp.0 == hold_bench::FRAME_WAKE {
                hold_bench::frame_tick(hwnd);
                return LRESULT(0);
            }
            with_app(|a| a.with_pane(|p, ctx| p.bench_tick(ctx)));
            return LRESULT(0);
        }
        navigate::WM_PATH_DISPLAY => {
            path_display::sync_path_display();
            return LRESULT(0);
        }
        WM_EDIT_BLUR => return client::edit_blur(),
        WM_XBUTTONDOWN => return LRESULT(1),
        WM_XBUTTONUP => return client::xbutton(wp),
        WM_APPCOMMAND => {
            if client::app_command(lp) {
                return LRESULT(1);
            }
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => return client::wheel(hwnd, msg, wp, lp),
        WM_MOUSEMOVE => {
            return client::mouse_move(hwnd, lp);
        }
        WM_MOUSELEAVE => return client::mouse_leave(),
        WM_SETCURSOR if !palette::is_open() && client::miller_cursor(hwnd, lp) => {
            return LRESULT(1);
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            if search::pointer(WM_LBUTTONDOWN, lp) {
                return LRESULT(0);
            }
            return client::pointer_down(hwnd, msg, wp, lp);
        }
        WM_LBUTTONUP => return client::pointer_up(hwnd, lp),
        WM_RBUTTONUP if !tool::TOOL_THREAD.get() => return client::right_up(hwnd, msg, wp, lp),
        WM_CAPTURECHANGED => return client::capture_changed(),
        WM_SETFOCUS => {
            set_active(true);
            sync_focus(false);
            icon_picker::window_focused(hwnd);
            return LRESULT(0);
        }
        WM_KILLFOCUS => {
            set_active(false);
            return LRESULT(0);
        }
        WM_CHAR if tool::TOOL_THREAD.get() => return LRESULT(0),
        WM_CHAR | WM_SYSCHAR if suppress_char(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_CHAR if palette::is_open() || icon_picker::is_open() => return LRESULT(0),
        WM_CHAR
            if with_app(|a| a.with_pane(|p, ctx| p.list_character(ctx, wp.0))).unwrap_or(false) =>
        {
            return LRESULT(0)
        }
        // Apps key / Shift+F10 (DefWindowProc turns them into lParam == -1).
        WM_CONTEXTMENU if lp.0 == -1 && !tool::TOOL_THREAD.get() && client::content_focused() => {
            return client::keyboard_menu(hwnd)
        }
        WM_TIMER if wp.0 == appearance::TIMER_ACCENT_FRAME => {
            appearance::flush_accent(hwnd);
        }
        appearance::WM_PALETTE_CHANGED => {
            appearance::receive(hwnd);
            return LRESULT(0);
        }
        appearance_assets::WM_APPEARANCE_ASSET_READY => {
            appearance_assets::receive(hwnd);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == appearance::TIMER_THEME_DEBOUNCE => {
            appearance::tick(hwnd);
            // Windows "show animations" (SPI_GETCLIENTAREAANIMATION) follows live.
            with_app(|a| a.anim_refresh_switch("system"));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == anim_clock::TIMER_FRAME => {
            with_app(App::anim_frame);
            return LRESULT(0);
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
            appearance::debounce(hwnd);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: balanced paint validation on our UI thread; Gfx manages its own DC.
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
            }
            with_app(App::paint_validated);
            return LRESULT(0);
        }
        WM_SHOWWINDOW if wp.0 == 0 => preview::pdf_edit::cancel(hwnd),
        WM_SIZE => {
            preview::pdf_edit::cancel(hwnd);
            if wp.0 as u32 != SIZE_MINIMIZED {
                with_app(|a| {
                    a.relayout_shell(client_size(hwnd));
                    if a.geometry.width > 0 && a.geometry.height > 0 && !a.render_suspended {
                        if let Err(e) =
                            a.g.resize(a.geometry.width as u32, a.geometry.height as u32)
                        {
                            a.handle_device_error(DrawError {
                                source: "resize_buffers",
                                error: e,
                            });
                        } else {
                            a.dirty = true;
                            a.paint();
                        }
                    }
                });
                sidebar::sync_shell_hosts();
            }
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            preview::pdf_edit::cancel(hwnd);
            // SAFETY: Win32 supplies a suggested RECT valid for this callback; copy
            // before SetWindowPos can re-enter. State borrow is released first.
            let suggested = unsafe { *(lp.0 as *const RECT) };
            let suggested = if FULLSCREEN.get() {
                // SAFETY: this stack rect identifies the monitor for the new DPI.
                let monitor = unsafe { MonitorFromRect(&suggested, MONITOR_DEFAULTTONEAREST) };
                placement::work(monitor).rcMonitor
            } else {
                suggested
            };
            with_app(|a| {
                a.g.set_dpi((wp.0 & 0xFFFF) as u32);
                if a.first_frame {
                    a.assets
                        .icons
                        .apply(hwnd, appearance_assets::snapshot().product);
                }
                a.geometry = update_shell_geometry(
                    a.client_dimensions(),
                    a.g.dpi() as u32,
                    a.sidebar.width(),
                );
                a.dirty = true;
            });
            // SAFETY: suggested bounds supplied by Windows for our live window.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            with_app(|a| {
                a.relayout_shell(client_size(hwnd));
                a.schedule_monitor(false);
            });
            sidebar::sync_shell_hosts();
            invalidate(hwnd);
            return LRESULT(0);
        }
        WM_ENTERSIZEMOVE => {
            with_app(|a| a.in_size_move = true);
        }
        WM_EXITSIZEMOVE => {
            with_app(|a| {
                a.in_size_move = false;
                a.schedule_monitor(false);
                a.publish_strip();
            });
        }
        WM_WINDOWPOSCHANGED => {
            // No work per move while dragging: the strip rect is published when
            // the move ends (and on programmatic moves / size / DPI changes).
            with_app(|a| {
                a.schedule_monitor(false);
                if !a.in_size_move && !a.drag_moving() {
                    a.publish_strip();
                }
            });
        }
        WM_ACTIVATE => {
            let active = wp.0 & 0xFFFF != WA_INACTIVE as usize;
            with_app(|a| {
                a.window_active = active;
                if active {
                    hub::activated(a.no);
                    for id in a.win.panes.visible() {
                        a.on_pane(id, |p, ctx| p.refresh_recent(ctx));
                    }
                    a.request_sidebar_totals();
                } else {
                    a.publish_folder();
                }
                changed(a, true);
            });
        }
        WM_DISPLAYCHANGE => {
            with_app(|a| a.schedule_monitor(true));
        }
        WM_MONITOR => {
            with_app(|a| a.check_monitor());
            return LRESULT(0);
        }
        WM_APP_GPU => {
            with_app(|a| a.poll_gpu());
            return LRESULT(0);
        }
        WM_RETENTION => {
            with_app(|a| a.poll_retention());
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if handle_key(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_TIMER if wp.0 == TIMER_EXIT => {
            // SAFETY: only our opt-in exit timer; normal close is always posted.
            unsafe {
                let _ = KillTimer(hwnd, TIMER_EXIT);
            }
            let _ = platform::post_with(hwnd, WM_CLOSE, CLOSE_FORCED);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_TOOLTIP || wp.0 == nav_popup::TIMER_TOOLTIP => {
            with_app(|a| a.with_pane(|p, ctx| p.tooltip_tick(ctx)));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_LOADING => {
            with_app(|a| a.with_pane(|p, ctx| p.loading_tick(ctx)));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == crate::pane::thumbs_service::TIMER_THUMBS_CLEANUP => {
            with_app(|a| a.with_pane(|p, ctx| p.cleanup_thumbs(ctx)));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == crate::pane::marquee::TIMER_MARQUEE => {
            with_app(|a| a.with_pane(|p, ctx| p.marquee_tick(ctx)));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == crate::pane::thumb_bench::TIMER_THUMB_BENCH => {
            with_app(|a| a.with_pane(|p, ctx| p.thumb_bench_tick(ctx)));
            return LRESULT(0);
        }
        #[cfg(not(feature = "release"))]
        WM_TIMER if wp.0 == crate::pane::TIMER_TEST_RENAME => {
            with_app(|a| a.with_pane(|p, ctx| p.test_rename_tick(ctx)));
            return LRESULT(0);
        }
        #[cfg(not(feature = "release"))]
        WM_TIMER if wp.0 == TIMER_TEST_HOOK => {
            // SAFETY: opt-in test timer, one shot, never armed by ordinary runs.
            unsafe {
                let _ = KillTimer(hwnd, TIMER_TEST_HOOK);
            }
            with_app(|a| a.with_pane(|p, ctx| p.refresh(ctx)));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == crate::pane::miller::TIMER_MILLER_OPEN => {
            with_app(|a| a.with_pane(|p, ctx| p.miller_open_tick(ctx)));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == browse::TIMER_SCROLL => {
            with_app(|a| a.with_pane(|p, ctx| p.scroll_tick(ctx)));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == browse::TIMER_BENCH => {
            with_app(|a| a.with_pane(|p, ctx| p.bench_tick(ctx)));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == browse::TIMER_GPU_CAP => {
            with_app(|a| a.start_gpu_if_ready());
            return LRESULT(0);
        }
        #[cfg(not(feature = "release"))]
        WM_TIMER if wp.0 == hold_bench::TIMER_KEYS => {
            hold_bench::key_tick(hwnd);
            return LRESULT(0);
        }
        #[cfg(not(feature = "release"))]
        WM_TIMER if wp.0 == hold_bench::TIMER_FRAMES => {
            with_app(|a| {
                a.dirty |= a
                    .hold_bench
                    .as_ref()
                    .is_some_and(hold_bench::Run::driving_frames);
            });
            return LRESULT(0);
        }
        preview::quicklook::WM_OPEN_QUICK_LOOK => {
            preview::quicklook::open_requested(hwnd);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == preview::quicklook::TIMER_QUICK_LOOK_PREWARM => {
            preview::quicklook::prewarm(hwnd);
            return LRESULT(0);
        }
        WM_CLOSE => {
            // The Shell borrows this HWND. Defer only the owner's close and
            // continue pumping messages until Emptied, without waiting on the STA.
            if with_app(|a| defer_close(a.win.services.emptying.as_mut(), wp.0)).unwrap_or(false) {
                return LRESULT(0);
            }
            if popup::preparing_connect() {
                popup::close();
            }
            #[cfg(not(feature = "release"))]
            let mut step = shutdown_trace(with_app(|a| a.diag.clone()));
            appearance::flush_accent(hwnd);
            with_app(App::suspend_shelf);
            #[cfg(not(feature = "release"))]
            step("shelf");
            preview::pdf_edit::cancel(hwnd);
            password::close();
            rename::cancel();
            #[cfg(not(feature = "release"))]
            step("cancel_edits");
            if let Some((no, allow_tray)) = with_app(|a| {
                (
                    a.no,
                    wp.0 != CLOSE_FORCED
                        && !a.discard
                        && !a.exit_after_first_frame
                        && a.win.services.thumb_bench.is_none(),
                )
            }) {
                if hub::begin_close(no, allow_tray) == registry::CloseToTray::Hide {
                    preview::quicklook::close_with_main(hwnd, true);
                    if hide_to_tray(hwnd, wp.0 == CLOSE_LAST_TAB) {
                        return LRESULT(0);
                    }
                    hub::begin_close(no, false);
                }
            }
            with_app(|a| {
                if !a.closing {
                    record(&a.diag, "close_requested", &[]);
                    #[cfg(not(feature = "release"))]
                    step("begin_close");
                    a.closing = true;
                    // The close is committed. Stop deferred GPU work before
                    // teardown starts, using the existing live window slot.
                    a.sidebar.close(&a.window_slot);
                    if a.no == 1 && a.gpu_rx.is_some() {
                        onboarding::cancel_renderer_wait();
                    }
                    a.stop_preview_media();
                    a.win.media_worker.abandon();
                    a.win.services.preview.abandon();
                    #[cfg(not(feature = "release"))]
                    step("preview");
                    a.win.services.search.shutdown();
                    #[cfg(not(feature = "release"))]
                    step("search");
                }
            });
            #[cfg(not(feature = "release"))]
            let quicklook_start = std::time::Instant::now();
            preview::quicklook::close_with_main(hwnd, false);
            #[cfg(not(feature = "release"))]
            with_app(|a| {
                record(
                    &a.diag,
                    "shutdown_quicklook",
                    &[(
                        "ms",
                        &format!("{:.3}", quicklook_start.elapsed().as_secs_f64() * 1000.),
                    )],
                )
            });
            if !with_app(|a| a.win.services.thumb_bench.is_some() || a.discard).unwrap_or(false) {
                save_placement(hwnd);
                #[cfg(not(feature = "release"))]
                step("placement_session");
            }
            if hub::process_exiting() {
                with_app(|a| a.g.detach_window_target_for_exit(a.no, exit_gpu_log));
                #[cfg(not(feature = "release"))]
                step("detach_target");
            }
            // WM_DESTROY hands off session ownership after the save.
            diagnostics::destroy_window(
                hwnd,
                #[cfg(not(feature = "release"))]
                with_app(|a| a.diag.clone()),
            );
            #[cfg(not(feature = "release"))]
            step("destroy_window");
            return LRESULT(0);
        }
        WM_DESTROY => {
            #[cfg(not(feature = "release"))]
            let mut step = shutdown_trace(with_app(|a| a.diag.clone()));
            uia::destroy(hwnd);
            #[cfg(not(feature = "release"))]
            step("uia_disconnect");
            touchpad::destroy(hwnd);
            frame_pump::forget(hwnd);
            dialogs::close(false);
            with_app(App::suspend_shelf);
            preview::pdf_edit::cancel(hwnd);
            preview::quicklook::close_with_main(hwnd, false);
            #[cfg(not(feature = "release"))]
            step("dialogs");
            with_app(|a| {
                a.closing = true;
                a.each_pane(|p, _| {
                    p.s.archive_out.take();
                });
                if let Some(cancel) = a.win.services.drag.archive_cancel.take() {
                    cancel.store(true, Ordering::Release);
                }
                a.stop_preview_media();
                a.win.media_worker.abandon();
                a.win.services.preview.abandon();
                a.win.services.search.shutdown();
                #[cfg(not(feature = "release"))]
                step("cancel_workers");
                a.cloud.close();
                a.git.close();
                a.remote.close();
                a.network.close();
                #[cfg(not(feature = "release"))]
                step("network");
                a.sidebar.close(&a.window_slot);
                #[cfg(not(feature = "release"))]
                step("sidebar");
                hub::closed(a.no);
                #[cfg(not(feature = "release"))]
                step("hub_closed");
                if let Some(kind) = a.tool {
                    record(
                        &a.diag,
                        "tool_window_closed",
                        &[("kind", kind.diagnostic_name())],
                    );
                } else {
                    a.drag_window_closing();
                }
            });
            // RevokeDragDrop + release of the drop target (before OleUninitialize).
            drag::revoke();
            #[cfg(not(feature = "release"))]
            step("drag_revoke");
            // SAFETY: our timer and thread message queue.
            unsafe {
                let _ = KillTimer(hwnd, TIMER_EXIT);
                PostQuitMessage(0);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    default_proc(hwnd, msg, wp, lp)
}

fn toggle_maximize(hwnd: HWND) {
    // SAFETY: no state borrow held across the re-entrant visibility/state change.
    unsafe {
        let _ = ShowWindow(
            hwnd,
            if IsZoomed(hwnd).as_bool() {
                SW_RESTORE
            } else {
                SW_MAXIMIZE
            },
        );
    }
}

#[cfg(all(test, not(feature = "release")))]
mod tests {
    use super::*;
    #[test]
    fn crash_hotkey_targets_the_root_when_the_edit_has_focus() {
        // SAFETY: test-owned hidden parent and child, no activation or input injection;
        // destroying the parent also destroys the child.
        unsafe {
            let parent = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!(""),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                HWND::default(),
                HMENU::default(),
                GetModuleHandleW(None).unwrap(),
                None,
            )
            .unwrap();
            let child = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                w!(""),
                WS_CHILD,
                0,
                0,
                0,
                0,
                parent,
                HMENU::default(),
                GetModuleHandleW(None).unwrap(),
                None,
            )
            .unwrap();
            let target = crash_target(child);
            DestroyWindow(parent).unwrap();
            assert_eq!(target, parent);
        }
    }
}

//! Win32 shell; WM_APP+2 = GPU ready, WM_APP+3 = retention done,
//! WM_APP+4 = deferred monitor/topology re-evaluation, +5 = deferred EDIT creation.
//! +13 = coalesced watcher events, +14 = deferred watcher start, +15 = nav bench step.

mod crash;
pub use crash::install as install_crash_hooks;
pub mod browse;
mod edit;
pub mod instance;
mod list_input;
mod nav_bench;
mod navigation;
mod placement;
mod shell;
mod watch;
use crate::{
    command::{Command, KeyChord},
    demo::Demo,
    details::{bench::Bench, Details},
    input,
};

use crate::geometry::{caption_geometry, hit_test, CaptionGeometry, Hit, Rect};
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
    cell::RefCell,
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
const TIMER_TOOLTIP: usize = 5;
const TIMER_LOADING: usize = 6;
#[cfg(not(feature = "release"))]
const TIMER_TEST_HOOK: usize = 7;
// +6 = owned forwarding queue; +7 = explicit Dev crash trigger.
const WM_FORWARD: u32 = WM_APP + 6;
#[cfg(not(feature = "release"))]
const WM_CRASH: u32 = WM_APP + 7;
const TIMER_EXIT: usize = 1;

pub fn debug_error(message: &str) {
    #[cfg(not(feature = "release"))]
    {
        let text: Vec<u16> = format!("OrielFolder: {message}\n")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: NUL-terminated buffer lives until the synchronous debug call returns.
        unsafe {
            OutputDebugStringW(PCWSTR(text.as_ptr()));
        }
    }
    #[cfg(feature = "release")]
    let _ = message;
}

/// Shared only on the UI thread; the app retains it through final OLE teardown.
pub struct Diagnostics {
    pub log: Logger,
    pub perf: Option<PerfWriter>,
    pub clock: ProcessClock,
    failure: Option<String>,
}
impl Diagnostics {
    pub fn new(log: Logger, perf: Option<PerfWriter>, clock: ProcessClock) -> Self {
        Self {
            log,
            perf,
            clock,
            failure: None,
        }
    }
    pub fn event(&mut self, event: &str, fields: &[(&str, &str)]) {
        self.event_at(event, self.clock.elapsed(), fields);
    }
    pub fn event_at(&mut self, event: &str, time: Duration, fields: &[(&str, &str)]) {
        let result = if let Some(perf) = &mut self.perf {
            perf.event_at(event, time, fields)
                .and_then(|()| perf.flush())
        } else {
            Ok(())
        };
        if let Err(error) = result {
            self.error(&format!("perf output: {error}"));
            self.failure = Some(error.to_string());
        }
    }
    pub fn error(&mut self, message: &str) {
        debug_error(message);
        if let Err(error) = self.log.error(message).and_then(|()| self.log.flush()) {
            debug_error(&format!("log output: {error}"));
            self.failure = Some(error.to_string());
        }
    }
    pub fn finish(&mut self) -> io::Result<()> {
        self.log.flush()?;
        if let Some(perf) = &mut self.perf {
            perf.flush()?;
        }
        if let Some(error) = self.failure.take() {
            Err(io::Error::other(error))
        } else {
            Ok(())
        }
    }
}
type SharedDiagnostics = Rc<RefCell<Diagnostics>>;
fn record(diag: &SharedDiagnostics, event: &str, fields: &[(&str, &str)]) {
    if let Ok(mut d) = diag.try_borrow_mut() {
        d.event(event, fields);
    }
}
fn record_at(diag: &SharedDiagnostics, event: &str, time: Duration, fields: &[(&str, &str)]) {
    if let Ok(mut d) = diag.try_borrow_mut() {
        d.event_at(event, time, fields);
    }
}
fn error(diag: &SharedDiagnostics, message: &str) {
    if let Ok(mut d) = diag.try_borrow_mut() {
        d.error(message);
    } else {
        debug_error(message);
    }
}

struct App {
    hwnd: HWND,
    g: Gfx,
    diag: SharedDiagnostics,
    geometry: CaptionGeometry,
    ui: Demo,
    details: Details,
    navigation: crate::details::navigation::Navigation,
    address: crate::details::address::AddressBar,
    watch: watch::Watch,
    loading: crate::details::state::Delay,
    nav_bench: Option<nav_bench::Run>,
    #[cfg(not(feature = "release"))]
    test_hook: Option<oriel_core::cli::TestHook>,
    list_utf16: crate::details::typeahead::Utf16Input,
    load: browse::StartupLoad,
    text: Option<TextEngine>,
    separator: String,
    decimal: String,
    shell: shell::Shell,
    status: crate::details::status::StatusBar,
    first_list_frame: bool,
    bench: Option<Bench>,
    bench_frame: bool,
    edit: Option<edit::EditHost>,
    initial_path: Vec<u16>,
    pending_path: Option<Vec<u16>>,
    pending_activate: bool,
    listary_text: HWND,
    listary_messages: Vec<u32>,
    settings: Settings,
    paths: AppPaths,
    tracking_client: bool,
    suppressed_char: input::CharSuppression,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    dirty: bool,
    closing: bool,
    first_frame: bool,
    first_frame_at: Option<std::time::Instant>,
    gpu_waiting: bool,
    first_gpu_frame: bool,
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
    #[cfg(not(feature = "release"))]
    inject_loss: bool,
}
thread_local! { static APP:RefCell<Option<App>>=const { RefCell::new(None) }; }
thread_local! { static FORWARDED: RefCell<std::collections::VecDeque<Vec<u16>>> = const { RefCell::new(std::collections::VecDeque::new()) }; }
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut a| a.as_mut().map(f))
    })
}

impl App {
    fn paint(&mut self) {
        if self.closing || self.render_suspended {
            self.dirty = false;
            return;
        }
        self.dirty = false;
        let frame_started = std::time::Instant::now();
        let list_drawable = self.prepare_details();
        self.prepare_navigation();
        let prepare_cpu = frame_started.elapsed();
        let geometry = &self.geometry;
        let hover = self.hover;
        let pressed = self.pressed;
        // SAFETY: live UI-owned HWND; IsZoomed does not retain or mutate app state.
        let zoomed = unsafe { IsZoomed(self.hwnd).as_bool() };
        #[cfg(not(feature = "release"))]
        let inject = std::mem::take(&mut self.inject_loss);
        #[cfg(feature = "release")]
        let inject = false;
        let dpi = self.g.dpi();
        let display_list = self.ui.display_list();
        let prep_cpu = frame_started.elapsed();
        let details = &self.details;
        let status = &self.status;
        let address = &self.address;
        let ui = &self.ui;
        let editing = ui.input.focused == Some(ui.path);
        let client = [
            geometry.width as f32 * 96.0 / dpi,
            geometry.height as f32 * 96.0 / dpi,
        ];
        let list_focus = self.ui.input.focused == Some(self.ui.content)
            && self.ui.input.active
            && self.ui.input.keyboard_cues;
        let active = self.ui.input.active;
        match self.g.draw(
            |frame| {
                paint_caption(frame, geometry, hover, pressed, zoomed, dpi);
                frame.display_list(&display_list);
                address.draw(frame, ui, editing);
                details.draw(frame, list_focus, active);
                status.draw(frame);
                address.draw_tooltip(frame, ui, client);
            },
            inject,
        ) {
            Ok(()) => {
                let presented = self
                    .diag
                    .try_borrow()
                    .map_or(Duration::ZERO, |d| d.clock.elapsed());
                if self.g.is_gpu() {
                    self.recovery_pending = false;
                }
                if self.g.upload_deferred() && !self.frame_driven() {
                    // Icon uploads are capped per frame; finish them next frame
                    // (an active animation already schedules that frame).
                    invalidate(self.hwnd);
                }
                if !self.first_frame {
                    self.first_frame = true;
                    self.first_frame_at = Some(std::time::Instant::now());
                    record_at(&self.diag, "first_frame", presented, &[]);
                    // SAFETY: deferred creation keeps EDIT/IME/font DLLs off first_frame.
                    unsafe {
                        let _ = PostMessageW(self.hwnd, WM_CREATE_EDIT, WPARAM(0), LPARAM(0));
                    }
                }
                if self.g.is_gpu() && !self.first_gpu_frame {
                    self.first_gpu_frame = true;
                    record(&self.diag, "first_gpu_frame", &[]);
                }
                self.list_frame_finished(
                    list_drawable,
                    crate::details::bench::Sample {
                        cpu: prep_cpu + self.g.submission_cpu,
                        prepare: prepare_cpu,
                        draw: self.g.submission_cpu,
                        layouts_created: self.details.layouts_created,
                    },
                    frame_started,
                    presented,
                );
            }
            Err(failure) => {
                if self.first_frame {
                    self.handle_device_error(failure);
                } else {
                    self.render_suspended = true;
                    error(
                        &self.diag,
                        &format!("software first frame {}: {}", failure.source, failure.error),
                    );
                }
            }
        }
    }
    fn handle_device_error(&mut self, failure: DrawError) {
        let hr = format!("0x{:08X}", failure.error.code().0 as u32);
        let removed = self.g.removed_reason();
        record(
            &self.diag,
            "device_lost",
            &[
                ("source", failure.source),
                ("hresult", &hr),
                ("removed_reason", &removed),
            ],
        );
        error(
            &self.diag,
            &format!("{} failed: {hr}; removed_reason={removed}", failure.source),
        );
        self.dirty = false;
        if self.recovery_pending {
            self.render_suspended = true;
            error(
                &self.diag,
                "device recovery frame failed; automatic redraw/recovery stopped",
            );
            if self.exit_after_first_frame {
                post_close(self.hwnd);
            }
            return;
        }
        self.rebuild_gpu();
    }
    fn rebuild_gpu(&mut self) {
        // SAFETY: monitor lookup only, no graphics work during WM_WINDOWPOSCHANGED.
        let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        self.monitor = monitor;
        match self.g.recover(monitor) {
            Ok(()) => {
                self.recovery_pending = true;
                self.render_suspended = false;
                self.dirty = true;
                record(
                    &self.diag,
                    "device_recovery",
                    &[("adapter", &self.g.adapter_name)],
                );
                invalidate(self.hwnd);
            }
            Err(e) => {
                error(
                    &self.diag,
                    &format!(
                        "device recovery failed: {e}; staying on software, no automatic retry"
                    ),
                );
                record(&self.diag, "device_recovery_failed", &[]);
                self.render_suspended = true;
                // Draw the software fallback once. Failed fallback remains suspended.
                let dpi = self.g.dpi();
                let display_list = self.ui.display_list();
                let fallback = self
                    .g
                    .draw(
                        |f| {
                            paint_caption(f, &self.geometry, self.hover, self.pressed, false, dpi);
                            f.display_list(&display_list);
                            self.details.draw(f, false, self.ui.input.active);
                        },
                        false,
                    )
                    .map_err(|e| error(&self.diag, &format!("software fallback: {}", e.error)));
                // A working software target may redraw on demand; only hardware
                // recovery is latched until an explicit topology change.
                self.render_suspended = fallback.is_err();
                self.recovery_pending = true;
                if self.exit_after_first_frame {
                    post_close(self.hwnd);
                }
            }
        }
    }
    fn poll_gpu(&mut self) {
        let result = self.gpu_rx.as_ref().map(|rx| rx.try_recv());
        let Some(Ok(result)) = result else {
            return;
        };
        self.gpu_rx = None;
        self.gpu_finished = true;
        let result = result.and_then(|gpu| self.g.upgrade(gpu));
        match result {
            Ok(()) => {
                record(
                    &self.diag,
                    "gpu_ready",
                    &[("adapter", &self.g.adapter_name)],
                );
                self.dirty = true;
                // A monitor move while the device worker ran must not leave an old adapter active.
                self.monitor_dirty = true;
                self.schedule_monitor(false);
            }
            Err(e) => {
                error(
                    &self.diag,
                    &format!("GPU unavailable, keeping software: {e}"),
                );
                record(&self.diag, "gpu_unavailable", &[]);
                self.dirty = true;
            }
        }
    }
    fn schedule_monitor(&mut self, topology: bool) {
        // SAFETY: borrowed live window; compare handles only on the hot move path.
        let current = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        if !topology && current == self.monitor && !self.monitor_dirty {
            return;
        }
        self.monitor = current;
        self.monitor_dirty = true;
        self.topology_changed |= topology;
        if self.in_size_move || self.monitor_posted {
            return;
        }
        self.monitor_posted = true;
        // SAFETY: payload-free work deferred until after the move handler returns.
        unsafe {
            let _ = PostMessageW(self.hwnd, WM_MONITOR, WPARAM(0), LPARAM(0));
        }
    }
    fn check_monitor(&mut self) {
        self.monitor_posted = false;
        if self.in_size_move {
            return;
        }
        let force = std::mem::take(&mut self.topology_changed);
        if self.gpu_rx.is_some() {
            self.topology_changed |= force;
            return;
        }
        self.monitor_dirty = false;
        let desired = adapter_luid(self.monitor).unwrap_or([0, 0]);
        if force || desired != self.g.adapter_luid {
            self.rebuild_gpu();
        }
    }
    fn poll_retention(&mut self) {
        if let Some(Ok(result)) = self.retention_rx.as_ref().map(|rx| rx.try_recv()) {
            self.retention_rx = None;
            if let Err(e) = result {
                if let Ok(mut d) = self.diag.try_borrow_mut() {
                    let _ = d.log.warn(&format!("log retention: {e}"));
                }
            }
        }
    }
}

fn changed(app: &mut App, dirty: bool) {
    if dirty {
        app.dirty = true;
        invalidate(app.hwnd);
    }
}
fn relayout(app: &mut App) {
    app.ui.resize(
        (app.geometry.width, app.geometry.height),
        app.g.dpi() as u32,
    );
    if let Some(r) = app.ui.rects.get(app.ui.content) {
        app.details.layout(
            [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32],
            app.g.dpi() as u32,
        );
    }
    if let Some(r) = app.ui.rects.get(app.ui.status) {
        app.status.layout(
            [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32],
            app.g.dpi() as u32,
        );
    }
}
fn update_edit_layout() {
    let snapshot = with_app(|a| {
        (
            a.edit.take(),
            a.ui.rects.get(a.ui.path),
            a.g.dpi() as u32,
            a.diag.clone(),
        )
    });
    if let Some((Some(mut edit), rect, dpi, diag)) = snapshot {
        if let Some(rect) = rect {
            if let Err(e) = edit.update(rect, dpi) {
                error(&diag, &format!("EDIT layout/font: {e}"));
            }
        }
        with_app(|a| a.edit = Some(edit));
    }
}
fn sync_focus(select_all: bool) {
    let snapshot = with_app(|a| {
        (
            a.hwnd,
            a.edit.as_ref().map(|e| e.hwnd),
            a.ui.input.focused == Some(a.ui.path),
            a.navigation
                .loading
                .as_ref()
                .unwrap_or(&a.navigation.current)
                .as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>(),
            a.diag.clone(),
        )
    });
    if let Some((main, edit, path_focus, text, diag)) = snapshot {
        // SAFETY: all native visibility/text/focus calls are outside APP; they may
        // synchronously send focus and paint messages to these own live HWNDs.
        unsafe {
            if let Some(edit) = edit.filter(|_| path_focus) {
                let entering = !IsWindowVisible(edit).as_bool();
                if entering || select_all {
                    if let Err(e) = SetWindowTextW(edit, PCWSTR(text.as_ptr())) {
                        error(&diag, &format!("edit path: {e}"));
                    }
                }
                let _ = ShowWindow(edit, SW_SHOW);
                edit::focus(edit, entering || select_all);
            } else {
                let focused = GetFocus();
                if focused == main || edit == Some(focused) {
                    edit::focus(main, false);
                }
                if let Some(edit) = edit {
                    let _ = ShowWindow(edit, SW_HIDE);
                    if let Err(e) = SetWindowTextW(edit, PCWSTR(text.as_ptr())) {
                        error(&diag, &format!("restore edit path: {e}"));
                    }
                }
            }
        }
    }
}
fn set_active(active: bool) {
    with_app(|a| {
        let dirty = a.ui.input.active != active
            && (a.ui.input.keyboard_cues || !a.details.selection.selected.is_empty());
        a.ui.input.active = active;
        changed(a, dirty);
    });
}
fn edit_focus(mouse: bool) {
    with_app(|a| {
        let keyboard = !mouse && a.ui.input.keyboard_cues;
        let dirty = a.ui.input.focus(&a.ui.tree, Some(a.ui.path), keyboard)
            || (!a.ui.input.active && keyboard);
        a.ui.input.active = true;
        changed(a, dirty);
    });
}
fn execute(command: Command) {
    if command == Command::SubmitPath {
        let edit = with_app(|a| a.edit.as_ref().map(|e| e.hwnd)).flatten();
        if let Some(edit) = edit {
            let text = edit::text(edit);
            if with_app(|a| a.navigate_input(&text)).unwrap_or(false) {
                execute(Command::FocusContent);
            }
        }
        return;
    }
    let focus = matches!(
        command,
        Command::FocusPath | Command::FocusContent | Command::Tab(_) | Command::CycleRegion(_)
    );
    with_app(|a| {
        if focus {
            let dirty = a.ui.execute_focus(&command);
            if a.ui.input.focused != Some(a.ui.content) {
                a.details.typeahead.clear();
                a.list_utf16 = Default::default();
            }
            changed(a, dirty);
        } else {
            if let Ok(mut d) = a.diag.try_borrow_mut() {
                if let Err(e) = d.log.info(&format!("command: {command:?}")) {
                    d.error(&format!("command log: {e}"));
                }
            }
            match &command {
                Command::NavigatePath(input) => {
                    record(&a.diag, "navigate_requested", &[]);
                    let _ = a.navigate_input(input);
                }
                Command::Back => a.history_step(crate::details::navigation::NavigationKind::Back),
                Command::Forward => {
                    a.history_step(crate::details::navigation::NavigationKind::Forward)
                }
                Command::Up => a.navigate_parent(),
                Command::Refresh => a.refresh(),
                Command::ToggleHidden => a.toggle_hidden(),
                Command::ToggleExtensions => a.toggle_extensions(),
                _ => {}
            }
        }
    });
    if focus {
        sync_focus(command == Command::FocusPath);
    }
}
fn handle_key(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    if wp.0 == VK_PROCESSKEY.0 as usize {
        return false;
    }
    // SAFETY: only reads the current thread's modifier state, never injects input.
    let chord = unsafe {
        KeyChord {
            vk: wp.0 as u16,
            ctrl: GetKeyState(VK_CONTROL.0 as i32) < 0,
            alt: GetKeyState(VK_MENU.0 as i32) < 0,
            shift: GetKeyState(VK_SHIFT.0 as i32) < 0,
        }
    };
    #[cfg(not(feature = "release"))]
    if chord.ctrl && chord.shift && matches!(chord.vk, 0x7a | 0x7b) {
        // SAFETY: defer intentional crash until outside the input callback/EDIT subclass.
        unsafe {
            let _ = PostMessageW(
                crash_target(hwnd),
                WM_CRASH,
                WPARAM(usize::from(chord.vk == 0x7b)),
                LPARAM(0),
            );
        }
        return true;
    }
    #[cfg(not(feature = "release"))]
    if chord.ctrl && chord.vk == VK_F9.0 {
        with_app(|a| {
            if a.g.is_gpu() {
                a.inject_loss = true;
                changed(a, true);
                record(&a.diag, "inject_device_removed", &[]);
            }
        });
        return true;
    }
    let decision = with_app(|a| {
        let handled = a.browse_key(chord);
        let command = if handled { None } else { a.ui.command(chord) };
        a.suppressed_char.key_down(
            hwnd.0 as usize,
            msg == WM_SYSKEYDOWN,
            (lp.0 as u32) & 0x01FF0000,
            chord,
            handled || command.is_some(),
        );
        (handled, command)
    });
    let Some((handled, command)) = decision else {
        return false;
    };
    if let Some(command) = command {
        execute(command);
        true
    } else {
        handled
    }
}
fn suppress_char(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    with_app(|a| {
        a.suppressed_char.take_char(
            hwnd.0 as usize,
            msg == WM_SYSCHAR,
            (lp.0 as u32) & 0x01FF0000,
            wp.0,
        )
    })
    .unwrap_or(false)
}

#[cfg(not(feature = "release"))]
fn crash_target(hwnd: HWND) -> HWND {
    // SAFETY: key dispatch provides our live main or EDIT HWND; query only,
    // so both paths post the intentional crash to the main wndproc.
    unsafe { GetAncestor(hwnd, GA_ROOT) }
}
fn create_edit() {
    let snapshot = with_app(|a| {
        if a.edit.is_some() || a.closing {
            return None;
        }
        Some((
            a.hwnd,
            a.ui.rects.get(a.ui.path)?,
            a.g.dpi() as u32,
            a.initial_path.clone(),
            a.diag.clone(),
        ))
    })
    .flatten();
    let Some((hwnd, rect, dpi, text, diag)) = snapshot else {
        return;
    };
    match edit::EditHost::create(hwnd, rect, dpi, &text) {
        Ok(edit) => {
            with_app(|a| a.edit = Some(edit));
            record(&diag, "edit_ready", &[]);
            let initial = with_app(|a| {
                a.pending_path
                    .take()
                    .map(|p| (p, std::mem::take(&mut a.pending_activate)))
            })
            .flatten();
            if let Some((path, activate)) = initial {
                apply_path(path, activate);
            }
            setup_listary(hwnd, &diag);
            // Do not activate a background/automated window just because its child is ready.
            // SAFETY: query only, on this window's UI thread.
            if unsafe { GetFocus() } == hwnd {
                sync_focus(false);
            }
        }
        Err(e) => error(&diag, &format!("create EDIT: {e}")),
    }
}

fn apply_path(path: Vec<u16>, activate: bool) {
    let edit = with_app(|a| {
        if let Some(edit) = &a.edit {
            Some(edit.hwnd)
        } else {
            a.pending_path = Some(path.clone());
            a.pending_activate = activate;
            None
        }
    })
    .flatten();
    if edit.is_some() {
        let path = String::from_utf16_lossy(&path);
        execute(Command::NavigatePath(path.clone()));
        with_app(|a| record(&a.diag, "forwarded_path_applied", &[("path", &path)]));
        if activate {
            execute(Command::FocusPath);
        }
    }
}

fn drain_forwarded(hwnd: HWND) {
    let paths = FORWARDED
        .with(|q| q.try_borrow_mut().ok().map(|mut q| std::mem::take(&mut *q)))
        .unwrap_or_default();
    for path in paths {
        // SAFETY: activation is deferred out of SendMessage and no APP borrow is held.
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        if !path.is_empty() {
            apply_path(path, true);
        } else {
            sync_focus(false);
        }
    }
}

fn setup_listary(hwnd: HWND, diag: &SharedDiagnostics) {
    let mut messages = Vec::new();
    for name in CURRENT.registered_messages {
        let name = HSTRING::from(*name);
        // SAFETY: identity string lives through synchronous registration.
        let message = unsafe { RegisterWindowMessageW(&name) };
        if message == 0 {
            error(diag, &format!("register Listary: {}", Error::from_win32()));
            return;
        }
        messages.push(message);
    }
    // SAFETY: hidden zero-size child has no WS_VISIBLE/WS_TABSTOP, ID or focus;
    // parent owns its destruction. Created only after first_frame.
    match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!(""),
            WS_CHILD,
            0,
            0,
            0,
            0,
            hwnd,
            HMENU::default(),
            GetModuleHandleW(None).unwrap_or_default(),
            None,
        )
    } {
        Ok(text) => {
            with_app(|a| {
                a.listary_text = text;
                a.listary_messages = messages;
                a.post_path_display();
            });
        }
        Err(e) => error(diag, &format!("Listary text child: {e}")),
    }
}

fn listary_reply(msg: u32) -> Option<LRESULT> {
    let snapshot = with_app(|a| {
        a.listary_messages.contains(&msg).then(|| {
            (
                a.listary_text,
                a.navigation.current.to_string_lossy().into_owned(),
            )
        })
    })
    .flatten()?;
    let (child, path) = snapshot;
    let text: Vec<_> = ipc::normalize(&path)
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: same-thread own hidden child; no OLE/COM, no state borrow, no focus/layout.
    Some(unsafe {
        if SetWindowTextW(child, PCWSTR(text.as_ptr())).is_ok() {
            LRESULT(child.0 as isize)
        } else {
            LRESULT(0)
        }
    })
}

fn save_placement(hwnd: HWND) {
    if !with_app(|a| a.settings.can_save()).unwrap_or(false) {
        return;
    }
    match placement::capture(hwnd) {
        Ok(p) => {
            with_app(|a| {
                a.store_browse_settings();
                a.settings.set_placement(p);
                match a.settings.save(&a.paths.settings()) {
                    Ok(()) => record(&a.diag, "settings_saved", &[]),
                    Err(e) => error(&a.diag, &format!("settings save: {e}")),
                }
            });
        }
        Err(e) => {
            with_app(|a| error(&a.diag, &format!("capture placement: {e}")));
        }
    }
}

fn paint_caption(
    frame: &Frame<'_>,
    g: &CaptionGeometry,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    zoomed: bool,
    dpi: f32,
) {
    let scale = 96.0 / dpi;
    let r = |r: Rect| {
        [
            r.left as f32 * scale,
            r.top as f32 * scale,
            r.right as f32 * scale,
            r.bottom as f32 * scale,
        ]
    };
    frame.fill(r(g.caption), 0xEEF1F6);
    frame.placeholder([16.0, 52.0], 0x1F2937);
    for (rect, hit) in g
        .buttons
        .iter()
        .zip([Hit::Minimize, Hit::Maximize, Hit::Close])
    {
        let hot = hover == Some(hit);
        let down = pressed == Some(hit);
        let bg = if hit == Hit::Close {
            if down {
                0xB02014
            } else {
                0xC42B1C
            }
        } else if down {
            0xD0D7E2
        } else {
            0xE0E5EE
        };
        if hot || down {
            frame.fill(r(*rect), bg);
        }
        let color = if hit == Hit::Close && (hot || down) {
            0xFFFFFF
        } else {
            0x1F2937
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
                        if hot || down { bg } else { 0xEEF1F6 },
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

fn geometry(hwnd: HWND) -> CaptionGeometry {
    let mut rc = RECT::default();
    // SAFETY: called only for our UI-owned window, output points to a stack RECT.
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
        caption_geometry(rc.right, rc.bottom, GetDpiForWindow(hwnd))
    }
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
    let def = default_proc(hwnd, WM_NCHITTEST, wp, lp);
    if matches!(
        def.0 as u32,
        HTLEFT | HTRIGHT | HTBOTTOM | HTBOTTOMLEFT | HTBOTTOMRIGHT
    ) {
        return def;
    }
    let mut pt = screen_point(lp);
    // SAFETY: coordinate conversion for this window, stack point. No state borrow.
    unsafe {
        let _ = ScreenToClient(hwnd, &mut pt);
        LRESULT(native_hit(hit_test(
            &geometry(hwnd),
            pt.x,
            pt.y,
            IsZoomed(hwnd).as_bool(),
        )) as isize)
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

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg >= 0xc000 {
        if let Some(reply) = listary_reply(msg) {
            return reply;
        }
    }
    match msg {
        WM_COPYDATA => {
            if lp.0 == 0 {
                return LRESULT(0);
            }
            // SAFETY: WM_COPYDATA supplies OS-marshalled storage for this call;
            // copy it before returning; never retain sender-owned pointers.
            let data = unsafe {
                (lp.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT)
                    .read_unaligned()
            };
            if data.dwData != ipc::COPYDATA_MAGIC
                || data.cbData as usize > ipc::MAX_PAYLOAD
                || data.cbData < 4
                || data.lpData.is_null()
            {
                return LRESULT(0);
            }
            // SAFETY: validated bounded non-null WM_COPYDATA buffer valid during callback.
            let bytes = unsafe {
                std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize)
            };
            let Ok(path) = ipc::decode(bytes) else {
                return LRESULT(0);
            };
            let queued = FORWARDED.with(|q| {
                let Ok(mut q) = q.try_borrow_mut() else {
                    return false;
                };
                if q.len() >= 32 {
                    return false;
                }
                q.push_back(path);
                // SAFETY: payload-free deferred dispatch; only owned data is queued.
                if unsafe { PostMessageW(hwnd, WM_FORWARD, WPARAM(0), LPARAM(0)) }.is_err() {
                    q.pop_back();
                    return false;
                }
                true
            });
            return LRESULT(isize::from(queued));
        }
        WM_FORWARD => {
            drain_forwarded(hwnd);
            return LRESULT(0);
        }
        #[cfg(not(feature = "release"))]
        WM_CRASH => {
            crash::trigger(if wp.0 == 0 { "panic" } else { "av" });
            return LRESULT(0);
        }
        WM_NCCALCSIZE if wp.0 != 0 => {
            // SAFETY: Win32 supplies a live NCCALCSIZE_PARAMS pointer for wParam!=0.
            unsafe {
                let params = lp.0 as *mut NCCALCSIZE_PARAMS;
                let original = (*params).rgrc[0];
                let result = default_proc(hwnd, msg, wp, lp);
                (*params).rgrc[0].top = if IsZoomed(hwnd).as_bool() {
                    original.top + ((*params).rgrc[0].left - original.left).max(0)
                } else {
                    original.top
                };
                return result;
            }
        }
        WM_NCHITTEST => return nc_hit(hwnd, wp, lp),
        WM_NCRBUTTONDOWN if wp.0 as u32 == HTCAPTION => return LRESULT(0),
        WM_NCRBUTTONUP if wp.0 as u32 == HTCAPTION => {
            system_menu(hwnd, screen_point(lp));
            return LRESULT(0);
        }
        WM_CONTEXTMENU if lp.0 != -1 && nc_hit(hwnd, WPARAM(0), lp).0 as u32 == HTCAPTION => {
            system_menu(hwnd, screen_point(lp));
            return LRESULT(0);
        }
        WM_NCLBUTTONDBLCLK if wp.0 as u32 == HTCAPTION => {
            toggle_maximize(hwnd);
            return LRESULT(0);
        }
        WM_NCMOUSEMOVE | WM_NCMOUSELEAVE => {
            let hover = if msg == WM_NCMOUSEMOVE {
                hit_from_native(wp.0)
            } else {
                None
            };
            with_app(|a| {
                if a.hover != hover || (msg == WM_NCMOUSELEAVE && a.pressed.is_some()) {
                    a.hover = hover;
                    if msg == WM_NCMOUSELEAVE {
                        a.pressed = None;
                    }
                    a.dirty = true;
                    invalidate(hwnd);
                }
            });
            return default_proc(hwnd, msg, wp, lp);
        }
        WM_NCLBUTTONDOWN if hit_from_native(wp.0).is_some() => {
            with_app(|a| {
                a.pressed = hit_from_native(wp.0);
                a.hover = a.pressed;
                a.dirty = true;
                a.paint();
            });
            return LRESULT(0);
        }
        WM_NCLBUTTONUP if hit_from_native(wp.0).is_some() => {
            let hit = hit_from_native(wp.0);
            let pressed = with_app(|a| {
                let old = a.pressed.take();
                a.dirty = true;
                invalidate(hwnd);
                old
            })
            .flatten();
            if pressed == hit || hit == Some(Hit::Maximize) {
                match hit {
                    Some(Hit::Minimize) => {
                        // SAFETY: own window; borrow was released before re-entrant ShowWindow.
                        unsafe {
                            let _ = ShowWindow(hwnd, SW_MINIMIZE);
                        }
                    }
                    Some(Hit::Maximize) => toggle_maximize(hwnd),
                    Some(Hit::Close) => post_close(hwnd),
                    _ => {}
                }
            }
            return LRESULT(0);
        }
        WM_CANCELMODE => {
            with_app(|a| {
                a.ui.input.cancel_press();
                a.pressed = None;
                a.hover = None;
                a.dirty = true;
                invalidate(hwnd);
            });
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_CREATE_EDIT => {
            create_edit();
            with_app(|a| changed(a, true));
            return LRESULT(0);
        }
        shell::WM_SHELL => {
            with_app(|a| a.poll_shell());
            return LRESULT(0);
        }
        browse::WM_LOADED => {
            with_app(|a| a.poll_folder());
            return LRESULT(0);
        }
        watch::WM_WATCH => {
            with_app(|a| a.poll_watch());
            return LRESULT(0);
        }
        watch::WM_START_WATCH => {
            with_app(|a| a.start_watch());
            return LRESULT(0);
        }
        nav_bench::WM_NAV => {
            with_app(|a| a.nav_step());
            return LRESULT(0);
        }
        browse::WM_BENCH => {
            with_app(|a| a.bench_tick());
            return LRESULT(0);
        }
        navigation::WM_PATH_DISPLAY => {
            navigation::sync_path_display();
            return LRESULT(0);
        }
        WM_EDIT_BLUR => {
            let edit = with_app(|a| a.edit.as_ref().map(|e| e.hwnd)).flatten();
            // SAFETY: same-thread focus query; the subclass only posted this message.
            let focused = unsafe { GetFocus() };
            if edit.is_some_and(|edit| focused != edit) {
                with_app(|a| {
                    a.ui.input.active = focused == a.hwnd;
                    // Another deliberate toolbar focus may already have followed
                    // the blur; only clear a stale path-element focus here.
                    if a.ui.input.focused == Some(a.ui.path) {
                        a.ui.input.focus(&a.ui.tree, Some(a.ui.content), false);
                    }
                    changed(a, true);
                });
                sync_focus(false);
            }
            return LRESULT(0);
        }
        WM_XBUTTONDOWN => return LRESULT(1),
        WM_XBUTTONUP => {
            match (wp.0 >> 16) & 0xffff {
                1 => execute(Command::Back),
                2 => execute(Command::Forward),
                _ => {}
            }
            return LRESULT(1);
        }
        WM_APPCOMMAND => {
            let command = match ((lp.0 as usize >> 16) & 0xffff) & !0xf000 {
                1 => Some(Command::Back),
                2 => Some(Command::Forward),
                3 => Some(Command::Refresh),
                _ => None,
            };
            if let Some(command) = command {
                execute(command);
                return LRESULT(1);
            }
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = ((wp.0 >> 16) as u16) as i16;
            // MK_SHIFT is bit 2 in the low-word mouse key-state flags.
            let horizontal = msg == WM_MOUSEHWHEEL || wp.0 & 0x0004 != 0;
            with_app(|a| {
                a.hide_tooltip();
                a.wheel(
                    if msg == WM_MOUSEHWHEEL {
                        delta.saturating_neg()
                    } else {
                        delta
                    },
                    horizontal,
                )
            });
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let point = screen_point(lp);
            let track = with_app(|a| {
                let hit = input::hit_test(&a.ui.tree, &a.ui.rects, point.x, point.y);
                a.navigation_hover(hit, point);
                let dirty =
                    a.ui.input.hover(hit) | a.details.pointer_move(point.x as f32, point.y as f32);
                changed(a, dirty);
                !std::mem::replace(&mut a.tracking_client, true)
            })
            .unwrap_or(false);
            if track {
                // SAFETY: client-only leave tracking, independent of DefWindowProc's NC tracking.
                let tracked = unsafe {
                    TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    })
                };
                if let Err(e) = tracked {
                    with_app(|a| {
                        a.tracking_client = false;
                        error(&a.diag, &format!("TrackMouseEvent: {e}"));
                    });
                }
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            with_app(|a| {
                a.tracking_client = false;
                a.hide_tooltip();
                a.address.hovered = None;
                a.details.panel.hovered = false;
                let dirty = a.ui.input.hover(None) | a.details.hover.take().is_some();
                changed(a, dirty);
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let point = screen_point(lp);
            // The pre-existing class emits a native second-press notification.
            // Normalize it only in the list body; toolbar/header behavior stays.
            if msg == WM_LBUTTONDBLCLK
                && !with_app(|a| a.details.in_body(point.x as f32, point.y as f32)).unwrap_or(false)
            {
                return default_proc(hwnd, msg, wp, lp);
            }
            let capture = with_app(|a| {
                a.hide_tooltip();
                let hit = input::hit_test(&a.ui.tree, &a.ui.rects, point.x, point.y);
                if hit == Some(a.ui.path) {
                    let scale = a.g.dpi() / 96.0;
                    match a
                        .address
                        .hit(point.x as f32 / scale, point.y as f32 / scale)
                    {
                        crate::details::address::Hit::Segment(i) => {
                            a.address.pressed = Some(i);
                            a.ui.input.focus(&a.ui.tree, Some(a.ui.content), false);
                            changed(a, true);
                            return true;
                        }
                        crate::details::address::Hit::Inert => return false,
                        crate::details::address::Hit::Empty => {}
                    }
                }
                let dirty = a.ui.input.press(&a.ui.tree, hit);
                let details_capture = a.details.pointer_down(point.x as f32, point.y as f32);
                a.list_press(point, wp.0);
                changed(a, dirty || hit == Some(a.ui.content));
                details_capture || a.ui.input.pressed.is_some()
            })
            .unwrap_or(false);
            sync_focus(false);
            if capture {
                // SAFETY: capture can synchronously re-enter; APP is no longer borrowed.
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let point = screen_point(lp);
            let command = with_app(|a| {
                if let Some(pressed) = a.address.pressed.take() {
                    let scale = a.g.dpi() / 96.0;
                    if a.address
                        .hit(point.x as f32 / scale, point.y as f32 / scale)
                        == crate::details::address::Hit::Segment(pressed)
                    {
                        if let Some(path) = a.address.target(pressed) {
                            a.request_folder(path, None);
                        }
                    }
                    changed(a, true);
                    return None;
                }
                let hit = input::hit_test(&a.ui.tree, &a.ui.rects, point.x, point.y);
                let dirty = a.ui.input.pressed.is_some();
                let retry = a.details.retry_release(point.x as f32, point.y as f32);
                a.details.release();
                let activated = a.ui.input.release(hit);
                changed(a, dirty);
                if retry {
                    Some(Command::Refresh)
                } else {
                    activated.and_then(|id| a.ui.button_command(id))
                }
            })
            .flatten();
            // SAFETY: release only our capture, outside APP to permit CAPTURECHANGED.
            unsafe {
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
            if let Some(command) = command {
                execute(command);
            }
            return LRESULT(0);
        }
        WM_CAPTURECHANGED => {
            with_app(|a| {
                let dirty = a.ui.input.cancel_press();
                let crumb = a.address.pressed.take().is_some();
                a.details.release();
                changed(a, dirty || crumb);
            });
            return LRESULT(0);
        }
        WM_SETFOCUS => {
            set_active(true);
            sync_focus(false);
            return LRESULT(0);
        }
        WM_KILLFOCUS => {
            set_active(false);
            return LRESULT(0);
        }
        WM_CHAR | WM_SYSCHAR if suppress_char(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_CHAR if with_app(|a| a.list_character(wp.0)).unwrap_or(false) => return LRESULT(0),
        WM_CONTEXTMENU
            if lp.0 == -1
                && with_app(|a| a.ui.input.focused == Some(a.ui.content)).unwrap_or(false) =>
        {
            return LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: balanced paint validation on our UI thread; Gfx manages its own DC.
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
            }
            with_app(|a| a.paint());
            return LRESULT(0);
        }
        WM_SIZE => {
            if wp.0 as u32 != SIZE_MINIMIZED {
                with_app(|a| {
                    a.geometry = geometry(hwnd);
                    relayout(a);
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
                update_edit_layout();
            }
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            // SAFETY: Win32 supplies a suggested RECT valid for this callback; copy
            // before SetWindowPos can re-enter. State borrow is released first.
            let suggested = unsafe { *(lp.0 as *const RECT) };
            with_app(|a| {
                a.g.set_dpi((wp.0 & 0xFFFF) as u32);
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
                a.geometry = geometry(hwnd);
                relayout(a);
                a.schedule_monitor(false);
            });
            update_edit_layout();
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
            });
        }
        WM_WINDOWPOSCHANGED => {
            with_app(|a| a.schedule_monitor(false));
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
        #[cfg(not(feature = "release"))]
        WM_KEYDOWN if wp.0 == VK_F9.0 as usize => {
            // SAFETY: read keyboard modifier state only, never the real cursor.
            if unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 {
                with_app(|a| {
                    if a.g.is_gpu() {
                        a.inject_loss = true;
                        a.dirty = true;
                        invalidate(hwnd);
                        record(&a.diag, "inject_device_removed", &[]);
                    }
                });
                return LRESULT(0);
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if handle_key(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_TIMER if wp.0 == TIMER_EXIT => {
            // SAFETY: only our opt-in exit timer; normal close is always posted.
            unsafe {
                let _ = KillTimer(hwnd, TIMER_EXIT);
            }
            post_close(hwnd);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_TOOLTIP => {
            // SAFETY: one-shot hover timer owned by this window.
            unsafe {
                let _ = KillTimer(hwnd, TIMER_TOOLTIP);
            }
            with_app(|a| {
                a.address.tooltip_visible = true;
                changed(a, true);
            });
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_LOADING => {
            with_app(|a| a.loading_tick());
            return LRESULT(0);
        }
        #[cfg(not(feature = "release"))]
        WM_TIMER if wp.0 == TIMER_TEST_HOOK => {
            // SAFETY: opt-in test timer, one shot, never armed by ordinary runs.
            unsafe {
                let _ = KillTimer(hwnd, TIMER_TEST_HOOK);
            }
            with_app(|a| a.refresh());
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == browse::TIMER_SCROLL => {
            with_app(|a| a.scroll_tick());
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == browse::TIMER_BENCH => {
            with_app(|a| a.bench_tick());
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == browse::TIMER_GPU_CAP => {
            with_app(|a| a.start_gpu_if_ready());
            return LRESULT(0);
        }
        WM_CLOSE => {
            with_app(|a| {
                if !a.closing {
                    record(&a.diag, "close_requested", &[]);
                    a.closing = true;
                }
            });
            save_placement(hwnd);
            // SAFETY: no state borrow held across destruction/re-entrant messages.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return LRESULT(0);
        }
        WM_DESTROY => {
            with_app(|a| {
                a.closing = true;
                a.window_slot.store(0, Ordering::Release);
            });
            // SAFETY: our timer and thread message queue. No OLE registrations in M1.2.
            unsafe {
                let _ = RemovePropW(hwnd, &HSTRING::from(CURRENT.mutex_name));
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

/// Owns the Win32/OLE lifetime so app code requires no unsafe blocks.
pub fn run(
    cli: &Cli,
    diag: SharedDiagnostics,
    settings: Settings,
    paths: AppPaths,
    load: browse::StartupLoad,
) -> io::Result<()> {
    // SAFETY: main UI thread, exactly one matching uninitialize on success.
    let ole = unsafe { OleInitialize(None) };
    if let Err(e) = &ole {
        error(&diag, &format!("OleInitialize: {e}"));
    }
    // SAFETY: query effective manifest-selected DPI awareness; never override it.
    let awareness = unsafe {
        let context = GetThreadDpiAwarenessContext();
        format!(
            "{:?}; per_monitor_v2={}",
            GetAwarenessFromDpiAwarenessContext(context),
            AreDpiAwarenessContextsEqual(context, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
                .as_bool()
        )
    };
    if let Ok(mut d) = diag.try_borrow_mut() {
        if let Err(e) = d.log.info(&format!("effective DPI awareness: {awareness}")) {
            d.error(&format!("DPI diagnostic: {e}"));
        }
    }
    let result = run_window(cli, diag.clone(), settings, paths, load).map_err(io::Error::other);
    // SAFETY: run_window destroyed HWND and explicitly dropped graphics/state
    // on this same UI thread. No worker owns an STA object or is joined here.
    if ole.is_ok() {
        unsafe {
            OleUninitialize();
        }
    }
    record(&diag, "shutdown_done", &[]);
    if let Ok(mut d) = diag.try_borrow_mut() {
        d.log.info("shutdown")?;
        d.finish()?;
    }
    result
}

fn run_window(
    cli: &Cli,
    diag: SharedDiagnostics,
    settings: Settings,
    paths: AppPaths,
    load: browse::StartupLoad,
) -> Result<()> {
    let class: Vec<_> = CURRENT.window_class.encode_utf16().chain(Some(0)).collect();
    let restored = placement::restore(settings.placement());
    // SAFETY: module is borrowed for process lifetime; class buffer remains live
    // until registration/window cleanup. Callback has the correct ABI.
    let (hwnd, hinst) = unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW)?,
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(Error::from_win32());
        }
        let scale = GetDpiForSystem().max(96) as f32 / 96.0;
        let created = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            PCWSTR(class.as_ptr()),
            &HSTRING::from(CURRENT.display_name),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            restored.map_or(CW_USEDEFAULT, |p| p.0.left),
            restored.map_or(CW_USEDEFAULT, |p| p.0.top),
            restored.map_or((1120.0 * scale) as i32, |p| p.0.right - p.0.left),
            restored.map_or((740.0 * scale) as i32, |p| p.0.bottom - p.0.top),
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        );
        match created {
            Ok(hwnd) => (hwnd, hinst),
            Err(e) => {
                let _ = UnregisterClassW(PCWSTR(class.as_ptr()), hinst);
                return Err(e);
            }
        }
    };
    record(&diag, "window_created", &[]);
    let result = (|| -> Result<()> {
        if !cli.new_instance {
            // SAFETY: non-owning marker on our HWND distinguishes the mutex owner
            // from --new-instance windows with the same class. Removed on destroy.
            unsafe {
                SetPropW(hwnd, &HSTRING::from(CURRENT.mutex_name), HANDLE(hwnd.0))?;
            }
        }
        // SAFETY: immediate frame recalculation on the newly created HWND. No
        // application-state borrow is held while Windows re-enters NCCALCSIZE.
        unsafe {
            SetWindowPos(
                hwnd,
                HWND::default(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )?;
        }
        if cli.mica {
            let backdrop = 2i32;
            // SAFETY: attribute reads a stack i32 of the specified size synchronously.
            if let Err(e) = unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    &backdrop as *const _ as *const _,
                    std::mem::size_of::<i32>() as u32,
                )
            } {
                error(&diag, &format!("optional Mica unavailable: {e}"));
            }
        }
        // SAFETY: HWND is live and UI-owned through explicit shutdown below.
        let (g, monitor) = unsafe {
            (
                Gfx::new_soft(hwnd, GetDpiForWindow(hwnd).max(96), |phase| {
                    record(&diag, phase, &[])
                })?,
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            )
        };
        record(&diag, "software_ready", &[]);
        let window_slot = load.wake.window.clone();
        window_slot.store(hwnd.0 as isize, Ordering::Release);
        let geometry = geometry(hwnd);
        let ui = Demo::new((geometry.width, geometry.height), g.dpi() as u32);
        record(&diag, "ui_ready", &[]);
        let initial_path: Vec<u16> = load.path.as_os_str().encode_wide().collect();
        let mut details = Details::new(browse::strings());
        details.order = shell::sort_from_settings(&settings);
        details.show_hidden = settings.bool_value("showHiddenFiles").unwrap_or(false);
        details.set_show_file_extensions(settings.bool_value("showFileExtensions").unwrap_or(true));
        let shell = shell::Shell::new(window_slot.clone());
        let mut app = App {
            hwnd,
            g,
            diag: diag.clone(),
            geometry,
            ui,
            details,
            navigation: crate::details::navigation::Navigation::new(load.path.clone()),
            address: Default::default(),
            watch: watch::Watch::new(window_slot.clone()),
            loading: Default::default(),
            nav_bench: nav_bench::Run::new(&cli.nav_bench, &load.path),
            #[cfg(not(feature = "release"))]
            test_hook: cli.test_hook.clone(),
            list_utf16: Default::default(),
            load,
            text: None,
            separator: browse::separator(),
            decimal: browse::decimal(),
            shell,
            status: Default::default(),
            first_list_frame: false,
            bench: cli.scroll_bench.then(|| {
                Bench::new(
                    cli.scroll_frames.unwrap_or(600),
                    cli.scroll_speed.unwrap_or(6000.0),
                )
            }),
            bench_frame: false,
            edit: None,
            initial_path: initial_path.iter().copied().chain(Some(0)).collect(),
            pending_path: cli.folder.as_ref().map(|_| initial_path),
            pending_activate: false,
            listary_text: HWND::default(),
            listary_messages: Vec::new(),
            settings,
            paths,
            tracking_client: false,
            suppressed_char: input::CharSuppression::default(),
            hover: None,
            pressed: None,
            dirty: true,
            closing: false,
            first_frame: false,
            first_frame_at: None,
            gpu_waiting: false,
            first_gpu_frame: false,
            exit_after_first_frame: cli.exit_after_first_frame,
            monitor,
            monitor_posted: false,
            monitor_dirty: false,
            topology_changed: false,
            in_size_move: false,
            window_slot,
            gpu_rx: None,
            gpu_finished: false,
            retention_rx: None,
            recovery_pending: false,
            render_suspended: false,
            #[cfg(not(feature = "release"))]
            inject_loss: false,
        };
        relayout(&mut app);
        // Clear the coalescing flag before draining: this also receives results
        // sent before HWND publication, when the callback could not post a wake.
        app.poll_folder();
        app.sync_navigation_buttons();
        APP.with(|cell| {
            if let Ok(mut state) = cell.try_borrow_mut() {
                *state = Some(app);
            }
        });
        // SAFETY: show without activation first; software EndDraw completes before
        // any GPU worker is spawned or window activation loads input services.
        unsafe {
            let _ = ShowWindow(
                hwnd,
                if restored.is_some_and(|p| p.1) {
                    SW_SHOWMAXIMIZED
                } else {
                    SW_SHOWNOACTIVATE
                },
            );
        }
        record(&diag, "window_shown", &[]);
        with_app(|a| a.paint());
        if !with_app(|a| a.first_frame).unwrap_or(false) {
            return Err(Error::new(E_FAIL, "software first frame failed"));
        }
        if let Err(e) = crash::start_worker() {
            error(&diag, &format!("crash dump worker: {e}"));
        }
        #[cfg(not(feature = "release"))]
        if let Some(kind) = &cli.crash_test {
            // SAFETY: explicit Dev CLI trigger, posted after reporter initialization.
            unsafe {
                let _ = PostMessageW(hwnd, WM_CRASH, WPARAM(usize::from(kind == "av")), LPARAM(0));
            }
        }
        with_app(|a| {
            a.start_gpu_if_ready();
            start_retention(a);
        });
        // SAFETY: no state borrow is held across activation and focus re-entrancy.
        if !cli.exit_after_first_frame
            && cli.exit_after_ms.is_none()
            && !cli.scroll_bench
            && cli.nav_bench.is_empty()
        {
            // SAFETY: normal interactive launch only; automated startup/exit runs
            // remain unactivated and inject no input.
            unsafe {
                let _ = SetForegroundWindow(hwnd);
                let _ = SetFocus(hwnd);
            }
        }
        if let Some(delay) = cli
            .exit_after_ms
            .or(cli.exit_after_first_frame.then_some(5000))
            .map(|delay| {
                if cli.exit_after_first_frame {
                    delay.min(5000)
                } else {
                    delay
                }
            })
        {
            if delay == 0 {
                post_close(hwnd);
            } else {
                // SAFETY: own UI window and unique timer ID; no callback pointer.
                if unsafe {
                    SetTimer(
                        hwnd,
                        TIMER_EXIT,
                        delay.min(USER_TIMER_MAXIMUM as u64) as u32,
                        None,
                    )
                } == 0
                {
                    return Err(Error::from_win32());
                }
            }
        }
        let mut msg = MSG::default();
        loop {
            // SAFETY: valid stack MSG, blocking idle loop on our UI thread.
            let got = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) }.0;
            if got == -1 {
                return Err(Error::from_win32());
            }
            if got == 0 {
                break;
            }
            // SAFETY: MSG was filled by GetMessageW and remains live through dispatch.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            with_app(|a| {
                a.poll_retention();
                if a.dirty {
                    a.paint();
                }
            });
        }
        Ok(())
    })();
    // SAFETY: clean up even on a startup error; destruction precedes resource drop.
    unsafe {
        if IsWindow(hwnd).as_bool() {
            let _ = DestroyWindow(hwnd);
        }
    }
    // Take state out before COM releases can pump window messages.
    let app = APP.with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut state| state.take())
    });
    if let Some(mut app) = app {
        app.window_slot.store(0, Ordering::Release);
        drop(app.gpu_rx.take());
        drop(app.retention_rx.take());
        app.load.loader.cancel();
        app.stop_watch(true);
        app.shell.shutdown();
        app.g.shutdown();
    }
    // SAFETY: all windows of the registered class have been destroyed.
    unsafe {
        let _ = UnregisterClassW(PCWSTR(class.as_ptr()), hinst);
    }
    result
}

fn start_retention(app: &mut App) {
    let paths = app.paths.clone();
    let path = app
        .diag
        .try_borrow()
        .ok()
        .map(|d| d.log.path().to_path_buf());
    let Some(path) = path else {
        return;
    };
    let (tx, rx) = mpsc::channel();
    let window = app.window_slot.clone();
    match std::thread::Builder::new()
        .name("log-retention".into())
        .spawn(move || {
            let result = retain_logs(&path)
                .and_then(|()| oriel_core::crash_files::retain_dumps(&paths.dumps()));
            if tx.send(result).is_ok() {
                let raw = window.load(Ordering::Acquire);
                if raw != 0 {
                    // SAFETY: payload-free posted wake-up; no worker owns the window.
                    unsafe {
                        let _ =
                            PostMessageW(HWND(raw as *mut _), WM_RETENTION, WPARAM(0), LPARAM(0));
                    }
                }
            }
        }) {
        Ok(_) => app.retention_rx = Some(rx),
        Err(e) => error(&app.diag, &format!("retention worker: {e}")),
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

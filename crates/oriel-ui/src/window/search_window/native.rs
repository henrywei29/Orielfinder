//! The native window: its class, its place on the screen, and the front of the screen.
//!
//! The window procedure only notes what happened. The message loop in `thread` reads
//! the notes when nothing else is running, so no state is borrowed while Windows calls
//! back into this thread.

use super::{
    layout::{Placement, Sizes},
    preview_place::Pair,
};
use crate::{
    geometry::Rect,
    window::{
        appearance, appearance_assets, folder_icons, frame_pump, placement, platform, popup,
        settings,
    },
};
use oriel_core::identity::CURRENT;
use oriel_render::WM_APP_GPU;
use std::{cell::Cell, mem::size_of};
use windows::{
    core::{w, Error, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::{
            GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
        },
        Graphics::{
            Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND},
            Gdi::{
                InvalidateRect, MonitorFromPoint, MonitorFromWindow, UpdateWindow, ValidateRect,
                HMONITOR, MONITOR_DEFAULTTONEAREST,
            },
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{
                ReleaseCapture, SendInput, SetFocus, INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT,
            },
            WindowsAndMessaging::*,
        },
    },
};

/// Requests from other threads are waiting in `control`.
pub(super) const WM_REQUEST: u32 = WM_APP + 107;
/// With `WM_REQUEST`: a menu has its own message loop, and the request cannot wait until
/// the user has closed it.
pub(super) const CLOSE_MENU: usize = 1;
/// Icons have arrived, or something that was started has answered.
pub(super) const WM_SHELL_ANSWER: u32 = WM_APP + 108;
/// Id of the text box.
pub(super) const TEXT_BOX: i32 = 101;

/// What has happened since the message loop looked last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Events {
    pub request: bool,
    pub results: bool,
    pub shell_answer: bool,
    pub graphics_ready: bool,
    pub settings: bool,
    /// Colors, animations or the mouse wheel were changed in Windows.
    pub system: bool,
    /// The size of the screen or its scale.
    pub screen: bool,
    pub text: bool,
    pub pointer_left: bool,
    /// Another window came to the front.
    pub deactivated: bool,
    /// Alt+F4.
    pub close: bool,
    pub repaint: bool,
}

thread_local! {
    static MOVING: Cell<bool> = const { Cell::new(false) };
    static EVENTS: Cell<Events> = const { Cell::new(NOTHING) };
}

const NOTHING: Events = Events {
    request: false,
    results: false,
    shell_answer: false,
    graphics_ready: false,
    settings: false,
    system: false,
    screen: false,
    text: false,
    pointer_left: false,
    deactivated: false,
    close: false,
    repaint: false,
};

pub(super) fn take_events() -> Option<Events> {
    let events = EVENTS.replace(NOTHING);
    (events != NOTHING).then_some(events)
}

pub(super) fn text_changed(hwnd: HWND) {
    note(hwnd, |events| events.text = true);
}

fn note(hwnd: HWND, event: impl FnOnce(&mut Events)) {
    let mut events = EVENTS.get();
    if events == NOTHING {
        // Messages that Windows sends directly do not end GetMessage. This one does.
        let _ = platform::post(hwnd, WM_NULL);
    }
    event(&mut events);
    EVENTS.set(events);
}

/// A hidden window. It is placed and sized each time before it is shown.
pub(super) fn create() -> Result<HWND> {
    let class = HSTRING::from(format!("{}.Search", CURRENT.window_class));
    // SAFETY: the class has a callback that lives as long as the process, and no pointer
    // to any state. The borrowed strings live until the window has been created.
    unsafe {
        let module = GetModuleHandleW(None)?;
        let description = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            hInstance: module.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            lpfnWndProc: Some(window_procedure),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            style: CS_DROPSHADOW,
            ..Default::default()
        };
        if RegisterClassExW(&description) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Error::from_win32());
        }
        CreateWindowExW(
            // Not in the taskbar and not in Alt+Tab.
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            &class,
            w!(""),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            0,
            0,
            None,
            None,
            module,
            None,
        )
    }
}

/// False on Windows 10, which has neither round corners nor an outline of its own.
pub(super) fn round_corners(hwnd: HWND) -> bool {
    let corners = DWMWCP_ROUND;
    // SAFETY: the attribute is read from the stack before the call returns.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            std::ptr::from_ref(&corners).cast(),
            size_of_val(&corners) as u32,
        )
    }
    .is_ok()
}

pub(super) fn destroy(hwnd: HWND) {
    // SAFETY: called once by the thread that created the window and its text box.
    let _ = unsafe { DestroyWindow(hwnd) };
}

pub(super) fn pointer() -> POINT {
    let mut point = POINT::default();
    // SAFETY: only writes the point on the stack.
    let _ = unsafe { GetCursorPos(&mut point) };
    point
}

pub(super) fn screen_with(point: POINT) -> HMONITOR {
    // SAFETY: a query without any pointers.
    unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) }
}

fn bounds(hwnd: HWND) -> Option<Rect> {
    let mut window = RECT::default();
    // SAFETY: Windows only writes the local rectangle.
    unsafe { GetWindowRect(hwnd, &mut window) }.ok()?;
    Some(rect(window))
}

pub(super) fn drag(hwnd: HWND, point: POINT) -> Option<[f64; 2]> {
    let before = bounds(hwnd)?;
    let packed = u32::from(point.x as u16) | (u32::from(point.y as u16) << 16);
    MOVING.set(true);
    // SAFETY: the message carries screen coordinates only. The nested loop can
    // call the window procedure but never borrows the SearchWindow.
    unsafe {
        let _ = ReleaseCapture();
        SendMessageW(
            hwnd,
            WM_NCLBUTTONDOWN,
            WPARAM(HTCAPTION as usize),
            LPARAM(packed as isize),
        );
    }
    let completed = MOVING.replace(false);
    let after = bounds(hwnd)?;
    if !completed || (before.left, before.top) == (after.left, after.top) {
        return None;
    }
    // SAFETY: use the screen holding the window, even if the pointer is over another one.
    let screen = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let work = rect(placement::work(screen).rcWork);
    Some(Placement { bounds: after }.position_in(work))
}

/// Moves the window to its place on that screen. It is not shown by this. The answer is
/// the place for the preview, if there is one.
pub(super) fn place(
    hwnd: HWND,
    screen: HMONITOR,
    sizes: Sizes,
    with_preview: bool,
    position: Option<[f64; 2]>,
) -> Result<Option<Rect>> {
    let work = rect(placement::work(screen).rcWork);
    let places = |dpi| {
        let alone = Placement::on_screen(work, dpi, sizes, position).bounds;
        if !with_preview {
            return (alone, None);
        }
        let pair = if position.is_some() {
            Pair::anchored(work, dpi, alone)
        } else {
            Pair::new(work, dpi, alone)
        };
        (pair.window, Some(pair.preview))
    };
    let expected_dpi = (placement::dpi(screen) * 96.0).round() as u32;
    let (window, preview) = places(expected_dpi);
    set_bounds(hwnd, window)?;
    // Windows decides which scale the window has, and only after the move.
    let dpi = dpi(hwnd);
    if dpi == expected_dpi {
        return Ok(preview);
    }
    let (window, preview) = places(dpi);
    set_bounds(hwnd, window)?;
    Ok(preview)
}

fn rect(rect: RECT) -> Rect {
    Rect::new(rect.left, rect.top, rect.right, rect.bottom)
}

fn set_bounds(hwnd: HWND, bounds: Rect) -> Result<()> {
    // SAFETY: this thread's own window. The call may run the window procedure, which
    // only takes notes.
    unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
    }
}

pub(super) fn dpi(hwnd: HWND) -> u32 {
    // SAFETY: a query about this thread's own window.
    unsafe { GetDpiForWindow(hwnd) }.max(96)
}

pub(super) fn client_size(hwnd: HWND) -> [u32; 2] {
    let mut client = RECT::default();
    // SAFETY: a query that writes the rectangle on the stack.
    let _ = unsafe { GetClientRect(hwnd, &mut client) };
    [client.right.max(1) as u32, client.bottom.max(1) as u32]
}

pub(super) fn show(hwnd: HWND) {
    // SAFETY: this thread's own window.
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNA) };
}

pub(super) fn hide(hwnd: HWND) {
    // SAFETY: this thread's own window.
    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
}

/// Another frame, once everything else is done.
pub(super) fn repaint(hwnd: HWND) {
    // SAFETY: this thread's own window. Its next WM_PAINT is noted as usual.
    let _ = unsafe { InvalidateRect(hwnd, None, false) };
}

/// A child window that has just been shown would be empty until its first WM_PAINT.
pub(super) fn paint_now(child: HWND) {
    // SAFETY: a child of this thread's own window. It only draws itself.
    unsafe {
        let _ = InvalidateRect(child, None, true);
        let _ = UpdateWindow(child);
    }
}

pub(super) fn is_foreground(hwnd: HWND) -> bool {
    foreground() == hwnd
}

pub(super) fn foreground() -> HWND {
    // SAFETY: a query. The window may belong to any program and is only compared or
    // brought to the front again.
    unsafe { GetForegroundWindow() }
}

pub(super) fn bring_to_front(hwnd: HWND) -> bool {
    // SAFETY: a window that is gone makes the call fail and nothing else.
    let _ = unsafe { SetForegroundWindow(hwnd) };
    is_foreground(hwnd)
}

/// Windows only lets the program that got the last input come to the front. If that was
/// another one, an input without any movement or button makes it this one.
pub(super) fn take_front(hwnd: HWND) {
    if bring_to_front(hwnd) {
        return;
    }
    let nothing = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT::default(),
        },
    };
    // SAFETY: the one input is read before the call returns.
    unsafe { SendInput(&[nothing], size_of::<INPUT>() as i32) };
    bring_to_front(hwnd);
}

/// The program that opens a result may come to the front, although this one is there.
pub(super) fn let_others_come_to_front() {
    // SAFETY: no pointers. It lasts until the user presses another key.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

/// The question that is asked in front of this window, by this thread or by a main window.
/// Both `TaskDialog` and its `MessageBox` fallback are dialogs that belong to `owner`.
pub(super) fn confirmation(owner: HWND) -> Option<HWND> {
    // SAFETY: only reads which windows belong to which. The class name fits on the stack.
    unsafe {
        let dialog = GetWindow(owner, GW_ENABLEDPOPUP).ok()?;
        if dialog == owner || GetWindow(dialog, GW_OWNER).ok() != Some(owner) {
            return None;
        }
        let mut class = [0u16; 16];
        let len = GetClassNameW(dialog, &mut class) as usize;
        class[..len]
            .iter()
            .copied()
            .eq("#32770".encode_utf16())
            .then_some(dialog)
    }
}

unsafe extern "system" fn window_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_REQUEST => {
            if wparam.0 == CLOSE_MENU {
                if MOVING.replace(false) {
                    // SAFETY: cancel our own modal move before processing the close request.
                    unsafe { SendMessageW(hwnd, WM_CANCELMODE, WPARAM(0), LPARAM(0)) };
                }
                popup::close();
                if let Some(dialog) = confirmation(hwnd) {
                    let _ = platform::post_with(dialog, WM_CLOSE, 0);
                }
            }
            note(hwnd, |events| events.request = true);
        }
        super::WM_SEARCH_WINDOW_RESULTS => note(hwnd, |events| events.results = true),
        WM_SHELL_ANSWER => note(hwnd, |events| events.shell_answer = true),
        WM_APP_GPU => note(hwnd, |events| events.graphics_ready = true),
        settings::WM_SETTINGS_CHANGED
        | appearance::WM_PALETTE_CHANGED
        | appearance_assets::WM_APPEARANCE_ASSET_READY => {
            note(hwnd, |events| events.settings = true)
        }
        folder_icons::WM_FOLDER_ICONS => note(hwnd, |events| events.repaint = true),
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
            note(hwnd, |events| events.system = true)
        }
        // The drop already sizes both windows for the new monitor.
        WM_DPICHANGED if MOVING.get() => {}
        WM_DPICHANGED | WM_DISPLAYCHANGE => note(hwnd, |events| events.screen = true),
        WM_COMMAND if is_text_change(wparam) => text_changed(hwnd),
        WM_MOUSELEAVE => note(hwnd, |events| events.pointer_left = true),
        WM_CLOSE => note(hwnd, |events| events.close = true),
        // Alt alone or Alt with a letter would look for a menu bar and beep.
        WM_SYSCOMMAND if wparam.0 & 0xfff0 == SC_KEYMENU as usize => {}
        WM_ACTIVATE => {
            if wparam.0 & 0xffff == WA_INACTIVE as usize {
                note(hwnd, |events| events.deactivated = true);
            }
            // SAFETY: the original arguments, for the usual handling of the focus.
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
        WM_SETFOCUS => focus_text_box(hwnd),
        WM_CTLCOLOREDIT => {
            return appearance::edit_brush_background(wparam, crate::theme::palette().content)
        }
        WM_ENTERIDLE => popup::idle(hwnd, wparam),
        // The next one is only sent after this one was accepted.
        frame_pump::WM_FRAME_PUMP => {
            let _ = frame_pump::due(hwnd);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            // SAFETY: the message loop draws the whole client area.
            let _ = unsafe { ValidateRect(hwnd, None) };
            note(hwnd, |events| events.repaint = true);
        }
        // SAFETY: the original arguments.
        _ => return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
    LRESULT(0)
}

fn is_text_change(wparam: WPARAM) -> bool {
    let (id, notification) = (wparam.0 & 0xffff, wparam.0 >> 16);
    id == TEXT_BOX as usize && notification == EN_CHANGE as usize
}

fn focus_text_box(hwnd: HWND) {
    // SAFETY: the text box is a child on the same thread. Without one nothing happens.
    unsafe {
        if let Ok(text_box) = GetDlgItem(hwnd, TEXT_BOX) {
            let _ = SetFocus(text_box);
        }
    }
}

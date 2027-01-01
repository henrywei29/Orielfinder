//! Notification-area icon, owned by a hidden top-level window on the hub thread.

use super::*;
use crate::controls::Page;
use std::{sync::atomic::AtomicBool, time::Instant};
use windows::Win32::UI::Shell::*;

pub(super) const WM_TRAY_INIT: u32 = WM_APP + 56;
const WM_TRAY_ICON: u32 = WM_APP + 57;
pub(super) const WM_TRAY_SHOW: u32 = WM_APP + 58;
pub(super) const WM_TRAY_STARTUP: u32 = WM_APP + 59;
#[cfg(not(feature = "release"))]
pub(super) const WM_AUTOSTART_TEST: u32 = WM_APP + 60;
const ICON_ID: u32 = 1;
const SHOW_ID: u16 = 1;
const EXIT_ID: u16 = 2;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
static AVAILABLE: AtomicBool = AtomicBool::new(false);
static ENABLED: AtomicBool = AtomicBool::new(false);
static STOPPED: AtomicBool = AtomicBool::new(false);
thread_local! {
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static LAST_BALLOON: Cell<Balloon> = const { Cell::new(Balloon::Update) };
}

/// What a balloon is about decides what a click on it opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Balloon {
    Update,
    UpdatePrompt(crate::pane::toast::UpdateNotice),
    Downloads,
    DownloadAttention,
    SearchShortcutTaken,
}

fn open_balloon(balloon: Balloon) {
    let opener = hub::main_window_from_tray();
    match balloon {
        Balloon::Downloads | Balloon::DownloadAttention => downloads::open(opener),
        Balloon::Update => hub::open_settings(opener, Some(Page::About)),
        Balloon::UpdatePrompt(notice) => updater::activate_notice(opener, notice, false),
        Balloon::SearchShortcutTaken => search_window::notice::open_setting(opener),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MenuAction {
    Show,
    Exit,
}

pub(super) fn menu_action(id: u16) -> Option<MenuAction> {
    match id {
        SHOW_ID => Some(MenuAction::Show),
        EXIT_ID => Some(MenuAction::Exit),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StartupMode {
    Tray,
    Minimized,
}

pub(super) fn startup_mode(setting: bool, available: bool) -> StartupMode {
    if setting && available {
        StartupMode::Tray
    } else {
        StartupMode::Minimized
    }
}

pub(super) fn available() -> bool {
    AVAILABLE.load(Ordering::Acquire) && !STOPPED.load(Ordering::Acquire)
}
pub(super) fn appearance_changed() {
    let raw = TRAY_HWND.load(Ordering::Acquire);
    if raw != 0 {
        let _ = platform::post(HWND(raw as _), appearance_assets::WM_APPEARANCE_ASSET_READY);
    }
}

pub(super) fn class_name() -> String {
    format!("{}.Tray", hub::hub_names().0)
}

/// The hub alone creates the window and adds or re-adds the icon.
pub(super) fn initialize() -> bool {
    if STOPPED.load(Ordering::Acquire) {
        return false;
    }
    ENABLED.store(true, Ordering::Release);
    if available() {
        return true;
    }
    let existing = TRAY_HWND.load(Ordering::Acquire);
    if existing != 0 {
        return add(HWND(existing as _));
    }
    let hwnd = match create_window() {
        Ok(hwnd) => hwnd,
        Err(error) => {
            hub::hub_event(
                "tray_add_failed",
                &[
                    ("step", "create_window"),
                    ("hr", &format!("{:#010x}", error.code().0 as u32)),
                ],
            );
            return false;
        }
    };
    TRAY_HWND.store(hwnd.0 as isize, Ordering::Release);
    add(hwnd)
}

fn create_window() -> Result<HWND> {
    let class = HSTRING::from(class_name());
    // SAFETY: process-owned class and module, window never shown. It is a real
    // top-level HWND so Explorer can broadcast TaskbarCreated to it.
    unsafe {
        let taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
        if taskbar == 0 {
            return Err(Error::from_win32());
        }
        TASKBAR_CREATED.set(taskbar);
        let module = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(tray_proc),
            hInstance: module.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(Error::from_win32());
        }
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            &class,
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            HWND::default(),
            HMENU::default(),
            module,
            None,
        )
    }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    }
}

struct TrayIcon {
    handle: HICON,
    owned: bool,
}

impl TrayIcon {
    fn load() -> Result<Self> {
        let id = appearance_assets::snapshot().product;
        let path =
            HSTRING::from(oriel_render::appearance_asset_path(id.relative_path()).as_os_str());
        // SAFETY: system metric queries retain no pointers; the owned small icon is
        // loaded after first_frame without LR_SHARED.
        if let Ok(handle) = unsafe {
            LoadImageW(
                HINSTANCE::default(),
                &path,
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON).max(16),
                GetSystemMetrics(SM_CYSMICON).max(16),
                LR_LOADFROMFILE,
            )
        } {
            return Ok(Self {
                handle: HICON(handle.0),
                owned: true,
            });
        }
        if let Ok(exe) = std::env::current_exe() {
            let mut handle = HICON::default();
            let path = HSTRING::from(exe.as_os_str());
            // SAFETY: copy the first small icon from our exe into an owned handle.
            let count = unsafe { ExtractIconExW(&path, 0, None, Some(&mut handle), 1) };
            if count == 1 && !handle.is_invalid() {
                return Ok(Self {
                    handle,
                    owned: true,
                });
            }
        }
        // SAFETY: standard system icon is shared and must not be destroyed.
        let handle = unsafe { LoadIconW(HINSTANCE::default(), IDI_APPLICATION)? };
        Ok(Self {
            handle,
            owned: false,
        })
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.owned {
            // SAFETY: the extracted handle is ours; Shell_NotifyIcon has returned.
            unsafe {
                let _ = DestroyIcon(self.handle);
            }
        }
    }
}

fn add(hwnd: HWND) -> bool {
    if STOPPED.load(Ordering::Acquire) {
        return false;
    }
    let mut data = icon_data(hwnd);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = WM_TRAY_ICON;
    for (to, from) in data
        .szTip
        .iter_mut()
        .take(127)
        .zip(CURRENT.display_name.encode_utf16())
    {
        *to = from;
    }
    let Ok(icon) = TrayIcon::load() else {
        hub::hub_event("tray_add_failed", &[("step", "load_icon")]);
        return false;
    };
    data.hIcon = icon.handle;
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    // SAFETY: live stack data and hub-owned HWND.
    unsafe {
        if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
            hub::hub_event("tray_add_failed", &[("step", "add")]);
            return false;
        }
        if !Shell_NotifyIconW(NIM_SETVERSION, &data).as_bool() {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            hub::hub_event("tray_add_failed", &[("step", "set_version")]);
            return false;
        }
        if STOPPED.load(Ordering::Acquire) {
            // Removal raced Explorer's icon creation; delete the late icon.
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            return false;
        }
    }
    AVAILABLE.store(true, Ordering::Release);
    hub::hub_event("tray_icon", &[("on", "true")]);
    true
}

/// Preference changes keep the hub window alive so the icon can be enabled again.
pub(super) fn disable_live() {
    if super::downloads::direct::active() {
        initialize();
        return;
    }
    ENABLED.store(false, Ordering::Release);
    let raw = TRAY_HWND.load(Ordering::Acquire);
    if raw != 0 && AVAILABLE.swap(false, Ordering::AcqRel) {
        // SAFETY: the hub thread owns this live tray HWND; Shell copies stack data.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(HWND(raw as _)));
        }
        hub::hub_event("tray_icon", &[("on", "false")]);
    }
}

/// Normal exit and crash handling can remove the icon without waiting on the hub.
pub(super) fn remove() -> Option<Duration> {
    STOPPED.store(true, Ordering::Release);
    ENABLED.store(false, Ordering::Release);
    AVAILABLE.store(false, Ordering::Release);
    let raw = TRAY_HWND.swap(0, Ordering::AcqRel);
    if raw == 0 {
        return None;
    }
    let data = icon_data(HWND(raw as *mut _));
    let start = Instant::now();
    // SAFETY: the hub window lives until process exit; the buffer is synchronous.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
    hub::hub_event("tray_icon", &[("on", "false")]);
    Some(start.elapsed())
}

pub(super) fn is_show_event(event: u32) -> bool {
    matches!(event, NIN_SELECT | NIN_KEYSELECT)
}

/// Show a tray balloon notification using the existing tray icon.
/// Must be called on the hub thread; returns `false` if the tray icon is unavailable.
pub(super) fn show_balloon(balloon: Balloon, title: &str, body: &str) -> bool {
    if !available() {
        return false;
    }
    let raw = TRAY_HWND.load(Ordering::Acquire);
    if raw == 0 {
        return false;
    }
    let mut data = icon_data(HWND(raw as _));
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = NIIF_INFO;
    for (to, from) in data
        .szInfoTitle
        .iter_mut()
        .take(63)
        .zip(title.encode_utf16())
    {
        *to = from;
    }
    for (to, from) in data.szInfo.iter_mut().take(255).zip(body.encode_utf16()) {
        *to = from;
    }
    LAST_BALLOON.set(balloon);
    // SAFETY: hub-owned live tray HWND and NUL-terminated UTF-16 stack buffers.
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != 0 && msg == TASKBAR_CREATED.get() {
        if TRAY_HWND.load(Ordering::Acquire) == hwnd.0 as isize && ENABLED.load(Ordering::Acquire) {
            AVAILABLE.store(false, Ordering::Release);
            // SAFETY: same HWND and icon id. Also makes a synthetic restart
            // exercise a full re-add while Explorer is still running.
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd));
            }
            if add(hwnd) {
                hub::hub_event("tray_readded", &[]);
            } else if !STOPPED.load(Ordering::Acquire) {
                // A restart without a replacement icon must not strand windows.
                hub::show_hidden(false);
            }
        }
        return LRESULT(0);
    }
    match msg {
        appearance_assets::WM_APPEARANCE_ASSET_READY => {
            if available() {
                if let Ok(icon) = TrayIcon::load() {
                    let mut data = icon_data(hwnd);
                    data.uFlags = NIF_ICON;
                    data.hIcon = icon.handle;
                    // SAFETY: stack NOTIFYICONDATA and owned handle live until Shell copies the icon.
                    unsafe {
                        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
                    }
                }
            }
            return LRESULT(0);
        }
        WM_DEVICECHANGE => {
            hub::post(hub::WM_DRIVES_CHANGED);
            return LRESULT(0);
        }
        WM_TRAY_ICON if ((lp.0 as usize >> 16) as u16) == ICON_ID as u16 => {
            match u32::from(lp.0 as u16) {
                event if is_show_event(event) => {
                    hub::show_hidden(true);
                }
                NIN_BALLOONUSERCLICK => {
                    open_balloon(LAST_BALLOON.get());
                }
                WM_CONTEXTMENU => popup(hwnd, point(wp.0 as isize)),
                _ => {}
            }
        }
        WM_CONTEXTMENU => popup(hwnd, point(lp.0)),
        WM_COMMAND => match menu_action(wp.0 as u16) {
            Some(MenuAction::Show) => {
                hub::show_hidden(true);
            }
            Some(MenuAction::Exit) => hub::exit_from_tray(),
            None => {}
        },
        // SAFETY: pass through messages for the hub's own tray HWND unchanged.
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

fn point(packed: isize) -> POINT {
    POINT {
        x: i32::from(packed as i16),
        y: i32::from((packed >> 16) as i16),
    }
}

fn popup(hwnd: HWND, mut point: POINT) {
    let [show, exit] = platform::strings().tray_menu().map(HSTRING::from);
    // SAFETY: same-thread HWND and popup menu; all strings live through AppendMenu.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let filled = AppendMenuW(menu, MF_STRING, usize::from(SHOW_ID), &show)
            .and_then(|()| AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()))
            .and_then(|()| AppendMenuW(menu, MF_STRING, usize::from(EXIT_ID), &exit))
            .and_then(|()| SetMenuDefaultItem(menu, u32::from(SHOW_ID), 0));
        if filled.is_ok() {
            if (point.x, point.y) == (-1, -1) {
                let _ = GetCursorPos(&mut point);
            }
            let _ = SetForegroundWindow(hwnd);
            let _ = TrackPopupMenuEx(menu, TPM_RIGHTBUTTON.0, point.x, point.y, hwnd, None);
            let _ = platform::post(hwnd, WM_NULL);
        }
        let _ = DestroyMenu(menu);
    }
}

/// Apply either startup mode once, after the hub's icon decision.
pub(super) fn finish_startup(hwnd: HWND, to_tray: bool) {
    let Some((no, diag)) =
        with_app(|a| std::mem::take(&mut a.startup_pending).then(|| (a.no, a.diag.clone())))
            .flatten()
    else {
        return;
    };
    let mode = if to_tray && available() {
        "tray"
    } else {
        hub::set_hidden(no, false);
        // SAFETY: own HWND; preserves the creation-time normal rectangle,
        // and neither activates this window nor raises it to the foreground.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
        }
        "minimized"
    };
    record(&diag, "startup_launch", &[("mode", mode)]);
}

#[cfg(not(feature = "release"))]
pub(super) fn test_step(step: &str, diag: &SharedDiagnostics) {
    let raw = TRAY_HWND.load(Ordering::Acquire);
    let hwnd = HWND(raw as *mut _);
    match step {
        "state" => {
            let (hidden, visible) = hub::tray_counts();
            record(
                diag,
                "tray_state",
                &[
                    ("icon", &available().to_string()),
                    ("hwnd", &raw.to_string()),
                    ("hidden_windows", &hidden.to_string()),
                    ("visible_windows", &visible.to_string()),
                ],
            );
        }
        "close-last" => hub::close_active_main(),
        "click" if raw != 0 => {
            let _ = platform::post_params(
                hwnd,
                WM_TRAY_ICON,
                0,
                (NIN_SELECT | (ICON_ID << 16)) as isize,
            );
        }
        "balloon-click" if raw != 0 => {
            let _ = platform::post_params(
                hwnd,
                WM_TRAY_ICON,
                0,
                (NIN_BALLOONUSERCLICK | (ICON_ID << 16)) as isize,
            );
        }
        "show" if raw != 0 => {
            let _ = platform::post_with(hwnd, WM_COMMAND, usize::from(SHOW_ID));
        }
        "exit" if raw != 0 => {
            let _ = platform::post_with(hwnd, WM_COMMAND, usize::from(EXIT_ID));
        }
        "taskbar-created" if raw != 0 => {
            // SAFETY: process-local re-registration returns the same message id.
            let msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
            if msg != 0 {
                let _ = platform::post(hwnd, msg);
            }
        }
        _ => {}
    }
}

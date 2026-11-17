//! Safe native operations used by pane wiring; no browsing state or policy.
use super::*;
use crate::pane::double_click::ClickConfig;
use windows::Win32::{
    Globalization::*,
    System::{ProcessStatus::*, Threading::GetCurrentProcess, Time::*},
};
pub(crate) fn strings() -> &'static crate::strings::Strings {
    // SAFETY: reads current user's UI language, no filesystem or Shell work.
    crate::strings::for_language(unsafe { GetUserDefaultUILanguage() })
}
pub(crate) fn separator() -> String {
    let mut out = [0u16; 16];
    // SAFETY: bounded output, null locale selects the user default.
    let count = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_STHOUSAND, Some(&mut out)) };
    if count > 0 {
        String::from_utf16_lossy(&out[..count as usize - 1])
    } else {
        ",".into()
    }
}
pub(crate) fn decimal() -> String {
    let mut out = [0u16; 16];
    // SAFETY: bounded output, null locale selects the user default.
    let count = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SDECIMAL, Some(&mut out)) };
    if count > 0 {
        String::from_utf16_lossy(&out[..count as usize - 1])
    } else {
        ".".into()
    }
}
pub(crate) fn date(ticks: u64) -> String {
    if ticks == 0 {
        return String::new();
    }
    let filetime = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    let mut date = [0u16; 128];
    let mut time = [0u16; 128];
    // SAFETY: all initialized outputs are local; convert UTC using the system
    // time-zone rules, then let the user's locale choose short date/time order.
    unsafe {
        if FileTimeToSystemTime(&filetime, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
        {
            return String::new();
        }
        let d = GetDateFormatEx(
            PCWSTR::null(),
            DATE_SHORTDATE,
            Some(&local),
            PCWSTR::null(),
            Some(&mut date),
            PCWSTR::null(),
        );
        let t = GetTimeFormatEx(
            PCWSTR::null(),
            TIME_NOSECONDS,
            Some(&local),
            PCWSTR::null(),
            Some(&mut time),
        );
        crate::pane::format::date_parts(
            &String::from_utf16_lossy(&date[..(d.max(1) as usize - 1)]),
            &String::from_utf16_lossy(&time[..(t.max(1) as usize - 1)]),
        )
    }
}
pub(crate) fn working_set() -> Result<usize> {
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut memory = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    // SAFETY: pseudo-handle borrowed, correctly sized initialized output.
    unsafe {
        GetProcessMemoryInfo(GetCurrentProcess(), &mut memory, size)?;
    }
    Ok(memory.WorkingSetSize)
}

pub(crate) fn equal_prefix(a: &[u16], b: &[u16]) -> bool {
    // SAFETY: counted live UTF-16 slices, default user locale, no retained data.
    unsafe {
        CompareStringEx(PCWSTR::null(), NORM_IGNORECASE, a, b, None, None, LPARAM(0)) == CSTR_EQUAL
    }
}

pub(crate) fn post(hwnd: HWND, msg: u32) -> Result<()> {
    // SAFETY: payload-free asynchronous wake, never retains or dereferences a pointer.
    unsafe { PostMessageW(hwnd, msg, WPARAM(0), LPARAM(0)) }
}
pub(crate) fn post_with(hwnd: HWND, msg: u32, wparam: usize) -> Result<()> {
    // SAFETY: asynchronous post of a plain integer; no pointer crosses.
    unsafe { PostMessageW(hwnd, msg, WPARAM(wparam), LPARAM(0)) }
}
/// Client px → screen px of a window (menu anchors).
pub(crate) fn client_to_screen(hwnd: HWND, at: [i32; 2]) -> [i32; 2] {
    let mut p = POINT { x: at[0], y: at[1] };
    // SAFETY: coordinate conversion for our own window; stack point.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut p);
    }
    [p.x, p.y]
}
/// Posts a message with both parameters (Dev hook: a right-button-up at a point).
#[cfg(not(feature = "release"))]
pub(crate) fn post_params(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> Result<()> {
    // SAFETY: asynchronous post of plain integers to our own window.
    unsafe { PostMessageW(hwnd, msg, WPARAM(wparam), LPARAM(lparam)) }
}
pub(crate) fn set_timer(hwnd: HWND, id: usize, ms: u32) -> usize {
    if !pane_timer_allowed(id) {
        return 0;
    }
    // SAFETY: pane timers are UI-thread window timers with no callback pointer.
    unsafe { SetTimer(hwnd, id, ms, None) }
}
pub(crate) fn kill_timer(hwnd: HWND, id: usize) {
    if !pane_timer_allowed(id) {
        return;
    }
    // SAFETY: stops only the specified window timer; no synchronous dispatch.
    unsafe {
        let _ = KillTimer(hwnd, id);
    }
}

thread_local! { static PANE_VISIBLE: std::cell::Cell<bool> = const { std::cell::Cell::new(true) }; }
pub(crate) fn pane_timers<R>(visible: bool, f: impl FnOnce() -> R) -> R {
    PANE_VISIBLE.with(|v| {
        let old = v.replace(visible);
        let result = f();
        v.set(old);
        result
    })
}
fn pane_timer_allowed(id: usize) -> bool {
    // Window services/bench/prewarm timers remain independent of pane results.
    use crate::pane::{
        browse, drag, filter_bar, home_view, marquee, miller, recycle_view, rename, TIMER_LOADING,
        TIMER_TOOLTIP,
    };
    !matches!(
        id,
        browse::TIMER_SCROLL
            | TIMER_LOADING
            | TIMER_TOOLTIP
            | marquee::TIMER_MARQUEE
            | miller::TIMER_MILLER_OPEN
            | filter_bar::TIMER_FILTER
            | filter_bar::TIMER_FILTER_NOTICE
            | rename::TIMER_RENAME_QUIET
            | home_view::TIMER_HOME_HOVER
            | recycle_view::TIMER_BIN_SCROLL
            | drag::TIMER_SPRING
            | drag::TIMER_DRAG_SCROLL
    ) || PANE_VISIBLE.with(|v| v.get())
}
pub(crate) fn wheel_lines() -> u32 {
    let mut lines = 3u32;
    // SAFETY: documented u32 output for this read-only user preference query.
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some((&mut lines as *mut u32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    lines
}
pub(crate) fn click_config(dpi: u32) -> (u32, ClickConfig) {
    // SAFETY: native preferences and message time only; no input/cursor changes.
    unsafe {
        (
            GetMessageTime() as u32,
            ClickConfig {
                time_ms: GetDoubleClickTime(),
                width: GetSystemMetricsForDpi(SM_CXDOUBLECLK, dpi),
                height: GetSystemMetricsForDpi(SM_CYDOUBLECLK, dpi),
            },
        )
    }
}
/// Reads the current high-contrast Highlight color in RGB order.
pub(crate) fn high_contrast_highlight() -> Option<u32> {
    #[repr(C)]
    struct HighContrast {
        cb_size: u32,
        flags: u32,
        scheme: *mut u16,
    }
    let mut value = HighContrast {
        cb_size: std::mem::size_of::<HighContrast>() as u32,
        flags: 0,
        scheme: std::ptr::null_mut(),
    };
    // SAFETY: HIGHCONTRASTW-layout stack struct with cbSize set; the call only
    // fills it (the scheme pointer is system-owned and never dereferenced here).
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            value.cb_size,
            Some(&mut value as *mut HighContrast as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    (ok.is_ok() && value.flags & 1 != 0).then(|| {
        // SAFETY: reads a predefined system color. COLORREF stores bytes as BGR.
        let color = unsafe { GetSysColor(COLOR_HIGHLIGHT) };
        (color << 8).swap_bytes()
    })
}
pub(crate) fn search_modifiers() -> bool {
    // SAFETY: inspect only the current thread's modifier state.
    unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 || GetKeyState(VK_MENU.0 as i32) < 0 }
}
/// Drag threshold (`SM_CXDRAG`, `SM_CYDRAG`) for the window's DPI, physical px.
pub(crate) fn drag_threshold(dpi: u32) -> (i32, i32) {
    // SAFETY: plain metric queries, no state.
    let (cx, cy) = unsafe {
        (
            GetSystemMetricsForDpi(SM_CXDRAG, dpi),
            GetSystemMetricsForDpi(SM_CYDRAG, dpi),
        )
    };
    (cx.max(1), cy.max(1))
}
/// Neither mouse button is down (a drag that ended over a refused target was released,
/// not cancelled / left). Reads the button state only.
pub(crate) fn buttons_released() -> bool {
    // SAFETY: reads the asynchronous key state of the two mouse buttons only.
    unsafe {
        GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0 && GetAsyncKeyState(VK_RBUTTON.0 as i32) >= 0
    }
}

pub(crate) fn control_pressed() -> bool {
    // SAFETY: read-only query of this thread's key state.
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0 }
}
pub(crate) fn invalidate_pane(hwnd: HWND) {
    super::invalidate(hwnd);
}
pub(crate) fn close_pane(hwnd: HWND) {
    super::post_close(hwnd);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_pane_results_cannot_arm_or_kill_visible_pane_timers() {
        assert!(pane_timer_allowed(crate::pane::TIMER_LOADING));
        pane_timers(false, || {
            for id in [
                crate::pane::TIMER_LOADING,
                crate::pane::TIMER_TOOLTIP,
                crate::pane::miller::TIMER_MILLER_OPEN,
                crate::pane::rename::TIMER_RENAME_QUIET,
                crate::pane::drag::TIMER_DRAG_SCROLL,
            ] {
                assert!(!pane_timer_allowed(id));
            }
            for id in [
                crate::pane::menus::TIMER_PREWARM,
                crate::pane::ops::TIMER_FEEDBACK,
            ] {
                assert!(pane_timer_allowed(id));
            }
            pane_timers(true, || {
                assert!(pane_timer_allowed(crate::pane::TIMER_LOADING))
            });
            assert!(!pane_timer_allowed(crate::pane::TIMER_LOADING));
        });
        assert!(pane_timer_allowed(crate::pane::TIMER_LOADING));
    }
    #[test]
    fn native_prefix_comparison_supports_case_and_cjk() {
        let wide = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        let matched = equal_prefix(&wide("AbC"), &wide("aBc"));
        // SAFETY: immediate diagnostic for this test thread's native comparison.
        let code = unsafe { GetLastError() };
        assert!(matched, "CompareStringEx error {code:?}");
        assert!(equal_prefix(&wide("中文"), &wide("中文")));
        assert!(!equal_prefix(&wide("中"), &wide("文")));
    }
}

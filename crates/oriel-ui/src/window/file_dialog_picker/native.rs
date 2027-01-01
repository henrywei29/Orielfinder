use super::*;
use windows::Win32::{System::Threading::GetCurrentThreadId, UI::Shell::DefSubclassProc};

const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_CLIPCHILDREN.0);

// WM_SETCURSOR runs before queued mouse input. Publish only value copies to
// the reentrant window procedure, never a pointer into the outer loop.
thread_local! {
    pub(super) static SPLITTER_PX: Cell<BoxDip> = const { Cell::new([0.; 4]) };
    static RESIZING: Cell<bool> = const { Cell::new(false) };
    static IN_MENU: Cell<bool> = const { Cell::new(false) };
}

fn resize_cursor() -> bool {
    // SAFETY: shared system cursor remains valid for the lifetime of the process.
    unsafe {
        let Ok(cursor) = LoadCursorW(None, IDC_SIZEWE) else {
            return false;
        };
        SetCursor(cursor);
    }
    true
}

pub(super) fn start_resize() {
    RESIZING.set(true);
    resize_cursor();
}

fn over_splitter(hwnd: HWND) -> bool {
    let mut pt = POINT::default();
    // SAFETY: live picker HWND and a stack-owned output point in physical pixels.
    unsafe {
        GetCursorPos(&mut pt).is_ok()
            && ScreenToClient(hwnd, &mut pt).as_bool()
            && scroll::contains(SPLITTER_PX.get(), pt.x as f32, pt.y as f32)
    }
}

fn dimensions(size: (f32, f32), dpi: u32) -> (i32, i32) {
    let scale = dpi as f32 / 96.;
    let mut r = RECT {
        right: (size.0 * scale).round() as i32,
        bottom: (size.1 * scale).round() as i32,
        ..Default::default()
    };
    // SAFETY: stack client rectangle and the exact non-client styles used at creation.
    let _ = unsafe { AdjustWindowRectExForDpi(&mut r, STYLE, false, WINDOW_EX_STYLE(0), dpi) };
    // The shared frame retains the nonclient sides and bottom only.
    r.top = 0;
    (r.right - r.left, r.bottom - r.top)
}

pub(super) fn create(owner: isize, title: &str) -> Result<HWND> {
    let class = HSTRING::from(format!("{}.FilePicker", CURRENT.window_class));
    // SAFETY: this private class has a process-lifetime callback. No pointer to
    // picker state is published. All borrowed strings live through creation.
    unsafe {
        let module = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            hInstance: module.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            lpfnWndProc: Some(proc),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Error::from_win32());
        }
        let mut owner = HWND(owner as *mut _);
        if !IsWindow(owner).as_bool() {
            owner = HWND::default()
        }
        let target = if owner.is_invalid() {
            GetForegroundWindow()
        } else {
            owner
        };
        let monitor = MonitorFromWindow(target, MONITOR_DEFAULTTONEAREST);
        let work = placement::work(monitor).rcWork;
        let mut center = work;
        if !owner.is_invalid() && !IsIconic(owner).as_bool() {
            let _ = GetWindowRect(owner, &mut center);
        }
        let (w, h) = dimensions(
            layout::DEFAULT,
            (placement::dpi(monitor) * 96.).round() as u32,
        );
        let x = (center.left + (center.right - center.left - w) / 2)
            .clamp(work.left, (work.right - w).max(work.left));
        let y = (center.top + (center.bottom - center.top - h) / 2)
            .clamp(work.top, (work.bottom - h).max(work.top));
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            &class,
            &HSTRING::from(title),
            STYLE,
            x,
            y,
            w,
            h,
            owner,
            None,
            module,
            None,
        )?;
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let corners = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            std::ptr::from_ref(&corners).cast(),
            std::mem::size_of_val(&corners) as u32,
        );
        Ok(hwnd)
    }
}

fn should_wait_for_owner(
    native_dialog: bool,
    exists: bool,
    enabled: bool,
    caller_owns: bool,
    gone: bool,
    expired: bool,
) -> bool {
    // A browser's helper disconnects after reading the result. The browser
    // itself still needs time to enable its window. A native dialog keeps it disabled.
    !native_dialog && exists && !enabled && !(caller_owns && gone) && !expired
}

fn should_return_foreground(in_front: bool, has_owner: bool, caller_owns: bool) -> bool {
    in_front && (has_owner || caller_owns)
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: a stale window leaves the initialized output at zero.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

pub(super) fn grant_foreground(picker: HWND, caller_pid: Option<u32>) {
    let Some(pid) = caller_pid else { return };
    // SAFETY: only the pipe server may open the replacement dialog in front.
    unsafe {
        if GetForegroundWindow() == picker {
            let _ = AllowSetForegroundWindow(pid);
        }
    }
}

pub(super) struct ForegroundTarget {
    hwnd: HWND,
    pid: u32,
    has_owner: bool,
    caller_owns: bool,
}

impl ForegroundTarget {
    pub(super) fn capture(owner: isize, caller_pid: Option<u32>) -> Self {
        let hwnd = if owner == 0 {
            // SAFETY: snapshot before creating the picker, while the caller is still in front.
            unsafe { GetForegroundWindow() }
        } else {
            HWND(owner as _)
        };
        let pid = window_pid(hwnd);
        Self {
            hwnd,
            pid,
            has_owner: owner != 0,
            caller_owns: Some(pid) == caller_pid,
        }
    }

    pub(super) fn return_foreground(self, picker: HWND, native_dialog: bool) {
        if self.pid == 0 || (!self.has_owner && !self.caller_owns) {
            return;
        }
        // SAFETY: picker is still alive on this STA. Recheck the target after
        // pumping messages and never enable a window owned by another process.
        unsafe {
            wait_with_messages(picker, 500, |gone, expired| {
                should_wait_for_owner(
                    native_dialog,
                    window_pid(self.hwnd) == self.pid,
                    IsWindowEnabled(self.hwnd).as_bool(),
                    self.caller_owns,
                    gone,
                    expired,
                )
            });
            if window_pid(self.hwnd) == self.pid
                && should_return_foreground(
                    GetForegroundWindow() == picker,
                    self.has_owner,
                    self.caller_owns,
                )
            {
                let _ = SetForegroundWindow(self.hwnd);
                // Activation on another input queue can outlive SetForegroundWindow.
                wait_with_messages(picker, 200, |_, expired| {
                    !expired && GetForegroundWindow() == picker
                });
            }
        }
    }
}

fn wait_with_messages(picker: HWND, millis: u64, waiting: impl Fn(bool, bool) -> bool) {
    let end = Instant::now() + std::time::Duration::from_millis(millis);
    let mut msg = MSG::default();
    // SAFETY: PeekMessage dispatches sent messages on this STA. Leave queued
    // input alone during teardown. Enabling a remote owner need not wake us.
    unsafe {
        loop {
            let gone = PeekMessageW(&mut msg, picker, CALLER_GONE, CALLER_GONE, PM_NOREMOVE);
            let remaining = end.saturating_duration_since(Instant::now()).as_millis() as u32;
            if !waiting(gone.as_bool() && msg.message == CALLER_GONE, remaining == 0) {
                break;
            }
            let _ = MsgWaitForMultipleObjectsEx(
                None,
                remaining.min(10),
                QS_SENDMESSAGE | QS_POSTMESSAGE,
                Default::default(),
            );
        }
    }
}

pub(super) fn destroy(hwnd: HWND) {
    // SAFETY: destroy the owned window and all child EDITs on their creating thread.
    unsafe {
        if IsWindow(hwnd).as_bool() {
            let _ = DestroyWindow(hwnd);
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Observe title-bar movement before the shared frame consumes it.
    match msg {
        WM_MOUSELEAVE | WM_NCMOUSEMOVE | WM_ENTERMENULOOP => {
            CLEAR_HOVER.set(true);
            if msg == WM_ENTERMENULOOP {
                IN_MENU.set(true);
            }
        }
        WM_EXITMENULOOP => IN_MENU.set(false),
        WM_CAPTURECHANGED => {
            RESIZING.set(false);
            CAPTURE_LOST.set(true);
            let _ = platform::post(hwnd, WM_NULL);
        }
        WM_SETCURSOR
            if wp.0 == hwnd.0 as usize
                && !IN_MENU.get()
                && (RESIZING.get() || (lp.0 as u16 == HTCLIENT as u16 && over_splitter(hwnd)))
                && resize_cursor() =>
        {
            return LRESULT(1)
        }
        _ => {}
    }
    if let Some(result) = frame::message(hwnd, msg, wp, lp) {
        // The shared handler has already applied the maximized work-area inset.
        return if msg == WM_NCCALCSIZE {
            LRESULT(0)
        } else {
            result
        };
    }
    match msg {
        settings::WM_SETTINGS_CHANGED
        | appearance::WM_PALETTE_CHANGED
        | appearance_assets::WM_APPEARANCE_ASSET_READY => SYNC.set(true),
        favorites::WM_FAVORITES | tags::WM_TAGS_CHANGED => SIDEBAR.set(true),
        folder_icons::WM_FOLDER_ICONS => invalidate(hwnd),
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
            SYSTEM.set(true);
            let _ = platform::post(hwnd, WM_NULL);
        }
        WM_COMMAND if matches!((wp.0 >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) => {
            if wp.0 & 0xffff == 103 && wp.0 >> 16 == EN_KILLFOCUS as usize {
                RENAME_BLUR.set(true);
                let _ = platform::post(hwnd, WM_NULL);
            }
            invalidate(hwnd);
        }
        WM_ACTIVATE if wp.0 & 0xffff != 0 => {
            REFRESH.set(true);
            // SAFETY: wake our outer loop and preserve default activation/focus handling.
            unsafe {
                let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
        }
        // A native menu, overwrite prompt or sizing loop may dispatch the
        // wake itself. Keep the result and release the pump's in-flight flag.
        WAKE | WM_APP_GPU => NESTED_WAKE.set(true),
        frame_pump::WM_FRAME_PUMP => {
            let _ = frame_pump::due(hwnd);
        }
        WM_COMMAND if wp.0 & 0xffff == 101 && (wp.0 >> 16) == EN_CHANGE as usize => {
            EDITED.set(true);
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            return appearance::edit_brush_background(wp, crate::theme::palette().content)
        }
        WM_GETMINMAXINFO if lp.0 != 0 => {
            // SAFETY: Windows supplies writable MINMAXINFO during this synchronous message.
            unsafe {
                let (x, y) = dimensions(layout::MINIMUM, GetDpiForWindow(hwnd).max(96));
                (*(lp.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x, y };
            }
        }
        WM_DPICHANGED if lp.0 != 0 => {
            // SAFETY: copy the suggested RECT before SetWindowPos can reenter this procedure.
            unsafe {
                let r = *(lp.0 as *const RECT);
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
            RESIZE.set(true);
        }
        WM_SIZE => RESIZE.set(true),
        WM_PAINT => {
            REPAINT.set(true);
            // SAFETY: our outer loop paints the entire client after queued input.
            let _ = unsafe { ValidateRect(hwnd, None) };
        }
        CALLER_GONE => {
            close(hwnd);
            end_menu_and_prompt(hwnd);
        }
        WM_CLOSE | WM_DESTROY => close(hwnd),
        _ => {
            // SAFETY: original arguments forwarded unchanged.
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        }
    }
    LRESULT(0)
}

fn close(hwnd: HWND) {
    CLOSE.set(true);
    // Wakes GetMessage even for a sent WM_CLOSE.
    let _ = platform::post(hwnd, WM_NULL);
}

/// Both have message loops of their own, and the dialog can only close after them.
fn end_menu_and_prompt(hwnd: HWND) {
    // SAFETY: the menu and the prompt belong to this thread.
    unsafe {
        let _ = EndMenu();
        if let Some(prompt) = prompt_of(hwnd) {
            let _ = EndDialog(prompt, IDNO.0 as isize);
        }
    }
}

/// The message box that is open above this dialog.
pub(super) fn prompt_of(picker: HWND) -> Option<HWND> {
    let mut search = PromptSearch {
        picker,
        found: None,
    };
    // SAFETY: the callback only uses `search`, and only until this call returns.
    unsafe {
        let search = LPARAM(&raw mut search as isize);
        let _ = EnumThreadWindows(GetCurrentThreadId(), Some(look_at_window), search);
    }
    search.found
}

struct PromptSearch {
    picker: HWND,
    found: Option<HWND>,
}

/// Returns false to end the search.
unsafe extern "system" fn look_at_window(window: HWND, search: LPARAM) -> BOOL {
    // SAFETY: `prompt_of` passes its own search. The class name goes into a stack buffer.
    unsafe {
        let search = &mut *(search.0 as *mut PromptSearch);
        let mut class = [0; 16];
        let length = GetClassNameW(window, &mut class) as usize;
        let is_message_box = class[..length] == *w!("#32770").as_wide();
        let is_above = GetWindow(window, GW_OWNER).is_ok_and(|owner| owner == search.picker);
        if is_message_box && is_above {
            search.found = Some(window);
        }
        BOOL::from(search.found.is_none())
    }
}

unsafe extern "system" fn child(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: key bindings are handled in pre-dispatch, all native editing stays in the control.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

pub(super) fn editor(
    parent: HWND,
    dpi: u32,
    id: usize,
    text: &str,
    label: &str,
) -> Result<edit::EditHost> {
    let wide: Vec<_> = text.encode_utf16().chain(Some(0)).collect();
    let mut host = edit::EditHost::create_borderless(
        parent,
        Rect::new(0, 0, 0, 0),
        dpi,
        &wide,
        id,
        child,
        14.,
    )?;
    let _ = host.set_accessible_name(label);
    Ok(host)
}
pub(super) fn position(host: &mut edit::EditHost, r: BoxDip, dpi: u32) -> Result<()> {
    let [l, t, right, b] = r.map(|x| (x * dpi as f32 / 96.).round() as i32);
    host.update_line(
        Rect::new(l, t, right, b),
        dpi,
        appearance_assets::chrome_font(14.),
        8.,
    )
}

pub(super) fn menu(
    hwnd: HWND,
    r: BoxDip,
    dpi: u32,
    items: impl Iterator<Item = String>,
    checked: Option<usize>,
    align: TRACK_POPUP_MENU_FLAGS,
) -> Option<usize> {
    let mut pt = POINT {
        x: (r[0] * dpi as f32 / 96.) as i32,
        y: (if align == TPM_BOTTOMALIGN { r[1] } else { r[3] } * dpi as f32 / 96.) as i32,
    };
    // SAFETY: own popup, menu copies each string. Return scalar IDs and destroy on dismissal.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (i, text) in items.enumerate() {
            let flags = if checked == Some(i) {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            let _ = AppendMenuW(menu, flags, i + 1, &HSTRING::from(text.replace('&', "&&")));
        }
        let _ = ClientToScreen(hwnd, &mut pt);
        let id = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD.0 | TPM_NONOTIFY.0 | align.0,
            pt.x,
            pt.y,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        (id.0 as usize).checked_sub(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_for_owner_only_while_it_can_still_be_enabled() {
        for caller_owns in [false, true] {
            for gone in [false, true] {
                let wait = |native, exists, enabled, expired| {
                    should_wait_for_owner(native, exists, enabled, caller_owns, gone, expired)
                };
                assert_eq!(
                    wait(false, true, false, false),
                    !caller_owns || !gone,
                    "disabled owner, caller_owns={caller_owns}, gone={gone}"
                );
                assert!(!wait(false, true, true, false), "enabled");
                assert!(!wait(false, false, false, false), "destroyed");
                assert!(!wait(false, true, false, true), "timeout");
                assert!(!wait(true, true, false, false), "native dialog");
            }
        }
    }

    #[test]
    fn return_foreground_respects_user_switch_and_previous_window_process() {
        for caller_owns in [false, true] {
            assert!(should_return_foreground(true, true, caller_owns));
            assert!(!should_return_foreground(false, true, caller_owns));
            assert_eq!(
                should_return_foreground(true, false, caller_owns),
                caller_owns
            );
            assert!(!should_return_foreground(false, false, caller_owns));
        }
    }

    fn message_box_above(owner: HWND) -> HWND {
        // SAFETY: a window of the class that Windows has for message boxes. It is never shown.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("#32770"),
                None,
                WS_POPUP,
                0,
                0,
                10,
                10,
                owner,
                None,
                None,
                None,
            )
        }
        .unwrap()
    }

    #[test]
    fn a_dialog_closes_when_its_caller_is_gone() {
        let dialog = create(0, "Picker test").unwrap();
        CLOSE.set(false);
        // SAFETY: an integer-only message to the window of this thread.
        unsafe { SendMessageW(dialog, CALLER_GONE, WPARAM(0), LPARAM(0)) };
        assert!(CLOSE.get());
        destroy(dialog);
    }

    #[test]
    fn a_dialog_only_finds_its_own_prompt() {
        let (dialog, other) = (create(0, "One").unwrap(), create(0, "Two").unwrap());
        let prompt_of_other = message_box_above(other);
        assert_eq!(prompt_of(dialog), None);
        let prompt = message_box_above(dialog);
        assert_eq!(prompt_of(dialog), Some(prompt));
        assert_eq!(prompt_of(other), Some(prompt_of_other));
        destroy(dialog);
        destroy(other);
    }

    #[test]
    fn a_closing_dialog_asks_nothing_and_does_not_count_the_answer() {
        CLOSE.set(false);
        assert!(input::ask_unless_closing(|| true));
        assert!(!input::ask_unless_closing(|| false));
        let closes_meanwhile = || {
            CLOSE.set(true);
            true
        };
        assert!(!input::ask_unless_closing(closes_meanwhile));
        assert!(!input::ask_unless_closing(|| panic!(
            "no prompt may open now"
        )));
    }
}

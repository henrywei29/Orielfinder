use super::*;
use windows::Win32::UI::Shell::DefSubclassProc;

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
        WM_COMMAND if matches!((wp.0 >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) => invalidate(hwnd),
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
        WM_CLOSE | WM_DESTROY => {
            CLOSE.set(true);
            // SAFETY: wake GetMessage even for a sent WM_CLOSE. No borrowed payload.
            let _ = unsafe { PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0)) };
        }
        _ => {
            // SAFETY: original arguments forwarded unchanged.
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        }
    }
    LRESULT(0)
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

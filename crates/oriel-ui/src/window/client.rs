use super::*;
pub(super) fn wheel(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    with_app(|a| a.with_pane(|p, ctx| p.clear_rename_error(ctx)));
    rename::finish(false, false);
    let mut point = screen_point(lp);
    // SAFETY: the wheel position is a screen point and the HWND is live.
    let client_point = unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut point) }
        .as_bool()
        .then_some(point);
    let delta = ((wp.0 >> 16) as u16) as i16;
    let horizontal = msg == WM_MOUSEHWHEEL || wp.0 & 0x0004 != 0;
    with_app(|a| {
        a.with_pane(|p, ctx| {
            p.hide_tooltip(ctx);
            p.wheel(
                ctx,
                if msg == WM_MOUSEHWHEEL {
                    delta.saturating_neg()
                } else {
                    delta
                },
                horizontal,
                // MK_CONTROL is bit 3 of the low-word key-state flags.
                wp.0 & 0x0008 != 0,
                client_point,
            );
        })
    });
    LRESULT(0)
}
pub(super) fn mouse_move(hwnd: HWND, lp: LPARAM) -> LRESULT {
    let point = screen_point(lp);
    let (track, width) = with_app(|a| {
        a.with_pane(|p, ctx| {
            let track = p.mouse_move(ctx, point);
            (track, p.s.views.miller.take_outer_resize())
        })
    })
    .unwrap_or_default();
    if let Some(width) = width {
        if let Err(e) = placement::resize_miller_window(hwnd, width) {
            with_app(|a| error(&a.diag, &format!("Miller window resize: {e}")));
        }
    }
    // Past the drag threshold: SHDoDragDrop outside the App borrow (M4.6).
    drag::start_if_requested(hwnd);
    if track {
        // SAFETY: client-only tracking, independent of default NC tracking.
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
                a.win.active_pane().tracking_failed();
                error(&a.diag, &format!("TrackMouseEvent: {e}"));
            });
        }
    }
    LRESULT(0)
}
/// Resize cursor over Miller grips and Details header dividers.
pub(super) fn miller_cursor(hwnd: HWND, lp: LPARAM) -> bool {
    use crate::views::ViewMode::{Details, MillerColumns};
    if lp.0 as u16 != HTCLIENT as u16
        || !with_app(|a| {
            !a.win.active().log_page.open
                && !a.win.active().menu.is_open()
                && match a.win.active().location {
                    crate::pane::special::Location::Folder => {
                        matches!(a.win.active().views.mode, MillerColumns | Details)
                    }
                    crate::pane::special::Location::RecycleBin => true,
                    crate::pane::special::Location::Home => false,
                }
        })
        .unwrap_or(false)
    {
        return false;
    }
    let mut p = POINT::default();
    // SAFETY: read-only cursor position; the point output lives through both calls.
    if unsafe { GetCursorPos(&mut p) }.is_err()
        || !unsafe { ScreenToClient(hwnd, &mut p) }.as_bool()
    {
        return false;
    }
    let grip = with_app(|a| {
        let (x, y) = (p.x as f32, p.y as f32);
        if a.win.active().location == crate::pane::special::Location::RecycleBin {
            let scale = a.g.dpi().max(96.0) / 96.0;
            a.win
                .active_mut()
                .recycle
                .over_divider(x / scale, y / scale)
        } else if a.win.active().views.mode == Details {
            a.win.active_mut().views.details.resize_cursor(x, y)
        } else {
            a.win.active_mut().views.miller.grip_at([x, y]).is_some()
        }
    })
    .unwrap_or(false);
    if grip {
        // SAFETY: shared system cursor; no ownership transfer or pointer movement.
        if let Ok(cursor) = unsafe { LoadCursorW(None, IDC_SIZEWE) } {
            unsafe {
                SetCursor(cursor);
            }
            return true;
        }
    }
    false
}

pub(super) fn mouse_leave() -> LRESULT {
    with_app(|a| a.with_pane(|p, ctx| p.mouse_leave(ctx)));
    LRESULT(0)
}
pub(super) fn pointer_down(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    rename::finish(false, false);
    let point = screen_point(lp);
    // A second-press notification outside the list keeps default processing.
    let decision = with_app(|a| {
        a.with_pane(|p, ctx| p.pointer_down(ctx, point, wp.0, msg == WM_LBUTTONDBLCLK))
    });
    if msg == WM_LBUTTONDBLCLK && !decision.is_some_and(|v| v.is_some()) {
        return default_proc(hwnd, msg, wp, lp);
    }
    let capture = decision.flatten().unwrap_or(false);
    sync_focus(false);
    if capture {
        // SAFETY: capture may re-enter; APP borrow has been released.
        unsafe {
            let _ = SetCapture(hwnd);
        }
    }
    LRESULT(0)
}
pub(super) fn pointer_up(hwnd: HWND, lp: LPARAM) -> LRESULT {
    let point = screen_point(lp);
    let command = with_app(|a| a.with_pane(|p, ctx| p.pointer_up(ctx, point))).flatten();
    // SAFETY: release only our capture, outside APP to permit CAPTURECHANGED.
    unsafe {
        if GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
    }
    if let Some(command) = command {
        execute(command);
    }
    LRESULT(0)
}
/// Right button up in the client (handled here so one action never opens two
/// menus): the Details header overlay, an app menu (native popup, shown outside the
/// App borrow), the Shell menu (Shift), else default handling.
pub(super) fn right_up(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let started = std::time::Instant::now();
    let point = screen_point(lp);
    // MK_SHIFT in the message's own key state.
    let shift = wp.0 & 0x0004 != 0;
    let decision = with_app(|a| a.with_pane(|p, ctx| p.right_up(ctx, point, shift)));
    match decision {
        Some(crate::pane::menus::RightUp::Menu(popup)) => {
            rename::finish(false, false);
            show_menu(hwnd, popup, started);
            LRESULT(0)
        }
        Some(crate::pane::menus::RightUp::Handled) => LRESULT(0),
        _ => default_proc(hwnd, msg, wp, lp),
    }
}
/// `WM_CONTEXTMENU` with `lParam == -1` (Apps key, Shift+F10) and the list focused.
pub(super) fn keyboard_menu(hwnd: HWND) -> LRESULT {
    let started = std::time::Instant::now();
    rename::finish(false, false);
    if let Some(popup) = with_app(|a| a.with_pane(|p, ctx| p.keyboard_menu(ctx))).flatten() {
        show_menu(hwnd, popup, started);
    }
    LRESULT(0)
}
pub(super) fn show_menu(hwnd: HWND, popup: crate::pane::menus::Popup, started: std::time::Instant) {
    let (cmd, shown) = popup::track(hwnd, &popup, started);
    let crate::pane::menus::Popup {
        origin,
        point,
        kind,
        keyboard,
        ..
    } = popup;
    with_app(|a| {
        if let Some(shown) = shown {
            record(
                &a.diag,
                "context_menu_app",
                &[
                    ("kind", kind),
                    ("ms", &format!("{:.3}", shown.as_secs_f64() * 1000.0)),
                    ("keyboard", &keyboard.to_string()),
                    ("x", &point[0].to_string()),
                    ("y", &point[1].to_string()),
                ],
            );
        }
        a.with_pane(|p, ctx| p.menu_command(ctx, origin, point, cmd));
    });
}
/// `WM_APP+36` Shell menu events / `+37` ShellNew results (an open 新建 submenu gets
/// them at once). The wakes are coalesced: when the App is busy (a nested loop
/// inside a borrow), the message is posted again so no wake is ever lost.
pub(super) fn shell_menu_events(hwnd: HWND, msg: u32) -> LRESULT {
    let handled = if msg == crate::pane::menus::WM_SHELL_MENU {
        with_app(|a| a.with_pane(|p, ctx| p.poll_shell_menus(ctx))).is_some()
    } else {
        match with_app(|a| a.with_pane(|p, ctx| p.poll_shellnew(ctx))) {
            Some(got) => {
                if got && popup::is_open() {
                    let data = with_app(|a| {
                        (
                            a.win.services.menus.new_entries(),
                            a.win.services.menus.icons.clone(),
                        )
                    });
                    if let Some((Some(entries), icons)) = data {
                        popup::update_new(hwnd, &entries, &icons);
                    }
                }
                true
            }
            None => false,
        }
    };
    if !handled {
        let _ = platform::post(hwnd, msg);
    }
    LRESULT(0)
}
pub(super) fn capture_changed() -> LRESULT {
    with_app(|a| a.with_pane(|p, ctx| p.capture_changed(ctx)));
    LRESULT(0)
}
pub(super) fn content_focused() -> bool {
    with_app(|a| a.ui.input.focused == Some(a.ui.content)).unwrap_or(false)
}
pub(super) fn edit_blur() -> LRESULT {
    let edit = with_app(|a| a.edit.as_ref().map(|e| e.hwnd)).flatten();
    // SAFETY: same-thread query after the subclass's posted blur.
    let focused = unsafe { GetFocus() };
    if edit.is_some_and(|edit| focused != edit) {
        with_app(|a| a.with_pane(|p, ctx| p.edit_blur(ctx, focused)));
        sync_focus(false);
    }
    LRESULT(0)
}
pub(super) fn xbutton(wp: WPARAM) -> LRESULT {
    if let Some(command) = Pane::xbutton_command(wp) {
        execute(command);
    }
    LRESULT(1)
}
pub(super) fn app_command(lp: LPARAM) -> bool {
    if let Some(command) = Pane::app_command(lp) {
        execute(command);
        true
    } else {
        false
    }
}

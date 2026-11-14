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
            (track, p.views.miller.take_outer_resize())
        })
    })
    .unwrap_or_default();
    if let Some(width) = width {
        if let Err(e) = placement::resize_miller_window(hwnd, width) {
            with_app(|a| error(&a.diag, &format!("Miller window resize: {e}")));
        }
    }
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
                a.pane.tracking_failed();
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
            !a.pane.log_page.open
                && !a.pane.menu.is_open()
                && match a.pane.location {
                    crate::pane::special::Location::Folder => {
                        matches!(a.pane.views.mode, MillerColumns | Details)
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
        if a.pane.location == crate::pane::special::Location::RecycleBin {
            let scale = a.g.dpi().max(96.0) / 96.0;
            a.pane.recycle.over_divider(x / scale, y / scale)
        } else if a.pane.views.mode == Details {
            a.pane.views.details.resize_cursor(x, y)
        } else {
            a.pane.views.miller.grip_at([x, y]).is_some()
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
/// Right button up in the client: the Details header menu, else default handling
/// (which posts WM_CONTEXTMENU as before).
pub(super) fn right_up(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let point = screen_point(lp);
    if with_app(|a| a.with_pane(|p, ctx| p.right_up(ctx, point))).unwrap_or(false) {
        return LRESULT(0);
    }
    default_proc(hwnd, msg, wp, lp)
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

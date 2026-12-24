//! F11 frame transitions. Native calls that dispatch window messages run outside APP.
use super::*;
use crate::command_bar::SavedWindow;

pub(super) fn monitor_rect(hwnd: HWND) -> RECT {
    // SAFETY: lookup only, using our live window on its owning thread.
    placement::work(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }).rcMonitor
}

fn capture(hwnd: HWND) -> Result<(SavedWindow, WINDOWPLACEMENT)> {
    let mut native = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    let mut outer = RECT::default();
    // SAFETY: read the live UI-owned HWND; both outputs are initialized stack values.
    let (style, ex_style, maximized) = unsafe {
        GetWindowPlacement(hwnd, &mut native)?;
        GetWindowRect(hwnd, &mut outer)?;
        (
            GetWindowLongPtrW(hwnd, GWL_STYLE),
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE),
            IsZoomed(hwnd).as_bool(),
        )
    };
    // The normal path uses SetWindowPos with screen coordinates. The maximized
    // path restores the original WINDOWPLACEMENT with its workspace coordinates.
    let rect = if maximized {
        native.rcNormalPosition
    } else {
        outer
    };
    Ok((
        SavedWindow {
            style,
            ex_style,
            normal_rect: [rect.left, rect.top, rect.right, rect.bottom],
            maximized,
            placement: placement::capture(hwnd).ok(),
        },
        native,
    ))
}

fn clear_caption(a: &mut App, fullscreen: bool) {
    FULLSCREEN.set(fullscreen);
    a.hover = None;
    a.pressed = None;
    a.cancel_bar_press();
}

fn enter(hwnd: HWND) -> Result<()> {
    let (saved, native) = capture(hwnd)?;
    let bounds = monitor_rect(hwnd);
    if bounds.left >= bounds.right || bounds.top >= bounds.bottom {
        return Err(Error::from_win32());
    }
    if with_app(|a| {
        if a.fullscreen.enter(saved) {
            a.fullscreen_placement = Some(native);
            clear_caption(a, true);
            true
        } else {
            false
        }
    }) != Some(true)
    {
        return Ok(());
    }
    // SAFETY: all style, visibility and position calls use our live HWND
    // after dropping APP. NCCALCSIZE already sees the new fullscreen state.
    let result = unsafe {
        if saved.maximized {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let style = saved.style & !((WS_OVERLAPPEDWINDOW | WS_MAXIMIZE).0 as isize);
        SetWindowLongPtrW(hwnd, GWL_STYLE, style);
        SetWindowPos(
            hwnd,
            HWND_TOP,
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
        )
    };
    if result.is_err() {
        leave(hwnd)?;
    }
    result
}

fn leave(hwnd: HWND) -> Result<()> {
    let Some((saved, native)) = with_app(|a| {
        let saved = a.fullscreen.leave()?;
        clear_caption(a, false);
        Some((saved, a.fullscreen_placement.take()))
    })
    .flatten() else {
        return Ok(());
    };
    // SAFETY: these calls can dispatch synchronously. App state was updated and
    // its borrow released; the saved placement lives on this thread's stack.
    unsafe {
        // SetWindowPlacement owns the maximized state and recomputes its bounds.
        SetWindowLongPtrW(hwnd, GWL_STYLE, saved.style & !(WS_MAXIMIZE.0 as isize));
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, saved.ex_style);
        let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
        let rect = saved.normal_rect;
        let restored = if let Some(native) = native.filter(|_| saved.maximized) {
            SetWindowPlacement(hwnd, &native)
        } else {
            SetWindowPos(
                hwnd,
                HWND::default(),
                rect[0],
                rect[1],
                rect[2] - rect[0],
                rect[3] - rect[1],
                flags,
            )
        };
        let frame = SetWindowPos(
            hwnd,
            HWND::default(),
            0,
            0,
            0,
            0,
            flags | SWP_NOMOVE | SWP_NOSIZE,
        );
        restored.and(frame)
    }
}

pub(super) fn toggle_fullscreen(hwnd: HWND) {
    let Some(active) = with_app(|a| (!a.closing).then(|| a.fullscreen.is_active())).flatten()
    else {
        return;
    };
    let result = if active { leave(hwnd) } else { enter(hwnd) };
    let size = client_size(hwnd);
    with_app(|a| {
        if let Err(e) = result {
            error(&a.diag, &format!("toggle fullscreen: {e}"));
        } else {
            record(
                &a.diag,
                "fullscreen_toggled",
                &[(
                    "active",
                    if a.fullscreen.is_active() {
                        "true"
                    } else {
                        "false"
                    },
                )],
            );
        }
        a.relayout_shell(size);
        changed(a, true);
    });
    sidebar::sync_shell_hosts();
}

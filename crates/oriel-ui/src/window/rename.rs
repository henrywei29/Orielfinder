//! Native rename EDIT mirror. Every synchronous native call is outside APP.
use super::*;
use crate::pane::rename::{self as state, selection_range, EDIT_ID};
pub(super) use state::{WM_ACTION_LOG, WM_RENAME_DONE, WM_RENAME_KEY, WM_RENAME_SYNC};
use windows::Win32::UI::{
    Controls::{EM_GETLINECOUNT, EM_SETMARGINS, EM_SETRECT, EM_SETSEL},
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};
const EN_CHANGE: usize = 0x300;
const BLUR: usize = 0;

/// The message loop sees client, caption and child presses before dispatch, so
/// rename can commit without changing any protected non-client handler.
pub(super) fn pre_dispatch(msg: &MSG) -> bool {
    let input = matches!(
        msg.message,
        WM_LBUTTONDOWN
            | WM_RBUTTONDOWN
            | WM_NCLBUTTONDOWN
            | WM_NCRBUTTONDOWN
            | WM_KEYDOWN
            | WM_SYSKEYDOWN
            | WM_CHAR
            | WM_MOUSEMOVE
    );
    let track = input
        && with_app(|a| {
            if a.win.active().rename.pending > 0 || a.win.active().rename.editor.is_some() {
                a.win.active_mut().rename.input_selection =
                    Some(a.win.active_pane().rename_selection_snapshot());
                true
            } else {
                false
            }
        })
        .unwrap_or(false);
    match msg.message {
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => {
            with_app(|a| {
                a.with_pane(|p, ctx| p.clear_rename_error(ctx));
            });
            let outside = with_app(|a| {
                a.win.active().rename.editor.is_some()
                    && a.rename_edit.as_ref().is_none_or(|e| e.hwnd != msg.hwnd)
            })
            .unwrap_or(false);
            if outside {
                finish(
                    msg.message == WM_NCLBUTTONDOWN && msg.wParam.0 == HTCLOSE as usize,
                    false,
                );
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            with_app(|a| {
                a.with_pane(|p, ctx| p.clear_rename_error(ctx));
            });
        }
        WM_KEYUP | WM_SYSKEYUP if msg.wParam.0 == 13 => {
            key_up(msg.wParam);
        }
        _ => {}
    }
    track
}
pub(super) fn post_dispatch() {
    with_app(|a| {
        if let Some(before) = a.win.active_mut().rename.input_selection.take() {
            if before != a.win.active_pane().rename_selection_snapshot() {
                a.win.active_mut().rename.interaction =
                    a.win.active_mut().rename.interaction.wrapping_add(1);
            }
        }
    });
}

pub(super) fn sync() -> LRESULT {
    let snapshot = with_app(|a| {
        let editor = a
            .win
            .active_mut()
            .rename
            .editor
            .as_mut()
            .filter(|_| !a.closing)
            .map(|e| {
                let initial = std::mem::take(&mut e.initial);
                let select = std::mem::take(&mut e.select);
                let wide: Vec<u16> = e.text.encode_utf16().collect();
                (
                    e.serial,
                    e.box_,
                    wide,
                    initial,
                    select,
                    selection_range(
                        &e.text.encode_utf16().collect::<Vec<_>>(),
                        e.target.is_dir,
                        e.cycle,
                    ),
                )
            });
        (
            a.hwnd,
            a.rename_edit.take(),
            editor,
            a.win.active_mut().rename.restore_focus.take(),
            a.g.dpi() as u32,
            a.win.active_mut().views.active().body(),
            a.diag.clone(),
        )
    });
    let Some((hwnd, mut edit, snapshot, restore, dpi, body, diag)) = snapshot else {
        return LRESULT(0);
    };
    if let Some((serial, box_, wide, initial, select, range)) = snapshot {
        let style = if box_.multiline {
            WINDOW_STYLE((ES_MULTILINE | ES_CENTER | ES_AUTOVSCROLL) as u32)
        } else {
            WINDOW_STYLE(ES_AUTOHSCROLL as u32)
        };
        // Recreate only on a new session: the immutable multiline style may have
        // changed between views. No parent/App borrow during destruction.
        if initial {
            if let Some(e) = edit.take() {
                // SAFETY: destroys this session's child outside APP; queued blur
                // carries its old serial and cannot commit the next editor.
                unsafe {
                    let _ = DestroyWindow(e.hwnd);
                }
            }
        }
        let to_rect = |r: [f32; 4]| Rect {
            left: r[0].round() as i32,
            top: r[1].round() as i32,
            right: r[2].round() as i32,
            bottom: r[3].round() as i32,
        };
        let mut r = box_.rect;
        let text: Vec<u16> = wide.into_iter().chain(Some(0)).collect();
        if edit.is_none() {
            match edit::EditHost::create_styled(
                hwnd,
                to_rect(r),
                dpi,
                &text,
                EDIT_ID,
                subclass,
                (style, box_.font),
            ) {
                Ok(e) => edit = Some(e),
                Err(e) => error(&diag, &format!("rename EDIT: {e}")),
            }
        }
        if let Some(e) = &mut edit {
            // SAFETY: own child, synchronous buffer/RECT lifetimes, no APP borrow.
            unsafe {
                let _ = SetWindowSubclass(e.hwnd, Some(subclass), 1, serial);
                let pad = box_.padding.round() as i32;
                SendMessageW(
                    e.hwnd,
                    EM_SETMARGINS,
                    WPARAM(3),
                    LPARAM((pad | pad << 16) as isize),
                );
                if let Err(err) = e.update_sized(to_rect(r), dpi, box_.font) {
                    error(&diag, &format!("rename layout: {err}"));
                }
                if box_.multiline {
                    let lines = SendMessageW(e.hwnd, EM_GETLINECOUNT, WPARAM(0), LPARAM(0))
                        .0
                        .max(1) as f32;
                    r[3] = (r[1] + (lines * (box_.font * 1.4) + 4.0) * dpi as f32 / 96.0)
                        .max(r[3])
                        .min(body[3]);
                    if let Err(err) = e.update_sized(to_rect(r), dpi, box_.font) {
                        error(&diag, &format!("rename multiline layout: {err}"));
                    }
                    let format = RECT {
                        left: pad,
                        top: 0,
                        right: (r[2] - r[0]) as i32 - pad,
                        bottom: (r[3] - r[1]) as i32,
                    };
                    SendMessageW(
                        e.hwnd,
                        EM_SETRECT,
                        WPARAM(0),
                        LPARAM(&format as *const _ as isize),
                    );
                }
                let _ = ShowWindow(e.hwnd, SW_SHOW);
                if initial {
                    edit::focus(e.hwnd, false);
                }
                if select {
                    SendMessageW(e.hwnd, EM_SETSEL, WPARAM(range.0), LPARAM(range.1 as isize));
                }
            }
        } else {
            with_app(|a| a.with_pane(|p, ctx| p.finish_rename(ctx, true, false)));
        }
    } else if let Some(e) = &edit {
        // SAFETY: own child, outside APP. Preserve a click's newly acquired focus.
        unsafe {
            let focused = GetFocus() == e.hwnd;
            let _ = ShowWindow(e.hwnd, SW_HIDE);
            if focused && restore.is_some() {
                edit::focus(hwnd, false);
            }
        }
    }
    with_app(|a| a.rename_edit = edit);
    LRESULT(0)
}

pub(super) fn finish(cancel: bool, enter: bool) {
    if !with_app(|a| a.win.active().rename.editor.is_some()).unwrap_or(false) {
        return;
    }
    let editor = with_app(|a| a.rename_edit.as_ref().map(|e| e.hwnd)).flatten();
    let text = editor.map(edit::text);
    with_app(|a| {
        if let (Some(e), Some(text)) = (&mut a.win.active_mut().rename.editor, text) {
            e.text = text;
        }
        a.with_pane(|p, ctx| p.finish_rename(ctx, cancel, enter));
    });
    sync();
}
pub(super) fn cancel() {
    finish(true, false);
}
pub(super) fn key(wp: WPARAM, lp: LPARAM) -> LRESULT {
    if !with_app(|a| {
        a.win
            .active_mut()
            .rename
            .editor
            .as_ref()
            .is_some_and(|e| e.serial == lp.0 as usize)
    })
    .unwrap_or(false)
    {
        return LRESULT(0);
    }
    match wp.0 {
        0x71 => {
            changed_text();
            with_app(|a| a.with_pane(|p, ctx| p.begin_rename(ctx)));
            sync();
        }
        27 => finish(true, false),
        13 => finish(false, true),
        9 | BLUR => finish(false, false),
        _ => {}
    }
    LRESULT(0)
}
pub(super) fn is_change(wp: WPARAM) -> bool {
    wp.0 & 0xffff == EDIT_ID && wp.0 >> 16 & 0xffff == EN_CHANGE
}
pub(super) fn changed_text() -> LRESULT {
    let editor = with_app(|a| a.rename_edit.as_ref().map(|e| e.hwnd)).flatten();
    if let Some(h) = editor {
        let text = edit::text(h);
        with_app(|a| {
            if let Some(e) = &mut a.win.active_mut().rename.editor {
                e.text = text;
                let _ = platform::post(a.hwnd, WM_RENAME_SYNC);
            }
        });
    }
    LRESULT(0)
}
pub(super) fn done(wp: WPARAM) -> LRESULT {
    with_app(|a| a.with_wake(wp, |p, ctx| p.poll_rename(ctx)));
    LRESULT(0)
}
pub(super) fn action_log(hwnd: HWND) -> LRESULT {
    if with_app(|a| a.with_pane(|p, ctx| p.poll_action_log(ctx))).is_none()
        && tool::TOOL_THREAD.get()
    {
        let _ = platform::post(hwnd, WM_ACTION_LOG);
    }
    LRESULT(0)
}
pub(super) fn quiet_tick() -> LRESULT {
    with_app(|a| a.with_pane(|p, ctx| p.rename_quiet_tick(ctx)));
    LRESULT(0)
}
pub(super) fn key_up(wp: WPARAM) -> LRESULT {
    with_app(|a| a.win.active_mut().rename.enter.key_up(wp.0 as u16));
    LRESULT(0)
}

pub(super) fn intercept_key(wp: WPARAM) -> bool {
    if with_app(|a| a.win.active_mut().rename.enter.key_down(wp.0 as u16)).unwrap_or(false) {
        return true;
    }
    if !with_app(|a| a.win.active().rename.editor.is_some()).unwrap_or(false) {
        return false;
    }
    // SAFETY: read-only modifier state. Alt+F4 keeps native window-close semantics.
    if wp.0 == VK_F4.0 as usize && unsafe { GetKeyState(VK_MENU.0 as i32) } < 0 {
        return false;
    }
    if wp.0 == VK_F2.0 as usize {
        with_app(|a| a.with_pane(|p, ctx| p.begin_rename(ctx)));
    }
    true
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    if matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN)
        && !(matches!(wp.0, 13 | 27) && edit::composing(hwnd))
        && handle_key(hwnd, msg, wp, lp)
    {
        return LRESULT(0);
    }
    let post = |key| {
        // SAFETY: owned parent, scalar key and editor serial only, never pointers.
        unsafe {
            let _ = PostMessageW(
                GetParent(hwnd).unwrap_or_default(),
                WM_RENAME_KEY,
                WPARAM(key),
                LPARAM(data as isize),
            );
        }
    };
    match msg {
        WM_CHAR | WM_SYSCHAR if suppress_translated_char(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_KEYDOWN if !edit::composing(hwnd) => {
            // SAFETY: read this thread's modifier state only.
            if wp.0 == 0x41 && unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 {
                // SAFETY: own EDIT, scalar UTF-16 offsets only, outside APP.
                unsafe {
                    SendMessageW(hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1));
                }
                return LRESULT(0);
            }
            match wp.0 {
                13 | 27 | 9 | 0x71 => {
                    if wp.0 == 13 {
                        with_app(|a| a.win.active_mut().rename.enter.committed());
                    }
                    post(wp.0);
                    return LRESULT(0);
                }
                0x26 | 0x28 => return LRESULT(0),
                _ => {}
            }
        }
        // Do not call the global keymap from this subclass. Ordinary editing,
        // clipboard, undo and IME belong entirely to the EDIT.
        WM_CHAR if matches!(wp.0, 1 | 13 | 27 | 9) => return LRESULT(0),
        WM_KEYUP if wp.0 == 13 => {
            key_up(wp);
        }
        WM_KILLFOCUS => post(BLUR),
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            // SAFETY: synchronous forwarding after APP has been released.
            unsafe {
                return SendMessageW(GetParent(hwnd).unwrap_or_default(), msg, wp, lp);
            }
        }
        WM_NCDESTROY => {
            // SAFETY: remove only our subclass before native destruction.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(subclass), 1);
            }
        }
        _ => {}
    }
    // SAFETY: unchanged native arguments, on the child-owning UI thread.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

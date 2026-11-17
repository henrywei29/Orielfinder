//! Filter bar EDIT (03 §3.4): a second hosted EDIT (id 102) for IME / CJK input.
//! The pane decides open / closed and the bar rect; this module mirrors that onto
//! the native child outside the App borrow, debounces EN_CHANGE and routes Esc /
//! Enter / Down / Ctrl+Shift+F typed in the EDIT.
use super::*;
use crate::pane::filter_bar::{DEBOUNCE_MS, FILTER_EDIT_ID, TIMER_FILTER};
pub(super) use crate::pane::filter_bar::{WM_FILTER_KEY, WM_FILTER_SYNC};
use windows::Win32::UI::{
    Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SHIFT},
    Shell::{DefSubclassProc, RemoveWindowSubclass},
};

const EN_CHANGE: usize = 0x0300;
/// WM_FILTER_KEY payloads.
const KEY_CLOSE: usize = 27;
const KEY_LIST: usize = 13;
const KEY_TOGGLE: usize = 70;

/// WM_FILTER_SYNC: create / move / show / hide the EDIT to match the pane.
pub(super) fn sync() -> LRESULT {
    let snapshot = with_app(|a| {
        let scale = a.g.dpi().max(96.0) / 96.0;
        (
            a.hwnd,
            a.filter_edit.take(),
            a.win
                .active_mut()
                .filter_bar
                .edit_rect(scale)
                .filter(|_| !a.closing),
            a.win.active_mut().filter_bar.focus.take(),
            a.g.dpi() as u32,
            a.diag.clone(),
            !a.tabs.ole_strip,
        )
    });
    let Some((hwnd, mut edit, rect, focus, dpi, diag, allow_focus)) = snapshot else {
        return LRESULT(0);
    };
    if let Some([left, top, right, bottom]) = rect {
        let rect = Rect {
            left,
            top,
            right,
            bottom,
        };
        if edit.is_none() {
            match edit::EditHost::create_child(hwnd, rect, dpi, &[0], FILTER_EDIT_ID, subclass) {
                Ok(created) => edit = Some(created),
                Err(e) => error(&diag, &format!("filter EDIT: {e}")),
            }
        }
        if let Some(e) = edit.as_mut() {
            if let Err(err) = e.update(rect, dpi) {
                error(&diag, &format!("filter EDIT layout: {err}"));
            }
            // SAFETY: our own live child; APP is not borrowed here.
            unsafe {
                let _ = ShowWindow(e.hwnd, SW_SHOW);
            }
            if allow_focus && focus == Some(true) {
                edit::focus(e.hwnd, true);
            }
        }
    } else if let Some(e) = edit.as_ref() {
        // SAFETY: our own live child; clearing re-enters `changed`, which only arms
        // the debounce timer (the closed pane ignores it).
        unsafe {
            let had_focus = GetFocus() == e.hwnd;
            let _ = SetWindowTextW(e.hwnd, w!(""));
            let _ = ShowWindow(e.hwnd, SW_HIDE);
            if allow_focus && (had_focus || focus == Some(false)) {
                edit::focus(hwnd, false);
            }
        }
    }
    with_app(|a| a.filter_edit = edit);
    LRESULT(0)
}
/// WM_COMMAND from the filter EDIT announcing a text change.
pub(super) fn is_change(wp: WPARAM) -> bool {
    wp.0 & 0xFFFF == FILTER_EDIT_ID && (wp.0 >> 16) & 0xFFFF == EN_CHANGE
}
/// EN_CHANGE: (re)arm the 300 ms debounce.
pub(super) fn changed() -> LRESULT {
    if let Some(hwnd) = with_app(|a| a.hwnd) {
        platform::set_timer(hwnd, TIMER_FILTER, DEBOUNCE_MS);
    }
    LRESULT(0)
}
/// Debounce elapsed: apply the EDIT's text.
pub(super) fn apply() -> LRESULT {
    let edit = with_app(|a| a.filter_edit.as_ref().map(|e| e.hwnd)).flatten();
    let text = edit.map(edit::text).unwrap_or_default();
    with_app(|a| a.with_pane(|p, ctx| p.apply_filter_text(ctx, &text)));
    LRESULT(0)
}
/// A key the EDIT handed to the window (posted, so no re-entrancy).
pub(super) fn key(wp: WPARAM) -> LRESULT {
    match wp.0 {
        KEY_CLOSE | KEY_TOGGLE => {
            with_app(|a| a.with_pane(|p, ctx| p.close_filter_bar(ctx)));
        }
        KEY_LIST => {
            // Enter / Down: apply now and continue in the list.
            apply();
            if let Some(hwnd) = with_app(|a| a.hwnd) {
                edit::focus(hwnd, false);
            }
        }
        _ => {}
    }
    LRESULT(0)
}
unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if tab_strip::edit_key(hwnd, msg, wp) {
        return LRESULT(0);
    }
    let post = |key: usize| {
        // SAFETY: payload-free post to our own parent window.
        unsafe {
            let _ = PostMessageW(
                GetParent(hwnd).unwrap_or_default(),
                WM_FILTER_KEY,
                WPARAM(key),
                LPARAM(0),
            );
        }
    };
    match msg {
        WM_KEYDOWN if !edit::composing(hwnd) => {
            // SAFETY: reads this thread's modifier state only.
            let (ctrl, shift) = unsafe {
                (
                    GetKeyState(VK_CONTROL.0 as i32) < 0,
                    GetKeyState(VK_SHIFT.0 as i32) < 0,
                )
            };
            let key = match wp.0 as u16 {
                k if k == VK_ESCAPE.0 => Some(KEY_CLOSE),
                k if k == VK_RETURN.0 || k == VK_DOWN.0 => Some(KEY_LIST),
                0x46 if ctrl && shift => Some(KEY_TOGGLE),
                _ => None,
            };
            if let Some(key) = key {
                post(key);
                return LRESULT(0);
            }
        }
        // Single-line EDITs beep on Enter / Esc characters; they were handled above.
        WM_CHAR if matches!(wp.0, 13 | 27) => return LRESULT(0),
        WM_NCDESTROY => {
            // SAFETY: remove our exact callback before forwarding final destruction.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(subclass), 1);
            }
        }
        _ => {}
    }
    // SAFETY: unchanged arguments on the EDIT's thread; IME messages and all
    // other keys reach the original control procedure.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

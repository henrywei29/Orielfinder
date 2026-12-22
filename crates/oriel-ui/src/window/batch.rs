//! Native EDITs of the batch-rename dialog (M4.4; ids 110..117, one per
//! `pane::batch::Field`). The pane decides tab, rects, focus and programmatic
//! texts; this module mirrors them onto the children outside the App borrow.
//! The subclass hands Tab / Enter / Esc / ↑ ↓ and focus changes to the window as
//! posted `WM_BATCH_KEY` (no re-entrancy); IME, editing, clipboard and the EDIT's
//! own Ctrl+Z stay native. While the dialog is open the address / filter EDITs
//! are disabled (the dialog is modal).
use super::*;
use crate::pane::batch::{Field, Key, EDIT_BASE};
pub(super) use crate::pane::batch::{WM_BATCH_KEY, WM_BATCH_SIBLINGS, WM_BATCH_SYNC};
use windows::Win32::UI::{
    Controls::EM_SETSEL,
    Input::KeyboardAndMouse::{EnableWindow, GetKeyState, VK_CONTROL, VK_SHIFT},
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

const EN_CHANGE: usize = 0x0300;
/// `WM_BATCH_KEY` codes besides the virtual keys 9 / 13 / 27 / 38 / 40.
const FOCUS_GAINED: usize = 1;
const FOCUS_LOST: usize = 2;
const SHIFT: isize = 0x100;
const CTRL: isize = 0x200;

/// `WM_BATCH_SYNC`: create / move / show / focus / set text, or destroy on close.
pub(super) fn sync() -> LRESULT {
    let snapshot = with_app(|a| {
        let scale = a.g.dpi().max(96.0) / 96.0;
        let closing = a.closing;
        let open = a
            .win
            .services
            .ops
            .batch
            .as_mut()
            .filter(|_| !closing)
            .map(|d| {
                let focus = std::mem::take(&mut d.focus_request).then(|| d.focus_field());
                (
                    d.edit_rects(scale),
                    std::mem::take(&mut d.set_text),
                    focus,
                    d.texts.clone(),
                )
            });
        (
            a.hwnd,
            std::mem::take(&mut a.batch_edits),
            open,
            a.g.dpi() as u32,
            a.diag.clone(),
            [
                a.edit.as_ref().map(|e| e.hwnd),
                a.filter_edit.as_ref().map(|e| e.hwnd),
                a.password.hwnd(),
            ],
        )
    });
    let Some((hwnd, mut edits, open, dpi, diag, others)) = snapshot else {
        return LRESULT(0);
    };
    let to_rect = |r: [i32; 4]| Rect {
        left: r[0],
        top: r[1],
        right: r[2],
        bottom: r[3],
    };
    if let Some((rects, set_text, focus, texts)) = open {
        if edits.is_empty() {
            for f in Field::ALL {
                let text: Vec<u16> = texts[f.index()].encode_utf16().chain(Some(0)).collect();
                let style = if f.numeric() {
                    WINDOW_STYLE((ES_AUTOHSCROLL | ES_NUMBER) as u32)
                } else {
                    WINDOW_STYLE(ES_AUTOHSCROLL as u32)
                };
                match edit::EditHost::create_with_border(
                    hwnd,
                    to_rect([0; 4]),
                    dpi,
                    &text,
                    f.id(),
                    subclass,
                    (style, crate::demo::EDIT_FONT_DIP),
                    false,
                ) {
                    Ok(e) => {
                        // SAFETY: own child; the reference data is the field index.
                        unsafe {
                            let _ = SetWindowSubclass(e.hwnd, Some(subclass), 1, f.index());
                        }
                        edits.push(e);
                    }
                    Err(e) => {
                        error(&diag, &format!("batch EDIT: {e}"));
                        break;
                    }
                }
            }
        }
        for (f, rect) in rects {
            let Some(e) = edits.get_mut(f.index()) else {
                continue;
            };
            match rect {
                Some(r) => {
                    if let Err(err) = e.update_line(
                        to_rect(r),
                        dpi,
                        crate::demo::EDIT_FONT_DIP,
                        crate::theme::metrics::FIELD_PADDING,
                    ) {
                        error(&diag, &format!("batch EDIT layout: {err}"));
                    }
                    // SAFETY: own live child, outside APP.
                    unsafe {
                        let _ = ShowWindow(e.hwnd, SW_SHOW);
                    }
                }
                // SAFETY: own live child, outside APP.
                None => unsafe {
                    let _ = ShowWindow(e.hwnd, SW_HIDE);
                },
            }
        }
        for (f, text) in set_text {
            if let Some(e) = edits.get(f.index()) {
                let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
                // SAFETY: own child; EN_CHANGE re-enters `changed`, which reads the
                // text through the control HWND (the list is out of App here).
                unsafe {
                    let _ = SetWindowTextW(e.hwnd, PCWSTR(wide.as_ptr()));
                }
            }
        }
        if let Some(target) = focus {
            match target.and_then(|f| edits.get(f.index())) {
                Some(e) => edit::focus(e.hwnd, true),
                None => edit::focus(hwnd, false),
            }
        }
        for other in others.into_iter().flatten() {
            // SAFETY: own children; modal dialog → the address / filter boxes are inert.
            unsafe {
                let _ = EnableWindow(other, false);
            }
        }
    } else if !edits.is_empty() {
        // SAFETY: own children, outside APP; focus goes back to the list first.
        unsafe {
            let focused = GetFocus();
            if focused.is_invalid() || edits.iter().any(|e| e.hwnd == focused) {
                edit::focus(hwnd, false);
            }
            for e in edits.drain(..) {
                let _ = DestroyWindow(e.hwnd);
            }
            for other in others.into_iter().flatten() {
                let _ = EnableWindow(other, true);
            }
        }
    }
    with_app(|a| a.batch_edits = edits);
    LRESULT(0)
}
/// WM_COMMAND EN_CHANGE from one of the dialog's EDITs.
pub(super) fn is_change(wp: WPARAM) -> bool {
    let id = wp.0 & 0xFFFF;
    (EDIT_BASE..EDIT_BASE + Field::ALL.len()).contains(&id) && (wp.0 >> 16) & 0xFFFF == EN_CHANGE
}
pub(super) fn changed(wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(field) = Field::from_index((wp.0 & 0xFFFF).saturating_sub(EDIT_BASE)) else {
        return LRESULT(0);
    };
    // lParam is the control's HWND (a live child of this window).
    let text = edit::text(HWND(lp.0 as *mut _));
    with_app(|a| a.with_pane(|p, ctx| p.batch_text(ctx, field, text)));
    LRESULT(0)
}
/// `WM_BATCH_KEY` posted by the subclass.
pub(super) fn key(wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(field) = Field::from_index((lp.0 & 0xFF) as usize) else {
        return LRESULT(0);
    };
    let key = match wp.0 {
        FOCUS_GAINED | FOCUS_LOST => {
            with_app(|a| a.with_pane(|p, ctx| p.batch_focus(ctx, field, wp.0 == FOCUS_GAINED)));
            return LRESULT(0);
        }
        9 => Key::Tab {
            back: lp.0 & SHIFT != 0,
            ctrl: lp.0 & CTRL != 0,
        },
        13 => Key::Enter,
        27 => Key::Esc,
        38 => Key::Up,
        40 => Key::Down,
        _ => return LRESULT(0),
    };
    with_app(|a| {
        a.with_pane(|p, ctx| {
            if let Some(d) = &mut p.w.ops.batch {
                // The key was typed in this field: it has the focus.
                d.field_focused(field);
            }
            p.batch_key(ctx, key)
        })
    });
    LRESULT(0)
}
pub(super) fn names() -> LRESULT {
    with_app(|a| a.with_pane(|p, ctx| p.poll_batch_names(ctx)));
    LRESULT(0)
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    field: usize,
) -> LRESULT {
    let post = |code: usize, flags: isize| {
        // SAFETY: scalar payload to our own parent; never pointers.
        unsafe {
            let _ = PostMessageW(
                GetParent(hwnd).unwrap_or_default(),
                WM_BATCH_KEY,
                WPARAM(code),
                LPARAM(field as isize | flags),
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
            if wp.0 == 0x41 && ctrl {
                // SAFETY: own EDIT, select all.
                unsafe {
                    SendMessageW(hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1));
                }
                return LRESULT(0);
            }
            if matches!(wp.0, 9 | 13 | 27 | 38 | 40) {
                let flags = if shift { SHIFT } else { 0 } | if ctrl { CTRL } else { 0 };
                post(wp.0, flags);
                return LRESULT(0);
            }
        }
        // Single-line EDITs beep on these characters; they were handled above.
        WM_CHAR if matches!(wp.0, 1 | 9 | 13 | 27) => return LRESULT(0),
        WM_SETFOCUS => post(FOCUS_GAINED, 0),
        WM_KILLFOCUS => post(FOCUS_LOST, 0),
        WM_MOUSEWHEEL => {
            // SAFETY: synchronous forwarding to the parent (preview list scroll).
            unsafe {
                return SendMessageW(GetParent(hwnd).unwrap_or_default(), msg, wp, lp);
            }
        }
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

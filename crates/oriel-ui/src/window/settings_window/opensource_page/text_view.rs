//! M9.9 native control id 319 = read-only multiline licence text.
//! No new WM_APP or timer. All child calls occur outside settings TLS borrows.
use super::*;
use crate::geometry::Rect;
use windows::Win32::UI::Controls::{EM_SETLIMITTEXT, EM_SETSEL};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
pub(in super::super) struct Editor {
    host: edit::EditHost,
    revision: u64,
}
impl Editor {
    pub(in super::super) fn hwnd(&self) -> HWND {
        self.host.hwnd
    }
}
fn style() -> WINDOW_STYLE {
    WINDOW_STYLE(
        ES_READONLY as u32 | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_AUTOHSCROLL as u32,
    ) | WS_VSCROLL
        | WS_HSCROLL
        | WS_TABSTOP
}
pub(in super::super) fn sync() {
    let Some((parent, dpi, level, rect, visible, text, revision, focus, mut editor, name)) =
        with(|s| {
            let visible = s.navigation.page == Page::OpenSource;
            if !s.opensource.native_sync || s.closing || s.hidden_for_exit || s.force_close {
                return None;
            }
            s.opensource.native_sync = false;
            // Never create a hidden child for the temporary loading string.
            if !visible && s.opensource.native.is_none() && !s.opensource.text_ready {
                return None;
            }
            if hub::process_exiting() {
                return None;
            }
            Some((
                s.hwnd,
                s.g.dpi() as u32,
                s.level,
                s.opensource.text_rect(),
                visible,
                s.opensource.text.clone(),
                s.opensource.text_revision,
                std::mem::take(&mut s.opensource.focus_text),
                s.opensource.native.take(),
                language::strings()
                    .t(TextKey::Settings_LicensesTitle)
                    .to_owned(),
            ))
        })
        .flatten()
    else {
        return;
    };
    let scale = dpi as f32 / 96.;
    let rect = Rect::new(
        (rect[0] * scale).round() as i32,
        (rect[1] * scale).round() as i32,
        (rect[2] * scale).round() as i32,
        (rect[3] * scale).round() as i32,
    );
    // Create the hidden multiline child once the worker supplies its text.
    // CreateWindowExW uses WS_CHILD without WS_VISIBLE. Only a visit shows it.
    if editor.is_none() {
        match edit::EditHost::create_styled(
            parent,
            rect,
            dpi,
            &[0],
            319,
            subclass,
            (style(), 13. + level),
        ) {
            Ok(host) => {
                // SAFETY: our read-only child; limit counts UTF-16 code units.
                unsafe {
                    SendMessageW(
                        host.hwnd,
                        EM_SETLIMITTEXT,
                        WPARAM(8 * 1024 * 1024),
                        LPARAM(0),
                    );
                }
                editor = Some(Editor {
                    host,
                    revision: u64::MAX,
                });
            }
            Err(e) => {
                with(|s| error(&s.diag, &format!("licence EDIT: {e}")));
            }
        }
    }
    if hub::process_exiting() {
        with(|s| s.opensource.native = editor);
        return;
    }
    if let Some(editor) = &mut editor {
        if let Err(e) = editor.host.set_accessible_name(&name) {
            with(|s| error(&s.diag, &format!("licence EDIT annotation: {e}")));
        }
        if visible || editor.revision != revision {
            let family = edit_faces::resolve(parent, "Cascadia Mono", "en");
            let _ = editor
                .host
                .update_family_sized(rect, dpi, 13. + level, &family);
        }
        // SAFETY: owned child, synchronous copies; no RefCell borrow is held.
        unsafe {
            if editor.revision != revision {
                let value = if text.is_empty() { &[0][..] } else { &text };
                let _ = SetWindowTextW(editor.host.hwnd, PCWSTR(value.as_ptr()));
                SendMessageW(editor.host.hwnd, EM_SETSEL, WPARAM(0), LPARAM(0));
                editor.revision = revision;
            }
            // General's native batch may already have hidden this child.
            if visible || GetWindowLongW(editor.host.hwnd, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0 {
                let _ = ShowWindow(
                    editor.host.hwnd,
                    if visible { SW_SHOWNOACTIVATE } else { SW_HIDE },
                );
            }
            if visible && focus {
                let _ = SetFocus(editor.host.hwnd);
            }
        }
    }
    with(|s| s.opensource.native = editor);
}
// SAFETY: native EDIT subclass contract; only Tab is routed back to our owner.
unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_DESTROY {
        uia::annotation::clear(hwnd);
    }
    match msg {
        WM_KEYDOWN if wp.0 == 9 => {
            // SAFETY: query-only modifier state.
            let reverse = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            hub::settings_message(Message::LicenseTab(reverse));
            return LRESULT(0);
        }
        WM_CHAR if wp.0 == 9 => return LRESULT(0),
        WM_NCDESTROY => {
            // SAFETY: removes only the subclass installed by EditHost.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(subclass), id);
            }
        }
        _ => {}
    }
    // SAFETY: unmodified callback arguments to native child implementation.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn licence_edit_preserves_hard_wrapping_and_uses_validated_monospace_candidates() {
        let bits = style().0;
        for flag in [
            ES_READONLY as u32,
            ES_MULTILINE as u32,
            ES_AUTOHSCROLL as u32,
            WS_HSCROLL.0,
            WS_VSCROLL.0,
        ] {
            assert_ne!(bits & flag, 0);
        }
        for lang in ["en", "zh-Hans", "ko"] {
            assert_eq!(
                edit_faces::candidates("Cascadia Mono", lang),
                ["Cascadia Mono", "Consolas"]
            );
        }
    }
}

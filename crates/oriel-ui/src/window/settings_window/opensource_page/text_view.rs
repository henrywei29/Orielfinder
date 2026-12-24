//! M9.9 native control id 319 = read-only multiline licence text.
//! No new WM_APP or timer. All child calls occur outside settings TLS borrows.
use super::*;
use crate::geometry::Rect;
use windows::Win32::UI::Controls::{EM_SETLIMITTEXT, EM_SETSEL};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
pub(in super::super) struct Editor {
    host: edit::EditHost,
    rect: Rect,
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
impl View {
    fn take_native_sync(&mut self, visible: bool, first_frame: bool) -> Option<bool> {
        // Both the Dev hook and the normal loop sync before paint. Keep the
        // request and any Tab focus until the first licence frame is presented.
        if !self.native_sync || first_frame {
            return None;
        }
        self.native_sync = false;
        let focus = std::mem::take(&mut self.focus_text);
        // Never create a hidden child for the temporary loading string.
        (visible || self.native.is_some() || self.text_ready).then_some(visible && focus)
    }
}
pub(in super::super) fn sync() {
    let Some((parent, dpi, level, rect, visible, text, revision, focus, mut editor, name)) =
        with(|s| {
            let visible = s.navigation.page == Page::OpenSource;
            if s.closing || s.hidden_for_exit || s.force_close {
                return None;
            }
            let first = matches!(s.pending_page, Some((Page::OpenSource, _, true)));
            let focus = s.opensource.take_native_sync(visible, first)?;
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
                focus,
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
                    rect,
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
    #[cfg(not(feature = "release"))]
    let mut timing = PageTiming::default();
    if let Some(editor) = &mut editor {
        // Measure only native work, outside the settings state borrow.
        macro_rules! measure {
            ($field:ident, $op:expr) => {{
                #[cfg(not(feature = "release"))]
                let start = Instant::now();
                let result = $op;
                #[cfg(not(feature = "release"))]
                {
                    timing.$field = start.elapsed();
                }
                result
            }};
        }
        if let Err(e) = measure!(license_name, editor.host.set_accessible_name(&name)) {
            with(|s| error(&s.diag, &format!("licence EDIT annotation: {e}")));
        }
        if visible || editor.revision != revision {
            let family = measure!(
                license_resolve,
                edit_faces::resolve(parent, "Cascadia Mono", "en")
            );
            if measure!(
                license_font,
                editor.host.configure_font(dpi, 13. + level, &family)
            )
            .is_ok()
                && editor.rect != rect
            {
                if measure!(license_move, editor.host.update_position(rect, dpi)).is_ok() {
                    editor.rect = rect;
                }
                #[cfg(not(feature = "release"))]
                {
                    timing.license_moves = 1;
                }
            }
        }
        // SAFETY: owned child, synchronous copies; no RefCell borrow is held.
        unsafe {
            if editor.revision != revision {
                let value = if text.is_empty() { &[0][..] } else { &text };
                let _ = measure!(
                    license_text,
                    SetWindowTextW(editor.host.hwnd, PCWSTR(value.as_ptr()))
                );
                SendMessageW(editor.host.hwnd, EM_SETSEL, WPARAM(0), LPARAM(0));
                editor.revision = revision;
            }
            // General's native batch may already have hidden this child.
            let shown = GetWindowLongW(editor.host.hwnd, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0;
            if visible != shown {
                let _ = measure!(
                    license_show,
                    ShowWindow(
                        editor.host.hwnd,
                        if visible { SW_SHOWNOACTIVATE } else { SW_HIDE },
                    )
                );
            }
            if visible && focus {
                let _ = measure!(license_focus, SetFocus(editor.host.hwnd));
            }
        }
    }
    with(|s| {
        s.opensource.native = editor;
        #[cfg(not(feature = "release"))]
        if s.pending_page.is_some() {
            s.timing.license_name += timing.license_name;
            s.timing.license_resolve += timing.license_resolve;
            s.timing.license_font += timing.license_font;
            s.timing.license_move += timing.license_move;
            s.timing.license_text += timing.license_text;
            s.timing.license_show += timing.license_show;
            s.timing.license_focus += timing.license_focus;
            s.timing.license_moves += timing.license_moves;
        } else if visible && !timing.license_show.is_zero() {
            // The first frame's settings_page has already been emitted.
            record(
                &s.diag,
                "opensource_shown",
                &[
                    (
                        "license_show_ms",
                        &format!("{:.3}", timing.license_show.as_secs_f64() * 1000.),
                    ),
                    ("license_moves", &timing.license_moves.to_string()),
                ],
            );
        }
    });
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
    fn first_frame_keeps_tab_until_show_and_navigation_cancels_it() {
        let mut view = View {
            native_sync: true,
            focus_text: true,
            ..Default::default()
        };
        assert_eq!(view.take_native_sync(true, true), None);
        assert_eq!(view.take_native_sync(true, false), Some(true));
        assert_eq!(view.take_native_sync(true, false), None);

        view.native_sync = true;
        view.focus_text = true;
        assert_eq!(view.take_native_sync(true, true), None);
        assert_eq!(view.take_native_sync(false, false), None);
        view.native_sync = true;
        assert_eq!(view.take_native_sync(true, false), Some(false));
    }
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
                edit_faces::candidates("Cascadia Mono", lang, 1252),
                ["Cascadia Mono", "Consolas"]
            );
        }
    }
}

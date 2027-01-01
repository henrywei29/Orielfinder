//! M9.9 native control id 319 = read-only multiline licence text.
//! No new WM_APP or timer. All child calls occur outside settings TLS borrows.
use super::*;
mod wrap;
use crate::geometry::Rect;
use windows::Win32::UI::Controls::{
    EM_GETFIRSTVISIBLELINE, EM_GETRECT, EM_GETSEL, EM_LINEFROMCHAR, EM_LINEINDEX, EM_LINESCROLL,
    EM_SETLIMITTEXT, EM_SETSEL,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
pub(in super::super) struct Editor {
    host: edit::EditHost,
    rect: Rect,
    revision: u64,
    width: i32,
    breaks: wrap::Breaks,
    original: Arc<[u16]>,
}
impl Editor {
    pub(in super::super) fn hwnd(&self) -> HWND {
        self.host.hwnd
    }

    fn update_text(&mut self, source: &Arc<[u16]>, revision: u64, font_changed: bool) {
        let hwnd = self.hwnd();
        let mut bounds = RECT::default();
        // SAFETY: synchronous messages on the owned EDIT, with live stack storage.
        unsafe {
            SendMessageW(
                hwnd,
                EM_GETRECT,
                WPARAM(0),
                LPARAM(&raw mut bounds as isize),
            );
        }
        let width = bounds.right - bounds.left;
        let resize = revision == self.revision;
        if resize && self.width == width && !font_changed {
            return;
        }
        let mut display = Vec::with_capacity(source.len());
        let body = source.strip_suffix(&[0]).unwrap_or(source);
        let breaks = wrap::for_edit(hwnd, width, body, &mut display);
        display.push(0);
        // Preserve the first visible source line and the selection across reflow.
        // SAFETY: this thread owns the EDIT and display remains NUL-terminated.
        unsafe {
            let (selection, top) = if resize {
                let line = SendMessageW(hwnd, EM_GETFIRSTVISIBLELINE, WPARAM(0), LPARAM(0));
                let index = SendMessageW(hwnd, EM_LINEINDEX, WPARAM(line.0 as usize), LPARAM(0));
                let translate = |pos| breaks.display(self.breaks.original(pos));
                (
                    selection(hwnd).map(translate),
                    translate(index.0.max(0) as usize),
                )
            } else {
                ([0, 0], 0)
            };
            if SetWindowTextW(hwnd, PCWSTR(display.as_ptr())).is_err() {
                return;
            }
            SendMessageW(
                hwnd,
                EM_SETSEL,
                WPARAM(selection[0]),
                LPARAM(selection[1] as isize),
            );
            if top > 0 {
                let line = SendMessageW(hwnd, EM_LINEFROMCHAR, WPARAM(top), LPARAM(0));
                let first = SendMessageW(hwnd, EM_GETFIRSTVISIBLELINE, WPARAM(0), LPARAM(0));
                SendMessageW(hwnd, EM_LINESCROLL, WPARAM(0), LPARAM(line.0 - first.0));
            }
        }
        self.revision = revision;
        self.width = width;
        self.breaks = breaks;
        self.original = source.clone();
    }
}

fn selection(hwnd: HWND) -> [usize; 2] {
    let (mut start, mut end) = (0u32, 0u32);
    // SAFETY: EDIT writes both UTF-16 indices before returning.
    unsafe {
        SendMessageW(
            hwnd,
            EM_GETSEL,
            WPARAM(&raw mut start as usize),
            LPARAM(&raw mut end as isize),
        );
    }
    [start as usize, end as usize]
}

fn copy_original(hwnd: HWND) {
    let selected = selection(hwnd);
    let text = with(|s| {
        let editor = s.opensource.native.as_ref()?;
        let [start, end] = selected.map(|i| editor.breaks.original(i));
        let value = editor.original.get(start..end)?;
        (!value.is_empty()).then(|| String::from_utf16_lossy(value))
    });
    if let Some(Some(text)) = text {
        let _ = oriel_shell::clipboard::set_text(hwnd.0 as isize, &text);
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
                    width: 0,
                    breaks: wrap::Breaks::default(),
                    original: Arc::default(),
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
            let font_changed = measure!(
                license_font,
                editor.host.configure_font(dpi, 13. + level, &family)
            );
            if font_changed.is_ok() && editor.rect != rect {
                if measure!(license_move, editor.host.update_position(rect, dpi)).is_ok() {
                    editor.rect = rect;
                }
                #[cfg(not(feature = "release"))]
                {
                    timing.license_moves = 1;
                }
            }
            measure!(
                license_text,
                editor.update_text(&text, revision, font_changed.unwrap_or(false))
            );
        }
        // SAFETY: owned child, synchronous copies; no RefCell borrow is held.
        unsafe {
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
// SAFETY: native EDIT subclass contract. Copy excludes display-only line breaks.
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
        WM_COPY => {
            copy_original(hwnd);
            return LRESULT(0);
        }
        WM_CHAR if wp.0 == 3 => {
            copy_original(hwnd);
            return LRESULT(0);
        }
        // SAFETY: query-only Ctrl+Insert state.
        WM_KEYDOWN if wp.0 == 0x2d && unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 => {
            copy_original(hwnd);
            return LRESULT(0);
        }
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
    fn wrapping_preserves_blocks_and_maps_selections_to_the_original() {
        let original = "  * first second third\r\n\r\nA   B   C   D\r\n    fn demo() { return; }\r\n```\r\nsome long code here\r\n```\r\nNext line";
        let source: Vec<_> = original.encode_utf16().collect();
        let mut display = Vec::new();
        let breaks = wrap::reflow(&source, &mut display, |line, pad| line.len().min(11 - pad));
        let text = String::from_utf16(&display).unwrap();
        assert_eq!(
            text,
            original.replace("first second third", "first \r\n    second \r\n    third")
        );
        assert_eq!(breaks.original(display.len()), source.len());
        let start = text.find("first").unwrap();
        let end = text.find("third").unwrap() + 5;
        assert_eq!(
            &original[breaks.original(start)..breaks.original(end)],
            "first second third"
        );
        for i in 0..=source.len() {
            assert_eq!(breaks.original(breaks.display(i)), i);
        }
    }

    #[test]
    fn indented_licence_prose_wraps_but_code_keeps_its_columns() {
        let source: Vec<_> =
            "     claim that you wrote the original software.\r\n    let value = read_text();"
                .encode_utf16()
                .collect();
        let mut display = Vec::new();
        wrap::reflow(&source, &mut display, |line, pad| line.len().min(21 - pad));
        assert_eq!(
            String::from_utf16(&display).unwrap(),
            "     claim that you \r\n     wrote the \r\n     original \r\n     software.\r\n    let value = read_text();"
        );
    }

    #[test]
    fn aligned_columns_stay_wide_but_sentence_spacing_wraps() {
        let source: Vec<_> = "First.  Second line\r\nName   ID   Version"
            .encode_utf16()
            .collect();
        let mut display = Vec::new();
        wrap::reflow(&source, &mut display, |line, _| line.len().min(9));
        assert_eq!(
            String::from_utf16(&display).unwrap(),
            "First.  \r\nSecond \r\nline\r\nName   ID   Version"
        );
    }

    #[test]
    fn wrapping_keeps_hard_breaks_and_unicode_scalars() {
        let source: Vec<_> = "中文段落😀继续\r\n\r\nA\tB\tC\r\nEnd"
            .encode_utf16()
            .collect();
        let mut display = Vec::new();
        wrap::reflow(&source, &mut display, |line, _| line.len().min(5));
        assert_eq!(
            String::from_utf16(&display).unwrap(),
            "中文段落\r\n😀继续\r\n\r\nA\tB\tC\r\nEnd"
        );
    }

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

//! Native child hosting stays outside the pure controls library and TLS borrows.
use super::*;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

pub(super) struct Editor {
    host: edit::EditHost,
    index: usize,
    page: Page,
    text: String,
}

/// M9.6 uses 309 in the gallery. M9.7 reserves 310/311 for the startup paths.
pub(super) fn control_id(_page: Page, index: usize, id: &str) -> usize {
    match id {
        "general.tab1Path" => 310,
        "general.tab2Path" => 311,
        _ => 300 + index,
    }
}

pub(super) fn sync() {
    let needed = with(|s| {
        std::mem::replace(&mut s.edit_sync, false)
            && (s
                .page()
                .controls
                .iter()
                .any(|c| matches!(c.kind, Kind::TextBox(_)))
                || !s.editors.is_empty())
    })
    .unwrap_or(false);
    if !needed {
        return;
    }
    let Some((parent, dpi, level, family, page, focus, mut editors, specs)) = with(|s| {
        let specs = s
            .page()
            .controls
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let Kind::TextBox(text) = &c.kind else {
                    return None;
                };
                let r = s.combo_anchor(i);
                Some((
                    i,
                    r,
                    text.text.clone(),
                    c.enabled,
                    r[1] >= CAPTION_HEIGHT.get() + 76. && r[3] <= s.height,
                    control_id(s.navigation.page, i, &c.id),
                ))
            })
            .collect::<Vec<_>>();
        (
            s.hwnd,
            s.g.dpi() as u32,
            s.level,
            s.settings
                .string_value("FontFamily")
                .unwrap_or("Segoe UI Variable")
                .to_owned(),
            s.navigation.page,
            s.focus,
            std::mem::take(&mut s.editors),
            specs,
        )
    }) else {
        return;
    };
    let scale = dpi as f32 / 96.;
    let pixels = |r: [f32; 4]| {
        Rect::new(
            (r[0] * scale).round() as i32,
            (r[1] * scale).round() as i32,
            (r[2] * scale).round() as i32,
            (r[3] * scale).round() as i32,
        )
    };
    for (index, outer, text, enabled, visible, native_id) in &specs {
        if *index >= 50 {
            continue;
        }
        let initial = pixels(controls::edit_content_rect(*outer, 14. + level));
        if !editors.iter().any(|e| e.index == *index && e.page == page) {
            let wide: Vec<_> = text.encode_utf16().chain(Some(0)).collect();
            if let Ok(host) = edit::EditHost::create_borderless(
                parent,
                initial,
                dpi,
                &wide,
                *native_id,
                subclass,
                14. + level,
            ) {
                // SAFETY: replace only our subclass's scalar ref-data. It tags blur
                // commits with their originating page even after navigation/hiding.
                unsafe {
                    let tag = ((page as usize + 1) << 16) | index;
                    let _ = SetWindowSubclass(host.hwnd, Some(subclass), 1, tag);
                }
                editors.push(Editor {
                    host,
                    index: *index,
                    page,
                    text: text.clone(),
                });
            }
        }
        if let Some(editor) = editors
            .iter_mut()
            .find(|e| e.index == *index && e.page == page)
        {
            let hwnd = editor.host.hwnd;
            let _ = editor
                .host
                .update_family_sized(initial, dpi, 14. + level, &family);
            // The shared EditHost measures its selected GDI font once per font/DPI
            // change. Keep the child inside the renderer's complete outer border.
            let rect = pixels(controls::edit_content_rect(
                *outer,
                editor.host.line_height() as f32 / scale,
            ));
            let _ = editor.host.update(rect, dpi);
            // SAFETY: owned child, no settings state borrow across reentrant native calls.
            unsafe {
                let _ = EnableWindow(hwnd, *enabled);
                let _ = ShowWindow(hwnd, if *visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
                if editor.text != *text && read_text(hwnd) != *text {
                    let _ = SetWindowTextW(hwnd, &HSTRING::from(text));
                }
                if focus == Focus::Control(*index) && *visible && *enabled && GetFocus() != hwnd {
                    let _ = SetFocus(hwnd);
                }
                let _ = InvalidateRect(hwnd, None, true);
            }
            editor.text.clone_from(text);
        }
    }
    editors.retain(|editor| {
        let keep = editor.page == page && specs.iter().any(|s| s.0 == editor.index);
        if !keep {
            // SAFETY: destroy only this tool's obsolete child.
            unsafe {
                let _ = DestroyWindow(editor.host.hwnd);
            }
        }
        keep
    });
    let edit_focused = editors.iter().any(|e| {
        Some(e.index)
            == match focus {
                Focus::Control(i) => Some(i),
                _ => None,
            }
    });
    if !edit_focused {
        // SAFETY: return focus to our tool, never to another thread's window.
        unsafe {
            if GetFocus() != parent {
                let _ = SetFocus(parent);
            }
        }
    }
    with(|s| s.editors = editors);
}
#[cfg(not(feature = "release"))]
pub(super) fn read_drafts() {
    let editors = with(|s| {
        s.editors
            .iter()
            .map(|e| (e.host.hwnd, e.page, e.index))
            .collect::<Vec<_>>()
    })
    .unwrap_or_default();
    for (hwnd, page, index) in editors {
        let text = read_text(hwnd);
        with(|s| {
            if let Some(c) = s.pages[page as usize]
                .as_mut()
                .and_then(|p| p.controls.get_mut(index))
            {
                if let Kind::TextBox(edit) = &mut c.kind {
                    edit.text = text;
                }
            }
        });
    }
}
#[cfg(not(feature = "release"))]
pub(super) fn editor_hosted(editors: &[Editor], page: Page, index: usize) -> bool {
    editors.iter().any(|e| e.page == page && e.index == index)
}
pub(super) fn focused(editors: &[Editor], page: Page, index: usize) -> bool {
    // SAFETY: query-only focus on this tool's UI thread.
    let focus = unsafe { GetFocus() };
    editors
        .iter()
        .any(|e| e.page == page && e.index == index && e.host.hwnd == focus)
}
fn read_text(hwnd: HWND) -> String {
    // SAFETY: live UI-owned EDIT, bounded output buffer, synchronous reads only.
    unsafe {
        let mut buffer = vec![0u16; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
        let len = GetWindowTextW(hwnd, &mut buffer) as usize;
        String::from_utf16_lossy(&buffer[..len])
    }
}
fn commit(hwnd: HWND, page: Page, index: usize) {
    let text = read_text(hwnd);
    hub::settings_message(Message::EditCommit { page, index, text });
}
unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_KEYDOWN && matches!(wp.0, 13 | 27) && edit::composing(hwnd) {
        // SAFETY: composition Enter/Esc belong to the native EDIT/IME, with the
        // original callback arguments and no settings-state borrow held.
        return unsafe { DefSubclassProc(hwnd, msg, wp, lp) };
    }
    let index = data & 0xffff;
    let page = Page::from_index((data >> 16).saturating_sub(1)).unwrap_or(Page::General);
    match msg {
        WM_SETFOCUS | WM_LBUTTONDOWN => {
            hub::settings_message(Message::EditFocus(page, index, msg == WM_LBUTTONDOWN));
        }
        WM_KEYDOWN if wp.0 == 13 => {
            commit(hwnd, page, index);
            return LRESULT(0);
        }
        WM_KEYDOWN if wp.0 == 27 => {
            if let Some(text) = with(|s| {
                s.pages[page as usize]
                    .as_ref()
                    .and_then(|p| p.controls.get(index))
                    .and_then(|c| {
                        if let Kind::TextBox(t) = &c.kind {
                            Some(t.committed.clone())
                        } else {
                            None
                        }
                    })
            })
            .flatten()
            {
                // SAFETY: own EDIT, committed value copied out of the state borrow.
                unsafe {
                    let _ = SetWindowTextW(hwnd, &HSTRING::from(text));
                }
            }
            hub::settings_message(Message::EditCancel(page, index));
            return LRESULT(0);
        }
        WM_KEYDOWN if wp.0 == 9 => {
            commit(hwnd, page, index);
            // SAFETY: query-only modifier state.
            let reverse = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            hub::settings_message(Message::EditTab(page, reverse));
            return LRESULT(0);
        }
        WM_CHAR if matches!(wp.0, 9 | 13 | 27) => return LRESULT(0),
        WM_KILLFOCUS => commit(hwnd, page, index),
        WM_NCDESTROY => {
            // SAFETY: remove exactly the subclass installed by EditHost.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(subclass), id);
            }
        }
        _ => {}
    }
    // SAFETY: unchanged callback arguments, native EDIT owns remaining input/IME.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

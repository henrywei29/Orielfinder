//! Native child hosting stays outside the pure controls library and TLS borrows.
use super::*;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

pub(super) struct Editor {
    host: edit::EditHost,
    index: usize,
    page: Page,
    text: String,
}

/// M9.6 uses 309 in the gallery. M9.7: 310/311 startup paths. M9.8: 312..318
/// for Red/Orange/Yellow/Green/Blue/Purple/Gray names (Unicode scalar limit on commit).
pub(super) fn control_id(_page: Page, index: usize, id: &str) -> usize {
    match id {
        "general.tab1Path" => 310,
        "general.tab2Path" => 311,
        _ => tag_names::color(id)
            .and_then(|color| oriel_core::tags::COLORS.iter().position(|c| *c == color))
            .map_or(300 + index, |i| 312 + i),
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
    let Some((parent, dpi, level, family, lang, page, focus, mut editors, specs)) = with(|s| {
        let specs = s
            .page()
            .controls
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let Kind::TextBox(text) = &c.kind else {
                    return None;
                };
                if !c.visible {
                    return None;
                }
                let r = s.combo_anchor(i);
                Some((
                    i,
                    r,
                    text.text.clone(),
                    c.enabled,
                    r[1] >= CAPTION_HEIGHT.get() + 76. && r[3] <= s.height,
                    control_id(s.navigation.page, i, &c.id),
                    text.placeholder.clone(),
                    c.data().name,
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
            language::strings().lang().code(),
            s.navigation.page,
            s.focus,
            std::mem::take(&mut s.editors),
            specs,
        )
    }) else {
        return;
    };
    let scale = dpi as f32 / 96.;
    let family = if specs.is_empty() {
        family
    } else {
        edit_faces::resolve(parent, &family, lang)
    };
    let pixels = |r: [f32; 4]| {
        Rect::new(
            (r[0] * scale).round() as i32,
            (r[1] * scale).round() as i32,
            (r[2] * scale).round() as i32,
            (r[3] * scale).round() as i32,
        )
    };
    for (index, outer, text, enabled, visible, native_id, placeholder, name) in &specs {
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
            if let Err(e) = editor.host.set_accessible_name(name) {
                with(|s| error(&s.diag, &format!("settings EDIT annotation: {e}")));
            }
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
                let cue: Vec<_> = placeholder.encode_utf16().chain(Some(0)).collect();
                SendMessageW(
                    hwnd,
                    windows::Win32::UI::Controls::EM_SETCUEBANNER,
                    WPARAM(0),
                    LPARAM(cue.as_ptr() as isize),
                );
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
        let current = editor.page == page && specs.iter().any(|s| s.0 == editor.index);
        // Keep this page's seven EDITs warm across page switches/collapse. No
        // rebuilding fonts or native windows on each visit to Appearance.
        let keep = current || editor.page == Page::Appearance;
        if keep && !current {
            // SAFETY: hidden cached EDIT remains owned by this settings thread.
            unsafe {
                let _ = ShowWindow(editor.host.hwnd, SW_HIDE);
            }
        }
        if !keep {
            // SAFETY: destroy only this tool's obsolete child.
            unsafe {
                let _ = DestroyWindow(editor.host.hwnd);
            }
        }
        keep
    });
    let edit_focused = editors.iter().any(|e| {
        e.page == page
            && specs.iter().any(|s| s.0 == e.index && s.4 && s.3)
            && Some(e.index)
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
pub(super) fn tag_hook(op: &str) -> bool {
    let request = op
        .strip_prefix("tag-name:")
        .map(|s| (s, true))
        .or_else(|| op.strip_prefix("tag-name-draft:").map(|s| (s, false)));
    if let Some((request, commit_now)) = request {
        let Some((color, text)) = request.split_once('=') else {
            return true;
        };
        let Some(color) = oriel_core::tags::parse_color(color) else {
            return true;
        };
        let index = with(|s| {
            if s.navigation.page != Page::Appearance || !s.settings.folder_tags_enabled() {
                return None;
            }
            let index = s
                .page()
                .controls
                .iter()
                .position(|c| tag_names::color(&c.id) == Some(color) && c.visible)?;
            s.focus = Focus::Control(index);
            s.reveal_control(index);
            s.edit_sync = true;
            Some(index)
        })
        .flatten();
        sync();
        if let Some((hwnd, index)) = index.and_then(|index| {
            with(|s| {
                s.editors
                    .iter()
                    .find(|e| e.page == Page::Appearance && e.index == index)
                    .map(|e| (e.host.hwnd, index))
            })
            .flatten()
        }) {
            // SAFETY: this settings thread owns the EDIT. Copy text then use the
            // same commit read/message path as Enter/blur, outside any TLS borrow.
            unsafe {
                let _ = SetWindowTextW(hwnd, &HSTRING::from(text));
            }
            if commit_now {
                commit(hwnd, Page::Appearance, index);
            }
        }
        return true;
    }
    if let Some((color, key)) = op
        .strip_prefix("tag-name-key:")
        .and_then(|s| s.split_once(':'))
    {
        let editor = with(|s| {
            s.editors
                .iter()
                .find(|e| {
                    e.page == Page::Appearance
                        && s.pages[e.page as usize]
                            .as_ref()
                            .and_then(|p| p.controls.get(e.index))
                            .and_then(|c| tag_names::color(&c.id))
                            .is_some_and(|c| c.as_str().eq_ignore_ascii_case(color))
                })
                .map(|e| e.host.hwnd)
        })
        .flatten();
        if let (Some(hwnd), Some(key)) = (
            editor,
            match key {
                "Enter" => Some(13),
                "Escape" | "Esc" => Some(27),
                _ => None,
            },
        ) {
            // SAFETY: posted element key to this tool's native EDIT, no physical input.
            let _ = platform::post_with(hwnd, WM_KEYDOWN, key);
        }
        return true;
    }
    false
}
#[cfg(not(feature = "release"))]
pub(super) fn editor_hosted(editors: &[Editor], page: Page, index: usize) -> bool {
    editors.iter().any(|e| e.page == page && e.index == index)
}
#[cfg(not(feature = "release"))]
pub(super) fn editor_face(editors: &[Editor], page: Page, index: usize) -> &str {
    editors
        .iter()
        .find(|e| e.page == page && e.index == index)
        .map_or("", |e| e.host.font_family())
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
    if msg == WM_DESTROY {
        uia::annotation::clear(hwnd);
    }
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

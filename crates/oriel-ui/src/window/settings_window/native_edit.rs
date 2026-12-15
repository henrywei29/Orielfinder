//! Native child hosting stays outside the pure controls library and TLS borrows.
use super::*;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

pub(super) struct Editor {
    host: edit::EditHost,
    index: usize,
    native_id: usize,
    placement: Option<(Rect, u32, f32, String)>,
    cue: String,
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

// Returning to General can swap the visible licence EDIT for both startup
// paths. Apply the visibility changes in one native update without changing
// z-order or focus. The ordinary ShowWindow path handles a failed batch.
fn apply_visibility(changes: &[(HWND, bool)]) {
    if changes.is_empty() {
        return;
    }
    // SAFETY: these live sibling EDITs belong to the current UI thread. No
    // settings state borrow spans the synchronous window messages.
    unsafe {
        let mut batch = BeginDeferWindowPos(changes.len() as i32);
        for &(hwnd, show) in changes {
            batch = batch.and_then(|handle| {
                let visibility = if show { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
                DeferWindowPos(
                    handle,
                    hwnd,
                    HWND::default(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | visibility,
                )
            });
        }
        if batch.and_then(|handle| EndDeferWindowPos(handle)).is_err() {
            for &(hwnd, show) in changes {
                let _ = ShowWindow(hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
    }
}

fn uncovered(r: [f32; 4], popup: Option<[f32; 4]>) -> bool {
    popup.is_none_or(|p| r[0] >= p[2] || p[0] >= r[2] || r[1] >= p[3] || p[1] >= r[3])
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
    let Some((parent, dpi, level, family, lang, page, focus, mut editors, specs, batch, licence)) =
        with(|s| {
            let popup = s.open_combo().and_then(|i| {
                let Kind::Combo(combo) = &s.page().controls[i].kind else {
                    return None;
                };
                Some(combo.popup(s.combo_anchor(i), [s.width, s.height]))
            });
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
                        r[1] >= CAPTION_HEIGHT.get() + 76.
                            && r[3] <= s.height
                            && uncovered(r, popup),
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
                s.returning_to_general() && s.focus == Focus::Nav,
                s.opensource.native.as_ref().map(|e| e.hwnd()),
            )
        })
    else {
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
    let mut changes = Vec::new();
    let mut visibility = |hwnd: HWND, show: bool| {
        // SAFETY: check WS_VISIBLE on the owned child itself, even if the
        // parent is minimized. Never call ShowWindow under a TLS borrow.
        unsafe {
            if (GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0) == show {
                return;
            }
            if !batch {
                let _ = ShowWindow(hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
            } else {
                changes.push((hwnd, show));
            }
        }
    };
    if batch {
        if let Some(hwnd) = licence {
            visibility(hwnd, false);
        }
    }
    for (index, outer, text, enabled, visible, native_id, placeholder, name) in &specs {
        if *index >= 50 {
            continue;
        }
        let initial = pixels(controls::edit_content_rect(*outer, 14. + level));
        if !editors
            .iter()
            .any(|e| e.native_id == *native_id && e.page == page)
        {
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
                    native_id: *native_id,
                    placement: None,
                    cue: String::new(),
                    page,
                    text: text.clone(),
                });
            }
        }
        if let Some(editor) = editors
            .iter_mut()
            .find(|e| e.native_id == *native_id && e.page == page)
        {
            let moved = editor.index != *index;
            editor.index = *index;
            let hwnd = editor.host.hwnd;
            // SAFETY: refresh the cached child's index after dynamic error rows
            // moved controls; native_id remains the stable 310/311 identity.
            if moved {
                // SAFETY: scalar subclass data belongs to this cached child.
                unsafe {
                    let tag = ((page as usize + 1) << 16) | index;
                    let _ = SetWindowSubclass(hwnd, Some(subclass), 1, tag);
                }
            }
            if let Err(e) = editor.host.set_accessible_name(name) {
                with(|s| error(&s.diag, &format!("settings EDIT annotation: {e}")));
            }
            // Re-show a cached child in place. A DPI, face, level or geometry
            // change still remeasures the font and aligns the final content rect.
            if editor.placement.as_ref().is_none_or(|(rect, d, l, f)| {
                *rect != initial || *d != dpi || *l != level || f != &family
            }) {
                editor.placement = None;
                if editor
                    .host
                    .update_family_sized(initial, dpi, 14. + level, &family)
                    .is_ok()
                {
                    let rect = pixels(controls::edit_content_rect(
                        *outer,
                        editor.host.line_height() as f32 / scale,
                    ));
                    if editor.host.update(rect, dpi).is_ok() {
                        editor.placement = Some((initial, dpi, level, family.clone()));
                    }
                }
            }
            // SAFETY: owned child, no settings state borrow across reentrant native calls.
            unsafe {
                if (GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_DISABLED.0 == 0) != *enabled {
                    let _ = EnableWindow(hwnd, *enabled);
                }
                if editor.cue != *placeholder {
                    let cue: Vec<_> = placeholder.encode_utf16().chain(Some(0)).collect();
                    SendMessageW(
                        hwnd,
                        windows::Win32::UI::Controls::EM_SETCUEBANNER,
                        WPARAM(0),
                        LPARAM(cue.as_ptr() as isize),
                    );
                    editor.cue.clone_from(placeholder);
                }
                visibility(hwnd, *visible);
                if editor.text != *text && read_text(hwnd) != *text {
                    let _ = SetWindowTextW(hwnd, &HSTRING::from(text));
                }
                if focus == Focus::Control(*index) && *visible && *enabled && GetFocus() != hwnd {
                    let _ = SetFocus(hwnd);
                }
                if *visible && !batch {
                    let _ = InvalidateRect(hwnd, None, true);
                }
            }
            editor.text.clone_from(text);
        }
    }
    editors.retain(|editor| {
        let current = editor.page == page && specs.iter().any(|s| s.5 == editor.native_id);
        // Keep startup paths and tag names for the settings lifetime.
        // EditHost reuses fonts until the family, size or DPI changes.
        let keep = current || matches!(editor.page, Page::General | Page::Appearance);
        if keep && !current {
            visibility(editor.host.hwnd, false);
        }
        if !keep {
            // SAFETY: destroy only this tool's obsolete child.
            unsafe {
                let _ = DestroyWindow(editor.host.hwnd);
            }
        }
        keep
    });
    apply_visibility(&changes);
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
            .map(|e| (e.host.hwnd, e.page, e.native_id))
            .collect::<Vec<_>>()
    })
    .unwrap_or_default();
    for (hwnd, page, native_id) in editors {
        let text = read_text(hwnd);
        with(|s| {
            if let Some(c) = s.pages[page as usize].as_mut().and_then(|p| {
                p.controls
                    .iter_mut()
                    .enumerate()
                    .find(|(i, c)| {
                        matches!(c.kind, Kind::TextBox(_))
                            && control_id(page, *i, &c.id) == native_id
                    })
                    .map(|(_, c)| c)
            }) {
                if let Kind::TextBox(edit) = &mut c.kind {
                    edit.text = text;
                }
            }
        });
    }
}
/// Synchronously commits every hosted native EDIT's current text into settings
/// state and `SettingsStore`. Used on whole-process exit when `DestroyWindow`
/// (and therefore `WM_KILLFOCUS` → posted `EditCommit`) is skipped.
pub(super) fn commit_all() {
    let editors = with(|s| {
        s.editors
            .iter()
            .map(|e| (e.host.hwnd, e.page, e.native_id))
            .collect::<Vec<_>>()
    })
    .unwrap_or_default();
    for (hwnd, page, native_id) in editors {
        let text = read_text(hwnd);
        with(|s| {
            let index = s.pages[page as usize].as_ref().and_then(|p| {
                p.controls.iter().enumerate().find_map(|(i, c)| {
                    (matches!(c.kind, Kind::TextBox(_)) && control_id(page, i, &c.id) == native_id)
                        .then_some(i)
                })
            });
            if let Some(index) = index {
                s.commit_edit(page, index, text);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combo_covers_only_intersecting_startup_and_tag_editors_until_closed() {
        let mut ids = vec!["general.tab1Path".to_owned(), "general.tab2Path".to_owned()];
        ids.extend(
            oriel_core::tags::COLORS
                .map(|color| format!("appearance.tags.name.{}", color.as_str())),
        );
        for (i, id) in ids.iter().enumerate() {
            let page = if i < 2 {
                Page::General
            } else {
                Page::Appearance
            };
            assert_eq!(control_id(page, i, id), 310 + i);
            let y = 120. + i as f32 * 35.;
            let rect = [20., y, 260., y + 30.];
            assert!(uncovered(rect, None));
            assert!(!uncovered(rect, Some([200., y - 5., 320., y + 1.])));
            assert!(uncovered(rect, Some([260., y, 310., y + 30.])));
            assert!(uncovered(rect, Some([20., y + 30., 260., y + 100.])));
            assert!(uncovered(rect, None));
        }
    }
}

//! Native child hosting stays outside the pure controls library and TLS borrows.
use super::*;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

pub(super) struct Editor {
    host: edit::EditHost,
    index: usize,
    native_id: usize,
    rect: Rect,
    cue: String,
    help: String,
    page: Page,
    text: String,
}

pub(super) fn edit_help(control: &Control) -> &str {
    match &control.kind {
        Kind::TextBox(text) if text.invalid => control.tooltip_text(),
        _ => "",
    }
}

/// All other boxes: 300 and their position on the page.
const OTHERS: std::ops::Range<usize> = 300..350;
const DOWNLOAD_VALUE: usize = 348;
const DOWNLOAD_PORT: usize = 346;
const DOWNLOAD_SECRET: usize = 347;

/// M9.6 uses 309 in the gallery. M9.7: 310/311 startup paths. M9.8: 312..318
/// for Red/Orange/Yellow/Green/Blue/Purple/Gray names (Unicode scalar limit on commit).
pub(super) fn control_id(_page: Page, index: usize, id: &str) -> usize {
    if let Some(native_id) = pair_list::native_id(id) {
        return native_id;
    }
    match id {
        _ if download_page::editable(id) => DOWNLOAD_VALUE,
        "dl.host" => 349,
        download_page::PROGRAM_PORT => DOWNLOAD_PORT,
        download_page::PROGRAM_SECRET => DOWNLOAD_SECRET,
        "general.tab1Path" => 310,
        "general.tab2Path" => 311,
        _ => tag_names::color(id)
            .and_then(|color| oriel_core::tags::COLORS.iter().position(|c| *c == color))
            .map_or(OTHERS.start + index, |i| 312 + i),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Position {
    rect: Option<Rect>,
    show: Option<bool>,
}

impl Position {
    fn args(self) -> (i32, i32, i32, i32, SET_WINDOW_POS_FLAGS) {
        let mut flags = SWP_NOZORDER | SWP_NOACTIVATE;
        if let Some(show) = self.show {
            flags |= if show { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
        }
        if let Some(r) = self.rect {
            (
                r.left,
                r.top,
                (r.right - r.left).max(0),
                (r.bottom - r.top).max(0),
                flags,
            )
        } else {
            (0, 0, 0, 0, flags | SWP_NOMOVE | SWP_NOSIZE)
        }
    }
}

fn hide_if_visible(changes: &mut Vec<(HWND, Position)>, hwnd: HWND) {
    // SAFETY: check the owned child's own style even if its parent is hidden.
    if unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32 & WS_VISIBLE.0 != 0 {
        changes.push((
            hwnd,
            Position {
                rect: None,
                show: Some(false),
            },
        ));
    }
}

// Move and show in one operation, including the licence/startup EDIT swap.
// The cache must describe applied geometry even if a native call fails.
fn apply_positions(changes: &[(HWND, Position)], editors: &mut [Editor]) {
    if changes.is_empty() {
        return;
    }
    // SAFETY: live sibling EDITs on this thread, no TLS borrow across native
    // messages. A failed DeferWindowPos invalidates the batch handle.
    unsafe {
        let batched = changes.len() > 1
            && (|| -> Result<()> {
                let mut batch = BeginDeferWindowPos(changes.len() as i32)?;
                for &(hwnd, pos) in changes {
                    let (x, y, w, h, flags) = pos.args();
                    batch = DeferWindowPos(batch, hwnd, HWND::default(), x, y, w, h, flags)?;
                }
                EndDeferWindowPos(batch)
            })()
            .is_ok();
        for &(hwnd, pos) in changes {
            if !batched {
                let (x, y, w, h, flags) = pos.args();
                if SetWindowPos(hwnd, HWND::default(), x, y, w, h, flags).is_err() {
                    continue;
                }
            }
            if let Some(rect) = pos.rect {
                if let Some(editor) = editors.iter_mut().find(|e| e.host.hwnd == hwnd) {
                    editor.rect = rect;
                }
            }
        }
    }
}

fn edit_position(
    was_visible: bool,
    visible: bool,
    current: Rect,
    outer: [f32; 4],
    scale: f32,
    line_height: i32,
) -> Option<Position> {
    let show = (was_visible != visible).then_some(visible);
    let rect = visible
        .then(|| {
            let [l, t, r, b] = controls::edit_content_rect(outer, line_height as f32 / scale)
                .map(|v| (v * scale).round() as i32);
            Rect::new(l, t, r, b)
        })
        .filter(|r| *r != current);
    (show.is_some() || rect.is_some()).then_some(Position { rect, show })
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
                        edit_help(c).to_owned(),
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
    let family = if !specs.iter().any(|spec| spec.4) {
        family
    } else {
        edit_faces::resolve(parent, &family, lang)
    };
    let mut changes = Vec::new();
    let mut focus_hwnd = parent;
    let mut select_value = false;
    if batch {
        if let Some(hwnd) = licence {
            hide_if_visible(&mut changes, hwnd);
        }
    }
    for (index, outer, text, enabled, visible, native_id, placeholder, name, help) in &specs {
        if (OTHERS.end..pair_list::FIRST_ID).contains(native_id) {
            continue;
        }
        if !editors
            .iter()
            .any(|e| e.native_id == *native_id && e.page == page)
        {
            // Create hidden. Only measured content bounds are ever shown.
            let initial = Rect::new(0, 0, 0, 0);
            let wide: Vec<_> = text.encode_utf16().chain(Some(0)).collect();
            let style = ES_AUTOHSCROLL
                | if *native_id == DOWNLOAD_SECRET {
                    ES_PASSWORD
                } else {
                    0
                };
            if let Ok(host) = edit::EditHost::create_with_border(
                parent,
                initial,
                dpi,
                &wide,
                *native_id,
                subclass,
                (WINDOW_STYLE(style as u32), 14. + level),
                false,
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
                    rect: initial,
                    cue: String::new(),
                    help: String::new(),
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
            if editor.help != *help {
                match uia::annotation::help(hwnd, help) {
                    Ok(()) => editor.help.clone_from(help),
                    Err(e) => {
                        with(|s| error(&s.diag, &format!("settings EDIT help: {e}")));
                    }
                }
            }
            // SAFETY: the style is read from our own live child on its UI thread.
            let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
            let was_visible = style & WS_VISIBLE.0 != 0;
            let mut changed = false;
            let line = if *visible {
                match editor.host.configure_font(dpi, 14. + level, &family) {
                    Ok(updated) => changed = updated,
                    Err(e) => {
                        with(|s| error(&s.diag, &format!("settings EDIT font: {e}")));
                    }
                }
                editor.host.line_height()
            } else {
                0
            };
            if let Some(pos) =
                edit_position(was_visible, *visible, editor.rect, *outer, scale, line)
            {
                changes.push((hwnd, pos));
            }
            // SAFETY: owned child, no settings state borrow across reentrant native calls.
            unsafe {
                if (style & WS_DISABLED.0 == 0) != *enabled {
                    changed = true;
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
                    changed = true;
                }
                if editor.text != *text && read_text(hwnd) != *text {
                    changed |= SetWindowTextW(hwnd, &HSTRING::from(text)).is_ok();
                }
                if focus == Focus::Control(*index) && *visible && *enabled {
                    focus_hwnd = hwnd;
                    select_value = *native_id == DOWNLOAD_VALUE
                        && with(|s| s.downloads.select_inline()).unwrap_or(false);
                }
                // Window positioning repaints exposed areas. Palette changes
                // independently refresh child colors via appearance::refresh_edits.
                if changed && was_visible && *visible {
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
            hide_if_visible(&mut changes, editor.host.hwnd);
        }
        if !keep {
            // SAFETY: destroy only this tool's obsolete child.
            unsafe {
                let _ = DestroyWindow(editor.host.hwnd);
            }
        }
        keep
    });
    apply_positions(&changes, &mut editors);
    // SAFETY: focus the final, visible child only after the whole sibling batch.
    // Returning to the parent preserves the native WM_KILLFOCUS commit.
    unsafe {
        if GetFocus() != focus_hwnd {
            let _ = SetFocus(focus_hwnd);
        }
    }
    if select_value {
        edit::select(focus_hwnd, 0, -1);
    }
    with(|s| s.editors = editors);
}

pub(super) fn download_changed(wp: WPARAM, lp: LPARAM) {
    if wp.0 & 0xffff != DOWNLOAD_VALUE || wp.0 >> 16 != EN_CHANGE as usize {
        return;
    }
    let hwnd = HWND(lp.0 as _);
    // Only read our live child, never an HWND supplied by an unrelated WM_COMMAND.
    if with(|s| {
        s.editors
            .iter()
            .any(|e| e.host.hwnd == hwnd && e.page == Page::Downloads)
    }) == Some(true)
    {
        let text = read_text(hwnd);
        with(|s| s.downloads.inline_text(&text));
    }
}
pub(super) fn read_drafts() {
    let editors = with(|s| {
        s.editors
            .iter()
            .filter(|e| e.native_id != DOWNLOAD_SECRET)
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
            .filter(|e| {
                e.page != Page::Downloads
                    || !matches!(e.native_id, DOWNLOAD_VALUE | DOWNLOAD_SECRET)
            })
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
pub(super) fn editor_face(editors: &[Editor], page: Page, index: usize) -> String {
    editors
        .iter()
        .find(|e| e.page == page && e.index == index)
        .map_or_else(String::new, |e| e.host.font_family())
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
    // SAFETY: `hwnd` belongs to this subclass. Keep the committed value a mask,
    // and send the replacement only to the download settings handler.
    if page == Page::Downloads && unsafe { GetDlgCtrlID(hwnd) } == DOWNLOAD_SECRET as i32 {
        if let Some((no, current)) = with(|s| {
            let control = s.pages[page as usize].as_ref()?.controls.get(index)?;
            let Kind::TextBox(edit) = &control.kind else {
                return None;
            };
            (control.id == download_page::PROGRAM_SECRET).then(|| (s.no, edit.committed.clone()))
        })
        .flatten()
        {
            if text != current {
                // SAFETY: string is copied synchronously by the native EDIT.
                let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(current)) };
                hub::settings_message(Message::Download(
                    no,
                    download_page::Update::ProgramSecret(oriel_fs::remote::Secret::new(text)),
                ));
            }
        }
        return;
    }
    hub::settings_message(Message::EditCommit { page, index, text });
}
fn finishes_edit(message: u32, key: usize) -> bool {
    message == WM_KILLFOCUS || (message == WM_KEYDOWN && matches!(key, 9 | 13))
}

// The child EDIT receives mouse moves inside the border instead of its parent.
fn edit_tooltip(hwnd: HWND, page: Page, index: usize, leaving: bool) {
    let track = with(|s| {
        if s.navigation.page != page {
            return false;
        }
        if leaving {
            if s.tooltip_pending == Some(index) {
                s.request_tooltip(None);
            }
            return false;
        }
        if s.tooltip_pending != Some(index) && s.control_tooltip(index).is_some() {
            s.request_tooltip(Some(index));
        }
        s.tooltip_pending == Some(index)
    });
    if track == Some(true) {
        let mut event = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            ..Default::default()
        };
        // SAFETY: the notification is for this live EDIT on its owner thread.
        unsafe {
            let _ = TrackMouseEvent(&mut event);
        }
    }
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
    // The inline editor also ends on unchanged Enter. Blur while positioning or
    // destroying a cached child must not commit a newly opened row.
    let inline = page == Page::Downloads
        && (finishes_edit(msg, wp.0) || (msg == WM_KEYDOWN && wp.0 == 27))
        // SAFETY: query the control id of this subclass's own child.
        && unsafe { GetDlgCtrlID(hwnd) } == DOWNLOAD_VALUE as i32;
    if inline {
        if msg == WM_KEYDOWN && wp.0 != 9 {
            with(|s| {
                if wp.0 == 27 {
                    s.cancel_inline();
                } else {
                    s.finish_inline(false);
                }
            });
            return LRESULT(0);
        }
        if msg == WM_KILLFOCUS {
            with(|s| {
                if s.editors.iter().any(|e| e.host.hwnd == hwnd) {
                    s.finish_inline(true);
                }
            });
        }
    } else if finishes_edit(msg, wp.0) {
        commit(hwnd, page, index);
    }
    match msg {
        WM_MOUSEMOVE | WM_MOUSELEAVE if page == Page::Search => {
            edit_tooltip(hwnd, page, index, msg == WM_MOUSELEAVE);
        }
        WM_SETFOCUS | WM_LBUTTONDOWN => {
            hub::settings_message(Message::EditFocus(page, index, msg == WM_LBUTTONDOWN));
        }
        WM_KEYDOWN if wp.0 == 13 => return LRESULT(0),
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
            // SAFETY: query-only modifier state.
            let reverse = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            hub::settings_message(Message::EditTab(page, reverse));
            return LRESULT(0);
        }
        WM_CHAR if matches!(wp.0, 9 | 13 | 27) => return LRESULT(0),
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
    fn edits_finish_on_enter_tab_and_blur_only() {
        for (message, key) in [(WM_KEYDOWN, 13), (WM_KEYDOWN, 9), (WM_KILLFOCUS, 0)] {
            assert!(finishes_edit(message, key));
        }
        for (message, key) in [(WM_KEYDOWN, 27), (WM_CHAR, 13), (WM_KEYDOWN, 65)] {
            assert!(!finishes_edit(message, key));
        }
    }

    #[test]
    fn each_list_has_two_distinct_ids_per_row() {
        for (list, first) in [
            ("windowWeb", 400),
            ("windowCommands", 402),
            ("windowActions", 404),
            ("filters", 406),
        ] {
            for row in [0, 1, 13, 8192] {
                for (column, side) in ["left", "right"].iter().enumerate() {
                    let id = format!("search.{list}.{row}.{side}");
                    assert_eq!(control_id(Page::Search, 17, &id), first + 8 * row + column);
                }
            }
        }
    }

    #[test]
    fn native_pairs_follow_the_painted_boxes_after_scroll_at_each_dpi() {
        use crate::controls::{control_box_rect, Card, PageLayout};
        use oriel_core::web_search::WebSearch;
        let web = <WebSearch as pair_list::Pair>::LIST;
        let pair = web.boxes(0, ["", ""], ["g", "https://google.com/?q={query}"]);
        let mut controls = vec![Control::new("header", "", Kind::Group)];
        controls.extend(pair);
        let mut card = Card::new(0);
        card.rows.extend(web.box_rows(&controls));
        let layout = PageLayout::new(&controls, &[card], &[], 126., 5., 2.);
        for scale in [1., 1.5, 2.] {
            for (control, slot) in controls.iter().zip(&layout.slots).skip(1) {
                let [left, top, right, bottom] = slot.rect;
                let shifted = [left + 250., top - 17.5, right + 250., bottom - 17.5];
                let outer = control_box_rect(control, shifted);
                let origin = Rect::new(0, 0, 0, 0);
                let line = (24. * scale) as i32;
                let position = edit_position(false, true, origin, outer, scale, line).unwrap();
                let [l, t, r, b] = outer.map(|v| (v * scale).round() as i32);
                let rect = position.rect.unwrap();
                assert!(l < rect.left && rect.left < rect.right && rect.right < r);
                assert!(t < rect.top && rect.top < rect.bottom && rect.bottom < b);
                assert!((rect.top + rect.bottom - t - b).abs() <= 1);
            }
        }
    }

    #[test]
    fn scroll_positions_only_visible_edits_at_the_final_line_rect() {
        let outer = [20., 100., 220., 132.];
        let old = Rect::new(28, 80, 212, 98);
        for i in 0..7 {
            let y = 800. + i as f32 * 48.;
            let hidden = [20., y, 220., y + 32.];
            assert_eq!(edit_position(false, false, old, hidden, 1., 18), None);
        }
        assert_eq!(
            edit_position(true, false, old, outer, 1., 18),
            Some(Position {
                rect: None,
                show: Some(false)
            })
        );
        let content = Rect::new(28, 107, 212, 125);
        assert_eq!(
            edit_position(true, true, old, outer, 1., 18),
            Some(Position {
                rect: Some(content),
                show: None
            })
        );
        assert_eq!(edit_position(true, true, content, outer, 1., 18), None);
        assert_eq!(
            edit_position(false, true, old, outer, 1., 18),
            Some(Position {
                rect: Some(content),
                show: Some(true)
            })
        );
    }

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

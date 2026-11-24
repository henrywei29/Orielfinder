use super::*;
use crate::{strings::Strings, theme};
use oriel_preview::PreviewType;
use oriel_render::{TextLayout, TextStyle};

const PAD: f32 = 12.0;
const CARD: f32 = 76.0;
const ROW: f32 = 24.0;
const LABEL: f32 = 72.0;

pub(super) struct Layouts {
    width: f32,
    name: Option<TextLayout>,
    icon: Option<TextLayout>,
    card: Option<TextLayout>,
    count: Option<TextLayout>,
    rows: [Option<(TextLayout, TextLayout)>; 8],
}

impl State {
    fn has_card(&self) -> bool {
        self.result
            .as_ref()
            .is_some_and(|r| !matches!(r.kind(), PreviewType::None | PreviewType::Generic))
    }

    fn rows_top(&self) -> f32 {
        55.0 + if self.has_card() { CARD + PAD } else { 0.0 }
    }

    fn max_scroll(&self) -> f32 {
        let (Some([_, top, _, bottom]), Some(result)) = (self.rect, &self.result) else {
            return 0.0;
        };
        let rows = result
            .values
            .iter()
            .filter(|value| !value.is_empty())
            .count();
        (self.rows_top() + ROW * rows as f32 + PAD - (bottom - top)).max(0.0)
    }

    pub(super) fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    pub(super) fn prepare(&mut self, engine: &TextEngine, strings: &Strings) {
        let Some([left, _, right, _]) = self.rect else {
            return;
        };
        let width = right - left;
        if self.layouts.as_ref().is_some_and(|l| l.width == width) {
            return;
        }
        let shape = |text: &str, width: f32, height: f32, style| {
            let units: Vec<_> = text.encode_utf16().collect();
            engine
                .layout(&units, width.max(1.0), height, style, false)
                .ok()
        };
        let inner = (width - PAD * 2.0).max(1.0);
        let mut layouts = Layouts {
            width,
            name: None,
            icon: None,
            card: None,
            count: None,
            rows: std::array::from_fn(|_| None),
        };
        if let Some(result) = &self.result {
            layouts.name = shape(&result.name, inner - 28.0, 26.0, TextStyle::Name);
            layouts.icon = shape(
                if result.request.target.folder {
                    "\u{e8b7}"
                } else {
                    "\u{e7c3}"
                },
                22.0,
                26.0,
                TextStyle::Icon,
            );
            let kind = strings.preview_type(result.kind());
            if self.has_card() {
                layouts.card = shape(kind, inner - 20.0, 24.0, TextStyle::Name);
                if let Some(count) = result.folder_count {
                    layouts.count = shape(
                        &strings.preview_item_count(count),
                        inner - 20.0,
                        24.0,
                        TextStyle::Secondary,
                    );
                }
            }
            for (i, label) in strings.preview_rows().into_iter().enumerate() {
                let value = &result.values[i];
                if !value.is_empty() {
                    layouts.rows[i] = shape(label, LABEL, ROW, TextStyle::Secondary).zip(shape(
                        value,
                        inner - LABEL,
                        ROW,
                        TextStyle::Name,
                    ));
                }
            }
        } else {
            layouts.name = shape(strings.preview_empty(), inner, 24.0, TextStyle::Message);
            layouts.icon = shape("\u{e8a5}", 42.0, 40.0, TextStyle::EmptyIcon);
        }
        self.layouts = Some(layouts);
    }

    pub(crate) fn draw(&self, frame: &Frame<'_>, strings: &Strings) {
        let Some([left, top, right, bottom]) = self.rect else {
            return;
        };
        let rect = [left, top, right, bottom];
        let px = 1.0 / frame.dpi_scale();
        frame.fill([left - 2.0, top, left, bottom], theme::TOOLBAR);
        frame.fill(rect, theme::SURFACE);
        frame.fill([left, top, left + px, bottom], theme::BORDER);
        frame.clip(rect);
        if let Some(layout) = &self.layouts {
            let text = |layout: &Option<TextLayout>, rect, color| {
                if let Some(layout) = layout {
                    frame.text_layout(layout, rect, color, 1.0);
                }
            };
            if self.result.is_none() {
                let center = (top + bottom) / 2.0;
                let middle = (left + right) / 2.0;
                text(
                    &layout.icon,
                    [middle - 21.0, center - 34.0, middle + 21.0, center + 6.0],
                    theme::TEXT_TERTIARY,
                );
                text(
                    &layout.name,
                    [left + PAD, center + 8.0, right - PAD, center + 32.0],
                    theme::TEXT_TERTIARY,
                );
            } else {
                let y = top - self.scroll;
                let (l, r) = (left + PAD, right - PAD);
                text(
                    &layout.icon,
                    [l, y + PAD, l + 22.0, y + PAD + 26.0],
                    theme::TEXT_TERTIARY,
                );
                text(
                    &layout.name,
                    [l + 28.0, y + PAD, r, y + PAD + 26.0],
                    theme::TEXT,
                );
                self.draw_type_area(frame, layout, [l, y + 42.0, r, y + 42.0 + CARD]);
                let mut row_top = y + self.rows_top();
                frame.fill([l, row_top - 5.0, r, row_top - 5.0 + px], theme::BORDER);
                for (index, row) in layout.rows.iter().enumerate() {
                    let Some((label, value)) = row else { continue };
                    let value_rect = [l + LABEL, row_top, r, row_top + ROW];
                    if self.focused_row == Some(index) {
                        frame.fill(value_rect, theme::SELECTION);
                    }
                    frame.text_layout(
                        label,
                        [l, row_top, l + LABEL, row_top + ROW],
                        theme::TEXT_TERTIARY,
                        1.0,
                    );
                    frame.text_layout(value, value_rect, theme::TEXT, 1.0);
                    row_top += ROW;
                }
            }
        }
        if self.layouts.is_none() && self.result.is_none() {
            // The software first frame already has a DirectWrite format, even
            // when the asynchronous listing hasn't created its text engine.
            use oriel_render::{DisplayList, DrawCmd};
            let y = (top + bottom) * 0.5;
            let x = (left + right) * 0.5;
            frame.outline(
                [x - 15.0, y - 29.0, x + 15.0, y - 5.0],
                theme::TEXT_TERTIARY,
            );
            frame.fill([x + 5.0, y - 29.0, x + 6.0, y - 5.0], theme::TEXT_TERTIARY);
            let label = strings.preview_empty();
            frame.display_list(&DisplayList(vec![DrawCmd::Text {
                origin: [
                    (x - label.chars().count() as f32 * 5.0).max(left + PAD),
                    y + 8.0,
                ],
                text: label.into(),
                size: 13.0,
                color: theme::TEXT_TERTIARY,
            }]));
        }
        if self.cancel.is_some() {
            let w = right - left;
            // SAFETY: reads uptime without I/O or retained pointers.
            let t = (unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } % 900)
                as f32
                / 900.0;
            let x = left + t * (w + 44.0) - 44.0;
            frame.fill([x, top, x + 44.0, top + 2.0], theme::FOCUS);
        }
        frame.unclip();
    }

    // M6.3: replace the placeholder here with a renderer for the result's type.
    fn draw_type_area(&self, frame: &Frame<'_>, layout: &Layouts, rect: [f32; 4]) {
        let Some(card) = &layout.card else { return };
        let [left, top, right, _] = rect;
        frame.fill(rect, theme::ZEBRA);
        frame.text_layout(
            card,
            [left + 10.0, top + 10.0, right - 10.0, top + 34.0],
            theme::TEXT,
            1.0,
        );
        if let Some(count) = &layout.count {
            frame.text_layout(
                count,
                [left + 10.0, top + 35.0, right - 10.0, top + 59.0],
                theme::TEXT_TERTIARY,
                1.0,
            );
        }
    }

    fn row_at(&self, [x, y]: [f32; 2]) -> Option<usize> {
        let [left, top, right, _] = self.rect?;
        if x < left + PAD + LABEL || x >= right - PAD {
            return None;
        }
        let offset = y - (top - self.scroll + self.rows_top());
        if offset < 0.0 {
            return None;
        }
        self.layouts
            .as_ref()?
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.is_some())
            .nth((offset / ROW) as usize)
            .map(|(index, _)| index)
    }

    pub(super) fn value(&self, i: usize) -> Option<&str> {
        self.result
            .as_ref()?
            .values
            .get(i)
            .filter(|s| !s.is_empty())
            .map(String::as_str)
    }
}

#[derive(Clone, Copy)]
pub(in crate::window) struct Drag {
    pub id: PaneId,
    pub x: f32,
    pub width: f32,
}

impl App {
    pub(in crate::window) fn preview_header_hit(&self, point: POINT) -> Option<PaneId> {
        if self.strip_blocked() || popup::is_open() {
            return None;
        }
        let id = self.pane_at(point.x, point.y)?;
        let header = self.ui.bank(self.slot_of(id)).header?;
        (self
            .ui
            .rects
            .get(header.preview)?
            .contains(point.x, point.y)
            && self.ui.tree.get(header.preview)?.enabled)
            .then_some(id)
    }

    fn preview_hit(&self, p: POINT) -> Option<(PaneId, [f32; 2], bool)> {
        if self.strip_blocked() || popup::is_open() {
            return None;
        }
        let id = self.pane_at(p.x, p.y)?;
        if !self.preview_slots().contains(&Some(id)) {
            return None;
        }
        let preview = &self.win.panes.get(id)?.preview;
        let [l, t, r, b] = preview.rect.filter(|_| preview.visible())?;
        let scale = self.g.dpi().max(96.0) / 96.0;
        let [x, y] = [p.x as f32 / scale, p.y as f32 / scale];
        if (l - 2.0..r).contains(&x) && (t..b).contains(&y) {
            Some((id, [x, y], x < l))
        } else {
            None
        }
    }

    pub(in crate::window) fn blur_preview(&mut self) {
        if let Some(pane) = self.win.panes.get_mut(self.win.panes.active_id()) {
            if pane.preview.focused {
                pane.preview.blur();
                changed(self, true);
            }
        }
    }

    pub(in crate::window::preview) fn focus_preview(&mut self, id: PaneId, row: Option<usize>) {
        self.activate_pane(id, false);
        self.ui
            .input
            .focus(&self.ui.tree, Some(self.ui.content), false);
        if let Some(pane) = self.win.panes.get_mut(id) {
            pane.preview.focused = true;
            pane.preview.focused_row = row;
        }
        changed(self, true);
    }

    pub(in crate::window) fn preview_key(&mut self, chord: KeyChord) -> bool {
        if !self.win.active().preview.focused || self.strip_blocked() || popup::is_open() {
            return false;
        }
        match (chord.vk, chord.ctrl, chord.alt, chord.shift) {
            (27 | 32, false, false, false) => {
                self.blur_preview();
                self.ui
                    .input
                    .focus(&self.ui.tree, Some(self.ui.content), true);
                self.with_pane(|pane, ctx| {
                    if !pane.browse_key(ctx, chord) && chord.vk == 32 {
                        pane.list_character(ctx, usize::from(chord.vk));
                    }
                });
                true
            }
            (67, true, false, false) => {
                self.copy_preview();
                true
            }
            (38 | 40 | 33 | 34, false, false, false) => {
                let direction = if matches!(chord.vk, 38 | 33) {
                    -1.0
                } else {
                    1.0
                };
                let p = &mut self.win.active_mut().preview;
                let step = if matches!(chord.vk, 33 | 34) {
                    p.rect.map_or(0.0, |r| r[3] - r[1])
                } else {
                    ROW
                };
                p.scroll += direction * step;
                p.clamp_scroll();
                changed(self, true);
                true
            }
            _ => {
                // Preserve window shortcuts and leave the panel when they change focus.
                if matches!(chord.vk, 9 | 117)
                    || self.ui.command(chord).is_some_and(|cmd| {
                        matches!(cmd, Command::FocusPath | Command::FocusContent)
                    })
                {
                    self.blur_preview();
                    false
                } else {
                    self.ui
                        .command(chord)
                        .is_none_or(|cmd| cmd.text_sensitive() || cmd == Command::Rename)
                }
            }
        }
    }

    pub(in crate::window::preview) fn copy_preview(&mut self) -> bool {
        let pane = self.win.active();
        let preview = &pane.preview;
        let Some(value) = preview
            .focused_row
            .filter(|_| preview.focused)
            .and_then(|index| preview.value(index))
        else {
            return false;
        };
        match oriel_shell::clipboard::set_text(self.hwnd.0 as isize, value) {
            Ok(_) => true,
            Err(e) => {
                error(&self.diag, &format!("preview copy: {e}"));
                false
            }
        }
    }

    pub(in crate::window) fn preview_wheel(
        &mut self,
        point: POINT,
        input: super::super::client::WheelInput,
    ) -> bool {
        let Some((id, _, _)) = self.preview_hit(point) else {
            return false;
        };
        if !input.horizontal && !input.ctrl {
            if let Some(pane) = self.win.panes.get_mut(id) {
                pane.preview.scroll -= f32::from(input.delta) * 0.5;
                pane.preview.clamp_scroll();
            }
            changed(self, true);
        }
        true
    }
}

pub(in crate::window) fn message(hwnd: HWND, msg: u32, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_SETCURSOR if lp.0 as u16 == HTCLIENT as u16 => {
            let grip = with_app(|a| a.win.preview_drag.is_some()).unwrap_or(false) || {
                let mut point = POINT::default();
                // SAFETY: query-only cursor and coordinate conversion.
                (unsafe {
                    GetCursorPos(&mut point).is_ok() && ScreenToClient(hwnd, &mut point).as_bool()
                }) && with_app(|a| a.preview_hit(point).is_some_and(|(_, _, grip)| grip))
                    .unwrap_or(false)
            };
            if !grip {
                return None;
            }
            // SAFETY: system-owned cursor.
            unsafe {
                SetCursor(LoadCursorW(None, IDC_SIZEWE).ok()?);
            }
            Some(LRESULT(1))
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let point = screen_point(lp);
            // SAFETY: read-only capture query; leave a list gesture with its owner.
            if unsafe { GetCapture() } == hwnd {
                return None;
            }
            if let Some(id) = with_app(|a| a.preview_header_hit(point)).flatten() {
                rename::finish(false, false);
                with_app(|a| a.win.preview_header_press = Some(id));
                // SAFETY: own HWND, App borrow released before capture can re-enter.
                unsafe {
                    SetCapture(hwnd);
                }
                if unsafe { GetCapture() } != hwnd {
                    with_app(|a| a.win.preview_header_press = None);
                }
                return Some(LRESULT(0));
            }
            let (id, dip, grip) = with_app(|a| a.preview_hit(point)).flatten()?;
            rename::finish(false, false);
            with_app(|a| {
                let pane = a.win.panes.get(id)?;
                if grip {
                    let [left, _, right, _] = pane.preview.rect?;
                    a.win.preview_drag = Some(Drag {
                        id,
                        x: dip[0],
                        width: right - left,
                    });
                    a.activate_pane(id, false);
                } else {
                    a.focus_preview(id, pane.preview.row_at(dip));
                }
                Some(())
            });
            sync_focus(false);
            if grip {
                // SAFETY: own HWND and no active App borrow across capture change.
                unsafe {
                    SetCapture(hwnd);
                }
                if unsafe { GetCapture() } != hwnd {
                    with_app(|a| a.win.preview_drag = None);
                }
            } else {
                // SAFETY: move focus from a hosted EDIT to our own client area.
                edit::focus(hwnd, false);
            }
            Some(LRESULT(0))
        }
        WM_MOUSEMOVE => {
            let drag = with_app(|a| {
                let drag = a.win.preview_drag?;
                let x = screen_point(lp).x as f32 / (a.g.dpi().max(96.0) / 96.0);
                a.resize_preview(drag.id, drag.width + drag.x - x);
                Some(())
            })
            .flatten();
            if drag.is_some() || with_app(|a| a.win.preview_header_press.is_some()).unwrap_or(false)
            {
                Some(LRESULT(0))
            } else {
                None
            }
        }
        WM_LBUTTONUP => {
            let handled = with_app(|a| {
                if let Some(id) = a.win.preview_header_press.take() {
                    if a.preview_header_hit(screen_point(lp)) == Some(id) {
                        a.toggle_preview(id);
                    }
                    true
                } else if let Some(drag) = a.win.preview_drag.take() {
                    let x = screen_point(lp).x as f32 / (a.g.dpi().max(96.0) / 96.0);
                    a.resize_preview(drag.id, drag.width + drag.x - x);
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if handled {
                // SAFETY: outside the App borrow. Release only our own capture.
                unsafe {
                    if GetCapture() == hwnd {
                        let _ = ReleaseCapture();
                    }
                }
                Some(LRESULT(0))
            } else {
                None
            }
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            with_app(|a| {
                a.win.preview_drag = None;
                a.win.preview_header_press = None;
            });
            None
        }
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            let hit = with_app(|a| {
                if msg == WM_CONTEXTMENU {
                    return (lp.0 == -1 && a.win.active().preview.focused)
                        .then(|| (a.win.panes.active_id(), a.win.active().preview.focused_row));
                }
                let (id, point, _) = a.preview_hit(screen_point(lp))?;
                Some((id, a.win.panes.get(id)?.preview.row_at(point)))
            })
            .flatten();
            let (id, row) = hit?;
            rename::finish(false, false);
            let label = with_app(|a| {
                a.focus_preview(id, row);
                a.win.active().model.strings.preview_copy()
            })?;
            sync_focus(false);
            edit::focus(hwnd, false);
            if row.is_some() {
                let mut p = screen_point(lp);
                let label: Vec<_> = label.encode_utf16().chain(Some(0)).collect();
                // SAFETY: a menu owned exclusively by this call; popup can re-enter,
                // so it must run after releasing App.
                unsafe {
                    if msg == WM_CONTEXTMENU {
                        let _ = GetCursorPos(&mut p);
                    } else {
                        let _ = ClientToScreen(hwnd, &mut p);
                    }
                    if let Ok(menu) = CreatePopupMenu() {
                        let _ = AppendMenuW(menu, MF_STRING, 1, PCWSTR(label.as_ptr()));
                        let picked = TrackPopupMenu(
                            menu,
                            TPM_RETURNCMD | TPM_RIGHTBUTTON,
                            p.x,
                            p.y,
                            0,
                            hwnd,
                            None,
                        );
                        let _ = DestroyMenu(menu);
                        if picked.0 == 1 {
                            with_app(|a| a.copy_preview());
                        }
                    }
                }
            }
            Some(LRESULT(0))
        }
        _ => None,
    }
}

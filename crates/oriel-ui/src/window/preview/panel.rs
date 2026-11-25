use super::*;
use crate::{strings::Strings, theme};
use oriel_preview::PreviewType;
use oriel_render::{TextLayout, TextStyle};

const PAD: f32 = 12.0;
const CARD: f32 = 76.0;
const ROW: f32 = 24.0;
const LABEL: f32 = 72.0;
const HASH_HEIGHT: f32 = 68.0;

pub(super) struct Layouts {
    width: f32,
    name: Option<TextLayout>,
    icon: Option<TextLayout>,
    card: Option<TextLayout>,
    count: Option<TextLayout>,
    rows: [Option<(TextLayout, TextLayout)>; 9],
    hash: Option<(TextLayout, TextLayout)>,
    hash_icons: Option<(TextLayout, TextLayout)>,
}

impl State {
    fn has_card(&self) -> bool {
        self.result.as_ref().is_some_and(|r| {
            !matches!(r.kind(), PreviewType::None | PreviewType::Generic)
                && !matches!(r.payload, Payload::Blank)
        })
    }

    fn row_height(&self) -> f32 {
        self.result.as_ref().map_or(0.0, |r| {
            r.values.iter().filter(|value| !value.is_empty()).count() as f32 * ROW
        })
    }

    /// Space above the metadata table (and hash block) for the type area.
    fn available_height(&self, rect: [f32; 4]) -> f32 {
        let hash = self.result.as_ref().is_some_and(|r| r.hash.visible());
        rect[3]
            - rect[1]
            - 55.0
            - PAD * 2.0
            - self.row_height()
            - if hash { HASH_HEIGHT } else { 0.0 }
    }

    fn card_height(&self) -> f32 {
        if !self.has_card() {
            return 0.0;
        }
        let Some(rect) = self.rect else {
            return CARD;
        };
        match self.result.as_ref().map(|r| &r.payload) {
            Some(Payload::Image(_)) => self.image_card_height(self.available_height(rect)),
            Some(Payload::Media(media)) => self.player.as_ref().map_or(CARD, |player| {
                player.card_height(media, rect[2] - rect[0] - 2.0 * PAD)
            }),
            Some(Payload::Font(_)) => self.font.as_ref().map_or(CARD, |font| font.height),
            Some(payload) if payload.document().is_some() => {
                self.available_height(rect).clamp(84.0, 640.0)
            }
            _ => CARD,
        }
    }

    fn rows_top(&self) -> f32 {
        55.0 + if self.has_card() {
            self.card_height() + PAD
        } else {
            0.0
        }
    }

    pub(super) fn type_rect(&self) -> Option<[f32; 4]> {
        let [left, top, right, _] = self.rect?;
        let height = self.card_height();
        let y = top - self.scroll + 42.0;
        (height > 0.0).then_some([left + PAD, y, right - PAD, y + height])
    }

    fn hash_top(&self) -> f32 {
        self.rows_top() + self.row_height() + PAD
    }

    fn hash_button(&self) -> Option<[f32; 4]> {
        if !matches!(self.result.as_ref()?.hash, HashState::Done(_)) {
            return None;
        }
        let [_, top, right, _] = self.rect?;
        let x = right - PAD;
        let y = top - self.scroll + self.hash_top() + 21.0;
        Some([x - 28.0, y, x, y + 28.0])
    }

    fn max_scroll(&self) -> f32 {
        let (Some([_, top, _, bottom]), Some(result)) = (self.rect, &self.result) else {
            return 0.0;
        };
        let hash = if result.hash.visible() {
            HASH_HEIGHT
        } else {
            0.0
        };
        (self.rows_top() + self.row_height() + PAD + hash - (bottom - top)).max(0.0)
    }

    pub(super) fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    pub(super) fn prepare(&mut self, engine: &TextEngine, strings: &Strings) {
        let Some([left, _, right, _]) = self.rect else {
            return;
        };
        let width = right - left;
        self.prepare_font(engine, strings, width);
        self.clamp_scroll();
        self.prepare_viewport(engine);
        self.sync_image_view();
        self.prepare_image_labels(engine, strings);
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
            hash: None,
            hash_icons: None,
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
                if let Some(info) = match &result.payload {
                    Payload::Font(font) => font.info.as_ref(),
                    _ => None,
                } {
                    let family = if info.faces > 1 {
                        format!("{} ({})", info.family, info.faces)
                    } else {
                        info.family.clone()
                    };
                    layouts.count = shape(&family, inner - 20.0, 24.0, TextStyle::Secondary);
                } else if result.kind() == PreviewType::Font {
                    layouts.count = shape(&result.name, inner - 20.0, 24.0, TextStyle::Secondary);
                } else if let Some(count) = result.folder_count {
                    layouts.count = shape(
                        &strings.preview_item_count(count),
                        inner - 20.0,
                        24.0,
                        TextStyle::Secondary,
                    );
                }
            }
            let hash_value = match &result.hash {
                HashState::Running => Some(strings.preview_hash_calculating()),
                HashState::TooLarge => Some("> 100 MB"),
                HashState::Done(value) => Some(value.as_str()),
                _ => None,
            };
            if let Some(value) = hash_value {
                let has_button = matches!(result.hash, HashState::Done(_));
                let body_width = if has_button { inner - 33.0 } else { inner };
                let units: Vec<_> = value.encode_utf16().collect();
                layouts.hash = shape("SHA256", inner, 20.0, TextStyle::Strong)
                    .zip(engine.preview_layout(&units, body_width, true, true).ok());
                if has_button {
                    layouts.hash_icons = shape("\u{e8c8}", 28.0, 28.0, TextStyle::Icon).zip(shape(
                        "\u{e73e}",
                        28.0,
                        28.0,
                        TextStyle::Icon,
                    ));
                    if let Some((copy, check)) = &layouts.hash_icons {
                        let _ = copy.center();
                        let _ = check.center();
                    }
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
            } else if let Some(result) = &self.result {
                let y = top - self.scroll;
                let (l, r) = (left + PAD, right - PAD);
                let icon_top = y + PAD + 5.0;
                if let Some(icon) = &result.icon {
                    frame.bitmap(
                        [l, icon_top, l + 16.0, icon_top + 16.0],
                        icon.width,
                        icon.height,
                        icon.stride,
                        &icon.pixels,
                        1.0,
                    );
                } else {
                    text(
                        &layout.icon,
                        [l, y + PAD, l + 22.0, y + PAD + 26.0],
                        theme::TEXT_TERTIARY,
                    );
                }
                text(
                    &layout.name,
                    [l + 28.0, y + PAD, r, y + PAD + 26.0],
                    theme::TEXT,
                );
                if let Some(rect) = self
                    .type_rect()
                    .filter(|rect| rect[1] < bottom && rect[3] > top)
                {
                    self.draw_type_area(frame, layout, &result.payload, rect);
                }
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
                if let Some((label, value)) = &layout.hash {
                    let y = y + self.hash_top();
                    frame.text_layout(label, [l, y, r, y + 20.0], theme::TEXT_TERTIARY, 1.0);
                    frame.text_layout(value, [l, y + 23.0, r, y + HASH_HEIGHT], theme::TEXT, 1.0);
                    if let Some((copy, check)) = &layout.hash_icons {
                        if let Some(button) = self.hash_button() {
                            frame.rounded_fill(button, 4.0, theme::BUTTON);
                            frame.text_layout(
                                if self.hash_copied_until.is_some() {
                                    check
                                } else {
                                    copy
                                },
                                button,
                                theme::TEXT,
                                1.0,
                            );
                        }
                    }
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
        if self.cancel.is_some() && self.result.is_none() {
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

    fn draw_type_area(
        &self,
        frame: &Frame<'_>,
        layout: &Layouts,
        payload: &Payload,
        rect: [f32; 4],
    ) {
        if payload.document().is_some() {
            self.draw_viewport(frame, payload, rect);
            return;
        }
        match payload {
            Payload::Image(_) => return self.draw_image(frame, rect),
            Payload::Font(_) if self.font.is_some() => return self.draw_font(frame, rect),
            Payload::Media(media) => {
                if let Some(player) = &self.player {
                    player.draw(frame, media, rect);
                }
                return;
            }
            _ => (),
        }
        let Some(card) = &layout.card else { return };
        let [left, top, right, _] = rect;
        frame.rounded_fill(rect, 8.0, theme::ZEBRA);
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
            pane.preview.text_focused = false;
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
            (65, true, false, false) if self.win.active().preview.text_focused => {
                self.win.active_mut().preview.select_text_all();
                changed(self, true);
                true
            }
            (67, true, false, false) => {
                self.copy_preview();
                true
            }
            (37..=40 | 33 | 34, false, false, false) => {
                let direction = if matches!(chord.vk, 37 | 38 | 33) {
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
                let horizontal = matches!(chord.vk, 37 | 39);
                if (p.focused_row.is_some() || !p.card_scroll(direction * step, horizontal))
                    && !horizontal
                {
                    p.scroll += direction * step;
                    p.clamp_scroll();
                }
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
        let selected = preview.selected_text();
        let Some(value) = selected.as_deref().or_else(|| {
            preview
                .focused_row
                .filter(|_| preview.focused)
                .and_then(|index| preview.value(index))
        }) else {
            return false;
        };
        self.copy_preview_value(value)
    }

    fn copy_preview_value(&self, value: &str) -> bool {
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
        let Some((id, point, _)) = self.preview_hit(point) else {
            return false;
        };
        // SAFETY: plain key-state queries on this UI thread.
        let modifiers =
            unsafe { [VK_CONTROL, VK_MENU, VK_SHIFT].map(|key| GetKeyState(i32::from(key.0)) < 0) };
        if self.preview_wheel_zoom(id, point, input.delta, modifiers) {
            return true;
        }
        if let Some(pane) = self.win.panes.get_mut(id) {
            let p = &mut pane.preview;
            let amount = -f32::from(input.delta) * 0.5;
            let within = p.type_rect().is_some_and(|rect| inside(rect, point));
            if !(within && p.card_scroll(amount, input.horizontal)) && !input.horizontal {
                p.scroll += amount;
                p.clamp_scroll();
            }
        }
        changed(self, true);
        true
    }

    pub(super) fn copy_preview_hash(&mut self, id: PaneId) -> bool {
        let Some(pane) = self.win.panes.get(id) else {
            return false;
        };
        let Some(worker::PreviewResult {
            hash: HashState::Done(value),
            ..
        }) = &pane.preview.result
        else {
            return false;
        };
        if !self.copy_preview_value(value) {
            return false;
        }
        let deadline = self.preview_now() + 1_500;
        if let Some(pane) = self.win.panes.get_mut(id) {
            pane.preview.hash_copied_until = Some(deadline);
        }
        self.preview_hash_tick();
        changed(self, true);
        true
    }

    pub(in crate::window) fn preview_hash_tick(&mut self) {
        platform::kill_timer(self.hwnd, TIMER_HASH_COPY);
        let now = self.preview_now();
        let mut repaint = false;
        let mut next = None;
        for id in self.win.preview_slots.into_iter().flatten() {
            if let Some(pane) = self.win.panes.get_mut(id) {
                if let Some(expiry) = pane.preview.hash_copied_until {
                    if expiry <= now {
                        pane.preview.hash_copied_until = None;
                        repaint = true;
                    } else {
                        next = Some(next.map_or(expiry, |other: u64| other.min(expiry)));
                    }
                }
            }
        }
        if let Some(next) = next {
            platform::set_timer(self.hwnd, TIMER_HASH_COPY, (next - now) as u32);
        }
        changed(self, repaint);
    }

    fn preview_drag_text(&mut self, id: PaneId, point: POINT) {
        let scale = self.g.dpi().max(96.0) / 96.0;
        let dip = [point.x as f32 / scale, point.y as f32 / scale];
        if let Some(pane) = self.win.panes.get_mut(id) {
            let p = &mut pane.preview;
            if let (Some((start, _)), Some(end)) = (p.viewport.selection, p.text_position(dip)) {
                p.viewport.selection = Some((start, end));
                if let Some(rect) = p.type_rect() {
                    let outside = dip[1] - dip[1].clamp(rect[1], rect[3]);
                    p.card_scroll(outside.clamp(-64.0, 64.0), false);
                }
                changed(self, true);
            }
        }
    }
}

pub(super) fn inside([left, top, right, bottom]: [f32; 4], [x, y]: [f32; 2]) -> bool {
    (left..right).contains(&x) && (top..bottom).contains(&y)
}

pub(in crate::window) fn message(hwnd: HWND, msg: u32, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_SETCURSOR if lp.0 as u16 == HTCLIENT as u16 => {
            let cursor = if with_app(|a| a.win.preview_drag.is_some()).unwrap_or(false) {
                Some(IDC_SIZEWE)
            } else {
                let mut point = POINT::default();
                // SAFETY: query-only cursor and coordinate conversion.
                let valid = unsafe {
                    GetCursorPos(&mut point).is_ok() && ScreenToClient(hwnd, &mut point).as_bool()
                };
                valid
                    .then(|| {
                        with_app(|a| {
                            let (id, dip, grip) = a.preview_hit(point)?;
                            if grip {
                                Some(IDC_SIZEWE)
                            } else {
                                a.win
                                    .panes
                                    .get(id)?
                                    .preview
                                    .media_hit(dip)
                                    .map(|_| IDC_HAND)
                            }
                        })
                        .flatten()
                    })
                    .flatten()
            }?;
            // SAFETY: system-owned cursor.
            unsafe {
                SetCursor(LoadCursorW(None, cursor).ok()?);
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
            let select = with_app(|a| {
                let pane = a.win.panes.get(id)?;
                if grip {
                    let [left, _, right, _] = pane.preview.rect?;
                    a.win.preview_drag = Some(Drag {
                        id,
                        x: dip[0],
                        width: right - left,
                    });
                    a.activate_pane(id, false);
                    return Some(false);
                }
                let preview = &pane.preview;
                if let Some(action) = preview.media_hit(dip) {
                    a.focus_preview(id, None);
                    a.preview_media_action(id, action);
                    return Some(false);
                }
                if let Some(action) = preview.image_button_at(dip) {
                    a.focus_preview(id, None);
                    a.preview_zoom(id, action, None);
                    return Some(false);
                }
                let hash = preview.hash_button().is_some_and(|rect| inside(rect, dip));
                let index = preview
                    .type_rect()
                    .filter(|rect| inside(*rect, dip))
                    .and_then(|_| preview.text_position(dip));
                a.focus_preview(id, preview.row_at(dip));
                if hash {
                    a.copy_preview_hash(id);
                }
                if let Some(index) = index {
                    let p = &mut a.win.active_mut().preview;
                    p.text_focused = true;
                    p.viewport.selection = Some((index, index));
                    a.win.preview_selection_drag = Some(id);
                }
                Some(index.is_some())
            })
            .flatten()
            .unwrap_or(false);
            sync_focus(false);
            if select || !grip {
                edit::focus(hwnd, false);
            }
            if grip || select {
                // SAFETY: own HWND and no active App borrow across capture change.
                unsafe {
                    SetCapture(hwnd);
                }
                if unsafe { GetCapture() } != hwnd {
                    with_app(|a| {
                        a.win.preview_drag = None;
                        a.win.preview_selection_drag = None;
                    });
                }
            }
            Some(LRESULT(0))
        }
        WM_MBUTTONDOWN => {
            let point = screen_point(lp);
            let panning = with_app(|a| {
                let (id, dip, grip) = a.preview_hit(point)?;
                let pane = a.win.panes.get(id)?;
                (!grip && pane.preview.in_image(dip)).then(|| {
                    a.win.preview_pan = Some((id, dip));
                })
            })
            .flatten();
            panning?;
            // SAFETY: own HWND, no App borrow across the capture change.
            unsafe {
                SetCapture(hwnd);
            }
            if unsafe { GetCapture() } != hwnd {
                with_app(|a| a.win.preview_pan = None);
            }
            Some(LRESULT(0))
        }
        WM_MBUTTONUP => {
            let panning = with_app(|a| a.win.preview_pan.take().is_some()).unwrap_or(false);
            if !panning {
                return None;
            }
            // SAFETY: outside the App borrow. Release only our own capture.
            unsafe {
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
            Some(LRESULT(0))
        }
        WM_MOUSEMOVE if with_app(|a| a.win.preview_pan.is_some()).unwrap_or(false) => {
            with_app(|a| {
                let (id, last) = a.win.preview_pan?;
                let scale = a.g.dpi().max(96.0) / 96.0;
                let point = screen_point(lp);
                let dip = [point.x as f32 / scale, point.y as f32 / scale];
                a.win.preview_pan = Some((id, dip));
                a.preview_pan(id, [dip[0] - last[0], dip[1] - last[1]]);
                Some(())
            });
            Some(LRESULT(0))
        }
        WM_MOUSEMOVE => {
            let drag = with_app(|a| {
                if let Some(id) = a.win.preview_selection_drag {
                    a.preview_drag_text(id, screen_point(lp));
                    return Some(());
                }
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
                } else if let Some(id) = a.win.preview_selection_drag.take() {
                    a.preview_drag_text(id, screen_point(lp));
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
                a.win.preview_pan = None;
                a.win.preview_drag = None;
                a.win.preview_selection_drag = None;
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

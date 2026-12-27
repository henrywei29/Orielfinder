use super::actions::Act;
use super::*;
use oriel_preview::{
    panel::{overflow, Axis, Scroll},
    quicklook::FolderSize,
};
use oriel_render::{TextLayout, TextStyle};

#[path = "document.rs"]
mod document;
pub(super) use document::Document;

const CAPTION: f32 = 32.0;
const INFO_BAR: f32 = 70.0;
const ACTION_SIZE: f32 = 30.0;
const ACTION_STEP: f32 = 34.0;
const TOAST_WIDTH: f32 = 360.0;
const BUTTON_SIDE: f32 = 36.0;

pub(super) use crate::theme::viewer::QuickLookPalette as Palette;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Button {
    Close,
    Previous,
    Next,
    Action(Act),
    RetryOffice,
    /// "Show in folder" on the export toast (PR-29).
    Reveal,
}

impl Button {
    fn hit(self, enabled: bool, rect: [f32; 4], point: [f32; 2]) -> bool {
        (enabled || matches!(self, Self::Action(_))) && panel::inside(rect, point)
    }
}

pub(super) struct Chrome {
    title: Option<TextLayout>,
    name: Option<TextLayout>,
    metadata: Option<TextLayout>,
    count: Option<TextLayout>,
    placeholder: Option<TextLayout>,
    office: Option<office::Card>,
    icon: Option<TextLayout>,
    glyphs: Vec<(Act, Option<TextLayout>)>,
    toast: Option<TextLayout>,
    /// Reveal button label when the toast is an export result (PR-29).
    reveal: Option<TextLayout>,
    /// "Recognizing text…" over an image (M6.9).
    ocr_status: Option<TextLayout>,
    folder_details: Option<TextLayout>,
    folder_type: Option<TextLayout>,
    folder_date: Option<TextLayout>,
}

impl Window {
    pub(super) fn size(&self) -> [f32; 2] {
        let (width, height) = client_size(self.hwnd);
        let dip = 96.0 / self.gfx.dpi();
        [width as f32 * dip, height as f32 * dip]
    }

    pub(super) fn content(&self) -> [f32; 4] {
        let [w, h] = self.size();
        let margin = if self.selection.siblings.show_buttons() {
            BUTTON_SIDE + 8.0
        } else {
            8.0
        };
        [
            margin,
            CAPTION + 4.0,
            (w - margin).max(margin + 1.0),
            (h - INFO_BAR
                - if matches!(self.kind(), PreviewType::Pdf | PreviewType::Office) {
                    26.0
                } else {
                    0.0
                })
            .max(CAPTION + 5.0),
        ]
    }

    pub(super) fn title(&self) -> String {
        if let Some(loc) = oriel_core::location::archive_location(&self.selection.target.path) {
            return self.strings.quick_look_title_with_name(&loc.display_text());
        }
        self.strings
            .quick_look_title_with_name(&rules::title_name(&self.name()))
    }

    pub(super) fn name(&self) -> std::borrow::Cow<'_, str> {
        let path = &self.selection.target.path;
        path.file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
    }

    pub(super) fn button_rect(&self, button: Button) -> [f32; 4] {
        let [width, height] = self.size();
        let content = self.content();
        let top = (content[1] + content[3] - 60.0) * 0.5;
        match button {
            Button::Close => {
                let (w, h) = client_size(self.hwnd);
                let r = tool::quick_look_caption(w, h, self.gfx.dpi() as u32).buttons[2];
                let dip = 96.0 / self.gfx.dpi();
                [
                    r.left as f32 * dip,
                    0.0,
                    r.right as f32 * dip,
                    r.bottom as f32 * dip,
                ]
            }
            Button::Previous => [0.0, top, BUTTON_SIDE, top + 60.0],
            Button::Next => [width - BUTTON_SIDE, top, width, top + 60.0],
            Button::Action(act) => self.action_rect(act, height),
            Button::RetryOffice => self
                .chrome
                .as_ref()
                .and_then(|chrome| chrome.office.as_ref()?.retry_rect(content))
                .unwrap_or_default(),
            Button::Reveal => self
                .chrome
                .as_ref()
                .and_then(|chrome| {
                    toast_geometry(content, chrome.toast.as_ref()?, chrome.reveal.as_ref()).2
                })
                .unwrap_or_default(),
        }
    }

    /// Info card top (icon … action row, 230 DIP tall, centred in the content area).
    fn card_top(&self) -> f32 {
        let [_, t, _, b] = self.content();
        t + ((b - t - 230.0) * 0.5).max(0.0)
    }

    /// Action row: bottom bar (content mode) or centred under the info card.
    fn action_rect(&self, act: Act, height: f32) -> [f32; 4] {
        let actions = self.actions();
        let i = actions.iter().position(|&a| a == act).unwrap_or(0) as f32;
        if self.info_mode() {
            let [l, _, r, _] = self.content();
            let row = actions.len() as f32 * ACTION_STEP - 4.0;
            let x = (l + r - row) * 0.5 + i * ACTION_STEP;
            let y = self.card_top() + 194.0;
            [x, y, x + ACTION_SIZE, y + ACTION_SIZE]
        } else {
            let x = 12.0 + i * ACTION_STEP;
            let y = height - ACTION_SIZE - 3.0;
            [x, y, x + ACTION_SIZE, y + ACTION_SIZE]
        }
    }

    pub(super) fn buttons(&self) -> Vec<Button> {
        // The toast floats over everything else: its button is hit-tested first.
        let mut buttons = Vec::with_capacity(12);
        if self.toast_reveal.is_some() {
            buttons.push(Button::Reveal);
        }
        buttons.extend([Button::Close, Button::Previous, Button::Next]);
        buttons.extend(self.actions().into_iter().map(Button::Action));
        if self.state.office.is_some_and(office::Status::retry) {
            buttons.push(Button::RetryOffice);
        }
        buttons
    }

    pub(super) fn enabled(&self, button: Button) -> bool {
        match button {
            Button::Close => true,
            Button::Previous => self.selection.siblings.previous().is_some(),
            Button::Next => self.selection.siblings.next().is_some(),
            Button::Action(act) => self.act_enabled(act),
            Button::RetryOffice => self.state.office.is_some_and(office::Status::retry),
            Button::Reveal => self.toast_reveal.is_some(),
        }
    }

    pub(super) fn button_at(&self, point: [f32; 2]) -> Option<Button> {
        self.buttons()
            .into_iter()
            .filter(|&button| {
                !matches!(button, Button::Previous | Button::Next)
                    || self.selection.siblings.show_buttons()
            })
            .find(|&button| button.hit(self.enabled(button), self.button_rect(button), point))
    }

    pub(super) fn scroll(&mut self, axis: Axis, action: Scroll, input: InputKind) {
        let [l, t, r, b] = self.content();
        let moved = match self.state.result.as_ref().map(|result| &result.payload) {
            Some(Payload::Markdown(_) | Payload::Csv(..)) => {
                self.document.scroll(axis, action, [r - l, b - t])
            }
            Some(payload) if payload.document().is_some() => {
                self.state.viewport.scroll(axis, action)
            }
            Some(Payload::Font(_)) if axis == Axis::Vertical => {
                let max = self
                    .state
                    .font
                    .as_ref()
                    .map_or(0.0, |font| overflow(font.height, b - t));
                let next = action.offset(self.state.scroll, max, b - t, 20.0);
                let changed = next != self.state.scroll;
                self.state.scroll = next;
                changed
            }
            _ => false,
        };
        if moved {
            self.input(input);
            invalidate(self.hwnd);
        }
    }

    fn prepare_chrome(&self) -> Chrome {
        let [width, _] = self.size();
        let [left, _, right, _] = self.content();
        let inner = right - left - 16.0;
        let result = self.state.result.as_ref();
        let siblings = self.selection.siblings;
        let count = format!("{} / {}", siblings.index() + 1, siblings.total());
        let info = self.info_mode();
        let values = result.map(|r| &r.values);
        let labels = values.map_or_else(String::new, |v| {
            [0, 1, 4, 5, 3]
                .into_iter()
                .map(|index| v[index].as_str())
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        });
        let details = result.map_or_else(String::new, |r| {
            let size = match r.folder_size {
                Some(FolderSize::Exact(size)) => oriel_preview::format_size(size),
                Some(FolderSize::AtLeast(size)) => {
                    format!("≥ {}", oriel_preview::format_size(size))
                }
                None => r.values[1].clone(),
            };
            let count = r
                .folder_count
                .map(|count| self.strings.preview_item_count(count));
            [Some(size), count]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        });
        let shape = |text: &str, w, h, style, size, centered| {
            let layout = self
                .text
                .layout_sized(
                    &text.encode_utf16().collect::<Vec<_>>(),
                    w,
                    h,
                    style,
                    false,
                    Some(size),
                )
                .ok()?;
            if centered {
                let _ = layout.center();
            }
            Some(layout)
        };
        let drawing;
        let placeholder = if result.is_none() && self.kind() == PreviewType::Pdf {
            if self.state.pdf_drawing {
                drawing = self.strings.pdf_drawing(1);
                &drawing
            } else {
                self.strings.pdf_loading()
            }
        } else if result.is_none() {
            self.strings.loading
        } else {
            self.strings.preview_type(self.kind())
        };
        let name = self.name();
        Chrome {
            office: self.state.office.and_then(|status| {
                office::Card::new(
                    &self.text,
                    self.strings,
                    inner,
                    status,
                    #[cfg(not(feature = "release"))]
                    self.state.office_paint_at,
                )
            }),
            title: shape(
                &self.title(),
                width - 84.0,
                CAPTION,
                TextStyle::Name,
                12.0,
                false,
            ),
            name: shape(
                &name,
                if info { inner } else { width - 110.0 },
                if info { 32.0 } else { 20.0 },
                TextStyle::Strong,
                if info { 20.0 } else { 13.0 },
                info,
            ),
            metadata: shape(
                &labels,
                width - 24.0,
                18.0,
                TextStyle::Secondary,
                12.0,
                false,
            ),
            count: shape(&count, 88.0, 20.0, TextStyle::Secondary, 12.0, true),
            placeholder: shape(
                placeholder,
                inner - 20.0,
                28.0,
                TextStyle::Name,
                13.0,
                false,
            ),
            icon: shape(
                if self.selection.target.folder {
                    "\u{e8b7}"
                } else {
                    "\u{e7c3}"
                },
                inner,
                80.0,
                TextStyle::Icon,
                60.0,
                true,
            ),
            glyphs: self
                .actions()
                .into_iter()
                .map(|act| {
                    let glyph = shape(
                        act.glyph(),
                        ACTION_SIZE,
                        ACTION_SIZE,
                        TextStyle::Icon,
                        16.0,
                        true,
                    );
                    (act, glyph)
                })
                .collect(),
            toast: self.toast.as_deref().and_then(|text| {
                if self.toast_reveal.is_some() {
                    // PR-29: the whole path on up to two lines, left of the button.
                    let width = (inner - 16.0 - 160.0).clamp(220.0, 600.0);
                    let units: Vec<u16> = text.encode_utf16().collect();
                    return self
                        .text
                        .layout_wrapped(&units, width, 13.0 * 1.2 * 2.0, 13.0, 2, false)
                        .ok();
                }
                let width = if text.chars().count() > 24 {
                    (inner - 16.0).clamp(TOAST_WIDTH, 760.0)
                } else {
                    TOAST_WIDTH
                };
                shape(text, width, 36.0, TextStyle::Name, 13.0, true)
            }),
            reveal: self.toast_reveal.as_ref().and_then(|_| {
                shape(
                    self.strings.ink_reveal(),
                    160.0,
                    28.0,
                    TextStyle::Name,
                    12.5,
                    false,
                )
            }),
            ocr_status: self
                .image_text_busy()
                .then(|| {
                    shape(
                        self.strings.ocr_running(),
                        150.0,
                        22.0,
                        TextStyle::Name,
                        12.0,
                        false,
                    )
                })
                .flatten(),
            folder_details: shape(&details, inner, 24.0, TextStyle::Secondary, 14.0, true),
            folder_type: values
                .and_then(|v| shape(&v[0], inner, 22.0, TextStyle::Secondary, 13.0, true)),
            folder_date: values
                .and_then(|v| shape(&v[3], inner, 22.0, TextStyle::Secondary, 13.0, true)),
        }
    }

    pub(super) fn paint(&mut self) {
        if self.closing {
            return;
        }
        #[cfg(not(feature = "release"))]
        let paint_started = Instant::now();
        let [w, h] = self.size();
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let rect = self.content();
        let [l, t, r, b] = rect;
        let width = r - l;
        let height = b - t;
        if self.chrome.is_none() {
            self.chrome = Some(self.prepare_chrome());
        }
        self.state.rect = Some(rect);
        // The first Reader prepare establishes page/control bounds after the
        // worker-ready message. That message may already have cached an empty
        // UIA Document, so publish the layout transition after preparation.
        let uia_pdf_bounds = if crate::window::uia::window_active(self.hwnd) {
            self.state
                .pdf
                .as_ref()
                .map(|reader| (reader.body(), reader.control_rect(pdf::Control::Page)))
        } else {
            None
        };
        if let Some(reader) = &mut self.state.pdf {
            reader.prepare(
                (rect, Some([l, b, r, h - INFO_BAR])),
                1.,
                &self.gfx,
                &self.text,
                self.strings,
            );
            if uia_pdf_bounds.is_some_and(|before| {
                before != (reader.body(), reader.control_rect(pdf::Control::Page))
            }) {
                crate::window::uia::auxiliary::changed(self.hwnd);
            }
        }
        if let Some(view) = &mut self.state.image_view {
            view.set_viewport(rect);
        }
        self.ink_prepare();
        if let Some(result) = &self.state.result {
            match &result.payload {
                Payload::Markdown(markdown) => self.document.prepare_markdown(
                    &self.text,
                    markdown,
                    self.strings,
                    [width, height],
                ),
                Payload::Csv(table, truncated, _) => self.document.prepare_csv(
                    &self.text,
                    table,
                    *truncated,
                    self.strings,
                    [width, height],
                ),
                payload if payload.document().is_some() => self.state.viewport.prepare(
                    &self.text,
                    payload.document().unwrap(),
                    [(width - 16.0).max(1.0), (height - 16.0).max(1.0)],
                    !matches!(payload, Payload::Archive(_)),
                    matches!(payload, Payload::Text(_)),
                    if matches!(payload, Payload::Text(_)) {
                        12.0 / 11.0
                    } else {
                        1.0
                    },
                ),
                _ => {}
            }
        }
        self.state.prepare_font(&self.text, self.strings, width);
        if let Some(font) = &self.state.font {
            self.state.scroll = self.state.scroll.min(overflow(font.height, height));
        }
        if let Some(player) = &mut self.state.player {
            player.prepare(&self.gfx, &self.text, self.strings, width, 1.0);
        }
        // Explicit split borrow keeps the renderer and every retained layout
        // confined to this HWND's UI thread.
        if let Some(Button::Action(act)) = self.hover {
            if self.tip.as_ref().is_none_or(|(tip, _)| *tip != act) {
                let units: Vec<u16> = act.tip(self.strings).encode_utf16().collect();
                self.tip = self
                    .text
                    .layout_sized(&units, 240.0, 24.0, TextStyle::Name, false, Some(12.0))
                    .ok()
                    .map(|layout| (act, layout));
            }
        }
        let image_selection = self.image_text_selection();
        let chrome = self.chrome.as_ref().unwrap();
        let buttons: Vec<_> = self
            .buttons()
            .into_iter()
            .map(|button| (button, self.button_rect(button), self.enabled(button)))
            .collect();
        let tip = match self.hover {
            Some(Button::Action(act)) if self.ink.tip_ready => self
                .tip
                .as_ref()
                .filter(|(tip, _)| *tip == act)
                .map(|(_, layout)| (layout, self.button_rect(Button::Action(act)))),
            _ => None,
        };
        let image_ink = self.ink_available() && self.state.pdf.is_none();
        let mut visuals = Visuals {
            image_ink,
            image_selection,
            chrome,
            buttons,
            rect,
            width: w,
            height: h,
            palette: self.theme,
            logo: &self.logo,
            hover: self.hover,
            pressed: self.pressed,
            active: self.active,
            document: &self.document,
            state: &self.state,
            busy: self.busy,
            info: self.info_mode(),
            rotation: self.rotation,
            nav: self.selection.siblings.show_buttons(),
            tip,
            card_top: self.card_top(),
            ink: &mut self.ink,
        };
        let mut content_drawn = false;
        #[cfg(not(feature = "release"))]
        let draw_started = Instant::now();
        match self.gfx.draw(
            |frame| {
                content_drawn = visuals.draw(frame);
            },
            false,
        ) {
            Ok(()) => {
                self.recovering = false;
                if let Some(reader) = &mut self.state.pdf {
                    if reader.painted(&self.diag, "quicklook") {
                        invalidate(self.hwnd);
                    }
                }
                #[cfg(not(feature = "release"))]
                {
                    let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
                    self.paint_split =
                        (ms(draw_started - paint_started), ms(draw_started.elapsed()));
                    let window_cpu = draw_started - paint_started + self.gfx.submission_cpu;
                    if let Some(card) = self
                        .chrome
                        .as_mut()
                        .and_then(|chrome| chrome.office.as_mut())
                    {
                        if card.record_first_paint(
                            &self.diag,
                            "quicklook",
                            paint_started,
                            window_cpu,
                        ) {
                            self.state.office_paint_at = None;
                        }
                    }
                    self.painted(content_drawn, window_cpu);
                }
                if self.gfx.upload_deferred() {
                    invalidate(self.hwnd);
                }
                if self.theme_painted_generation != self.appearance.generation {
                    appearance::palette_frame(&self.diag, &format!("quicklook:{}", self.no));
                    self.theme_painted_generation = self.appearance.generation;
                    appearance::painted(
                        &self.diag,
                        &format!("quicklook:{}", self.no),
                        &self.appearance,
                    );
                }
                if self.lang_painted_generation != self.language.generation {
                    self.lang_painted_generation = self.language.generation;
                    record(
                        &self.diag,
                        "language_painted",
                        &[
                            ("target", &self.no.to_string()),
                            ("lang", self.strings.lang().code()),
                            ("generation", &self.language.generation.to_string()),
                        ],
                    );
                }
            }
            Err(error) => self.draw_error(error),
        }
    }

    pub(super) fn draw_error(&mut self, failure: DrawError) {
        if self.recovering {
            return;
        }
        self.recovering = true;
        error(
            &self.diag,
            &format!("Quick Look {}: {}", failure.source, failure.error),
        );
        self.state.stop_media(&self.gfx);
        // SAFETY: read the monitor of this owned HWND.
        let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        let _ = self.gfx.recover(monitor);
        invalidate(self.hwnd);
    }
}

struct Visuals<'a> {
    ink: &'a mut ink::Ink,
    image_ink: bool,
    /// Selected OCR boxes of the image (unrotated fractions).
    image_selection: Vec<[f32; 4]>,
    chrome: &'a Chrome,
    buttons: Vec<(Button, [f32; 4], bool)>,
    rect: [f32; 4],
    width: f32,
    height: f32,
    palette: Palette,
    logo: &'a Arc<[u8]>,
    hover: Option<Button>,
    pressed: Option<Button>,
    active: bool,
    document: &'a Document,
    state: &'a State,
    busy: bool,
    info: bool,
    rotation: Rotation,
    nav: bool,
    tip: Option<(&'a TextLayout, [f32; 4])>,
    card_top: f32,
}

fn label(frame: &Frame<'_>, layout: &Option<TextLayout>, rect: [f32; 4], color: u32) {
    if let Some(layout) = layout {
        frame.text_layout(layout, rect, color, 1.0);
    }
}

impl Visuals<'_> {
    fn draw(&mut self, frame: &Frame<'_>) -> bool {
        let [w, h] = [self.width, self.height];
        let p = self.palette;
        let px = 1.0 / frame.dpi_scale();
        let chrome = crate::theme::palette();
        frame.fill([0.0, 0.0, w, h], p.background);
        frame.fill([0., 0., w, CAPTION], chrome.chrome);
        if !self.info {
            frame.fill([0., h - INFO_BAR, w, h], chrome.chrome);
        }
        frame.bitmap([12.0, 9.0, 26.0, 23.0], 14, 14, 56, self.logo, 1.0);
        label(
            frame,
            &self.chrome.title,
            [34.0, 0.0, w - 48.0, CAPTION],
            chrome.caption.fg.rgb,
        );
        frame.fill([0.0, CAPTION - px, w, CAPTION], chrome.border_subtle);
        if self.busy && self.state.result.is_none() && self.state.office.is_none() {
            frame.fill([0.0, CAPTION, w, CAPTION + 2.0], p.layer);
            frame.fill([0.0, CAPTION, w * 0.25, CAPTION + 2.0], p.link);
        }

        let drawn = if self.info && self.state.result.is_some() {
            self.info_card(frame)
        } else {
            self.content(frame)
        };

        if self.info && self.state.result.is_some() {
            // PR-6 (08 §9.4): the info card has no bottom bar; `n / total` sits under its action row.
            let x = (self.rect[0] + self.rect[2]) * 0.5;
            let y = self.card_top + 232.0;
            label(
                frame,
                &self.chrome.count,
                [x - 44.0, y, x + 44.0, y + 20.0],
                p.subtle,
            );
        } else {
            let bar = h - INFO_BAR;
            frame.fill([0.0, bar, w, h], p.layer);
            frame.fill([0.0, bar, w, bar + px], p.border);
            if !self.info {
                label(
                    frame,
                    &self.chrome.name,
                    [12.0, bar, w - 98.0, bar + 20.0],
                    p.ink,
                );
                label(
                    frame,
                    &self.chrome.metadata,
                    [12.0, bar + 20.0, w - 12.0, bar + 38.0],
                    p.subtle,
                );
            }
            label(
                frame,
                &self.chrome.count,
                [w - 92.0, bar, w - 4.0, bar + 20.0],
                p.subtle,
            );
        }
        for &(button, rect, enabled) in &self.buttons {
            if matches!(button, Button::Previous | Button::Next) && !self.nav {
                continue;
            }
            self.button(frame, button, rect, enabled);
        }
        if !self.info {
            self.ink.draw_panel(frame, self.palette, self.image_ink);
        }
        if let Some((tip, [l, t, _, _])) = self.tip {
            let width = tip.width() + 16.0;
            let left = l.min(w - width - 4.0).max(4.0);
            let r = [left, t - 30.0, left + width, t - 4.0];
            frame.rounded_fill(r, crate::theme::metrics::POPUP_RADIUS, p.background);
            frame.rounded_outline(r, crate::theme::metrics::POPUP_RADIUS, 1., p.border);
            frame.text_layout(
                tip,
                crate::controls::nav_text_rect([r[0] + 8., r[1], r[2], r[3]], tip.bounds()),
                p.ink,
                1.0,
            );
        }
        if let Some(toast) = &self.chrome.toast {
            let reveal = self.chrome.reveal.as_ref();
            let (rect, text, button) = toast_geometry(self.rect, toast, reveal);
            frame.rounded_fill_alpha(rect, 8.0, p.ink, 0.88);
            frame.text_layout(toast, text, p.background, 1.0);
            if let (Some(label), Some(button)) = (reveal, button) {
                let hover = self.hover == Some(Button::Reveal);
                let pressed = hover && self.pressed == Some(Button::Reveal);
                let alpha = if pressed {
                    0.36
                } else if hover {
                    0.26
                } else {
                    0.16
                };
                frame.rounded_fill_alpha(button, 4.0, p.background, alpha);
                let foreground = if crate::theme::palette().is_high_contrast {
                    let style = crate::controls::button_paint(
                        crate::theme::palette(),
                        crate::controls::ButtonStyle::Normal,
                        true,
                        crate::controls::Visual::default(),
                    );
                    frame.rounded_fill(button, 4., style.fill);
                    frame.rounded_outline(button, 4., 1., style.border);
                    style.foreground.rgb
                } else {
                    p.background
                };
                let top = (button[1] + button[3] - label.height()) * 0.5;
                frame.text_layout(
                    label,
                    [button[0] + 10.0, top, button[2], button[3]],
                    foreground,
                    1.0,
                );
            }
        }
        drawn
    }

    fn info_card(&mut self, frame: &Frame<'_>) -> bool {
        let [l, _, r, _] = self.rect;
        let x = (l + r) * 0.5;
        let y = self.card_top;
        frame.clip(self.rect);
        let result = self.state.result.as_ref().unwrap();
        let icon_rect = [x - 36.0, y + 4.0, x + 36.0, y + 76.0];
        let target = &result.request.target;
        let has_chosen_icon = target.folder
            && folder_icons::draw(frame, &target.path, icon_rect, self.palette.ink, 1.0).is_some();
        let icon_drawn = if has_chosen_icon {
            true
        } else if let Some(icon) = &result.icon {
            frame.bitmap(
                icon_rect,
                icon.width,
                icon.height,
                icon.stride,
                &icon.pixels,
                1.0,
            )
        } else {
            label(
                frame,
                &self.chrome.icon,
                [l + 8.0, y, r - 8.0, y + 80.0],
                self.palette.link,
            );
            true
        };
        label(
            frame,
            &self.chrome.name,
            [l + 8.0, y + 80.0, r - 8.0, y + 112.0],
            self.palette.ink,
        );
        for (offset, line) in [
            (112.0, &self.chrome.folder_details),
            (136.0, &self.chrome.folder_type),
            (158.0, &self.chrome.folder_date),
        ] {
            label(
                frame,
                line,
                [l + 8.0, y + offset, r - 8.0, y + offset + 24.0],
                self.palette.subtle,
            );
        }
        frame.unclip();
        icon_drawn
    }

    fn content(&mut self, frame: &Frame<'_>) -> bool {
        let p = self.palette;
        if let Some(reader) = &self.state.pdf {
            let ink = &mut *self.ink;
            let mut overlay = |frame: &Frame<'_>, page: usize, pos: [f32; 4]| {
                let base = reader.page_bitmap(page).map(|bitmap| &bitmap.pixels);
                ink.draw_page(frame, page as u32, pos, 0, base);
            };
            return reader.draw(
                frame,
                pdf::Palette {
                    surround: p.zebra,
                    chrome: p.layer,
                    border: p.border,
                    ink: p.ink,
                    accent: p.link,
                },
                Some(&mut overlay),
            );
        }
        let [l, t, r, b] = self.rect;
        if let Some(card) = &self.chrome.office {
            card.draw(frame, self.rect, [p.layer, p.ink, p.border, p.link]);
            return false;
        }
        let payload = self.state.result.as_ref().map(|result| &result.payload);
        frame.clip(self.rect);
        let drawn = match payload {
            Some(Payload::Image(image)) => {
                let view = self.state.image_view.as_ref().unwrap();
                let bitmap = &image.bitmap;
                let drawn = frame.bitmap_quarter_turn(
                    view.dest(),
                    [bitmap.width, bitmap.height, bitmap.stride],
                    &bitmap.pixels,
                    self.rotation.quarter_turns(),
                );
                if self.image_ink {
                    self.ink.draw_page(
                        frame,
                        0,
                        view.dest(),
                        self.rotation.quarter_turns(),
                        Some(&bitmap.pixels),
                    );
                }
                for &fraction in &self.image_selection {
                    let r = image_text::shown_rect(
                        fraction,
                        self.rotation.quarter_turns(),
                        view.dest(),
                    );
                    frame.rounded_fill_alpha(r, 0.0, p.link, 0.30);
                }
                if let Some(status) = &self.chrome.ocr_status {
                    let r = [l + 8.0, t + 8.0, l + 24.0 + status.width(), t + 34.0];
                    frame.rounded_fill(r, 5.0, p.layer);
                    frame.text_layout(status, [r[0] + 8.0, r[1] + 4.0, r[2], r[3]], p.ink, 1.0);
                }
                drawn
            }
            Some(Payload::Markdown(_) | Payload::Csv(..)) => {
                self.document.draw(frame, self.rect, p);
                true
            }
            Some(payload) if payload.document().is_some() => {
                self.state
                    .viewport
                    .draw(frame, payload, self.rect, p.dark, true);
                true
            }
            Some(Payload::Font(_)) if self.state.font.is_some() => {
                self.state
                    .draw_font(frame, [l, t - self.state.scroll, r, b]);
                true
            }
            Some(Payload::Media(media)) => {
                if let Some(player) = &self.state.player {
                    player.draw(frame, media, self.rect);
                }
                true
            }
            _ => {
                frame.rounded_fill([l + 8.0, t + 8.0, r - 8.0, t + 56.0], 8.0, p.layer);
                label(
                    frame,
                    &self.chrome.placeholder,
                    [l + 18.0, t + 18.0, r - 18.0, t + 46.0],
                    p.ink,
                );
                payload.is_some()
            }
        };
        frame.unclip();
        drawn
    }

    fn button(&self, frame: &Frame<'_>, button: Button, rect: [f32; 4], enabled: bool) {
        let p = self.palette;
        let [l, t, r, b] = rect;
        let [x, y] = [(l + r) * 0.5, (t + b) * 0.5];
        let hover = self.hover == Some(button);
        let pressed = hover && self.pressed == Some(button);
        match button {
            Button::RetryOffice | Button::Reveal => {}
            Button::Close => {
                let palette = crate::theme::palette();
                if hover {
                    frame.rounded_fill(
                        rect,
                        crate::theme::metrics::CONTROL_RADIUS,
                        if pressed {
                            palette.danger_caption_close_pressed
                        } else {
                            palette.danger_caption_close
                        },
                    );
                }
                let ink = if !self.active {
                    palette.caption.inactive_fg
                } else if hover {
                    palette.danger_caption_close_fg
                } else {
                    palette.caption.fg
                };
                frame.line([x - 5., y - 5.], [x + 5., y + 5.], ink);
                frame.line([x - 5., y + 5.], [x + 5., y - 5.], ink);
            }
            Button::Action(act) => {
                if hover && enabled {
                    frame.rounded_fill_alpha(
                        rect,
                        crate::theme::metrics::CONTROL_RADIUS,
                        p.ink,
                        if pressed { 0.16 } else { 0.08 },
                    );
                }
                let glyph = self.chrome.glyphs.iter().find(|(a, _)| *a == act);
                if let Some((_, Some(glyph))) = glyph {
                    let ink = crate::theme::palette()
                        .disabled_ink(
                            crate::theme::PaintColor::opaque(if enabled {
                                p.ink
                            } else {
                                p.border
                            }),
                            enabled,
                        )
                        .rgb;
                    frame.text_layout(glyph, rect, ink, 1.0);
                }
            }
            Button::Previous | Button::Next => {
                let back = button == Button::Previous;
                let d = if back { -1.0 } else { 1.0 };
                if crate::theme::palette().is_high_contrast {
                    let p = crate::controls::button_paint(
                        crate::theme::palette(),
                        crate::controls::ButtonStyle::Normal,
                        enabled,
                        crate::controls::Visual {
                            hover,
                            pressed,
                            focused: false,
                        },
                    );
                    frame.rounded_fill(rect, 6., p.fill);
                    frame.rounded_outline(rect, 6., 1., p.border);
                    frame.line([x - 4. * d, y - 7.], [x + 4. * d, y], p.foreground);
                    frame.line([x + 4. * d, y], [x - 4. * d, y + 7.], p.foreground);
                    return;
                }
                frame.rounded_fill(
                    rect,
                    6.0,
                    if pressed {
                        p.border
                    } else if hover {
                        p.zebra
                    } else {
                        p.layer
                    },
                );
                let ink = if enabled { p.ink } else { p.border };
                frame.line([x - 4.0 * d, y - 7.0], [x + 4.0 * d, y], ink);
                frame.line([x + 4.0 * d, y], [x - 4.0 * d, y + 7.0], ink);
            }
        }
    }
}

/// Toast box, text box and (export toast, PR-29) reveal button rect, bottom-centred
/// in the content area. Shared by painting and hit-testing.
fn toast_geometry(
    content: [f32; 4],
    toast: &TextLayout,
    reveal: Option<&TextLayout>,
) -> ([f32; 4], [f32; 4], Option<[f32; 4]>) {
    let [l, _, r, b] = content;
    let x = (l + r) * 0.5;
    let Some(label) = reveal else {
        let box_width = toast.max_width();
        let width = (toast.width() + 32.0).min(box_width + 32.0);
        let rect = [x - width * 0.5, b - 52.0, x + width * 0.5, b - 16.0];
        let text = [
            x - box_width * 0.5,
            rect[1] + 8.0,
            x + box_width * 0.5,
            rect[3],
        ];
        return (rect, text, None);
    };
    let button_width = label.width() + 20.0;
    let text_width = toast.width().min(toast.max_width());
    let width = 16.0 + text_width + 12.0 + button_width + 8.0;
    let height = toast.height().max(20.0) + 16.0;
    let rect = [
        x - width * 0.5,
        b - 16.0 - height,
        x + width * 0.5,
        b - 16.0,
    ];
    let text = [
        rect[0] + 16.0,
        rect[1] + 8.0,
        rect[0] + 16.0 + toast.max_width(),
        rect[3],
    ];
    let middle = (rect[1] + rect[3]) * 0.5;
    let button = [
        rect[2] - 8.0 - button_width,
        middle - 14.0,
        rect[2] - 8.0,
        middle + 14.0,
    ];
    (rect, text, Some(button))
}

#[test]
fn bug088_disabled_quick_look_actions_keep_their_tooltips() {
    let rect = [12., 80., 42., 110.];
    for act in [Act::Rotate, Act::SaveRotation] {
        let action = Button::Action(act);
        assert!(action.hit(false, rect, [20., 90.]));
        assert!(action.hit(true, rect, [20., 90.]));
        assert!(!action.hit(false, rect, [20., 60.]));
    }
    assert!(!Button::Previous.hit(false, rect, [20., 90.]));
}

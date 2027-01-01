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
const INFO_BAR: f32 = 46.0;
const ACTION_SIZE: f32 = 30.0;
const ACTION_STEP: f32 = 32.0;
const TOAST_WIDTH: f32 = 360.0;
const BUTTON_SIDE: f32 = 36.0;

fn target_glyph(target: &Target) -> &'static str {
    if target.folder {
        "\u{e8b7}"
    } else {
        let ext = target.path.extension().and_then(|s| s.to_str());
        appearance_assets::file_glyph(ext.unwrap_or_default())
    }
}

pub(super) use crate::theme::viewer::QuickLookPalette as Palette;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Button {
    Close,
    Previous,
    Next,
    Action(Act),
    Reader(pdf::Control),
    RetryOffice,
    /// "Show in folder" on the export toast (PR-29).
    Reveal,
}

impl Button {
    pub(super) fn tip(self, strings: &Strings) -> Option<&'static str> {
        use oriel_core::catalogue::Key as K;
        Some(match self {
            Self::Action(act) => act.tip(strings),
            Self::Previous => strings.t(K::Uia_PreviousItem),
            Self::Next => strings.t(K::Uia_NextItem),
            Self::Reader(control) => strings.t(accessibility::reader_key(control)?),
            _ => return None,
        })
    }

    fn hit(self, enabled: bool, rect: [f32; 4], point: [f32; 2]) -> bool {
        (enabled || matches!(self, Self::Action(_))) && panel::inside(rect, point)
    }
}

fn content_rect([w, h]: [f32; 2], kind: PreviewType, thumbnail: bool) -> [f32; 4] {
    let margin = match kind {
        PreviewType::Image if thumbnail => 4.,
        PreviewType::Image => 6.,
        // The PDF layout already has a 6 DIP gap around each page.
        PreviewType::Pdf | PreviewType::Office => 0.,
        PreviewType::Media => 16.,
        // The shared document viewport already insets its glyphs.
        PreviewType::Text | PreviewType::HexBinary => 28. - viewport::INSET,
        PreviewType::Archive => 20. - viewport::INSET,
        PreviewType::Font => 20.,
        _ => 0.,
    };
    let footer = if matches!(
        kind,
        PreviewType::Folder | PreviewType::Generic | PreviewType::None
    ) {
        0.
    } else {
        INFO_BAR
    };
    [
        margin,
        CAPTION + margin,
        (w - margin).max(margin + 1.),
        (h - footer - margin).max(CAPTION + margin + 1.),
    ]
}

fn arrow_rect([w, h]: [f32; 2], next: bool) -> [f32; 4] {
    let x = if next { w - 4. - BUTTON_SIDE } else { 4. };
    [x, h * 0.5 - 30., x + BUTTON_SIDE, h * 0.5 + 30.]
}

struct ActionRow {
    left: f32,
    top: f32,
    split: Option<usize>,
}

impl ActionRow {
    fn new([w, h]: [f32; 2], actions: &[Act], info: bool) -> Self {
        let split = actions
            .iter()
            .position(|a| *a == Act::CopyPath)
            .filter(|&i| !info || i > 0);
        let width =
            actions.len() as f32 * ACTION_STEP - 2. + if split.is_some() { 11. } else { 0. };
        if info {
            let text_width = (w - 184.).clamp(width.max(0.), 360.);
            Self {
                left: (w + 88. - text_width) * 0.5,
                top: (h + CAPTION) * 0.5 + 32.,
                split,
            }
        } else {
            Self {
                left: w - 8. - width,
                top: h - (INFO_BAR + ACTION_SIZE) * 0.5,
                split,
            }
        }
    }

    fn center_card(&mut self, width: f32, fields: [&Option<TextLayout>; 4], buttons: usize) {
        let actions = if buttons == 0 {
            0.
        } else {
            self.rect(buttons - 1)[2] - self.left
        };
        let measured = fields
            .into_iter()
            .flatten()
            .map(TextLayout::width)
            .fold(actions, f32::max);
        self.left = self.left.max((width + 88. - measured.ceil()) * 0.5);
    }

    fn rect(&self, index: usize) -> [f32; 4] {
        let gap = if self.split.is_some_and(|i| index >= i) {
            11.
        } else {
            0.
        };
        let x = self.left + index as f32 * ACTION_STEP + gap;
        [x, self.top, x + ACTION_SIZE, self.top + ACTION_SIZE]
    }
}

pub(super) struct Chrome {
    dock: Option<dock::Dock>,
    row: ActionRow,
    title: Option<TextLayout>,
    name: Option<TextLayout>,
    metadata: Vec<TextLayout>,
    text_right: f32,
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
        content_rect(self.size(), self.kind(), thumbnail(&self.state))
    }

    pub(super) fn dock(&self) -> Option<&dock::Dock> {
        self.chrome.as_ref()?.dock.as_ref()
    }

    pub(super) fn toolbar_rect(&self) -> [f32; 4] {
        let [w, h] = self.size();
        if self.info_mode() {
            if let Some(chrome) = &self.chrome {
                let row = &chrome.row;
                return [row.left, row.top, w - row.left + 88., row.top + ACTION_SIZE];
            }
            self.content()
        } else {
            [0., h - INFO_BAR, w, h]
        }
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
            Button::Previous | Button::Next => arrow_rect(self.size(), button == Button::Next),
            Button::Reader(control) => self
                .dock()
                .and_then(|dock| dock.rect_of(control))
                .unwrap_or_default(),
            Button::Action(act) => {
                if let Some(chrome) = &self.chrome {
                    let index = chrome
                        .glyphs
                        .iter()
                        .position(|(a, _)| *a == act)
                        .unwrap_or(0);
                    chrome.row.rect(index)
                } else {
                    let actions = self.actions();
                    let index = actions.iter().position(|a| *a == act).unwrap_or(0);
                    ActionRow::new(self.size(), &actions, self.info_mode()).rect(index)
                }
            }
            Button::RetryOffice => self
                .chrome
                .as_ref()
                .and_then(|chrome| chrome.office.as_ref()?.retry_rect(self.content()))
                .unwrap_or_default(),
            Button::Reveal => self
                .chrome
                .as_ref()
                .and_then(|chrome| {
                    toast_geometry(
                        self.content(),
                        chrome.dock.as_ref(),
                        chrome.toast.as_ref()?,
                        chrome.reveal.as_ref(),
                    )
                    .2
                })
                .unwrap_or_default(),
        }
    }

    pub(super) fn buttons(&self) -> Vec<Button> {
        // The toast floats over everything else: its button is hit-tested first.
        let mut buttons = Vec::with_capacity(12);
        if self.toast_reveal.is_some() {
            buttons.push(Button::Reveal);
        }
        buttons.extend([Button::Close, Button::Previous, Button::Next]);
        if let Some(chrome) = &self.chrome {
            buttons.extend(chrome.glyphs.iter().map(|(act, _)| Button::Action(*act)));
        } else {
            buttons.extend(self.actions().into_iter().map(Button::Action));
        }
        if self.state.office.is_some_and(office::Status::retry) {
            buttons.push(Button::RetryOffice);
        }
        buttons
    }

    pub(super) fn enabled(&self, button: Button) -> bool {
        match button {
            Button::Close | Button::Reader(_) => true,
            Button::Previous => self.selection.siblings.previous().is_some(),
            Button::Next => self.selection.siblings.next().is_some(),
            Button::Action(act) => self.act_enabled(act),
            Button::RetryOffice => self.state.office.is_some_and(office::Status::retry),
            Button::Reveal => self.toast_reveal.is_some(),
        }
    }

    /// Even a disabled arrow must not start a pen stroke on the page beneath it.
    pub(super) fn over_arrow(&self, point: [f32; 2]) -> bool {
        if !self.selection.siblings.show_buttons() {
            return false;
        }
        let size = self.size();
        [false, true]
            .into_iter()
            .any(|next| panel::inside(arrow_rect(size, next), point))
    }

    pub(super) fn button_at(&self, point: [f32; 2]) -> Option<Button> {
        if let Some(control) = self.dock().and_then(|dock| dock.hit(point)) {
            if self.toast_reveal.is_none()
                || !panel::inside(self.button_rect(Button::Reveal), point)
            {
                return Some(Button::Reader(control));
            }
        }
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
        let [width, height] = self.size();
        let [left, _, right, _] = self.content();
        let inner = right - left - 16.0;
        let result = self.state.result.as_ref();
        let siblings = self.selection.siblings;
        let count = format!("{} / {}", siblings.index() + 1, siblings.total());
        let info = self.info_mode();
        let values = result.map(|r| &r.values);
        let actions = self.actions();
        let row = ActionRow::new([width, height], &actions, info);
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
        let count = siblings
            .show_buttons()
            .then(|| shape(&count, 150., 20., TextStyle::Secondary, 11., false))
            .flatten();
        let text_right = row.left - count.as_ref().map_or(8., |s| s.width() + 24.);
        let card_width = (width + 88. - 2. * row.left).max(1.);
        let mut metadata = Vec::new();
        if let Some(values) = values.filter(|_| !info) {
            let mut space = text_right - 8.;
            for index in [0, 1, 4, 5, 3] {
                if space < 12. || values[index].is_empty() {
                    continue;
                }
                if let Some(line) =
                    shape(&values[index], space, 16., TextStyle::Secondary, 11., false)
                {
                    space -= line.width() + 12.;
                    metadata.push(line);
                }
            }
        }
        let mut chrome = Chrome {
            dock: None,
            row,
            text_right,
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
                if info { card_width } else { text_right - 32. },
                if info { 24. } else { 18. },
                TextStyle::Strong,
                if info { 16. } else { 13. },
                false,
            ),
            metadata,
            count,
            placeholder: shape(
                placeholder,
                inner - 20.0,
                28.0,
                TextStyle::Name,
                13.0,
                false,
            ),
            icon: shape(
                target_glyph(&self.selection.target),
                if info { 72. } else { 16. },
                if info { 72. } else { 18. },
                TextStyle::Icon,
                if info { 72. } else { 16. },
                true,
            ),
            glyphs: actions
                .into_iter()
                .map(|act| {
                    let glyph = shape(
                        act.glyph(),
                        ACTION_SIZE,
                        ACTION_SIZE,
                        TextStyle::Icon,
                        14.0,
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
            folder_details: info
                .then(|| shape(&details, card_width, 18., TextStyle::Secondary, 12., false))
                .flatten(),
            folder_type: values
                .filter(|_| info)
                .and_then(|v| shape(&v[0], card_width, 18., TextStyle::Secondary, 12., false)),
            folder_date: values
                .filter(|_| info)
                .and_then(|v| shape(&v[3], card_width, 16., TextStyle::Secondary, 11., false)),
        };
        if info {
            chrome.row.center_card(
                width,
                [
                    &chrome.name,
                    &chrome.folder_details,
                    &chrome.folder_type,
                    &chrome.folder_date,
                ],
                chrome.glyphs.len(),
            );
        }
        chrome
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
        let uia_active = crate::window::uia::window_active(self.hwnd);
        let previous_zoom = self.dock().map(|dock| dock.zoom);
        let uia_pdf_bounds = if uia_active {
            self.state.pdf.as_ref().map(|reader| reader.body())
        } else {
            None
        };
        if let Some(reader) = &mut self.state.pdf {
            reader.prepare((rect, None), 1., &self.gfx, &self.text, self.strings);
            if uia_pdf_bounds.is_some_and(|before| before != reader.body()) {
                crate::window::uia::auxiliary::changed(self.hwnd);
            }
        }
        if let Some(view) = &mut self.state.image_view {
            view.set_viewport(rect);
        }
        dock::prepare(
            &mut self.chrome.as_mut().unwrap().dock,
            &self.state,
            &self.text,
            w,
            h - INFO_BAR,
        );
        if uia_active && previous_zoom != self.dock().map(|dock| dock.zoom) {
            crate::window::uia::auxiliary::changed(self.hwnd);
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
        if let Some((act, tip)) = self.hover.and_then(|b| b.tip(self.strings).map(|s| (b, s))) {
            if self.tip.as_ref().is_none_or(|(tip, _)| *tip != act) {
                let units: Vec<u16> = tip.encode_utf16().collect();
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
            Some(act) if self.ink.tip_ready => self
                .tip
                .as_ref()
                .filter(|(tip, _)| *tip == act)
                .map(|(_, layout)| (layout, self.button_rect(act))),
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
            frame.fill([0., h - INFO_BAR, w, h], p.layer);
        }
        frame.bitmap([12.0, 9.0, 26.0, 23.0], 14, 14, 56, self.logo, 1.0);
        label(
            frame,
            &self.chrome.title,
            [32.0, 0.0, w - 48.0, CAPTION],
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

        if !self.info {
            self.footer(frame);
            if let Some(dock) = &self.chrome.dock {
                dock.draw(
                    frame,
                    p,
                    self.hover,
                    self.state.pdf.as_ref().is_some_and(|r| r.thumbs_open()),
                );
            }
        }
        let row = &self.chrome.row;
        if let Some(split) = row.split {
            let x = row.rect(split)[0] - 7.;
            frame.line_alpha([x, row.top + 5.], [x, row.top + 25.], p.subtle, 1., 0.55);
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
            let (rect, text, button) =
                toast_geometry(self.rect, self.chrome.dock.as_ref(), toast, reveal);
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

    fn footer(&self, frame: &Frame<'_>) {
        let p = self.palette;
        let bar = self.height - INFO_BAR;
        frame.fill(
            [0., bar, self.width, bar + 1. / frame.dpi_scale()],
            p.border,
        );
        let c = self.chrome;
        let end = c.text_right;
        label(frame, &c.icon, [8., bar + 4., 24., bar + 22.], p.link);
        label(frame, &c.name, [32., bar + 4., end, bar + 22.], p.ink);
        let mut x = 8.;
        for field in &c.metadata {
            frame.text_layout(field, [x, bar + 26., end, bar + 42.], p.subtle, 1.);
            x += field.width() + 12.;
        }
        label(
            frame,
            &c.count,
            [end + 12., bar + 13., c.row.left - 12., bar + 33.],
            p.subtle,
        );
    }

    fn info_card(&mut self, frame: &Frame<'_>) -> bool {
        let l = self.chrome.row.left;
        let r = self.width + 88. - l;
        let y = self.chrome.row.top - 94.;
        frame.clip(self.rect);
        let result = self.state.result.as_ref().unwrap();
        let icon_rect = [l - 88., y + 26., l - 16., y + 98.];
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
            label(frame, &self.chrome.icon, icon_rect, self.palette.link);
            true
        };
        label(
            frame,
            &self.chrome.name,
            [l, y, r, y + 24.],
            self.palette.ink,
        );
        for (offset, line) in [
            (28., &self.chrome.folder_details),
            (50., &self.chrome.folder_type),
            (72., &self.chrome.folder_date),
        ] {
            label(
                frame,
                line,
                [l, y + offset, r, y + offset + 18.],
                self.palette.subtle,
            );
        }
        label(
            frame,
            &self.chrome.count,
            [l, y + 128., r, y + 148.],
            self.palette.subtle,
        );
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
            Button::RetryOffice | Button::Reveal | Button::Reader(_) => {}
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
                    let theme = crate::theme::palette();
                    let ink = theme.disabled_ink(theme.text_primary, enabled);
                    frame.text_layout(glyph, rect, ink.rgb, theme.disabled_opacity(enabled, 0.38));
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
                if hover {
                    frame.rounded_fill(rect, 6., if pressed { p.border } else { p.zebra });
                }
                draw_chevron(frame, p, [x, y], d, hover, enabled);
            }
        }
    }
}

fn draw_chevron(
    frame: &Frame<'_>,
    p: Palette,
    [x, y]: [f32; 2],
    direction: f32,
    hover: bool,
    enabled: bool,
) {
    let opacity = if hover {
        1.
    } else if enabled {
        0.4
    } else {
        0.16
    };
    let tip = [x + 4. * direction, y];
    for end in [[x - 4. * direction, y - 7.], [x - 4. * direction, y + 7.]] {
        if !hover {
            // Keep contrast on opposite-tone images without a second visible contour.
            let width = if enabled { 1.8 } else { 3.5 };
            frame.line_alpha(end, tip, p.background, width, opacity);
        }
        frame.line_alpha(end, tip, p.ink, 1.5, opacity);
    }
}

/// Toast box, text box and (export toast, PR-29) reveal button rect, bottom-centred
/// in the content area. Shared by painting and hit-testing.
fn toast_geometry(
    content: [f32; 4],
    dock: Option<&dock::Dock>,
    toast: &TextLayout,
    reveal: Option<&TextLayout>,
) -> ([f32; 4], [f32; 4], Option<[f32; 4]>) {
    let [l, _, r, b] = content;
    let b = dock.map_or(b, |dock| dock.rect[1]);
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

#[cfg(test)]
mod tests;

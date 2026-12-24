//! Image viewer (fit / zoom / pan, lazy high-resolution decode) and the font sample card.
//! The geometry is `oriel_preview::zoom::View`, shared with Quick Look (M6.5).
use super::payload::{ImageBitmap, ImageSource, Payload, HIRES_PIXELS};
use super::*;
use crate::{strings::Strings, theme};
use oriel_preview::pdf::Caret;

use oriel_render::{PrivateFont, TextLayout, TextStyle};

/// Zoom bar under the image (− / 适应 / 1:1 / + and the zoom percentage).
pub(super) const BAR: f32 = 32.0;
const BUTTON_WIDTHS: [f32; 4] = [28.0, 44.0, 36.0, 28.0];
const BUTTON_HEIGHT: f32 = 24.0;
const MIN_HEIGHT: f32 = 120.0;

#[derive(Default)]
pub(super) enum HiRes {
    #[default]
    None,
    Pending,
    Ready(ImageBitmap),
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ZoomAction {
    Out,
    Fit,
    Actual,
    In,
}

impl ZoomAction {
    const ALL: [Self; 4] = [Self::Out, Self::Fit, Self::Actual, Self::In];

    #[cfg(not(feature = "release"))]
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "out" => Self::Out,
            "fit" => Self::Fit,
            "1:1" | "actual" => Self::Actual,
            "in" => Self::In,
            _ => return None,
        })
    }
}

pub(super) struct ImageLabels {
    percent: u32,
    scale: f32,
    label: Option<TextLayout>,
    buttons: [Option<TextLayout>; 4],
}

pub(super) struct FontBlock {
    lang: oriel_core::language::Lang,
    width: f32,
    scale: f32,
    private: Option<PrivateFont>,
    loaded: bool,
    /// Shown in the badge line; kept for the Dev `preview_state` fields.
    #[cfg_attr(feature = "release", allow(dead_code))]
    family: String,
    #[cfg_attr(feature = "release", allow(dead_code))]
    faces: u32,
    lines: Vec<(TextLayout, f32, bool, f32)>,
    separators: [f32; 2],
    breaks: [usize; 2],
    pub widest: f32,
    pub height: f32,
}

fn surface(dark: bool) -> (u32, u32, u32) {
    crate::theme::viewer::surface(dark)
}

fn inside([left, top, right, bottom]: [f32; 4], [x, y]: [f32; 2]) -> bool {
    (left..right).contains(&x) && (top..bottom).contains(&y)
}

impl State {
    fn image_payload(&self) -> Option<&payload::ImagePayload> {
        match &self.result.as_ref()?.payload {
            Payload::Image(image) => Some(image),
            _ => None,
        }
    }

    /// Image area inside the type area, above the zoom bar.
    pub(super) fn image_viewport(&self) -> Option<[f32; 4]> {
        self.image_payload()?;
        let [left, top, right, bottom] = self.type_rect()?;
        Some([
            left + 1.0,
            top + 1.0,
            right - 1.0,
            (bottom - self.image_bar_height()).max(top + 2.0),
        ])
    }

    fn image_bar_height(&self) -> f32 {
        (BAR * self.scale()).max(24.0)
    }

    fn image_buttons(&self) -> Option<[[f32; 4]; 4]> {
        let [_, _, right, bottom] = self.type_rect().filter(|_| self.image_view.is_some())?;
        let s = self.scale();
        let height = (BUTTON_HEIGHT * s).max(20.0);
        let top = bottom - (self.image_bar_height() + height) / 2.0;
        let mut x = right - 6.0 * s;
        let mut rects = [[0.0; 4]; 4];
        for (i, width) in BUTTON_WIDTHS.iter().enumerate().rev() {
            let width = (width * s).max(20.0);
            rects[i] = [x - width, top, x, top + height];
            x -= width + 4.0 * s;
        }
        Some(rects)
    }

    pub(super) fn image_button_at(&self, point: [f32; 2]) -> Option<ZoomAction> {
        let rects = self.image_buttons()?;
        (0..4)
            .find(|&i| inside(rects[i], point))
            .map(|i| ZoomAction::ALL[i])
    }

    pub(super) fn in_image(&self, point: [f32; 2]) -> bool {
        self.image_viewport()
            .is_some_and(|rect| inside(rect, point))
    }

    /// Type-area height for an image: the fitted image plus the zoom bar, bounded by
    /// the space above the metadata table.
    pub(super) fn image_card_height(&self, available: f32) -> f32 {
        let (Some(image), Some([left, _, right, _])) = (self.image_payload(), self.rect) else {
            return MIN_HEIGHT;
        };
        let width = (right - left - 2.0 * 12.0 - 2.0).max(1.0);
        let natural = image.original.map(|side| side.max(1) as f32);
        let scale = (width / natural[0]).min(1.0);
        let s = self.scale();
        (natural[1] * scale + self.image_bar_height() + 2.0)
            .clamp(MIN_HEIGHT * s, available.max((MIN_HEIGHT + 40.0) * s))
    }

    pub(super) fn sync_image_view(&mut self) {
        if let (Some(viewport), Some(view)) = (self.image_viewport(), self.image_view.as_mut()) {
            view.set_viewport(viewport);
        }
    }

    pub(super) fn zoom_image(&mut self, action: ZoomAction, anchor: Option<[f32; 2]>) -> bool {
        self.sync_image_view();
        let Some(view) = self.image_view.as_mut() else {
            return false;
        };
        match action {
            ZoomAction::Out => view.step(false, anchor),
            ZoomAction::In => view.step(true, anchor),
            ZoomAction::Fit => view.reset(),
            ZoomAction::Actual => view.zoom_to(1.0, anchor),
        }
        self.zoom_at = Some(Instant::now());
        true
    }

    pub(super) fn pan_image(&mut self, delta: [f32; 2]) -> bool {
        self.sync_image_view();
        let Some(view) = self.image_view.as_mut() else {
            return false;
        };
        view.pan(delta);
        self.zoom_at = Some(Instant::now());
        true
    }

    /// Path to decode at high resolution when the fit-size bitmap is visibly too coarse.
    fn hires_wanted(&self, dpi_scale: f32) -> Option<PathBuf> {
        let image = self.image_payload()?;
        let view = self.image_view.as_ref()?;
        (image.source == ImageSource::Decoded
            && matches!(self.hires, HiRes::None)
            && view.wants_more_pixels(
                [image.bitmap.width, image.bitmap.height],
                dpi_scale,
                HIRES_PIXELS,
            ))
        .then(|| image.path.clone())
    }

    fn shown_bitmap(&self) -> Option<&ImageBitmap> {
        match &self.hires {
            HiRes::Ready(bitmap) => Some(bitmap),
            _ => self.image_payload().map(|image| &image.bitmap),
        }
    }

    pub(super) fn prepare_image_labels(&mut self, engine: &TextEngine, strings: &Strings) {
        let Some(view) = &self.image_view else {
            return;
        };
        let s = self.scale();
        let percent = (view.scale() * 1000.0).round() as u32;
        if self
            .image_labels
            .as_ref()
            .is_some_and(|l| l.percent == percent && l.scale == s)
        {
            return;
        }
        let height = (BUTTON_HEIGHT * s).max(20.0);
        let shape = |text: &str, width: f32, style, font| {
            let units: Vec<_> = text.encode_utf16().collect();
            engine
                .layout_sized(
                    &units,
                    width,
                    height,
                    style,
                    false,
                    (s != 1.0).then_some(font * s),
                )
                .ok()
        };
        let tenths = percent % 10;
        let label = if percent < 100 && tenths != 0 {
            format!("{}.{}%", percent / 10, tenths)
        } else {
            format!("{}%", (percent + 5) / 10)
        };
        let buttons = match self.image_labels.take().filter(|old| old.scale == s) {
            Some(labels) => labels.buttons,
            None => {
                let texts = ["\u{2212}", strings.preview_zoom_fit(), "1:1", "+"];
                std::array::from_fn(|i| {
                    let layout = shape(
                        texts[i],
                        (BUTTON_WIDTHS[i] * s).max(20.0),
                        TextStyle::Name,
                        13.0,
                    );
                    if let Some(layout) = &layout {
                        let _ = layout.center();
                    }
                    layout
                })
            }
        };
        self.image_labels = Some(ImageLabels {
            percent,
            scale: s,
            label: shape(&label, 72.0 * s, TextStyle::Secondary, 12.0),
            buttons,
        });
    }

    fn image_text_point(&self, point: [f32; 2], drag: bool) -> Option<[f32; 2]> {
        let viewport = self.image_viewport()?;
        let mut view = self.image_view?;
        view.set_viewport(viewport);
        self.image_text
            .as_ref()?
            .point_at(point, view.dest(), viewport, drag)
    }

    pub(super) fn image_text_cursor(&self, point: [f32; 2]) -> bool {
        self.image_text_point(point, false)
            .is_some_and(|point| self.image_text.as_ref().is_some_and(|text| text.hit(point)))
    }

    pub(super) fn image_text_down(&mut self, point: [f32; 2]) -> Option<Caret> {
        let point = self.image_text_point(point, false);
        self.image_text.as_mut()?.begin(point)
    }

    pub(super) fn image_text_drag(&mut self, start: Caret, point: [f32; 2]) -> bool {
        let Some(point) = self.image_text_point(point, true) else {
            return false;
        };
        self.image_text
            .as_mut()
            .is_some_and(|text| text.drag(start, point))
    }

    pub(super) fn prepare_ocr_status(&mut self, engine: &TextEngine, strings: &Strings) {
        let text = self
            .ocr_notice
            .map(|(notice, _)| strings.ocr_notice(notice))
            .or_else(|| {
                self.image_text
                    .as_ref()
                    .is_some_and(ImageText::busy)
                    .then(|| strings.ocr_running())
            });
        let area = self
            .pdf
            .as_deref()
            .map(pdf::Reader::body)
            .or_else(|| self.image_viewport());
        let status = text.zip(area).and_then(|(text, [l, t, r, b])| {
            let [width, height] = if self.ocr_notice.is_some() {
                [310., 60.]
            } else {
                [174., 32.]
            };
            let rect = [l + 6., t + 6., (l + width).min(r - 4.), (t + height).min(b)];
            (rect[2] - rect[0] > 12. && rect[3] > rect[1]).then_some((text, rect))
        });
        if self
            .ocr_status
            .as_ref()
            .map(|label| (label.text.as_str(), label.rect))
            != status
        {
            self.ocr_status =
                status.map(|(text, rect)| pdf::Label::status(engine, text.into(), rect));
        }
    }

    pub(super) fn draw_ocr_status(&self, frame: &Frame<'_>, bounds: [f32; 4]) {
        let Some(status) = &self.ocr_status else {
            return;
        };
        let palette = pdf::Palette::panel(self.dark);
        frame.clip(bounds);
        frame.rounded_fill(status.rect, 5., palette.chrome);
        status.draw(frame, palette.ink);
        frame.unclip();
    }

    pub(super) fn draw_image(&self, frame: &Frame<'_>, rect: [f32; 4]) {
        let (fill, ink, secondary) = surface(self.dark);
        frame.rounded_fill(rect, 8.0, fill);
        let (Some(view), Some(viewport), Some(bitmap)) = (
            self.image_view.as_ref(),
            self.image_viewport(),
            self.shown_bitmap(),
        ) else {
            return;
        };
        // The view was synced in `prepare`; scrolling the panel only moves the viewport.
        let mut view = *view;
        view.set_viewport(viewport);
        frame.clip(viewport);
        frame.bitmap(
            view.dest(),
            bitmap.width,
            bitmap.height,
            bitmap.stride,
            &bitmap.pixels,
            1.0,
        );
        if let Some(text) = &self.image_text {
            let accent = pdf::Palette::panel(self.dark).accent;
            for fraction in text.selection_boxes() {
                frame.rounded_fill_alpha(
                    image_text::shown_rect(fraction, 0, view.dest()),
                    0.,
                    accent,
                    0.30,
                );
            }
        }
        frame.unclip();
        self.draw_ocr_status(frame, viewport);
        let Some(labels) = &self.image_labels else {
            return;
        };
        let s = self.scale();
        if let Some(label) = &labels.label {
            let height = (BUTTON_HEIGHT * s).max(20.0);
            let top = rect[3] - (self.image_bar_height() + height) / 2.0;
            frame.text_layout(
                label,
                [rect[0] + 10.0 * s, top, rect[0] + 82.0 * s, top + height],
                secondary,
                1.0,
            );
        }
        if let Some(buttons) = self.image_buttons() {
            for (button, layout) in buttons.iter().zip(&labels.buttons) {
                if crate::theme::palette().is_high_contrast {
                    let p = crate::controls::button_paint(
                        crate::theme::palette(),
                        crate::controls::ButtonStyle::Normal,
                        true,
                        crate::controls::Visual::default(),
                    );
                    frame.rounded_fill(*button, 4. * s, p.fill);
                    frame.rounded_outline(*button, 4. * s, 1., p.border);
                    if let Some(layout) = layout {
                        frame.text_layout(layout, *button, p.foreground, 1.);
                    }
                    continue;
                }
                frame.rounded_fill(
                    *button,
                    4.0 * s,
                    crate::theme::viewer::image_button(self.dark),
                );
                if let Some(layout) = layout {
                    frame.text_layout(layout, *button, ink, 1.0);
                }
            }
        }
    }

    /// Builds the font samples for `width` (panel width); the private face is loaded once
    /// per result from the worker's bytes, which are then released.
    pub(super) fn prepare_font(&mut self, engine: &TextEngine, strings: &Strings, width: f32) {
        let s = self.scale();
        let Some(result) = self.result.as_mut() else {
            return;
        };
        let Payload::Font(font) = &mut result.payload else {
            return;
        };
        let inner = (width - 2.0 * 12.0 - 24.0).max(40.0);
        if let Some(block) = self
            .font
            .as_mut()
            .filter(|block| block.scale == s && block.lang == strings.lang())
        {
            if block.width != width {
                block.width = width;
                for (layout, _, _, _) in &mut block.lines {
                    let _ = layout.reflow(inner, 1.0);
                    if layout.width() > inner {
                        layout.cache_visible_glyphs(engine);
                    }
                }
                block.position_lines();
            }
            return;
        }
        let parsed = font.info.as_ref().map(|info| info.family.clone());
        let (private, loaded) = match self.font.take() {
            Some(block) => (block.private, block.loaded),
            None => {
                let private = font
                    .bytes
                    .take()
                    .and_then(|bytes| engine.private_font(&bytes, parsed.as_deref()).ok());
                let loaded = private.is_some();
                (private, loaded)
            }
        };
        let family = parsed
            .clone()
            .or_else(|| private.as_ref().map(PrivateFont::family))
            .unwrap_or_else(|| result.name.clone());
        let faces = font
            .info
            .as_ref()
            .map(|info| info.faces)
            .or_else(|| private.as_ref().map(PrivateFont::faces))
            .unwrap_or(1);
        let mut lines = Vec::new();
        let push = |lines: &mut Vec<_>,
                    text: &str,
                    size: f32,
                    face: bool,
                    centered: bool,
                    secondary: bool,
                    gap: f32| {
            let units: Vec<_> = text.encode_utf16().collect();
            let face = private.as_ref().filter(|_| face);
            if let Ok(mut layout) = engine.sample_layout(&units, inner, size * s, face, centered) {
                if s < 1.0 && layout.untrimmed(1.0).is_ok() {
                    let _ = layout.set_width(inner.max(layout.width()));
                }
                if layout.width() > inner {
                    layout.cache_visible_glyphs(engine);
                }
                lines.push((layout, 0.0, secondary, gap));
            }
        };
        let faces_text = if faces > 1 {
            format!(" ({faces})")
        } else {
            String::new()
        };
        push(
            &mut lines,
            &format!("{} \u{00b7} {family}{faces_text}", font.badge),
            11.0,
            false,
            true,
            true,
            8.0,
        );
        if !loaded {
            push(
                &mut lines,
                strings.preview_font_fallback(),
                11.0,
                false,
                true,
                true,
                8.0,
            );
        }
        push(
            &mut lines,
            "AaBbCcDdEeFfGgHhIiJjKk",
            24.0,
            true,
            true,
            false,
            8.0,
        );
        push(
            &mut lines,
            "0123456789 !@#$%^&*()",
            18.0,
            true,
            true,
            true,
            8.0,
        );
        let first_break = lines.len();
        push(
            &mut lines,
            "다람쥐 헌 쳇바퀴에 타고파",
            20.0,
            true,
            true,
            false,
            8.0,
        );
        push(
            &mut lines,
            "The quick brown fox jumps over the lazy dog",
            14.0,
            true,
            true,
            true,
            8.0,
        );
        let second_break = lines.len();
        for (size, secondary) in [(12.0, true), (16.0, true), (24.0, false), (36.0, false)] {
            push(
                &mut lines,
                &format!("{size}px - Preview"),
                size,
                true,
                false,
                secondary,
                4.0,
            );
        }
        let mut block = FontBlock {
            lang: strings.lang(),
            width,
            scale: s,
            private,
            loaded,
            family,
            faces,
            lines,
            separators: [0.0; 2],
            breaks: [first_break, second_break],
            widest: 0.0,
            height: 0.0,
        };
        block.position_lines();
        self.font = Some(block);
    }

    pub(super) fn draw_font(&self, frame: &Frame<'_>, rect: [f32; 4]) {
        let Some(block) = &self.font else {
            return;
        };
        let (fill, ink, secondary) = surface(self.dark);
        frame.rounded_fill(rect, 8.0, fill);
        frame.clip(rect);
        let px = 1.0 / frame.dpi_scale();
        for y in block.separators {
            let y = rect[1] + y + 4.0 * block.scale;
            frame.fill(
                [rect[0] + 12.0, y, rect[2] - 12.0, y + px],
                theme::palette().border_subtle,
            );
        }
        let scrolling = self.font_max() > 0.0;
        if scrolling {
            frame.clip([rect[0] + 12.0, rect[1], rect[2] - 12.0, rect[3]]);
        }
        for (layout, top, dim, _) in &block.lines {
            let x = rect[0] + 12.0 - self.font_x;
            let y = rect[1] + top;
            let color = if *dim { secondary } else { ink };
            if scrolling {
                frame.text_layout_clipped_x(
                    layout,
                    [x, y],
                    [rect[0] + 12.0, rect[2] - 12.0],
                    color,
                );
            } else {
                frame.text_layout(
                    layout,
                    [x, y, rect[2] - 12.0, y + layout.height()],
                    color,
                    1.0,
                );
            }
        }
        if scrolling {
            frame.unclip();
        }
        frame.unclip();
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn ocr_fields(&self) -> [(&'static str, String); 3] {
        if let Some(text) = &self.image_text {
            text.fields()
        } else if let Some(reader) = &self.pdf {
            reader.ocr_fields()
        } else {
            [
                ("ocr_busy", "0".into()),
                ("ocr_chars", "0".into()),
                ("ocr_selected", "0".into()),
            ]
        }
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn image_fields(&self) -> Vec<(&'static str, String)> {
        let mut fields = Vec::new();
        if let (Some(image), Some(view)) = (self.image_payload(), self.image_view.as_ref()) {
            let shown = self.shown_bitmap();
            fields.extend([
                (
                    "image_decoded",
                    format!("{}x{}", image.bitmap.width, image.bitmap.height),
                ),
                (
                    "image_original",
                    format!("{}x{}", image.original[0], image.original[1]),
                ),
                ("image_orientation", image.orientation.to_string()),
                (
                    "image_source",
                    match image.source {
                        ImageSource::Decoded => "decoded",
                        ImageSource::Thumbnail => "thumbnail",
                    }
                    .into(),
                ),
                ("image_zoom", format!("{:.2}", view.scale() * 100.0)),
                ("image_fitted", view.fitted().to_string()),
                ("image_offset", format!("{:?}", view.offset())),
                ("image_dest", format!("{:?}", view.dest())),
                ("image_viewport", format!("{:?}", view.viewport())),
                (
                    "image_hires",
                    match &self.hires {
                        HiRes::None => "none",
                        HiRes::Pending => "pending",
                        HiRes::Ready(_) => "ready",
                        HiRes::Failed => "failed",
                    }
                    .into(),
                ),
                (
                    "image_shown",
                    shown.map_or_else(String::new, |b| format!("{}x{}", b.width, b.height)),
                ),
                ("image_interpolation", "linear".into()),
            ]);
        }
        if let Some(block) = &self.font {
            fields.extend([
                ("font_private", block.loaded.to_string()),
                ("font_family", block.family.clone()),
                ("font_faces", block.faces.to_string()),
                (
                    "font_private_family",
                    block
                        .private
                        .as_ref()
                        .map_or_else(String::new, PrivateFont::family),
                ),
                ("font_block_height", format!("{:.1}", block.height)),
            ]);
        }
        fields
    }
}

impl FontBlock {
    fn position_lines(&mut self) {
        let mut top = 10.0 * self.scale;
        self.widest = 0.0;
        for (i, (layout, y, _, gap)) in self.lines.iter_mut().enumerate() {
            for (after, separator) in self.breaks.into_iter().zip(&mut self.separators) {
                if i == after {
                    *separator = top;
                    top += 9.0 * self.scale;
                }
            }
            *y = top;
            top += layout.height() + *gap * self.scale;
            self.widest = self.widest.max(layout.width());
        }
        self.height = top + 8.0 * self.scale;
    }
}

impl App {
    pub(super) fn preview_zoom(
        &mut self,
        id: PaneId,
        action: ZoomAction,
        anchor: Option<[f32; 2]>,
    ) -> bool {
        let zoomed = self
            .win
            .panes
            .get_mut(id)
            .is_some_and(|pane| pane.preview.zoom_image(action, anchor));
        if zoomed {
            self.request_hires(id);
            changed(self, true);
        }
        zoomed
    }

    pub(super) fn preview_pan(&mut self, id: PaneId, delta: [f32; 2]) -> bool {
        let panned = self
            .win
            .panes
            .get_mut(id)
            .is_some_and(|pane| pane.preview.pan_image(delta));
        if panned {
            changed(self, true);
        }
        panned
    }

    /// Wheel over the image with exactly the configured modifier zooms at the cursor.
    pub(super) fn preview_wheel_zoom(
        &mut self,
        id: PaneId,
        point: [f32; 2],
        delta: i16,
        modifiers: [bool; 3],
    ) -> bool {
        let Some(pane) = self.win.panes.get(id) else {
            return false;
        };
        let p = &pane.preview;
        if delta == 0
            || !p.in_image(point)
            || !oriel_preview::zoom::zoom_modifier(
                p.zoom_modifier,
                modifiers[0],
                modifiers[1],
                modifiers[2],
            )
        {
            return false;
        }
        let action = if delta > 0 {
            ZoomAction::In
        } else {
            ZoomAction::Out
        };
        self.preview_zoom(id, action, Some(point));
        true
    }

    fn request_hires(&mut self, id: PaneId) {
        let dpi_scale = self.g.dpi().max(96.0) / 96.0;
        let Some(pane) = self.win.panes.get(id) else {
            return;
        };
        let Some(path) = pane.preview.hires_wanted(dpi_scale) else {
            return;
        };
        let Some(generation) = pane.preview.result.as_ref().map(|r| r.request.generation) else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let request = worker::HiResRequest {
            pane: id,
            generation,
            path,
            cancel: cancel.clone(),
        };
        let assets = self.win.services.shell.preview_assets();
        if self
            .win
            .services
            .preview
            .send_hires(&self.window_slot, assets, request)
        {
            if let Some(pane) = self.win.panes.get_mut(id) {
                pane.preview.hires = HiRes::Pending;
                pane.preview.hires_cancel = Some(cancel);
            }
        }
    }
}

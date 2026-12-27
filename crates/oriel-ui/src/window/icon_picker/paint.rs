use super::*;
use crate::{
    controls::{button_paint, button_width, ButtonStyle, Visual},
    strings::Strings,
    theme::{self, metrics::CARD_RADIUS, metrics::CONTROL_RADIUS},
};
use folder_icons::{centered, draw_icon, sharp_placement};
use oriel_core::language::Lang;
use oriel_render::{TextLayout, TextStyle};

const TEXT_SIZE: f32 = 13.0;
const TITLE_SIZE: f32 = 15.0;
const CURRENT_ICON_SIDE: f32 = 40.0;
const COLOR_DOT: f32 = 16.0;
const COLOR_RING: f32 = 23.0;
/// Glyphs of the Windows icon font.
const CLOSE_GLYPH: u16 = 0xE8BB;
const FOLDER_GLYPH: u16 = 0xE8B7;
const DRIVE_GLYPH: u16 = 0xEDA2;

/// The texts have to be shaped again if any of this changes.
#[derive(PartialEq)]
struct Contents {
    client: [f32; 2],
    language: Lang,
    title: String,
    error: Option<String>,
}

pub(super) struct Texts {
    contents: Contents,
    title: TextLayout,
    error: Option<TextLayout>,
    pages: [TextLayout; 3],
    usual: TextLayout,
    browse: TextLayout,
    close: TextLayout,
    /// For themes without an icon pack.
    usual_icon: TextLayout,
}

impl Texts {
    fn new(
        engine: &TextEngine,
        strings: &Strings,
        contents: Contents,
        is_drive: bool,
    ) -> Result<(Self, Layout)> {
        let usual = strings.t(Key::Icon_Usual);
        let browse = strings.t(Key::SshKeyBrowse);
        let layout = Layout::new(
            contents.client,
            measured_button_width(engine, usual)?,
            measured_button_width(engine, browse)?,
        );
        let page = |page: Page| {
            centered_text(
                engine,
                page_name(strings, page),
                layout.pages[page as usize],
            )
        };
        let name = size_of(layout.name);
        let glyph = if is_drive { DRIVE_GLYPH } else { FOLDER_GLYPH };
        let texts = Self {
            title: text(engine, &contents.title, name, TextStyle::Title, TITLE_SIZE)?,
            error: match &contents.error {
                Some(error) => {
                    // The name is above it.
                    let half = [name[0], name[1] * 0.5];
                    Some(text(engine, error, half, TextStyle::Secondary, 12.0)?)
                }
                None => None,
            },
            pages: [page(Page::Presets)?, page(Page::Emoji)?, page(Page::Files)?],
            usual: centered_text(engine, usual, layout.usual)?,
            browse: centered_text(engine, browse, layout.browse)?,
            close: centered_glyph(engine, CLOSE_GLYPH, layout.close, 10.0)?,
            usual_icon: centered_glyph(engine, glyph, layout.current_icon, CURRENT_ICON_SIDE)?,
            contents,
        };
        Ok((texts, layout))
    }
}

pub(super) fn page_name(strings: &Strings, page: Page) -> &'static str {
    match page {
        Page::Presets => strings.t(Key::Icon_Pictures),
        Page::Emoji => strings.t(Key::Icon_Emoji),
        Page::Files => "Windows",
    }
}

fn size_of([left, top, right, bottom]: Area) -> [f32; 2] {
    [right - left, bottom - top]
}

fn text(
    engine: &TextEngine,
    text: &str,
    [width, height]: [f32; 2],
    style: TextStyle,
    size: f32,
) -> Result<TextLayout> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    engine.layout_sized(&wide, width, height, style, false, Some(size))
}

fn centered_text(engine: &TextEngine, content: &str, area: Area) -> Result<TextLayout> {
    let layout = text(engine, content, size_of(area), TextStyle::Name, TEXT_SIZE)?;
    layout.center()?;
    Ok(layout)
}

fn centered_glyph(engine: &TextEngine, glyph: u16, area: Area, size: f32) -> Result<TextLayout> {
    let [width, height] = size_of(area);
    let layout =
        engine.layout_sized(&[glyph], width, height, TextStyle::Icon, false, Some(size))?;
    layout.center()?;
    Ok(layout)
}

fn measured_button_width(engine: &TextEngine, content: &str) -> Result<f32> {
    const WIDEST: f32 = 170.0;
    let mut layout = text(engine, content, [1.0, 1.0], TextStyle::Name, TEXT_SIZE)?;
    layout.untrimmed(0.0)?;
    Ok(button_width(layout.width(), WIDEST))
}

impl App {
    pub(in crate::window) fn prepare_icon_picker(&mut self) {
        let scale = self.g.dpi().max(96.0) / 96.0;
        let client = [
            self.geometry.width as f32 / scale,
            self.geometry.height as f32 / scale,
        ];
        let strings = self.win.active().model.strings;
        let (Some(picker), Some(engine)) = (self.icon_picker.as_deref_mut(), &self.text) else {
            return;
        };
        let shown_before = picker.shown_to_screen_readers();
        if picker.current.generation != folder_icons::generation() {
            picker.read_current();
        }
        if let Err(problem) = picker.prepare_texts(engine, strings, client) {
            error(&self.diag, &format!("icon picker text: {problem}"));
        }
        picker.prepare_file_icons(scale);
        picker.prepare_scroll();
        picker.prepare_emoji_box(strings, scale);
        if picker.shown_to_screen_readers() != shown_before {
            uia::chrome::invalidate_surface(Surface::IconPicker);
        }
    }
}

impl Picker {
    pub(super) fn title(&self, strings: &Strings) -> String {
        match self.places.as_slice() {
            [place] => crate::pane::drag::display_name(place),
            places => strings.batch_count(places.len()),
        }
    }

    fn prepare_texts(
        &mut self,
        engine: &TextEngine,
        strings: &Strings,
        client: [f32; 2],
    ) -> Result<()> {
        let contents = Contents {
            client,
            language: strings.lang(),
            title: self.title(strings),
            error: self.error.clone(),
        };
        let is_current = |texts: &Texts| texts.contents == contents;
        if !self.texts.as_ref().is_some_and(is_current) {
            let (texts, layout) = Texts::new(engine, strings, contents, self.shows_drive())?;
            self.texts = Some(texts);
            self.layout = layout;
        }
        Ok(())
    }

    /// Starts to read the icons, again if they are needed in another size.
    fn prepare_file_icons(&mut self, scale: f32) {
        let side = (ICON_SIDE * scale).round() as u32;
        let has_them = self
            .file_icons
            .as_ref()
            .is_some_and(|files| files.side == side);
        if self.page != Page::Files || has_them {
            return;
        }
        match FileIcons::read(self.window, side, self.picked_file.clone()) {
            Ok(files) => self.file_icons = Some(files),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn prepare_scroll(&mut self) {
        if std::mem::take(&mut self.reveals_current) {
            if let Some(cell) = self.current_cell() {
                self.scroll = self.layout.scroll_to(cell, self.scroll);
            }
        }
        // The window may be larger than before.
        self.set_scroll(self.scroll);
    }

    fn prepare_emoji_box(&mut self, strings: &Strings, scale: f32) {
        let state = emoji_box::BoxState {
            is_shown: self.page == Page::Emoji,
            is_focused: self.focus == Spot::EmojiBox,
            outline: self.layout.tools.map(|edge| (edge * scale).round() as i32),
            dpi: (scale * 96.0).round() as u32,
            hint: strings.t(Key::Icon_EmojiHint),
            name: strings.t(Key::Icon_Emoji),
        };
        if state != self.box_state {
            self.box_state = state;
            let _ = platform::post_with(self.window, WM_ICON_PICKER, SYNC);
        }
    }

    fn shows_drive(&self) -> bool {
        self.places[0].parent().is_none()
    }

    pub(in crate::window) fn draw(&self, frame: &Frame<'_>, client: [f32; 2]) {
        let Some(texts) = &self.texts else {
            return;
        };
        draw_card(frame, client, self.layout.card);
        self.draw_head(frame, texts);
        self.draw_pages(frame, texts);
        match self.page {
            Page::Presets => self.draw_colors(frame),
            Page::Emoji => self.draw_box_outline(frame),
            Page::Files => self.draw_button(frame, Spot::Browse, &texts.browse),
        }
        self.draw_cells(frame);
        self.draw_scroll_bar(frame);
        if self.shows_focus && self.focus != Spot::EmojiBox {
            let palette = theme::palette();
            let area = self.area_of(self.focus);
            let (width, color) = (palette.focus_stroke_width, palette.focus_visual);
            frame.clip(self.focus_clip());
            frame.rounded_outline(inset(area, 1.0), CONTROL_RADIUS, width, color);
            frame.unclip();
        }
    }

    /// Icons can be partly scrolled out of view, and so can their focus.
    fn focus_clip(&self) -> Area {
        if matches!(self.focus, Spot::Cell(_)) {
            self.layout.cells
        } else {
            self.layout.card
        }
    }

    fn draw_head(&self, frame: &Frame<'_>, texts: &Texts) {
        let palette = theme::palette();
        let ink = palette.text_primary.rgb;
        let area = self.layout.current_icon;
        let place = &self.places[0];
        if folder_icons::draw(frame, place, area, ink, 1.0).is_none() {
            self.draw_usual_icon(frame, texts);
        }
        let mut name = self.layout.name;
        if let Some(error) = &texts.error {
            let height = name[3] - name[1];
            // The text is in the middle of its area, so this moves it up.
            name[1] -= height * 0.25;
            let below = [
                name[0],
                self.layout.name[1] + height * 0.5,
                name[2],
                name[3],
            ];
            let color = if palette.is_high_contrast {
                palette.text_primary
            } else {
                palette.danger_toast
            };
            frame.text_layout(error, below, color, 1.0);
        }
        frame.text_layout(&texts.title, name, palette.text_primary, 1.0);
        if self.current.is_changed {
            self.draw_button(frame, Spot::Usual, &texts.usual);
        }
        self.draw_highlight(frame, Spot::Close, false);
        let color = palette.row_text(false, self.hover == Some(Spot::Close));
        frame.text_layout(&texts.close, self.layout.close, color, 1.0);
    }

    fn draw_usual_icon(&self, frame: &Frame<'_>, texts: &Texts) {
        let palette = theme::palette();
        let (area, side) = (self.layout.current_icon, CURRENT_ICON_SIDE);
        let ink = palette.text_primary.rgb;
        let drawn = if self.shows_drive() {
            let color = palette.text_secondary.rgb;
            appearance_assets::structural_icon(frame, |g| g.drive, side, area, color, 1.0)
        } else {
            appearance_assets::folder_icon(frame, side, area, ink, 1.0)
        };
        if !drawn {
            frame.text_layout(&texts.usual_icon, area, palette.text_secondary, 1.0);
        }
    }

    fn draw_pages(&self, frame: &Frame<'_>, texts: &Texts) {
        let palette = theme::palette();
        let [first, _, last] = self.layout.pages;
        let track = [first[0], first[1], last[2], last[3]];
        frame.rounded_fill(track, CONTROL_RADIUS, palette.bg_layer2);
        for (page, text) in Page::ALL.into_iter().zip(&texts.pages) {
            let spot = Spot::Page(page);
            let is_shown = page == self.page;
            self.draw_highlight(frame, spot, is_shown);
            let color = palette.row_text(is_shown, self.hover == Some(spot));
            frame.text_layout(text, self.area_of(spot), color, 1.0);
        }
    }

    fn draw_colors(&self, frame: &Frame<'_>) {
        let palette = theme::palette();
        for (index, color) in COLORS.into_iter().enumerate() {
            let area = self.layout.color(index);
            let fill = if color == FolderTagColor::None {
                palette.tab_folder_icon
            } else {
                theme::PaintColor::opaque(color.rgb())
            };
            frame.rounded_fill(centered(area, COLOR_DOT), COLOR_DOT * 0.5, fill);
            let is_hovered = self.hover == Some(Spot::Color(index));
            let ring = if color == self.color {
                Some((2.0, palette.text_primary))
            } else {
                is_hovered.then_some((1.0, palette.text_tertiary))
            };
            if let Some((width, color)) = ring {
                let area = centered(area, COLOR_RING);
                frame.rounded_outline(area, COLOR_RING * 0.5, width, color);
            }
        }
    }

    fn draw_box_outline(&self, frame: &Frame<'_>) {
        let palette = theme::palette();
        let (width, color) = if self.focus == Spot::EmojiBox {
            (palette.focus_stroke_width, palette.textbox_focus_border)
        } else {
            (1.0, palette.border_control)
        };
        frame.rounded_fill(self.layout.tools, CONTROL_RADIUS, palette.content);
        frame.rounded_outline(self.layout.tools, CONTROL_RADIUS, width, color);
    }

    fn draw_button(&self, frame: &Frame<'_>, spot: Spot, text: &TextLayout) {
        let area = self.area_of(spot);
        let visual = Visual {
            hover: self.hover == Some(spot),
            pressed: self.pressed == Some(Pressed::Spot(spot)),
            focused: false,
        };
        let paint = button_paint(theme::palette(), ButtonStyle::Normal, true, visual);
        frame.rounded_fill(area, CONTROL_RADIUS, paint.fill);
        frame.rounded_outline(area, CONTROL_RADIUS, 1.0, paint.border);
        frame.text_layout(text, area, paint.foreground, 1.0);
    }

    /// The background of what is chosen or under the mouse.
    fn draw_highlight(&self, frame: &Frame<'_>, spot: Spot, is_chosen: bool) {
        let palette = theme::palette();
        let color = if is_chosen {
            palette.list_selected
        } else if self.hover == Some(spot) {
            palette.bg_hover
        } else {
            return;
        };
        frame.rounded_fill(inset(self.area_of(spot), 2.0), CONTROL_RADIUS, color);
    }

    fn draw_cells(&self, frame: &Frame<'_>) {
        let palette = theme::palette();
        let chosen = self.current_cell();
        frame.clip(self.layout.cells);
        for index in self.layout.visible_cells(self.scroll, self.cell_count()) {
            let spot = Spot::Cell(index);
            let is_chosen = chosen == Some(index);
            self.draw_highlight(frame, spot, is_chosen);
            let ink = palette.row_text(is_chosen, self.hover == Some(spot)).rgb;
            let area = centered(self.area_of(spot), ICON_SIDE);
            self.draw_cell_icon(frame, index, area, ink);
        }
        frame.unclip();
    }

    fn draw_cell_icon(&self, frame: &Frame<'_>, index: usize, area: Area, ink: u32) {
        match self.page {
            Page::Presets => {
                let icon = FolderIcon::Preset(&PRESETS[index], self.color);
                draw_icon(frame, &icon, area, ink, 1.0);
            }
            Page::Emoji => {
                if let Some(emoji) = Emoji::parse(EMOJI[index]) {
                    draw_icon(frame, &FolderIcon::Emoji(emoji), area, ink, 1.0);
                }
            }
            Page::Files => {
                let icon = self
                    .file_icons
                    .as_ref()
                    .and_then(|files| files.icons.get(index));
                if let Some(icon) = icon {
                    let bitmap = &icon.bitmap;
                    let (width, height) = (bitmap.width, bitmap.height);
                    let area = sharp_placement(area, [width, height], frame.dpi_scale());
                    // One that is late for this frame is there in the next.
                    frame.bitmap(area, width, height, bitmap.stride, &bitmap.pixels, 1.0);
                }
            }
        }
    }

    fn draw_scroll_bar(&self, frame: &Frame<'_>) {
        let Some([left, top, right, bottom]) = self.layout.thumb(self.scroll, self.cell_count())
        else {
            return;
        };
        // Narrower than the part that reacts to the mouse.
        let bar = [left + 4.0, top + 2.0, right - 2.0, bottom - 2.0];
        frame.rounded_fill(bar, 2.0, theme::palette().scrollbar_thumb);
    }
}

fn draw_card(frame: &Frame<'_>, [width, height]: [f32; 2], card: Area) {
    let palette = theme::palette();
    frame.fill([0.0, 0.0, width, height], palette.scrim_modal);
    if !palette.is_high_contrast {
        frame.soft_shadow(card, CARD_RADIUS, 24.0, palette.soft_shadow_opacity);
    }
    frame.rounded_fill(card, CARD_RADIUS, palette.content);
    frame.rounded_outline(card, CARD_RADIUS, 1.0, palette.border_subtle);
}

fn inset([left, top, right, bottom]: Area, by: f32) -> Area {
    [left + by, top + by, right - by, bottom - by]
}

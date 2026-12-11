use super::*;
use crate::{
    command_bar::{sort_dir_glyph, sort_field_glyph, ViewHighlight, BTN_RADIUS, GROUP_RADIUS},
    pane::context_menu::{Cmd, Labels, SubKind},
    strings::Strings,
    theme,
};
use oriel_core::catalogue::Key;
use oriel_fs::{SortColumn, SortDirection};
use oriel_render::{TextLayout, TextStyle};

pub(super) const SPLIT_GLYPH: u16 = 0xE89A;

pub(super) struct Glyphs {
    dpi: u32,
    layouts: Vec<(u16, TextLayout)>,
}

pub(super) struct Tooltip {
    hit: BarHit,
    text: TextLayout,
}

pub(super) struct WorkspaceLabels {
    dpi: u32,
    lang: oriel_core::language::Lang,
    add: TextLayout,
    arrangements: [TextLayout; 3],
}

impl WorkspaceLabels {
    fn new(engine: &TextEngine, dpi: u32, strings: &Strings) -> Result<Self> {
        use crate::workspace::Arrangement::*;
        let layout = |label: &str, width| {
            engine.layout_sized(
                &label.encode_utf16().collect::<Vec<_>>(),
                width,
                28.0,
                TextStyle::Name,
                false,
                Some(crate::window::appearance_assets::chrome_font(12.0)),
            )
        };
        Ok(Self {
            dpi,
            lang: strings.lang(),
            add: layout(strings.add_pane(), 72.0)?,
            arrangements: [
                layout(strings.pane_arrangement(Horizontal), 72.0)?,
                layout(strings.pane_arrangement(Vertical), 72.0)?,
                layout(strings.pane_arrangement(Grid), 72.0)?,
            ],
        })
    }
}

fn glyph(hit: BarHit) -> (u16, f32, f32) {
    let (code, width, size) = match hit {
        BarHit::DirectMiller => (0xF0E2, 28.0, 14.0),
        BarHit::DirectDetails => (0xE8EF, 28.0, 14.0),
        BarHit::DirectList => (0xE80A, 28.0, 14.0),
        BarHit::DirectIcons => (0xE91B, 28.0, 14.0),
        BarHit::ViewDropdown => (0xE70D, 24.0, 10.0),
        BarHit::NewDropdown => (0xE70D, 20.0, 8.0),
        BarHit::Extract => (0xE8B7, 28.0, 16.0),
        BarHit::NewFolder => (0xE8F4, 28.0, 16.0),
        BarHit::Cut => (0xE8C6, 28.0, 16.0),
        BarHit::Copy => (0xE8C8, 28.0, 16.0),
        BarHit::Paste => (0xE77F, 28.0, 16.0),
        BarHit::Rename => (0xE8AC, 28.0, 16.0),
        BarHit::Delete | BarHit::BinDeletePermanent => (0xE74D, 28.0, 16.0),
        BarHit::BinRestore => (0xE845, 28.0, 16.0),
        BarHit::BinEmpty => (0xE894, 28.0, 16.0),
        BarHit::BinRefresh => (0xE72C, 28.0, 16.0),
        BarHit::SortDropdown | BarHit::AddPane | BarHit::Arrangement => (0, 0.0, 0.0),
        // Segoe "TwoPage" (two columns) for RemixIcon ri-layout-column-fill.
        BarHit::Split => (SPLIT_GLYPH, 28.0, 16.0),
        BarHit::Preview => (preview::PREVIEW_GLYPH, 28.0, 16.0),
    };
    (code, width, size)
}

impl Glyphs {
    fn new(engine: &TextEngine, dpi: u32) -> Result<Self> {
        let sort_fields = [
            SortColumn::Name,
            SortColumn::Modified,
            SortColumn::Size,
            SortColumn::Type,
        ]
        .map(|c| (sort_field_glyph(c), 20.0, 14.0));
        let sort_directions = [SortDirection::Ascending, SortDirection::Descending]
            .map(|d| (sort_dir_glyph(d), 20.0, 10.0));
        let mut layouts = Vec::new();
        for (code, width, size) in BarHit::ALL
            .into_iter()
            .filter(|h| {
                !matches!(
                    h,
                    BarHit::SortDropdown | BarHit::AddPane | BarHit::Arrangement
                )
            })
            .map(glyph)
            .chain(sort_fields)
            .chain(sort_directions)
        {
            // The two chevrons have different sizes and widths.
            let key = if code == 0xE70D && width == 20.0 {
                0
            } else {
                code
            };
            if layouts.iter().any(|(k, _)| *k == key) {
                continue;
            }
            layouts.push((
                key,
                engine.layout_sized(
                    &[code],
                    width,
                    28.0,
                    TextStyle::Icon,
                    false,
                    Some(appearance_assets::chrome_font(size)),
                )?,
            ));
        }
        Ok(Self { dpi, layouts })
    }
    fn draw(&self, frame: &Frame<'_>, key: u16, rect: [f32; 4], color: u32, opacity: f32) {
        if let Some((_, layout)) = self.layouts.iter().find(|(k, _)| *k == key) {
            frame.text_layout(layout, rect, color, opacity);
        }
    }
}

fn tooltip_label(strings: &Strings, hit: BarHit) -> String {
    let (text, shortcut) = accessibility_label(strings, hit);
    super::super::hub::bindings()
        .first_text(shortcut)
        .map_or_else(|| text.clone(), |key| format!("{text} ({key})"))
}

pub(super) fn accessibility_label(strings: &Strings, hit: BarHit) -> (String, &'static str) {
    match hit {
        BarHit::DirectMiller => (
            strings.cmd(&Cmd::View(ViewMode::MillerColumns)),
            "span.view.miller",
        ),
        BarHit::DirectDetails => (
            strings.cmd(&Cmd::View(ViewMode::Details)),
            "span.view.details",
        ),
        BarHit::DirectList => (strings.cmd(&Cmd::View(ViewMode::List)), "span.view.list"),
        BarHit::DirectIcons => (strings.t(Key::Icons).into(), "span.view.icon"),
        BarHit::ViewDropdown => (strings.sub(SubKind::View), "span.view.menu"),
        BarHit::NewDropdown => (strings.sub(SubKind::New), "span.edit.newMenu"),
        BarHit::SortDropdown => (strings.sub(SubKind::Sort), "span.view.sortMenu"),
        BarHit::Preview => (strings.preview_toggle().into(), "span.view.preview"),
        BarHit::AddPane => (strings.add_pane().into(), ""),
        BarHit::Arrangement => (strings.arrangement_tooltip().into(), ""),
        BarHit::Extract => (
            strings.t(Key::Ui_ops_describe_2).into(),
            "span.edit.extractHere",
        ),
        BarHit::NewFolder => (strings.cmd(&Cmd::NewFolder), "span.edit.newFolder"),
        BarHit::Cut => (strings.cmd(&Cmd::Cut), "span.edit.cut"),
        BarHit::Copy => (strings.cmd(&Cmd::Copy), "span.edit.copy"),
        BarHit::Paste => (strings.cmd(&Cmd::Paste), "span.edit.paste"),
        BarHit::Rename => (strings.cmd(&Cmd::Rename), "span.edit.rename"),
        BarHit::Delete => (strings.cmd(&Cmd::Delete), "span.edit.delete"),
        BarHit::BinRestore => (strings.cmd(&Cmd::Bin(BinAction::Restore)), "span.edit.undo"),
        BarHit::BinDeletePermanent => (
            strings.cmd(&Cmd::Bin(BinAction::Delete)),
            "span.edit.delete",
        ),
        BarHit::BinEmpty => (strings.cmd(&Cmd::Bin(BinAction::Empty)), ""),
        BarHit::BinRefresh => (
            strings.cmd(&Cmd::Bin(BinAction::Refresh)),
            "span.view.refresh",
        ),
        // The correct key (fixes 05 #1: legacy showed Ctrl+Shift+S).
        BarHit::Split => (
            strings.t(Key::Ui_paint_tooltip_label_1).into(),
            "span.view.splitView",
        ),
    }
}

impl App {
    pub(in crate::window) fn prepare_command_bar(&mut self) {
        let dpi = self.ui.dpi();
        if self.first_frame && self.command_bar.state.multi.is_some() {
            let strings = self.win.active().model.strings;
            if self
                .command_bar
                .workspace_labels
                .as_ref()
                .is_none_or(|labels| labels.dpi != dpi || labels.lang != strings.lang())
            {
                if let Some(engine) = &self.text {
                    match WorkspaceLabels::new(engine, dpi, strings) {
                        Ok(labels) => self.command_bar.workspace_labels = Some(labels),
                        Err(e) => error(&self.diag, &format!("workspace toolbar layouts: {e}")),
                    }
                }
            }
        }
        if !self.first_frame
            || self
                .command_bar
                .glyphs
                .as_ref()
                .is_some_and(|g| g.dpi == dpi)
        {
            return;
        }
        if let Some(engine) = &self.text {
            match Glyphs::new(engine, dpi) {
                Ok(glyphs) => self.command_bar.glyphs = Some(glyphs),
                Err(e) => error(&self.diag, &format!("command bar layouts: {e}")),
            }
        }
    }
    pub(super) fn bar_tooltip_tick(&mut self) {
        platform::kill_timer(self.hwnd, TIMER_BAR_TOOLTIP);
        let Some(hit) = self.command_bar.hover else {
            return;
        };
        if self.command_bar.capturing || popup::is_open() || self.bar_button_rect(hit).is_none() {
            return;
        }
        let Some(engine) = &self.text else { return };
        let width = (self.geometry.width as f32 / self.bar_scale() - 16.0).clamp(1.0, 360.0);
        let text = tooltip_label(self.win.active().model.strings, hit);
        match engine.layout(
            &text.encode_utf16().collect::<Vec<_>>(),
            width,
            18.0,
            TextStyle::Secondary,
            false,
        ) {
            Ok(text) => {
                self.command_bar.tooltip = Some(Tooltip { hit, text });
                changed(self, true);
            }
            Err(e) => error(&self.diag, &format!("command bar tooltip: {e}")),
        }
    }
}

impl CommandBarState {
    pub(in crate::window) fn draw(
        &self,
        frame: &Frame<'_>,
        bar: &BarLayout,
        scale: f32,
        first_frame: bool,
    ) {
        let [l, t, r, b] = bar.viewport;
        if l >= r || t >= b {
            return;
        }
        frame.clip(bar.viewport);
        let px = 1.0 / scale;
        // 02 §7.1: bottom border only for a single pane (split: the pane headers
        // draw their own).
        if !self.state.split {
            frame.fill([l, b - px, r, b], theme::palette().border_subtle);
        }
        if let Some(pill) = bar.pill {
            frame.rounded_fill(pill, GROUP_RADIUS, theme::palette().bg_layer2);
        }
        if first_frame {
            for [x, t, _, b] in bar.separators.into_iter().flatten() {
                let x = (x * scale).round() / scale;
                frame.fill([x, t, x + px, b], theme::palette().border_subtle);
            }
            if let Some(glyphs) = &self.glyphs {
                for hit in BarHit::ALL {
                    if bar.visible_rect(hit).is_some() {
                        if let Some(rect) = bar.rect(hit) {
                            self.draw_button(frame, glyphs, hit, rect);
                        }
                    }
                }
            }
        }
        frame.unclip();
    }

    fn draw_button(&self, frame: &Frame<'_>, glyphs: &Glyphs, hit: BarHit, rect: [f32; 4]) {
        let highlight = match hit {
            BarHit::DirectMiller => Some(ViewHighlight::Miller),
            BarHit::DirectDetails => Some(ViewHighlight::Details),
            BarHit::DirectList => Some(ViewHighlight::List),
            BarHit::DirectIcons => Some(ViewHighlight::Icons),
            _ => None,
        };
        let active = (highlight.is_some() && highlight == self.state.active_view)
            || (hit == BarHit::Split && self.state.split)
            || (hit == BarHit::Preview && self.state.preview_on);
        let enabled = self.state.enabled(hit);
        let bg = if active && hit != BarHit::Split {
            Some(theme::palette().bg_selected)
        } else if enabled && self.press == Some(hit) && self.hover == Some(hit) {
            Some(theme::palette().toolbar_pressed)
        } else {
            None
        };
        if let Some(color) = bg {
            frame.rounded_fill(rect, BTN_RADIUS, color);
        } else if enabled {
            // A15: the hover overlay fades in / out over 150 ms (instant when off).
            let alpha = self.fade.alpha(hit, crate::anim::now_ms());
            if alpha > 0.0 {
                frame.rounded_fill_alpha(rect, BTN_RADIUS, theme::palette().toolbar_hover, alpha);
            }
        }
        let color = if active {
            theme::palette().accent.rgb
        } else if hit == BarHit::BinEmpty {
            crate::theme::palette().danger_caption_close.rgb
        } else if enabled && (self.hover == Some(hit) || self.press == Some(hit)) {
            theme::palette().text_primary.rgb
        } else {
            theme::palette().text_secondary.rgb
        };
        let color = theme::palette()
            .disabled_ink(theme::PaintColor::opaque(color), enabled)
            .rgb;
        let opacity = theme::palette().disabled_opacity(enabled, 0.3);
        if matches!(hit, BarHit::NewFolder | BarHit::Split)
            && appearance_assets::structural_icon(
                frame,
                |g| {
                    if hit == BarHit::NewFolder {
                        g.new_folder
                    } else {
                        g.split_view
                    }
                },
                appearance_assets::chrome_font(16.),
                rect,
                color,
                opacity,
            )
        {
            return;
        }
        if matches!(hit, BarHit::AddPane | BarHit::Arrangement) {
            let Some(labels) = &self.workspace_labels else {
                return;
            };
            let [l, t, r, b] = rect;
            if hit == BarHit::AddPane {
                frame.text_layout(&labels.add, [l + 8.0, t, r - 6.0, b], color, opacity);
            } else if let Some(value) = self.state.multi.and_then(|m| m.arrangement) {
                frame.text_layout(
                    &labels.arrangements[usize::from(value.setting())],
                    [l + 8.0, t, r - 24.0, b],
                    color,
                    opacity,
                );
                glyphs.draw(frame, 0xE70D, [r - 24.0, t, r, b], color, opacity);
            }
        } else if hit == BarHit::SortDropdown {
            let [x, t, r, b] = rect;
            glyphs.draw(
                frame,
                sort_field_glyph(self.state.sort.column),
                [x, t, x + 20.0, b],
                color,
                opacity,
            );
            glyphs.draw(
                frame,
                sort_dir_glyph(self.state.sort.direction),
                [r - 20.0, t, r, b],
                color,
                opacity,
            );
        } else {
            let key = if hit == BarHit::NewDropdown {
                0
            } else {
                glyph(hit).0
            };
            glyphs.draw(frame, key, rect, color, opacity);
        }
    }

    pub(in crate::window) fn draw_tooltip(
        &self,
        frame: &Frame<'_>,
        bar: &BarLayout,
        [w, h]: [f32; 2],
    ) {
        let Some(tooltip) = &self.tooltip else { return };
        let Some(anchor) = bar.visible_rect(tooltip.hit) else {
            return;
        };
        super::super::tooltip::draw(frame, &tooltip.text, anchor, [w, h], false);
    }
}

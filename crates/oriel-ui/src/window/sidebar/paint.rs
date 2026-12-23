use super::*;
use crate::{
    pane::home_page::{drive_glyph, drive_name, size_text},
    sidebar::{badge_text, bin_full, bin_glyph},
    strings::Strings,
    theme,
};
use oriel_core::catalogue::Key;
use oriel_core::view_mode::ViewMode;
use oriel_render::{TextLayout, TextStyle};

struct RowText {
    glyph: TextLayout,
    label: TextLayout,
    inset: f32,
    color: u32,
}

// Row content, icons and language are invalidated with Text. These inputs
// can change without rebuilding its layouts.
#[derive(PartialEq)]
struct PanelKey {
    palette_generation: u64,
    size: [u32; 2],
    dpi: f32,
    width: f32,
    scroll: f32,
    show: Show,
    expanded: bool,
    dots_enabled: bool,
    hover: Option<SideHit>,
    pressed: Option<SideHit>,
    drop_hot: bool,
    favorite_focus: Option<usize>,
    reorder: Option<(SideHit, Option<f32>)>,
    label_focus: Option<usize>,
    /// A15 hover fade of the bottom buttons (M9.13): the cached panel is
    /// redrawn on every fade step, not only when the hovered item changes.
    fade: crate::anim::FadeFingerprint<SideHit>,
}

pub(super) struct Text {
    panel: RefCell<Option<(PanelKey, oriel_render::OpaquePanel)>>,
    strings: &'static Strings,
    home: Option<RowText>,
    group: Option<[RowText; 2]>,
    labels_title: RowText,
    labels: Vec<TextLayout>,
    favorites_caption: TextLayout,
    favorites: Vec<RowText>,
    chevrons: [TextLayout; 2],
    drives: Vec<RowText>,
    cloud_group: [RowText; 2],
    cloud_drives: Vec<RowText>,
    network_caption: RowText,
    network_drives: Vec<RowText>,
    network_lock: TextLayout,
    bin: Option<RowText>,
    badge: Option<TextLayout>,
    help: TextLayout,
    log: TextLayout,
    workspace: TextLayout,
    settings: TextLayout,
}

pub(super) struct Tooltip {
    hit: SideHit,
    lines: Vec<TextLayout>,
}

impl Text {
    fn new(engine: &TextEngine, side: &SidebarState, strings: &'static Strings) -> Result<Self> {
        let glyph = |code, size, w, h| {
            engine.layout_sized(
                &[code],
                w,
                h,
                TextStyle::Icon,
                false,
                Some(appearance_assets::chrome_font(size)),
            )
        };
        let label = |text: &str, w, h, style, size: Option<f32>| {
            engine.layout_sized(
                &text.encode_utf16().collect::<Vec<_>>(),
                w,
                h,
                style,
                false,
                Some(appearance_assets::chrome_font(size.unwrap_or(13.))),
            )
        };
        let badge = badge_text(side.items())
            .map(|text| {
                label(
                    &text,
                    side.width - 56.0,
                    16.0,
                    TextStyle::Status,
                    Some(11.0),
                )
            })
            .transpose()?;
        let badge_space = badge.as_ref().map_or(0.0, |t| t.width() + 20.0);
        let row = |code,
                   h,
                   inset: f32,
                   color,
                   name: &str,
                   style,
                   size,
                   reserved: f32|
         -> Result<RowText> {
            let icon_w = inset - 20.0;
            Ok(RowText {
                glyph: glyph(code, icon_w, icon_w, h)?,
                label: label(
                    name,
                    (side.width - 16.0 - inset - reserved).max(1.0),
                    h,
                    style,
                    size,
                )?,
                inset,
                color,
            })
        };
        let home = side
            .show
            .home
            .then(|| {
                row(
                    0xE80F,
                    28.0,
                    36.0,
                    theme::palette().accent.rgb,
                    strings.view_name(ViewMode::Home),
                    TextStyle::Strong,
                    None,
                    0.0,
                )
            })
            .transpose()?;
        let group = side
            .show
            .drives
            .then(|| {
                let title = |code| {
                    row(
                        code,
                        24.0,
                        30.0,
                        crate::theme::palette().text_secondary.rgb,
                        strings.sidebar_local_disks(),
                        TextStyle::Strong,
                        Some(12.0),
                        0.0,
                    )
                };
                Ok::<_, Error>([title(0xE76C)?, title(0xE70D)?])
            })
            .transpose()?;
        let drives = if side.show.drives {
            side.drives
                .iter()
                .map(|drive| {
                    row(
                        drive_glyph(drive.kind),
                        26.0,
                        36.0,
                        crate::theme::palette().text_secondary.rgb,
                        &drive_name(drive, strings),
                        TextStyle::Name,
                        None,
                        0.0,
                    )
                })
                .collect::<Result<_>>()?
        } else {
            Vec::new()
        };
        let cloud_title = |code| {
            row(
                code,
                24.,
                30.,
                crate::theme::palette().text_secondary.rgb,
                strings.home_sections()[1],
                TextStyle::Strong,
                Some(12.),
                0.,
            )
        };
        let bin = side
            .show
            .bin
            .then(|| {
                row(
                    bin_glyph(side.items()),
                    36.0,
                    36.0,
                    crate::theme::palette().text_secondary.rgb,
                    strings.view_name(ViewMode::RecycleBin),
                    TextStyle::Name,
                    None,
                    badge_space,
                )
            })
            .transpose()?;
        let button = |code| {
            let text = glyph(code, 14.0, 28.0, 24.0)?;
            text.center()?;
            Ok::<_, Error>(text)
        };
        Ok(Self {
            panel: RefCell::default(),
            strings,
            home,
            group,
            labels_title: row(
                if side.show.labels_expanded {
                    0xe70d
                } else {
                    0xe76c
                },
                24.,
                32.,
                crate::theme::palette().text_secondary.rgb,
                strings.color_labels(),
                TextStyle::Strong,
                Some(12.),
                0.,
            )?,
            labels: COLORS
                .into_iter()
                .map(|c| {
                    label(
                        &tags::display_name(strings, c),
                        side.width - 52.,
                        26.,
                        TextStyle::Name,
                        None,
                    )
                })
                .collect::<Result<_>>()?,
            favorites_caption: label(
                strings.t(Key::Favorites),
                side.width - 32.,
                24.,
                TextStyle::Strong,
                Some(12.),
            )?,
            favorites: side
                .favorites
                .rows
                .iter()
                .map(|r| {
                    let k = favorites::kind(&side.favorites.view.known, &r.folder.path);
                    let reserved = if side.favorites.tree {
                        16. + r.depth as f32 * 16.
                    } else {
                        0.
                    };
                    row(
                        0xe8b7,
                        26.,
                        36.,
                        crate::theme::badges::favorite(k),
                        strings.favorite_name(k, &r.folder.name),
                        TextStyle::Name,
                        None,
                        reserved,
                    )
                })
                .collect::<Result<_>>()?,
            chevrons: [glyph(0xe76c, 10., 16., 26.)?, glyph(0xe70d, 10., 16., 26.)?],
            drives,
            cloud_group: [cloud_title(0xe76c)?, cloud_title(0xe70d)?],
            cloud_drives: side
                .cloud_drives
                .iter()
                .map(|drive| {
                    row(
                        // Segoe Fluent / MDL2 "Cloud" (0xEB9C has no glyph in these fonts).
                        0xe753,
                        26.,
                        36.,
                        theme::palette().accent.rgb,
                        &drive.label,
                        TextStyle::Name,
                        None,
                        0.,
                    )
                })
                .collect::<Result<_>>()?,
            network_caption: row(
                if side.show.network_expanded {
                    0xe70d
                } else {
                    0xe76c
                },
                24.,
                30.,
                crate::theme::palette().text_secondary.rgb,
                strings.t(Key::NetworkLocations),
                TextStyle::Strong,
                Some(12.),
                0.,
            )?,
            network_drives: side
                .network_drives
                .iter()
                .map(|drive| {
                    row(
                        drive_glyph(drive.kind),
                        26.,
                        36.,
                        crate::theme::palette().text_secondary.rgb,
                        &drive_name(drive, strings),
                        TextStyle::Name,
                        None,
                        0.,
                    )
                })
                .collect::<Result<_>>()?,
            network_lock: glyph(0xe72e, 10., 12., 14.)?,
            bin,
            badge,
            help: button(0xE897)?,
            log: button(0xE81C)?,
            workspace: button(0xE737)?,
            settings: button(0xE713)?,
        })
    }
}

impl App {
    pub(in crate::window) fn prepare_sidebar(&mut self) {
        if !self.first_frame || !self.sidebar.visible {
            return;
        }
        self.sidebar.dots_enabled = self.tag_dots_enabled();
        let labels = self.tool.is_none() && !self.win.active().log_page.open;
        if self.sidebar.show.color_labels != labels {
            let before = self.sidebar.source_snapshot();
            self.sidebar.show.dots = labels;
            self.sidebar.show.color_labels = labels;
            self.check_sidebar_source(before);
            self.sidebar.scroll = keep_scroll(self.sidebar.scroll, &self.sidebar_layout());
        }
        if self.ui.input.focused == Some(self.ui.sidebar) && self.ui.input.keyboard_cues {
            if self
                .sidebar
                .focused_row()
                .is_none_or(|hit| self.sidebar_layout().rect(hit).is_none())
            {
                let first = self.sidebar.keyboard_rows().next();
                self.sidebar.focus_row(first);
            }
        } else {
            self.sidebar.focus_row(None);
        }
        let strings = self.win.active().model.strings;
        if uia::active() {
            let s = &self.sidebar;
            let key = AccessibilityKey {
                show: s.show,
                expanded: s.expanded,
                dots: s.dots_enabled,
                scroll: s.scroll,
                width: s.width,
                size: [self.geometry.width, self.geometry.height],
                dpi: self.ui.dpi(),
                favorite: s.favorites.focus,
                label: s.label_focus,
                focused: self.ui.input.focused == Some(self.ui.sidebar)
                    && self.ui.input.keyboard_cues,
            };
            if self.sidebar.uia_key != Some(key) {
                self.sidebar.uia_key = Some(key);
                uia::chrome::invalidate_surface(uia::chrome::Surface::Sidebar);
            }
        }
        if self
            .sidebar
            .text
            .as_ref()
            .is_some_and(|text| std::ptr::eq(text.strings, strings))
        {
            return;
        }
        if let Some(engine) = &self.text {
            match Text::new(engine, &self.sidebar, strings) {
                Ok(text) => {
                    self.sidebar.text = Some(text);
                    uia::chrome::invalidate_surface(uia::chrome::Surface::Sidebar);
                }
                Err(e) => error(&self.diag, &format!("sidebar layouts: {e}")),
            }
        }
    }

    pub(super) fn sidebar_tooltip_timer(&mut self) {
        platform::kill_timer(self.hwnd, TIMER_TOOLTIP);
        if !self.first_frame
            || !self.sidebar.visible
            || self.sidebar.owns_pointer()
            || self.strip_blocked()
        {
            return;
        }
        let Some(hit) = self.sidebar.hover else {
            return;
        };
        let Some(engine) = &self.text else { return };
        let strings = self.win.active().model.strings;
        let lines = match hit {
            SideHit::TagDot(i) => [
                DOT_COLORS.get(i).map(|&c| tags::display_name(strings, c)),
                None,
            ],
            SideHit::ColorLabel(i) => {
                [COLORS.get(i).map(|&c| tags::display_name(strings, c)), None]
            }
            SideHit::Favorite(i) => [
                self.sidebar
                    .favorites
                    .rows
                    .get(i)
                    .map(|r| r.folder.path.display().to_string()),
                None,
            ],
            SideHit::Drive(i) => {
                let Some(drive) = self.sidebar.drives.get(i) else {
                    return;
                };
                [Some(drive_name(drive, strings)), size_text(drive, strings)]
            }
            SideHit::Cloud(i) => {
                let Some(drive) = self.sidebar.cloud_drives.get(i) else {
                    return;
                };
                [
                    Some(drive.label.clone()),
                    Some(drive.root.display().to_string()),
                ]
            }
            SideHit::Network(i) => {
                let Some(drive) = self.sidebar.network_drives.get(i) else {
                    return;
                };
                [Some(drive_name(drive, strings)), size_text(drive, strings)]
            }
            SideHit::Workspace | SideHit::Help | SideHit::Settings => {
                let (label, id) = if hit == SideHit::Help {
                    (strings.t(Key::Text_KeyboardShortcuts), "span.window.help")
                } else if hit == SideHit::Settings {
                    (strings.t(Key::Settings_Title), "span.window.settings")
                } else {
                    (strings.sidebar_workspaces(), "span.workspace.open")
                };
                let bindings = hub::bindings();
                let text = bindings
                    .first_text(id)
                    .map_or_else(|| label.to_owned(), |key| format!("{label} ({key})"));
                [Some(text), None]
            }
            _ => return,
        };
        let width = (self.geometry.width as f32 / self.sidebar_scale() - 16.0).min(440.0);
        let lines = lines
            .into_iter()
            .flatten()
            .map(|line| {
                engine.layout(
                    &line.encode_utf16().collect::<Vec<_>>(),
                    width,
                    18.0,
                    TextStyle::Secondary,
                    false,
                )
            })
            .collect::<Result<Vec<_>>>();
        match lines {
            Ok(lines) => {
                self.sidebar.tooltip = Some(Tooltip { hit, lines });
                changed(self, true);
            }
            Err(e) => error(&self.diag, &format!("sidebar tooltip: {e}")),
        }
    }
}

impl SidebarState {
    pub(in crate::window) fn snapshot_paint_ms(&self, height: f32) -> Option<u128> {
        if !self.visible || !self.favorites.view.snapshot_pending() {
            return None;
        }
        let layout = self.layout(height);
        self.text
            .as_ref()?
            .favorites
            .iter()
            .enumerate()
            .any(|(i, _)| layout.visible_rect(SideHit::Favorite(i)).is_some())
            .then(|| self.favorites.view.first_snapshot_paint_ms())
            .flatten()
    }
    pub(in crate::window) fn draw(&self, frame: &Frame<'_>, g: &CaptionGeometry, dpi: f32) {
        if !self.visible || g.height <= 0 || g.width <= 0 {
            return;
        }
        let columns = ShellColumns::compute(g.width, g.height, dpi as u32, self.width());
        let paint = || self.draw_contents(frame, &columns, g.height, dpi);
        let Some(text) = &self.text else {
            return paint();
        };
        let size = [columns.main_left_px.min(g.width) as u32, g.height as u32];
        let key = PanelKey {
            palette_generation: crate::theme::generation(),
            size,
            dpi,
            width: self.width,
            scroll: self.scroll,
            show: self.show,
            expanded: self.expanded,
            dots_enabled: self.dots_enabled,
            hover: self.hover,
            pressed: self.press.as_ref().and_then(|p| p.hit),
            drop_hot: self.drop_hot,
            favorite_focus: self.favorites.focus,
            reorder: self
                .drag
                .as_ref()
                .map(|d| (d.source, d.target.map(|t| t.line))),
            label_focus: self.label_focus,
            fade: self.fade.fingerprint(crate::anim::now_ms()),
        };
        let mut panel = text.panel.borrow_mut();
        if let Some((previous, handle)) = panel.as_mut() {
            if *previous == key {
                return frame.opaque_panel(handle, size, paint);
            }
        }
        // Resizing and sidebar scrolling typically change the key every frame.
        // Draw directly until two consecutive frames have identical inputs.
        *panel = Some((key, Default::default()));
        paint();
    }

    fn draw_contents(&self, frame: &Frame<'_>, columns: &ShellColumns, height_px: i32, dpi: f32) {
        let scale = dpi.max(96.0) / 96.0;
        let edge = columns.sidebar.right as f32 / scale;
        let right = columns.main_left_px as f32 / scale;
        let height = height_px as f32 / scale;
        let px = 1.0 / scale;
        frame.fill([0.0, 0.0, right, height], theme::palette().bg_layer2.rgb);
        frame.fill(
            [right - px, 0.0, right, height],
            theme::palette().border_subtle,
        );

        let layout = self.layout(height);
        let line = |y: f32| {
            let y = (y * scale).round() / scale;
            frame.fill(
                [12.0, y, edge - 12.0, y + px],
                theme::palette().border_subtle,
            );
        };
        frame.clip([0.0, 0.0, edge, height]);
        if let Some(y) = layout.header_line.filter(|&y| y < layout.bottom_line) {
            line(y);
        }
        line(layout.bottom_line);
        if layout.viewport[3] > layout.viewport[1] {
            frame.clip(layout.viewport);
            if let Some(y) = layout.group_line {
                line(y);
            }
            if let Some(text) = &self.text {
                if let Some(r) = layout.rect(SideHit::ColorLabelsToggle) {
                    if layout.visible_sections().next() != Some(Section::Labels) {
                        line(r[1] - 1.);
                    }
                    self.draw_sidebar_row(
                        frame,
                        &layout,
                        SideHit::ColorLabelsToggle,
                        Some(&text.labels_title),
                    );
                    for (i, label) in text.labels.iter().enumerate() {
                        let hit = SideHit::ColorLabel(i);
                        if layout.visible_rect(hit).is_none() {
                            continue;
                        }
                        if let Some([l, t, r, b]) = layout.rect(hit) {
                            self.draw_sidebar_background(frame, hit, [l, t, r, b]);
                            if self.label_focus == Some(i) {
                                frame.rounded_outline(
                                    [l, t, r, b],
                                    8.,
                                    1.,
                                    theme::palette().focus_visual,
                                );
                            }
                            let y = (t + b) * 0.5;
                            frame.rounded_fill(
                                [l + 16., y - 5., l + 26., y + 5.],
                                5.,
                                crate::theme::badges::tag(COLORS[i]),
                            );
                            frame.text_layout(
                                label,
                                [l + 38., t, r - 6., b],
                                theme::palette().text_primary.rgb,
                                1.,
                            );
                        }
                    }
                }
                if let Some(r) = layout.rect(SideHit::FavoritesCaption) {
                    frame.text_layout(
                        &text.favorites_caption,
                        [16., r[1], r[2] - 12., r[3]],
                        crate::theme::palette().text_secondary.rgb,
                        1.,
                    );
                    for (i, row) in text.favorites.iter().enumerate() {
                        self.draw_sidebar_row(frame, &layout, SideHit::Favorite(i), Some(row));
                    }
                }
                self.draw_sidebar_row(
                    frame,
                    &layout,
                    SideHit::GroupToggle,
                    text.group
                        .as_ref()
                        .map(|group| &group[usize::from(self.expanded)]),
                );
                for (i, row) in text.drives.iter().enumerate() {
                    self.draw_sidebar_row(frame, &layout, SideHit::Drive(i), Some(row));
                }
                self.draw_sidebar_row(
                    frame,
                    &layout,
                    SideHit::CloudToggle,
                    Some(&text.cloud_group[usize::from(self.show.cloud_expanded)]),
                );
                for (i, row) in text.cloud_drives.iter().enumerate() {
                    self.draw_sidebar_row(frame, &layout, SideHit::Cloud(i), Some(row));
                }
                self.draw_sidebar_row(
                    frame,
                    &layout,
                    SideHit::NetworkCaption,
                    Some(&text.network_caption),
                );
                for (i, row) in text.network_drives.iter().enumerate() {
                    self.draw_sidebar_row(frame, &layout, SideHit::Network(i), Some(row));
                }
                self.draw_sidebar_row(frame, &layout, SideHit::Bin, text.bin.as_ref());
                if let Some(drag) = &self.drag {
                    let rect = if drag.source.index().is_some() {
                        layout.rect(drag.source)
                    } else {
                        drag.source.section().and_then(|s| layout.block(s))
                    };
                    if let Some(rect) = rect {
                        let palette = theme::palette();
                        frame.rounded_outline(
                            rect,
                            theme::metrics::ROW_RADIUS,
                            2.,
                            if palette.is_high_contrast {
                                palette.focus_visual
                            } else {
                                palette.accent
                            },
                        );
                    }
                    if let Some(target) = drag.target {
                        let y = layout.insertion_line_y(target.line);
                        frame.fill(
                            [8., y - 1., self.width - 8., y + 1.],
                            theme::palette().accent,
                        );
                    }
                }
            }
            frame.unclip();
        }
        if let Some(text) = &self.text {
            if layout.bottom_line > 0.0 {
                frame.clip([0.0, 0.0, edge, layout.bottom_line]);
                self.draw_sidebar_row(frame, &layout, SideHit::Home, text.home.as_ref());
                for (i, c) in DOT_COLORS.into_iter().enumerate() {
                    let hit = SideHit::TagDot(i);
                    if let Some(rect @ [l, t, r, b]) = layout.rect(hit) {
                        let x = (l + r) / 2.;
                        let y = (t + b) / 2.;
                        let dot = [x - 6., y - 6., x + 6., y + 6.];
                        let alpha = if self.dots_enabled {
                            self.draw_sidebar_background(frame, hit, rect);
                            1.
                        } else {
                            theme::palette().disabled_opacity(false, 0.35)
                        };
                        let ink = theme::palette().disabled_ink(
                            theme::PaintColor::opaque(crate::theme::badges::tag(c)),
                            self.dots_enabled,
                        );
                        if c != oriel_core::tags::FolderTagColor::None {
                            frame.rounded_fill_alpha(dot, 6., ink, alpha);
                        }
                        frame.rounded_outline_alpha(dot, 6., 1., ink, alpha);
                    }
                }
                frame.unclip();
            }
            for (item, glyph) in [
                (SideHit::Help, &text.help),
                (SideHit::Log, &text.log),
                (SideHit::Workspace, &text.workspace),
                (SideHit::Settings, &text.settings),
            ] {
                if let Some(rect) = layout.rect(item) {
                    self.draw_sidebar_background(frame, item, rect);
                    let hot = self.hover == Some(item)
                        || self.press.as_ref().is_some_and(|p| p.hit == Some(item));
                    frame.text_layout(
                        glyph,
                        rect,
                        if hot {
                            theme::palette().text_primary.rgb
                        } else {
                            theme::palette().text_secondary.rgb
                        },
                        1.0,
                    );
                }
            }
        }
        frame.unclip();
    }

    fn draw_sidebar_background(&self, frame: &Frame<'_>, item: SideHit, rect: [f32; 4]) {
        let hover = self.hover == Some(item);
        let pressed = self.press.as_ref().is_some_and(|p| p.hit == Some(item));
        if super::unified_button(item) {
            // A15: the hover overlay fades in / out over 150 ms; press is instant.
            if hover && pressed {
                frame.rounded_fill(
                    rect,
                    theme::metrics::CONTROL_RADIUS,
                    theme::palette().bg_active,
                );
            } else {
                let alpha = self.fade.alpha(item, crate::anim::now_ms());
                if alpha > 0.0 {
                    frame.rounded_fill_alpha(
                        rect,
                        theme::metrics::CONTROL_RADIUS,
                        theme::palette().bg_hover,
                        alpha,
                    );
                }
            }
            return;
        }
        if hover || (item == SideHit::Bin && self.drop_hot) {
            frame.rounded_fill(
                rect,
                theme::metrics::ROW_RADIUS,
                if hover
                    && pressed
                    && !matches!(
                        item,
                        SideHit::Help | SideHit::Log | SideHit::Workspace | SideHit::Settings
                    )
                {
                    theme::palette().bg_selected
                } else if hover && pressed {
                    theme::palette().bg_active
                } else {
                    theme::palette().bg_hover
                },
            );
        }
    }

    fn draw_sidebar_row(
        &self,
        frame: &Frame<'_>,
        layout: &SidebarLayout,
        item: SideHit,
        text: Option<&RowText>,
    ) {
        let Some(text) = text else { return };
        if layout.visible_rect(item).is_none() {
            return;
        }
        let Some(rect @ [l, top, right, bottom]) = layout.rect(item) else {
            return;
        };
        self.draw_sidebar_background(frame, item, rect);
        let hc_ink = theme::palette().row_text(false, self.hover == Some(item));
        let mut l = l;
        let mut custom = None;
        if let SideHit::Favorite(i) = item {
            let Some(row) = self.favorites.rows.get(i) else {
                return;
            };
            if self.favorites.focus == Some(i) {
                frame.rounded_outline(
                    rect,
                    theme::metrics::ROW_RADIUS,
                    theme::palette().focus_stroke_width,
                    theme::palette().focus_visual,
                );
            }
            if self.favorites.tree {
                l += row.depth as f32 * 16.;
                if let Some(text) = &self.text {
                    if self.favorites.chevron(&row.folder.path) {
                        let expanded =
                            usize::from(self.favorites.expanded.contains(&row.folder.path));
                        frame.text_layout(
                            &text.chevrons[expanded],
                            [l + 6., top, l + 22., bottom],
                            crate::theme::palette().text_secondary.rgb,
                            1.,
                        );
                    }
                }
                l += 16.;
            }
            if self.favorites.custom {
                custom = self
                    .favorites
                    .view
                    .icons
                    .get(&row.folder.path)
                    .and_then(Option::as_ref);
            }
        }
        let x = l + 8.0;
        let bitmap_drawn = custom.is_some_and(|b| {
            frame.bitmap(
                [x, top + 5., x + 16., top + 21.],
                b.width,
                b.height,
                b.stride,
                &b.pixels,
                1.,
            )
        });
        let color = if theme::palette().is_high_contrast {
            hc_ink.rgb
        } else {
            text.color
        };
        let packed = !bitmap_drawn
            && custom.is_none()
            && matches!(
                item,
                SideHit::Drive(_)
                    | SideHit::Cloud(_)
                    | SideHit::Network(_)
                    | SideHit::Bin
                    | SideHit::Favorite(_)
            )
            && {
                let favorite = match item {
                    SideHit::Favorite(i) => self.favorites.rows.get(i),
                    _ => None,
                };
                let expanded = self.favorites.tree
                    && favorite
                        .is_some_and(|row| self.favorites.expanded.contains(&row.folder.path));
                if !expanded
                    && favorite.is_some_and(|row| {
                        favorites::kind(&self.favorites.view.known, &row.folder.path).is_none()
                    })
                {
                    appearance_assets::folder_icon(
                        frame,
                        appearance_assets::chrome_font(16.),
                        [x, top, l + text.inset - 12., bottom],
                        color,
                        1.,
                    )
                } else {
                    appearance_assets::structural_icon(
                        frame,
                        |g| match item {
                            SideHit::Drive(i) => match self.drives.get(i).map(|d| d.kind) {
                                Some(oriel_shell::home::DriveKind::Removable) => g.removable,
                                Some(oriel_shell::home::DriveKind::CdRom) => g.cd_rom,
                                Some(oriel_shell::home::DriveKind::Network) => g.network,
                                _ => g.drive,
                            },
                            SideHit::Cloud(_) => g.cloud,
                            SideHit::Network(_) => g.network,
                            SideHit::Bin => {
                                if self.items().unwrap_or(0) > 0 {
                                    g.recycle_bin_full
                                } else {
                                    g.recycle_bin_empty
                                }
                            }
                            SideHit::Favorite(_) if expanded => g.folder_open,
                            _ => g.folder,
                        },
                        appearance_assets::chrome_font(16.),
                        [x, top, l + text.inset - 12., bottom],
                        color,
                        1.,
                    )
                }
            };
        if !bitmap_drawn && !packed {
            frame.text_layout(
                &text.glyph,
                [x, top, l + text.inset - 12.0, bottom],
                if theme::palette().is_high_contrast {
                    hc_ink.rgb
                } else {
                    text.color
                },
                1.0,
            );
        }
        let mut label_right = right - 8.0;
        if let SideHit::Network(i) = item {
            if self
                .network_drives
                .get(i)
                .is_some_and(|d| super::super::network::needs_auth(&d.root))
            {
                if let Some(text) = &self.text {
                    frame.rounded_fill(
                        [x + 9., top + 12., x + 21., top + 25.],
                        2.,
                        theme::palette().bg_layer2.rgb,
                    );
                    frame.text_layout(
                        &text.network_lock,
                        [x + 9., top + 11., x + 21., top + 25.],
                        crate::theme::palette().text_secondary.rgb,
                        1.,
                    );
                }
            }
        }
        if item == SideHit::Bin {
            if bin_full(self.items()) {
                let y = (top + bottom) * 0.5 - 9.0;
                frame.rounded_fill(
                    [x + 12.0, y, x + 17.0, y + 5.0],
                    2.5,
                    theme::palette().accent,
                );
            }
            if let Some(badge) = self.text.as_ref().and_then(|text| text.badge.as_ref()) {
                let badge_w = badge.width() + 12.0;
                let badge_h = badge.height() + 2.0;
                let left = label_right - badge_w;
                let y = (top + bottom - badge_h) * 0.5;
                frame.rounded_fill(
                    [left, y, label_right, y + badge_h],
                    8.0,
                    theme::palette().bg_hover,
                );
                frame.text_layout(
                    badge,
                    [left + 6.0, y + 1.0, label_right - 6.0, y + badge_h - 1.0],
                    theme::palette().text_primary.rgb,
                    1.0,
                );
                label_right = left - 8.0;
            }
        }
        frame.text_layout(
            &text.label,
            [l + text.inset, top, label_right, bottom],
            if theme::palette().is_high_contrast {
                hc_ink.rgb
            } else if item == SideHit::GroupToggle {
                crate::theme::palette().text_secondary.rgb
            } else {
                theme::palette().text_primary.rgb
            },
            1.0,
        );
    }

    pub(in crate::window) fn draw_tooltip(&self, frame: &Frame<'_>, [w, h]: [f32; 2]) {
        let Some(tooltip) = &self.tooltip else { return };
        let Some(row) = self.layout(h).visible_rect(tooltip.hit) else {
            return;
        };
        if matches!(
            tooltip.hit,
            SideHit::Favorite(_) | SideHit::TagDot(_) | SideHit::ColorLabel(_)
        ) {
            if let Some(line) = tooltip.lines.first() {
                super::super::tooltip::draw(frame, line, row, [w, h], false);
            }
            return;
        }
        let width = (tooltip
            .lines
            .iter()
            .map(TextLayout::width)
            .fold(0.0, f32::max)
            + 16.0)
            .min(w);
        let height = (8.0 + tooltip.lines.len() as f32 * 18.0).min(h);
        let side = self.width + crate::sidebar::SPLITTER;
        let (x, y) = if side + width <= w {
            (side, row[1])
        } else {
            (row[0], row[3] + 4.0)
        };
        let x = x.clamp(0.0, (w - width).max(0.0));
        let y = y.clamp(0.0, (h - height).max(0.0));
        let rect = [x, y, x + width, y + height];
        frame.rounded_fill(
            rect,
            theme::metrics::POPUP_RADIUS,
            theme::palette().content.rgb,
        );
        frame.rounded_outline_alpha(
            rect,
            theme::metrics::POPUP_RADIUS,
            1.0,
            theme::palette().border_subtle,
            1.0,
        );
        frame.clip(rect);
        for (i, line) in tooltip.lines.iter().enumerate() {
            let top = y + 4.0 + i as f32 * 18.0;
            frame.text_layout(
                line,
                [x + 8.0, top, x + width - 8.0, top + 18.0],
                theme::palette().text_primary.rgb,
                1.0,
            );
        }
        frame.unclip();
    }
}

use super::*;
use crate::{
    pane::home_page::{drive_glyph, drive_name, size_text},
    sidebar::{badge_text, bin_full, bin_glyph, Group, VisibleRow},
    strings::Strings,
    theme,
};
use oriel_core::catalogue::Key;
use oriel_core::view_mode::ViewMode;
use oriel_render::{TextLayout, TextStyle};
use std::{collections::HashMap, path::Path};

/// The arrow in front of a favorite and one level of folders below it.
const TREE_ARROW: f32 = 16.;
const TREE_STEP: f32 = 16.;
const RAIL_ICON: f32 = 18.;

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
    folder_icons: u64,
    size: [u32; 2],
    dpi: f32,
    width: f32,
    scroll: f32,
    show: Show,
    dots_enabled: bool,
    hover: Option<SideHit>,
    pressed: Option<SideHit>,
    drop_hot: bool,
    favorite_focus: Option<usize>,
    reorder: Option<(SideHit, Option<f32>)>,
    rail: Option<(f32, Option<SideHit>)>,
    label_focus: Option<usize>,
    /// A15 hover fade of the bottom buttons (M9.13): the cached panel is
    /// redrawn on every fade step, not only when the hovered item changes.
    fade: crate::anim::FadeFingerprint<SideHit>,
}

struct RailRowText {
    icon: TextLayout,
    name: TextLayout,
}

struct RailDriveText {
    row: RailRowText,
    letter: TextLayout,
}

enum RailMark<'a> {
    Icon(&'a TextLayout),
    LabelDot(usize),
}

struct RailText {
    home: TextLayout,
    favorites: Vec<RailRowText>,
    labels: Vec<TextLayout>,
    drives: Vec<RailDriveText>,
    cloud: Vec<RailRowText>,
    bin: RailRowText,
    settings: RailRowText,
}

fn known_glyph(kind: Option<oriel_shell::quick_access::KnownFolder>) -> u16 {
    use oriel_shell::quick_access::KnownFolder::*;
    match kind {
        Some(Desktop) => 0xe7f4,
        Some(Downloads) => 0xe896,
        Some(Documents) => 0xe8a5,
        Some(Pictures) => 0xeb9f,
        Some(Music) => 0xec4f,
        Some(Videos) => 0xe714,
        None => 0xe8b7,
    }
}

fn favorite_glyph_and_color(
    favorites: &favorite_rows::Favorites,
    path: &std::path::Path,
) -> (u16, u32) {
    let kind = favorites::kind(&favorites.view.known, path);
    (known_glyph(kind), crate::theme::badges::favorite(kind))
}

enum FavoriteIcon<'a> {
    Custom(&'a oriel_shell::IconBitmap),
    Known,
    Folder { open: bool },
}

struct FavoriteIconBounds {
    bitmap: [f32; 4],
    pack_size: f32,
    pack: [f32; 4],
    glyph: [f32; 4],
}

/// Entries of different kinds line up when they share a group.
#[derive(Clone, Copy, Default)]
struct GroupLook {
    /// Room for the arrows of the favorites tree.
    indent: f32,
    /// Without other entries to line up with, the labels keep their own place.
    only_labels: bool,
}

impl GroupLook {
    fn new(group: &Group, favorites_tree: bool) -> Self {
        let mut hits = group.rows.iter().map(|row| row.hit);
        let only_labels = hits
            .clone()
            .all(|hit| matches!(hit, SideHit::ColorLabel(_)));
        let has_favorite = hits.any(|hit| matches!(hit, SideHit::Favorite(_)));
        Self {
            indent: if favorites_tree && has_favorite {
                TREE_ARROW
            } else {
                0.
            },
            only_labels,
        }
    }
}

struct FullText {
    looks: Vec<(Section, GroupLook)>,
    home: Option<RowText>,
    drives_caption: [RowText; 2],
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

impl FullText {
    fn look(&self, group: Section) -> GroupLook {
        let look = self.looks.iter().find(|look| look.0 == group);
        look.map_or_else(GroupLook::default, |look| look.1)
    }

    /// The text of a caption or an entry that is drawn like a row of files.
    fn row(&self, hit: SideHit, show: &Show) -> Option<&RowText> {
        match hit {
            SideHit::ColorLabelsToggle => Some(&self.labels_title),
            SideHit::GroupToggle => Some(&self.drives_caption[usize::from(show.drives_expanded)]),
            SideHit::CloudToggle => Some(&self.cloud_group[usize::from(show.cloud_expanded)]),
            SideHit::NetworkCaption => Some(&self.network_caption),
            SideHit::Favorite(i) => self.favorites.get(i),
            SideHit::Drive(i) => self.drives.get(i),
            SideHit::Cloud(i) => self.cloud_drives.get(i),
            SideHit::Network(i) => self.network_drives.get(i),
            _ => None,
        }
    }
}

enum BodyText {
    Full(Box<FullText>),
    Rail(Box<RailText>),
}

pub(super) struct Text {
    body: BodyText,
    panel: RefCell<Option<(PanelKey, oriel_render::OpaquePanel)>>,
    strings: &'static Strings,
    toggle: TextLayout,
    pin: TextLayout,
}

pub(super) struct Tooltip {
    pub(super) hit: SideHit,
    lines: Vec<TextLayout>,
}

fn layout_glyph(engine: &TextEngine, code: u16, size: f32, w: f32, h: f32) -> Result<TextLayout> {
    engine.layout_sized(
        &[code],
        w,
        h,
        TextStyle::Icon,
        false,
        Some(appearance_assets::chrome_font(size)),
    )
}

fn layout_label(
    engine: &TextEngine,
    text: &str,
    w: f32,
    h: f32,
    style: TextStyle,
    size: Option<f32>,
) -> Result<TextLayout> {
    engine.layout_sized(
        &text.encode_utf16().collect::<Vec<_>>(),
        w,
        h,
        style,
        false,
        Some(appearance_assets::chrome_font(size.unwrap_or(13.))),
    )
}

impl RailText {
    fn new(engine: &TextEngine, side: &SidebarState, strings: &'static Strings) -> Result<Self> {
        let scale = SidebarState::row_scale();
        let row_height = crate::sidebar::RAIL_ROW * scale;
        let label_height = crate::sidebar::RAIL_LABEL_ROW * scale;
        let name_width = (side.width - 16. - crate::sidebar::RAIL).max(1.);
        let icon = |code| {
            let text = layout_glyph(engine, code, RAIL_ICON, 24., row_height)?;
            text.center()?;
            Ok::<_, Error>(text)
        };
        let row = |code, text: &str| {
            Ok::<_, Error>(RailRowText {
                icon: icon(code)?,
                name: layout_label(engine, text, name_width, row_height, TextStyle::Name, None)?,
            })
        };
        Ok(Self {
            home: layout_glyph(engine, 0xe80f, 16., 28., 28.)?,
            favorites: side
                .favorites
                .rows
                .iter()
                .map(|r| {
                    let kind = favorites::kind(&side.favorites.view.known, &r.folder.path);
                    let (code, _) = favorite_glyph_and_color(&side.favorites, &r.folder.path);
                    row(code, strings.favorite_name(kind, &r.folder.name))
                })
                .collect::<Result<_>>()?,
            labels: COLORS
                .into_iter()
                .map(|color| {
                    layout_label(
                        engine,
                        &tags::display_name(strings, color),
                        name_width,
                        label_height,
                        TextStyle::Name,
                        None,
                    )
                })
                .collect::<Result<_>>()?,
            drives: side
                .drives
                .iter()
                .map(|drive| {
                    let letter = layout_label(
                        engine,
                        &drive.letter.to_string(),
                        12.,
                        12.,
                        TextStyle::Strong,
                        Some(9.),
                    )?;
                    letter.center()?;
                    Ok(RailDriveText {
                        row: row(drive_glyph(drive.kind), &drive_name(drive, strings))?,
                        letter,
                    })
                })
                .collect::<Result<_>>()?,
            cloud: side
                .cloud_drives
                .iter()
                .map(|drive| row(0xe753, &drive.label))
                .collect::<Result<_>>()?,
            bin: row(
                bin_glyph(side.items()),
                strings.view_name(ViewMode::RecycleBin),
            )?,
            settings: row(0xe713, strings.t(Key::Settings_Title))?,
        })
    }

    fn cell(&self, hit: SideHit) -> Option<(RailMark<'_>, &TextLayout)> {
        fn icon_row(row: &RailRowText) -> (RailMark<'_>, &TextLayout) {
            (RailMark::Icon(&row.icon), &row.name)
        }
        match hit {
            SideHit::Favorite(i) => self.favorites.get(i).map(icon_row),
            SideHit::ColorLabel(i) => self.labels.get(i).map(|name| (RailMark::LabelDot(i), name)),
            SideHit::Drive(i) => self.drives.get(i).map(|drive| icon_row(&drive.row)),
            SideHit::Cloud(i) => self.cloud.get(i).map(icon_row),
            SideHit::Bin => Some(icon_row(&self.bin)),
            SideHit::Settings => Some(icon_row(&self.settings)),
            _ => None,
        }
    }
}

impl Text {
    fn new(engine: &TextEngine, side: &SidebarState, strings: &'static Strings) -> Result<Self> {
        let glyph = |code, size, w, h| layout_glyph(engine, code, size, w, h);
        let label = |text: &str, w, h, style, size: Option<f32>| {
            layout_label(engine, text, w, h, style, size)
        };
        let toggle = glyph(0xE700, 16., 28., 28.)?;
        let pin = glyph(0xE718, 16., 28., 28.)?;
        if side.collapsed() {
            toggle.center()?;
            pin.center()?;
            let rail = RailText::new(engine, side, strings)?;
            rail.home.center()?;
            return Ok(Self {
                body: BodyText::Rail(Box::new(rail)),
                panel: RefCell::default(),
                strings,
                toggle,
                pin,
            });
        }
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
                    32.0,
                )
            })
            .transpose()?;
        let drives_title = |code| {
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
        let mut looks = Vec::new();
        let mut indents = HashMap::new();
        for group in side.groups() {
            let look = GroupLook::new(&group, side.favorites.tree);
            looks.push((group.section, look));
            indents.extend(group.rows.iter().map(|row| (row.hit, look.indent)));
        }
        let indent = |hit| indents.get(&hit).copied().unwrap_or(0.);
        let drives = side
            .drives
            .iter()
            .enumerate()
            .map(|(i, drive)| {
                row(
                    drive_glyph(drive.kind),
                    26.0,
                    36.0,
                    crate::theme::palette().text_secondary.rgb,
                    &drive_name(drive, strings),
                    TextStyle::Name,
                    None,
                    indent(SideHit::Drive(i)),
                )
            })
            .collect::<Result<_>>()?;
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
        let full = FullText {
            looks,
            home,
            drives_caption: [drives_title(0xE76C)?, drives_title(0xE70D)?],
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
                .enumerate()
                .map(|(i, c)| {
                    label(
                        &tags::display_name(strings, c),
                        side.width - 52. - indent(SideHit::ColorLabel(i)),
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
                    let kind = favorites::kind(&side.favorites.view.known, &r.folder.path);
                    let (code, color) = favorite_glyph_and_color(&side.favorites, &r.folder.path);
                    let reserved = if side.favorites.tree {
                        TREE_ARROW + r.depth as f32 * TREE_STEP
                    } else {
                        0.
                    };
                    row(
                        code,
                        26.,
                        36.,
                        color,
                        strings.favorite_name(kind, &r.folder.name),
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
                .enumerate()
                .map(|(i, drive)| {
                    row(
                        // Segoe Fluent / MDL2 "Cloud" (0xEB9C has no glyph in these fonts).
                        0xe753,
                        26.,
                        36.,
                        theme::palette().accent.rgb,
                        &drive.label,
                        TextStyle::Name,
                        None,
                        indent(SideHit::Cloud(i)),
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
                .enumerate()
                .map(|(i, drive)| {
                    row(
                        drive_glyph(drive.kind),
                        26.,
                        36.,
                        crate::theme::palette().text_secondary.rgb,
                        &drive_name(drive, strings),
                        TextStyle::Name,
                        None,
                        indent(SideHit::Network(i)),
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
        };
        Ok(Self {
            body: BodyText::Full(Box::new(full)),
            panel: RefCell::default(),
            strings,
            toggle,
            pin,
        })
    }
}

impl App {
    pub(in crate::window) fn prepare_sidebar(&mut self) {
        if !self.first_frame || !self.sidebar.visible {
            return;
        }
        self.refresh_sidebar_panel_use();
        if self.sidebar.reveal.state.open() {
            self.queue_sidebar_clip();
        }
        if self.sidebar.collapsed()
            && !self.sidebar.reveal.state.open()
            && self.ui.input.focused == Some(self.ui.sidebar)
            && self.ui.input.keyboard_cues
        {
            self.reveal_for_keyboard();
        }
        // Split views replace the shared address row with per-pane headers.
        let rows = self
            .ui
            .rects
            .get(self.ui.toolbar)
            .map_or(crate::sidebar::HEADER_ROWS, |rect| {
                let [_, t, _, b] = self.ui.dip_rect(rect);
                [t, b]
            });
        if self.sidebar.header_rows != rows {
            self.sidebar.header_rows = rows;
            self.sidebar.text = None;
            self.sidebar.uia_key = None;
        }
        self.sidebar.current = self.current_rail_row();
        self.sidebar.dots_enabled = self.tag_dots_enabled();
        let labels = self.tool.is_none() && !self.win.active().log_page.open;
        if self.sidebar.show.color_labels != labels {
            let before = self.sidebar.source_snapshot();
            self.sidebar.show.dots = labels;
            self.sidebar.show.color_labels = labels;
            self.check_sidebar_source(before);
            self.keep_sidebar_scroll();
        }
        if self.ui.input.focused == Some(self.ui.sidebar) && self.ui.input.keyboard_cues {
            let layout = self.sidebar_layout();
            if self
                .sidebar
                .focused_row()
                .is_none_or(|hit| layout.visible_rect(hit).is_none())
            {
                let rows = self.sidebar.keyboard_rows();
                let in_sight = |hit: &&SideHit| layout.visible_rect(**hit).is_some();
                let first = rows.iter().find(in_sight).or(rows.first()).copied();
                self.sidebar.focus_row(first);
                if let Some(hit) = first {
                    self.reveal_sidebar_hit(hit);
                }
            }
        } else {
            self.sidebar.focus_row(None);
        }
        let strings = self.win.active().model.strings;
        if uia::active() {
            let s = &self.sidebar;
            let key = AccessibilityKey {
                show: s.show,
                dots: s.dots_enabled,
                scroll: s.scroll,
                width: s.width,
                size: [self.geometry.width, self.geometry.height],
                dpi: self.ui.dpi(),
                favorite: s.favorites.focus,
                label: s.label_focus,
                rail: s.collapsed().then_some((s.rail_scroll, s.current)),
                focused: self.ui.input.focused == Some(self.ui.sidebar)
                    && self.ui.input.keyboard_cues,
            };
            if self.sidebar.uia_key != Some(key) {
                self.sidebar.uia_key = Some(key);
                uia::chrome::invalidate_surface(uia::chrome::Surface::Sidebar);
            }
        }
        let collapsed = self.sidebar.collapsed();
        if self.sidebar.text.as_ref().is_some_and(|text| {
            std::ptr::eq(text.strings, strings) && (self.sidebar.rail_text().is_some() == collapsed)
        }) {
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

    fn current_rail_row(&self) -> Option<SideHit> {
        if !self.sidebar.collapsed() {
            return None;
        }
        let tab = self.win.active();
        if tab.location == Location::Home {
            return Some(SideHit::Home);
        }
        if tab.location == Location::RecycleBin {
            return Some(SideHit::Bin);
        }
        if tab.location != Location::Folder {
            return None;
        }
        let label = tab.category();
        let path = &tab.navigation.current;
        self.sidebar_layout().rows().find(|hit| match *hit {
            SideHit::Favorite(i) => self.sidebar.favorites.rows[i].folder.path == *path,
            SideHit::ColorLabel(i) => label == Some(COLORS[i]),
            SideHit::Drive(i) => self.sidebar.drives[i].root == *path,
            SideHit::Cloud(i) => self.sidebar.cloud_drives[i].root == *path,
            _ => false,
        })
    }

    pub(super) fn sidebar_tooltip_timer(&mut self) {
        platform::kill_timer(self.hwnd, TIMER_TOOLTIP);
        self.show_sidebar_tooltip();
    }

    pub(super) fn show_sidebar_tooltip(&mut self) {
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
        let icons_only = self.sidebar.icons_only();
        if !icons_only && !self.sidebar.wants_delayed_tooltip(Some(hit)) {
            return;
        }
        let Some(engine) = &self.text else { return };
        let strings = self.win.active().model.strings;
        let mut lines = match hit {
            SideHit::Favorite(i) if icons_only => {
                let Some(row) = self.sidebar.favorites.rows.get(i) else {
                    return;
                };
                let kind = favorites::kind(&self.sidebar.favorites.view.known, &row.folder.path);
                [
                    Some(strings.favorite_name(kind, &row.folder.name).to_owned()),
                    None,
                ]
            }
            SideHit::Bin => [Some(strings.t(Key::Settings_RecycleBin).to_owned()), None],
            SideHit::Home => [Some(strings.t(Key::Home).to_owned()), None],
            SideHit::Toggle => [
                Some(strings.t(self.sidebar.toggle_label()).to_owned()),
                None,
            ],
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
            SideHit::Settings if icons_only => {
                [Some(strings.t(Key::Settings_Title).to_owned()), None]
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
        if icons_only {
            lines[1] = None;
        }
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
    fn full_text(&self) -> Option<&FullText> {
        match &self.text.as_ref()?.body {
            BodyText::Full(full) => Some(full),
            BodyText::Rail(_) => None,
        }
    }

    fn rail_text(&self) -> Option<&RailText> {
        match &self.text.as_ref()?.body {
            BodyText::Rail(rail) => Some(rail),
            BodyText::Full(_) => None,
        }
    }

    fn toggle_icon(&self) -> Option<&TextLayout> {
        let text = self.text.as_ref()?;
        Some(if self.reveal.state.open() {
            &text.pin
        } else {
            &text.toggle
        })
    }

    fn favorite_icon(&self, index: usize) -> Option<(FavoriteIcon<'_>, u32)> {
        let row = self.favorites.rows.get(index)?;
        let path = &row.folder.path;
        let (_, color) = favorite_glyph_and_color(&self.favorites, path);
        if self.favorites.custom {
            if let Some(bitmap) = self.favorites.view.icons.get(path).and_then(Option::as_ref) {
                return Some((FavoriteIcon::Custom(bitmap), color));
            }
        }
        let icon = if favorites::kind(&self.favorites.view.known, path).is_some() {
            FavoriteIcon::Known
        } else {
            let open =
                !self.collapsed() && self.favorites.tree && self.favorites.expanded.contains(path);
            FavoriteIcon::Folder { open }
        };
        Some((icon, color))
    }

    /// The folder, drive or server an entry leads to.
    fn path_of(&self, hit: SideHit) -> Option<&Path> {
        let drive = match hit {
            SideHit::Favorite(i) => return Some(&self.favorites.rows.get(i)?.folder.path),
            SideHit::Drive(i) => self.drives.get(i),
            SideHit::Cloud(i) => self.cloud_drives.get(i),
            SideHit::Network(i) => self.network_drives.get(i),
            _ => None,
        };
        Some(&drive?.root)
    }

    /// False if the user did not choose an icon for this entry.
    fn draw_chosen_icon(
        &self,
        frame: &Frame<'_>,
        hit: SideHit,
        rect: [f32; 4],
        size: f32,
        ink: u32,
    ) -> bool {
        let Some(path) = self.path_of(hit) else {
            return false;
        };
        let square = folder_icons::centered(rect, appearance_assets::chrome_font(size));
        folder_icons::draw(frame, path, square, ink, 1.).is_some()
    }

    fn draw_favorite_icon(
        frame: &Frame<'_>,
        icon: FavoriteIcon<'_>,
        glyph: &TextLayout,
        bounds: FavoriteIconBounds,
        color: u32,
    ) {
        let drawn = match icon {
            FavoriteIcon::Custom(image) => frame.bitmap(
                bounds.bitmap,
                image.width,
                image.height,
                image.stride,
                &image.pixels,
                1.,
            ),
            FavoriteIcon::Folder { open: true } => appearance_assets::structural_icon(
                frame,
                |g| g.folder_open,
                bounds.pack_size,
                bounds.pack,
                color,
                1.,
            ),
            FavoriteIcon::Folder { open: false } => {
                appearance_assets::folder_icon(frame, bounds.pack_size, bounds.pack, color, 1.)
            }
            FavoriteIcon::Known => false,
        };
        if !drawn {
            frame.text_layout(glyph, bounds.glyph, color, 1.);
        }
    }

    pub(in crate::window) fn snapshot_paint_ms(&self, height: f32) -> Option<u128> {
        if !self.visible || !self.favorites.view.snapshot_pending() || self.text.is_none() {
            return None;
        }
        let layout = self.layout(height);
        let is_favorite = |row: VisibleRow| matches!(row.hit, SideHit::Favorite(_));
        let has_favorite = layout.visible_rows().any(is_favorite);
        has_favorite
            .then(|| self.favorites.view.first_snapshot_paint_ms())
            .flatten()
    }
    pub(in crate::window) fn draw(&self, frame: &Frame<'_>, g: &CaptionGeometry, dpi: f32) {
        if !self.visible || self.overlay() || g.height <= 0 || g.width <= 0 {
            return;
        }
        let columns = ShellColumns::compute(g.width, g.height, dpi as u32, self.width());
        let paint = || {
            if self.collapsed() {
                self.draw_rail(frame, crate::sidebar::RAIL, g.height, dpi);
            } else {
                self.draw_contents(frame, &columns, g.height, dpi);
            }
        };
        let Some(text) = &self.text else {
            return paint();
        };
        let size = [columns.main_left_px.min(g.width) as u32, g.height as u32];
        let key = PanelKey {
            palette_generation: crate::theme::generation(),
            folder_icons: folder_icons::generation(),
            size,
            dpi,
            width: self.width,
            scroll: self.scroll,
            show: self.show,
            dots_enabled: self.dots_enabled,
            hover: self.hover,
            pressed: self.press.as_ref().and_then(|p| p.hit),
            drop_hot: self.drop_hot,
            favorite_focus: self.favorites.focus,
            reorder: self
                .drag
                .as_ref()
                .map(|d| (d.source, d.target.map(reorder::Target::line))),
            label_focus: self.label_focus,
            rail: self.collapsed().then_some((self.rail_scroll, self.current)),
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

    fn draw_toggle(&self, frame: &Frame<'_>, rect: [f32; 4], icon: &TextLayout) {
        self.draw_sidebar_background(frame, SideHit::Toggle, rect);
        let draw = |frame: &Frame<'_>| {
            frame.text_layout(icon, rect, theme::palette().text_primary.rgb, 1.)
        };
        if self.icons_only() {
            // At 16 DIP the menu glyph spans 17 × 11, Home roughly 15 × 15.
            let [l, t, r, b] = rect;
            frame.with_transform([0.9, 0., 0., 1.35, (l + r) * 0.05, (t + b) * -0.175], draw);
        } else {
            draw(frame);
        }
    }

    pub(in crate::window) fn draw_overlay(&self, frame: &Frame<'_>, g: &CaptionGeometry, dpi: f32) {
        if !self.overlay() || g.height <= 0 || g.width <= 0 {
            return;
        }
        let scale = dpi.max(96.) / 96.;
        let height = g.height as f32 / scale;
        let full = ShellColumns::compute(g.width, g.height, dpi as u32, Some(self.width));
        let panel_right = full.main_left_px as f32 / scale;
        let edge = self
            .hit_columns(g.width, g.height, dpi as u32)
            .splitter
            .right as f32
            / scale;
        // Uncover the names from left to right while keeping every icon in place.
        frame.clip([0., 0., edge, height]);
        self.draw_rail(frame, panel_right, g.height, dpi);
        frame.unclip();
        frame.fill(
            [edge - 1. / scale, 0., edge, height],
            theme::palette().border_subtle,
        );
        for i in 0..6 {
            let x = edge + i as f32;
            frame.fill_alpha([x, 0., x + 1., height], 0, (6 - i) as f32 * 0.018);
        }
    }

    fn draw_rail(&self, frame: &Frame<'_>, right: f32, height_px: i32, dpi: f32) {
        let scale = dpi.max(96.) / 96.;
        let height = height_px as f32 / scale;
        let px = 1. / scale;
        let palette = theme::palette();
        frame.fill([0., 0., right, height], palette.bg_layer2.rgb);
        frame.fill([right - px, 0., right, height], palette.border_subtle);
        let layout = self.layout(height);
        let line_right = layout.viewport[2] - 14.;
        let line = |y: f32| {
            let y = (y * scale).round() / scale;
            frame.fill([14., y, line_right, y + px], palette.border_subtle);
        };
        for y in [
            layout.header_line,
            layout.group_line,
            Some(layout.bottom_line),
        ] {
            y.into_iter().for_each(line);
        }
        if let (Some(rect), Some(icon)) = (layout.rect(SideHit::Toggle), self.toggle_icon()) {
            self.draw_toggle(frame, rect, icon);
        }
        let Some(icons) = self.rail_text() else {
            return;
        };
        if let Some(rect) = layout.visible_rect(SideHit::Home) {
            let highlight =
                self.current == Some(SideHit::Home) && self.hover == Some(SideHit::Home);
            if highlight {
                frame.rounded_fill(rect, theme::metrics::CONTROL_RADIUS, palette.bg_selected);
            }
            self.draw_sidebar_background(frame, SideHit::Home, rect);
            let ink = if highlight {
                palette.accent
            } else {
                palette.text_primary
            };
            frame.text_layout(&icons.home, rect, ink, 1.);
        }
        let show_names = !self.icons_only();
        for hit in [SideHit::Bin, SideHit::Settings] {
            if let Some(rect) = layout.visible_rect(hit) {
                self.draw_rail_cell(frame, hit, rect, icons, show_names);
            }
        }
        if layout.viewport[3] > layout.viewport[1] {
            frame.clip(layout.viewport);
            layout.rail_lines().for_each(line);
            for row in layout.visible_rows() {
                self.draw_rail_cell(frame, row.hit, row.rect, icons, show_names);
            }
            frame.unclip();
        }
    }

    fn rail_ink(&self, hit: SideHit, normal: u32) -> u32 {
        let palette = theme::palette();
        if palette.is_high_contrast {
            palette
                .row_text(self.current == Some(hit), self.hover == Some(hit))
                .rgb
        } else {
            normal
        }
    }

    fn draw_rail_icon(
        &self,
        frame: &Frame<'_>,
        hit: SideHit,
        glyph: &TextLayout,
        [x, y]: [f32; 2],
        [top, bottom]: [f32; 2],
    ) {
        let size = appearance_assets::chrome_font(RAIL_ICON);
        let half = size * 0.5;
        let pack_rect = [x - half, top, x + half, bottom];
        let glyph_rect = [x - 12., top, x + 12., bottom];
        let ink = self.rail_ink(hit, theme::palette().text_primary.rgb);
        if self.draw_chosen_icon(frame, hit, glyph_rect, RAIL_ICON, ink) {
            return;
        }
        if let SideHit::Favorite(i) = hit {
            let Some((favorite_icon, favorite_color)) = self.favorite_icon(i) else {
                return;
            };
            Self::draw_favorite_icon(
                frame,
                favorite_icon,
                glyph,
                FavoriteIconBounds {
                    bitmap: [x - 10., y - 10., x + 10., y + 10.],
                    pack_size: size,
                    pack: pack_rect,
                    glyph: glyph_rect,
                },
                self.rail_ink(hit, favorite_color),
            );
            return;
        }
        let normal = if matches!(hit, SideHit::Cloud(_)) {
            theme::palette().accent.rgb
        } else {
            theme::palette().text_secondary.rgb
        };
        let color = self.rail_ink(hit, normal);
        let drawn = matches!(hit, SideHit::Drive(_) | SideHit::Cloud(_) | SideHit::Bin)
            && appearance_assets::structural_icon(
                frame,
                |g| self.structural_glyph(hit, g),
                size,
                pack_rect,
                color,
                1.,
            );
        if !drawn {
            frame.text_layout(glyph, glyph_rect, color, 1.);
        }
    }

    fn draw_rail_badge(&self, frame: &Frame<'_>, hit: SideHit, icons: &RailText, [x, y]: [f32; 2]) {
        let palette = theme::palette();
        match hit {
            SideHit::Drive(i) => {
                if let Some(drive) = icons.drives.get(i) {
                    let badge = [x + 5., y + 3., x + 17., y + 15.];
                    frame.rounded_fill(badge, 3., palette.bg_layer2.rgb);
                    frame.text_layout(&drive.letter, badge, palette.text_primary.rgb, 1.);
                }
            }
            SideHit::Bin if bin_full(self.items()) => {
                frame.rounded_fill([x + 6., y - 11., x + 11., y - 6.], 2.5, palette.accent);
            }
            _ => {}
        }
    }

    fn draw_rail_cell(
        &self,
        frame: &Frame<'_>,
        hit: SideHit,
        [l, t, r, b]: [f32; 4],
        icons: &RailText,
        show_names: bool,
    ) {
        let Some((mark, name)) = icons.cell(hit) else {
            return;
        };
        let palette = theme::palette();
        let current = self.current == Some(hit);
        let cell = [l, t + 1., r, b - 1.];
        if current {
            frame.rounded_fill(cell, theme::metrics::ROW_RADIUS, palette.bg_selected);
        }
        if !current || self.hover == Some(hit) {
            self.draw_sidebar_background(frame, hit, cell);
        }
        if self.focused_row() == Some(hit) {
            frame.rounded_outline(
                cell,
                theme::metrics::ROW_RADIUS,
                palette.focus_stroke_width,
                palette.focus_visual,
            );
        }
        let center = [crate::sidebar::RAIL * 0.5, (t + b) * 0.5];
        if current {
            frame.rounded_fill(
                [l, center[1] - 9., l + 3., center[1] + 9.],
                1.5,
                palette.accent,
            );
        }
        match mark {
            RailMark::Icon(glyph) => {
                self.draw_rail_icon(frame, hit, glyph, center, [t, b]);
                self.draw_rail_badge(frame, hit, icons, center);
            }
            RailMark::LabelDot(index) => draw_label_dot(frame, index, center, 12.),
        }
        if show_names {
            let color = self.rail_ink(hit, palette.text_primary.rgb);
            frame.text_layout(name, [crate::sidebar::RAIL, t, r - 8., b], color, 1.);
        }
    }

    fn structural_glyph(&self, item: SideHit, g: oriel_core::iconpack::StructuralGlyphs) -> u16 {
        match item {
            SideHit::Drive(i) => match self.drives.get(i).map(|d| d.kind) {
                Some(oriel_shell::home::DriveKind::Removable) => g.removable,
                Some(oriel_shell::home::DriveKind::CdRom) => g.cd_rom,
                Some(oriel_shell::home::DriveKind::Network) => g.network,
                _ => g.drive,
            },
            SideHit::Cloud(_) => g.cloud,
            SideHit::Network(_) => g.network,
            SideHit::Bin if self.items().unwrap_or(0) > 0 => g.recycle_bin_full,
            SideHit::Bin => g.recycle_bin_empty,
            _ => g.folder,
        }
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
            if let Some(text) = self.full_text() {
                let labels_are_first = layout.visible_sections().next() == Some(Section::Labels);
                for row in layout.visible_rows() {
                    if row.hit == SideHit::ColorLabelsToggle && !labels_are_first {
                        line(row.rect[1] - 1.);
                    }
                    self.draw_listed_row(frame, &row, text);
                }
                if let (Some(rect), Some(bin)) = (layout.visible_rect(SideHit::Bin), &text.bin) {
                    self.draw_sidebar_row(frame, SideHit::Bin, rect, 0., bin);
                }
                if let Some(drag) = &self.drag {
                    let rect = if drag.source.index().is_some() {
                        layout.rect(drag.source)
                    } else {
                        drag.source.section().and_then(|s| layout.group_rect(s))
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
                        let y = layout.insertion_line_y(target.line());
                        frame.fill(
                            [8., y - 1., self.width - 8., y + 1.],
                            theme::palette().accent,
                        );
                    }
                }
            }
            frame.unclip();
        }
        if let Some(text) = self.full_text() {
            if layout.bottom_line > 0.0 {
                frame.clip([0.0, 0.0, edge, layout.bottom_line]);
                if let (Some(rect), Some(home)) = (layout.rect(SideHit::Home), &text.home) {
                    self.draw_sidebar_row(frame, SideHit::Home, rect, 0., home);
                }
                if let (Some(rect), Some(icon)) =
                    (layout.visible_rect(SideHit::Toggle), self.toggle_icon())
                {
                    self.draw_toggle(frame, rect, icon);
                }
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

    fn draw_listed_row(&self, frame: &Frame<'_>, row: &VisibleRow, text: &FullText) {
        let look = text.look(row.group);
        match row.hit {
            SideHit::FavoritesCaption => {
                let [_, top, right, bottom] = row.rect;
                frame.text_layout(
                    &text.favorites_caption,
                    [16., top, right - 12., bottom],
                    crate::theme::palette().text_secondary.rgb,
                    1.,
                );
            }
            SideHit::ColorLabel(i) => {
                if let Some(name) = text.labels.get(i) {
                    self.draw_label_row(frame, i, row.rect, look, name);
                }
            }
            hit => {
                if let Some(text) = text.row(hit, &self.show) {
                    let indent = self.row_indent(hit, look);
                    self.draw_sidebar_row(frame, hit, row.rect, indent, text);
                }
            }
        }
    }

    fn row_indent(&self, hit: SideHit, look: GroupLook) -> f32 {
        match hit {
            SideHit::Favorite(i) if self.favorites.tree => {
                let depth = self.favorites.rows.get(i).map_or(0, |row| row.depth);
                TREE_ARROW + depth as f32 * TREE_STEP
            }
            _ if hit.index().is_some() => look.indent,
            _ => 0.,
        }
    }

    fn draw_label_row(
        &self,
        frame: &Frame<'_>,
        index: usize,
        rect @ [l, t, r, b]: [f32; 4],
        look: GroupLook,
        name: &TextLayout,
    ) {
        self.draw_sidebar_background(frame, SideHit::ColorLabel(index), rect);
        if self.label_focus == Some(index) {
            frame.rounded_outline(rect, 8., 1., theme::palette().focus_visual);
        }
        // The middle of the dot and the start of the name.
        let (dot, text) = if look.only_labels {
            (l + 21., l + 38.)
        } else {
            (l + look.indent + 16., l + look.indent + 36.)
        };
        draw_label_dot(frame, index, [dot, (t + b) * 0.5], 10.);
        frame.text_layout(
            name,
            [text, t, r - 6., b],
            theme::palette().text_primary.rgb,
            1.,
        );
    }

    fn draw_tree_arrow(&self, frame: &Frame<'_>, index: usize, [left, top, _, bottom]: [f32; 4]) {
        let (Some(row), Some(text)) = (self.favorites.rows.get(index), self.full_text()) else {
            return;
        };
        let path = &row.folder.path;
        if !self.favorites.tree || !self.favorites.chevron(path) {
            return;
        }
        let expanded = usize::from(self.favorites.expanded.contains(path));
        let x = left + row.depth as f32 * TREE_STEP + 6.;
        frame.text_layout(
            &text.chevrons[expanded],
            [x, top, x + 16., bottom],
            crate::theme::palette().text_secondary.rgb,
            1.,
        );
    }

    fn draw_row_icon(
        &self,
        frame: &Frame<'_>,
        item: SideHit,
        glyph: &TextLayout,
        rect: [f32; 4],
        color: u32,
    ) {
        if self.draw_chosen_icon(frame, item, rect, 16., color) {
            return;
        }
        if let SideHit::Favorite(i) = item {
            let Some((favorite_icon, _)) = self.favorite_icon(i) else {
                return;
            };
            let [x, top, ..] = rect;
            Self::draw_favorite_icon(
                frame,
                favorite_icon,
                glyph,
                FavoriteIconBounds {
                    bitmap: [x, top + 5., x + 16., top + 21.],
                    pack_size: appearance_assets::chrome_font(16.),
                    pack: rect,
                    glyph: rect,
                },
                color,
            );
            return;
        }
        let packed = matches!(
            item,
            SideHit::Drive(_) | SideHit::Cloud(_) | SideHit::Network(_) | SideHit::Bin
        ) && appearance_assets::structural_icon(
            frame,
            |g| self.structural_glyph(item, g),
            appearance_assets::chrome_font(16.),
            rect,
            color,
            1.,
        );
        if !packed {
            frame.text_layout(glyph, rect, color, 1.0);
        }
    }

    fn draw_sidebar_row(
        &self,
        frame: &Frame<'_>,
        item: SideHit,
        rect @ [left, top, right, bottom]: [f32; 4],
        indent: f32,
        text: &RowText,
    ) {
        self.draw_sidebar_background(frame, item, rect);
        let hc_ink = theme::palette().row_text(false, self.hover == Some(item));
        let full_text = self.full_text();
        if let SideHit::Favorite(i) = item {
            if self.favorites.focus == Some(i) {
                frame.rounded_outline(
                    rect,
                    theme::metrics::ROW_RADIUS,
                    theme::palette().focus_stroke_width,
                    theme::palette().focus_visual,
                );
            }
            self.draw_tree_arrow(frame, i, rect);
        }
        let l = left + indent;
        let x = l + 8.0;
        let icon_rect = [x, top, l + text.inset - 12.0, bottom];
        let color = if theme::palette().is_high_contrast {
            hc_ink.rgb
        } else {
            text.color
        };
        self.draw_row_icon(frame, item, &text.glyph, icon_rect, color);
        let mut label_right = right - 8.0;
        if let SideHit::Network(i) = item {
            if self
                .network_drives
                .get(i)
                .is_some_and(|d| super::super::network::needs_auth(&d.root))
            {
                if let Some(full) = full_text {
                    frame.rounded_fill(
                        [x + 9., top + 12., x + 21., top + 25.],
                        2.,
                        theme::palette().bg_layer2.rgb,
                    );
                    frame.text_layout(
                        &full.network_lock,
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
            if let Some(badge) = full_text.and_then(|full| full.badge.as_ref()) {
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

    /// In the pinned sidebar these show one line under the row, like the file
    /// list does. All other tooltips are a box beside the sidebar, where they
    /// do not cover the slid-out names.
    fn tooltip_is_below_row(&self, hit: SideHit) -> bool {
        self.pinned()
            && matches!(
                hit,
                SideHit::Favorite(_) | SideHit::TagDot(_) | SideHit::ColorLabel(_)
            )
    }

    /// Where the box beside the sidebar goes, in a client area of this size.
    pub(super) fn tooltip_box(&self, [w, h]: [f32; 2]) -> Option<[f32; 4]> {
        let tooltip = self.tooltip.as_ref()?;
        let layout = self.layout(h);
        let row = layout.visible_rect(tooltip.hit)?;
        let icons_only = self.icons_only();
        let width = (tooltip
            .lines
            .iter()
            .map(TextLayout::width)
            .fold(0.0, f32::max)
            + 16.0)
            .min(w);
        let height = (8.0 + tooltip.lines.len() as f32 * 18.0).min(h);
        let side = if icons_only {
            crate::sidebar::RAIL
        } else {
            self.width + crate::sidebar::SPLITTER
        };
        let (x, y) = if side + width <= w {
            let top = if icons_only {
                let unclipped_row = layout.rect(tooltip.hit).unwrap_or(row);
                (unclipped_row[1] + unclipped_row[3] - height) * 0.5
            } else {
                row[1]
            };
            (side, top)
        } else {
            (row[0], row[3] + 4.0)
        };
        let x = x.clamp(0.0, (w - width).max(0.0));
        let y = y.clamp(0.0, (h - height).max(0.0));
        Some([x, y, x + width, y + height])
    }

    pub(in crate::window) fn draw_tooltip(&self, frame: &Frame<'_>, [w, h]: [f32; 2]) {
        let Some(tooltip) = &self.tooltip else { return };
        if self.tooltip_is_below_row(tooltip.hit) {
            let row = self.layout(h).visible_rect(tooltip.hit);
            if let (Some(row), Some(line)) = (row, tooltip.lines.first()) {
                super::super::tooltip::draw(frame, line, row, [w, h], false);
            }
            return;
        }
        let Some(rect @ [x, y, right, _]) = self.tooltip_box([w, h]) else {
            return;
        };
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
                [x + 8.0, top, right - 8.0, top + 18.0],
                theme::palette().text_primary.rgb,
                1.0,
            );
        }
        frame.unclip();
    }
}

fn draw_label_dot(frame: &Frame<'_>, index: usize, [x, y]: [f32; 2], diameter: f32) {
    let Some(&color) = COLORS.get(index) else {
        return;
    };
    let radius = diameter * 0.5;
    frame.rounded_fill(
        [x - radius, y - radius, x + radius, y + radius],
        radius,
        crate::theme::badges::tag(color),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::favorites::QuickFolder;
    use oriel_shell::quick_access::KnownFolder;
    use std::path::PathBuf;

    #[test]
    #[cfg(not(feature = "release"))]
    fn imp071_current_home_has_no_selection_background_or_accent_on_collapsed_rail() {
        crate::window::marquee_tests::with_pane(|_, ctx| {
            let engine = TextEngine::new().unwrap();
            let mut side = SidebarState::new(&Settings::default());
            side.reveal.state.configure(true, true, false);
            side.text = Some(Text::new(&engine, &side, &crate::strings::EN).unwrap());
            let width = crate::sidebar::RAIL as u32;
            let draw = |side: &SidebarState| {
                ctx.g
                    .draw_in_memory([width, 560], |frame| {
                        side.draw_rail(frame, crate::sidebar::RAIL, 560, 96.);
                    })
                    .unwrap()
            };
            let idle = draw(&side);
            side.current = Some(SideHit::Home);
            assert!(draw(&side) == idle, "Home should keep its idle appearance");
        });
    }

    #[test]
    #[cfg(not(feature = "release"))]
    fn imp071_sidebar_ink_and_pictures() {
        crate::window::marquee_tests::with_pane(|_, ctx| {
            let engine = TextEngine::new().unwrap();
            // SAFETY: the fixture owns this hidden HWND until after graphics shutdown.
            let mut gfx = unsafe { Gfx::new_soft(ctx.hwnd, 96, |_| {}).unwrap() };
            for dpi in [96, 144] {
                gfx.set_dpi(dpi);
                for (name, palette) in [
                    ("light", theme::Palette::light(None)),
                    ("dark", theme::Palette::dark(None)),
                ] {
                    theme::apply(palette, 1);
                    for collapsed in [true, false] {
                        let mut side = SidebarState::new(&Settings::default());
                        side.reveal.state.configure(collapsed, true, false);
                        assert_eq!(side.icons_only(), collapsed);
                        side.dots_enabled = true;
                        side.favorites.rows.push(favorite_rows::Row {
                            folder: QuickFolder {
                                name: "Projects".into(),
                                path: "D:/example".into(),
                            },
                            depth: 0,
                        });
                        side.text = Some(Text::new(&engine, &side, &crate::strings::EN).unwrap());
                        let columns = ShellColumns::compute(1200, 600, dpi, side.width());
                        let w = columns.main_left_px;
                        let h = 560 * dpi as i32 / 96;
                        let g = crate::geometry::caption_geometry(w, h, dpi, w);
                        let draw = |side: &SidebarState| {
                            gfx.draw_in_memory([w as u32, h as u32], |frame| {
                                side.draw(frame, &g, dpi as f32);
                            })
                            .unwrap()
                        };
                        if collapsed {
                            let pixels = draw(&side);
                            let layout = side.layout(560.);
                            let ink = |hit| {
                                let scale = dpi as f32 / 96.;
                                let [l, t, r, b] =
                                    layout.rect(hit).unwrap().map(|v| (v * scale) as i32);
                                let mut bounds = [r, b, l, t];
                                for y in t..b {
                                    for x in l..r {
                                        let offset = (y * w + x) as usize * 4;
                                        if pixels[offset].abs_diff(pixels[0]) > 40 {
                                            bounds = [
                                                bounds[0].min(x),
                                                bounds[1].min(y),
                                                bounds[2].max(x + 1),
                                                bounds[3].max(y + 1),
                                            ];
                                        }
                                    }
                                }
                                assert!(bounds[2] > bounds[0]);
                                assert!((bounds[0] + bounds[2] - w).abs() <= 2);
                                assert!((bounds[1] + bounds[3] - t - b).abs() <= 2);
                                println!("{dpi} {name} {hit:?} {bounds:?}");
                                [bounds[2] - bounds[0], bounds[3] - bounds[1]]
                            };
                            let toggle = ink(SideHit::Toggle);
                            let home = ink(SideHit::Home);
                            for axis in 0..2 {
                                assert!((toggle[axis] - home[axis]).abs() <= 2);
                            }
                            side.current = Some(SideHit::Home);
                        }
                        if let Some(dir) = std::env::var_os("ORIEL_SIDEBAR_IMAGES") {
                            let pixels = draw(&side);
                            let mode = if collapsed { "collapsed" } else { "expanded" };
                            let dir = PathBuf::from(dir);
                            std::fs::create_dir_all(&dir).unwrap();
                            let file = dir.join(format!("{mode}-{name}-{}.bmp", dpi * 100 / 96));
                            let mut bmp = b"BM".to_vec();
                            for value in [54 + pixels.len() as i32, 0, 54, 40, w, -h] {
                                bmp.extend(value.to_le_bytes());
                            }
                            bmp.extend(1u16.to_le_bytes());
                            bmp.extend(32u16.to_le_bytes());
                            bmp.extend([0; 24]);
                            bmp.extend(pixels);
                            std::fs::write(file, bmp).unwrap();
                        }
                    }
                }
            }
            gfx.shutdown();
        });
    }

    #[test]
    fn known_and_ordinary_favorites_share_one_icon_rule_across_pinned_tree_and_collapsed() {
        let mut s = SidebarState::new(&Settings::default());
        s.favorites.tree = true;
        let known_cases = [
            (KnownFolder::Desktop, r"C:\Users\u\Desktop", 0xe7f4),
            (KnownFolder::Downloads, r"C:\Users\u\Downloads", 0xe896),
            (KnownFolder::Documents, r"C:\Users\u\Documents", 0xe8a5),
            (KnownFolder::Pictures, r"C:\Users\u\Pictures", 0xeb9f),
            (KnownFolder::Music, r"C:\Users\u\Music", 0xec4f),
            (KnownFolder::Videos, r"C:\Users\u\Videos", 0xe714),
        ];
        let mut known_map = Vec::new();
        for (kind, path, _) in known_cases {
            known_map.push((kind, PathBuf::from(path)));
            s.favorites.rows.push(favorite_rows::Row {
                folder: QuickFolder {
                    name: path.into(),
                    path: path.into(),
                },
                depth: 0,
            });
        }
        let plain = PathBuf::from(r"D:\Projects");
        s.favorites.rows.push(favorite_rows::Row {
            folder: QuickFolder {
                name: "Projects".into(),
                path: plain.clone(),
            },
            depth: 0,
        });
        s.favorites.view.known = Arc::new(known_map);

        for (i, (kind, path, expected_glyph)) in known_cases.into_iter().enumerate() {
            let p = PathBuf::from(path);
            let (glyph, color) = favorite_glyph_and_color(&s.favorites, &p);
            assert_eq!(glyph, expected_glyph);
            assert_eq!(color, crate::theme::badges::favorite(Some(kind)));

            for expanded in [false, true] {
                if expanded {
                    s.favorites.expanded.insert(p.clone());
                } else {
                    s.favorites.expanded.remove(&p);
                }
                for collapsed in [false, true] {
                    s.reveal.state.configure(collapsed, true, false);
                    let (icon, icon_color) = s.favorite_icon(i).unwrap();
                    assert!(matches!(icon, FavoriteIcon::Known));
                    assert_eq!(icon_color, color);
                }
            }
        }

        let plain_index = known_cases.len();
        assert_eq!(favorite_glyph_and_color(&s.favorites, &plain).0, 0xe8b7);
        s.reveal.state.configure(false, true, false);
        assert!(matches!(
            s.favorite_icon(plain_index),
            Some((FavoriteIcon::Folder { open: false }, _))
        ));
        s.favorites.expanded.insert(plain.clone());
        assert!(matches!(
            s.favorite_icon(plain_index),
            Some((FavoriteIcon::Folder { open: true }, _))
        ));
        s.reveal.state.configure(true, true, false);
        assert!(matches!(
            s.favorite_icon(plain_index),
            Some((FavoriteIcon::Folder { open: false }, _))
        ));

        s.favorites.custom = true;
        let mut icons = std::collections::HashMap::new();
        icons.insert(
            plain,
            Some(oriel_shell::IconBitmap {
                width: 1,
                height: 1,
                stride: 4,
                pixels: vec![0, 0, 0, 255].into(),
            }),
        );
        s.favorites.view.icons = Arc::new(icons);
        assert!(matches!(
            s.favorite_icon(plain_index),
            Some((FavoriteIcon::Custom(_), _))
        ));
    }

    #[test]
    fn slid_out_panel_skips_delayed_tooltips_for_bin_and_settings_rows() {
        let mut s = SidebarState::new(&Settings::default());
        assert!(s.wants_delayed_tooltip(Some(SideHit::Settings)));
        assert!(!s.wants_delayed_tooltip(Some(SideHit::Bin)));

        s.reveal.state.configure(true, true, false);
        assert!(!s.wants_delayed_tooltip(Some(SideHit::Favorite(0))));
        s.reveal.state.keyboard();
        for hit in [
            SideHit::Toggle,
            SideHit::Home,
            SideHit::Favorite(0),
            SideHit::Drive(0),
            SideHit::Cloud(0),
        ] {
            assert!(s.wants_delayed_tooltip(Some(hit)), "{hit:?}");
        }
        for hit in [SideHit::Bin, SideHit::Settings] {
            assert!(!s.wants_delayed_tooltip(Some(hit)), "{hit:?}");
        }
    }
}

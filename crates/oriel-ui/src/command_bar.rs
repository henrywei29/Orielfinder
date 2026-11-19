//! Command bar state, scrolling geometry, and popup models in DIPs.
use crate::{
    pane::{context_menu as cm, group::GroupBy, special::Location},
    strings::Strings,
    workspace::tabs::TabKind,
};
use cm::{Check, Cmd, Labels, Node, SubKind};
use oriel_core::{settings::Placement, view_mode::ViewMode};
use oriel_fs::{SortColumn, SortDirection, SortOrder};

pub const ROW_HEIGHT: f32 = 36.0;
pub const PADDING_X: f32 = 8.0;
pub const BTN_SIZE: f32 = 28.0;
pub const BTN_RADIUS: f32 = 6.0;
pub const GROUP_RADIUS: f32 = 7.0;
pub const SORT_BTN_WIDTH: f32 = 38.0;
pub const DROP_BTN_WIDTH: f32 = 24.0;
pub const MIN_GAP: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarMode {
    FolderOrHome,
    RecycleBin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewHighlight {
    Miller,
    Details,
    List,
    Icons,
}

pub fn view_highlight(location: Location, mode: ViewMode) -> Option<ViewHighlight> {
    if location != Location::Folder {
        return None;
    }
    match mode {
        ViewMode::MillerColumns => Some(ViewHighlight::Miller),
        ViewMode::Details => Some(ViewHighlight::Details),
        ViewMode::List => Some(ViewHighlight::List),
        ViewMode::IconExtraLarge
        | ViewMode::IconLarge
        | ViewMode::IconMedium
        | ViewMode::IconSmall => Some(ViewHighlight::Icons),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarHit {
    DirectMiller,
    DirectDetails,
    DirectList,
    DirectIcons,
    ViewDropdown,
    NewFolder,
    NewDropdown,
    Cut,
    Copy,
    Paste,
    Rename,
    Delete,
    SortDropdown,
    /// 05 §ToggleSplitView: classic split on / off (M5.7).
    Split,
    BinRestore,
    BinDeletePermanent,
    BinEmpty,
    BinRefresh,
}

impl BarHit {
    pub(crate) const ALL: [Self; 18] = [
        Self::DirectMiller,
        Self::DirectDetails,
        Self::DirectList,
        Self::DirectIcons,
        Self::ViewDropdown,
        Self::NewFolder,
        Self::NewDropdown,
        Self::Cut,
        Self::Copy,
        Self::Paste,
        Self::Rename,
        Self::Delete,
        Self::SortDropdown,
        Self::Split,
        Self::BinRestore,
        Self::BinDeletePermanent,
        Self::BinEmpty,
        Self::BinRefresh,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolbarInput {
    pub tab_kind: TabKind,
    pub view_mode: ViewMode,
    pub has_target: bool,
    pub selected_count: usize,
    pub internal_clip_has_paths: bool,
    pub system_clip_has_files: bool,
    pub sort: SortOrder,
    pub group_by: GroupBy,
    /// The active tab shows the classic split (M5.7).
    pub split: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolbarState {
    pub mode: BarMode,
    pub active_view: Option<ViewHighlight>,
    pub checked_view: Option<ViewMode>,
    pub view_enabled: bool,
    pub new_folder: bool,
    pub new_dropdown: bool,
    pub cut: bool,
    pub copy: bool,
    pub paste: bool,
    pub rename: bool,
    pub delete: bool,
    pub sort_enabled: bool,
    pub sort: SortOrder,
    pub group_by: GroupBy,
    pub bin_restore: bool,
    pub bin_delete: bool,
    pub bin_empty: bool,
    pub bin_refresh: bool,
    /// Split shown (accent split glyph, no bottom border, no view ▼ / sort ▼:
    /// each pane header has its own, 02 §7.1 / §7.2).
    pub split: bool,
}

impl ToolbarState {
    pub fn enabled(&self, hit: BarHit) -> bool {
        match hit {
            BarHit::ViewDropdown => self.view_enabled && !self.split,
            BarHit::DirectMiller
            | BarHit::DirectDetails
            | BarHit::DirectList
            | BarHit::DirectIcons => self.view_enabled,
            BarHit::NewFolder => self.new_folder,
            BarHit::NewDropdown => self.new_dropdown,
            BarHit::Cut => self.cut,
            BarHit::Copy => self.copy,
            BarHit::Paste => self.paste,
            BarHit::Rename => self.rename,
            BarHit::Delete => self.delete,
            BarHit::SortDropdown => self.sort_enabled && !self.split,
            BarHit::Split => self.mode == BarMode::FolderOrHome,
            BarHit::BinRestore => self.bin_restore,
            BarHit::BinDeletePermanent => self.bin_delete,
            BarHit::BinEmpty => self.bin_empty,
            BarHit::BinRefresh => self.bin_refresh,
        }
    }
}

pub fn toolbar_state(input: ToolbarInput) -> ToolbarState {
    let mode = match input.tab_kind {
        TabKind::Bin => BarMode::RecycleBin,
        TabKind::Folder | TabKind::Home => BarMode::FolderOrHome,
    };
    let checked_view = (input.tab_kind == TabKind::Folder).then_some(input.view_mode);
    let view_enabled = mode == BarMode::FolderOrHome;
    let target = view_enabled && input.has_target;
    let selected = input.selected_count > 0;
    let file_actions = target && selected;
    let bin = mode == BarMode::RecycleBin;
    ToolbarState {
        mode,
        active_view: checked_view.and_then(|view| view_highlight(Location::Folder, view)),
        checked_view,
        view_enabled,
        new_folder: target,
        new_dropdown: target,
        cut: file_actions,
        copy: file_actions,
        paste: target && (input.internal_clip_has_paths || input.system_clip_has_files),
        rename: file_actions,
        delete: file_actions,
        sort_enabled: target,
        sort: input.sort,
        group_by: input.group_by,
        bin_restore: bin && selected,
        bin_delete: bin && selected,
        bin_empty: bin,
        bin_refresh: bin,
        split: input.split,
    }
}

pub struct BarLayout {
    pub viewport: [f32; 4],
    pub scroll: f32,
    pub max_scroll: f32,
    pub(crate) pill: Option<[f32; 4]>,
    pub(crate) separators: [Option<[f32; 4]>; 4],
    buttons: [Option<[f32; 4]>; BarHit::ALL.len()],
}

pub(crate) fn contains([l, t, r, b]: [f32; 4], x: f32, y: f32) -> bool {
    x >= l && x < r && y >= t && y < b
}

impl BarLayout {
    /// `split`: the classic split is shown — no view ▼ / sort ▼ (each pane header
    /// has them, 02 §7.2); the split button sits at the right end (folder mode).
    pub fn compute(rect: [f32; 4], mode: BarMode, scroll: f32, split: bool) -> Self {
        let mut layout = Self {
            viewport: rect,
            scroll: 0.0,
            max_scroll: 0.0,
            pill: None,
            separators: [None; 4],
            buttons: [None; BarHit::ALL.len()],
        };
        let [left, top, right, bottom] = rect;
        if right <= left || bottom <= top {
            return layout;
        }
        let mid_y = (top + bottom) * 0.5;
        let top = mid_y - BTN_SIZE * 0.5;
        let button = |x, w| [x, top, x + w, top + BTN_SIZE];
        let separator = |x, h: f32| [x, mid_y - h * 0.5, x + 1.0, mid_y + h * 0.5];
        let pill = 4.0 + BTN_SIZE * 4.0 + if split { 0.0 } else { DROP_BTN_WIDTH };
        const NEW_DROP: f32 = 20.0;
        let left_w = pill + 13.0 + BTN_SIZE + NEW_DROP + 9.0;
        const EDIT: f32 = BTN_SIZE * 5.0 + 2.0 * 4.0;
        let sort = if split { 0.0 } else { 9.0 + SORT_BTN_WIDTH };
        let right_w = EDIT + sort + 9.0 + BTN_SIZE;
        const BIN: f32 = BTN_SIZE * 4.0 + 2.0 + 9.0 * 2.0;
        let folder = mode == BarMode::FolderOrHome;
        let width = 2.0 * PADDING_X
            + if folder {
                left_w + MIN_GAP + right_w
            } else {
                BIN
            };
        layout.max_scroll = (width - (right - left)).max(0.0);
        layout.scroll = if scroll.is_nan() {
            0.0
        } else {
            scroll.clamp(0.0, layout.max_scroll)
        };
        let x = left + PADDING_X - layout.scroll;
        let mut put = |hit: BarHit, x, width| layout.buttons[hit as usize] = Some(button(x, width));
        if folder {
            layout.pill = Some(button(x, pill));
            for (i, hit) in [
                BarHit::DirectMiller,
                BarHit::DirectDetails,
                BarHit::DirectList,
                BarHit::DirectIcons,
            ]
            .into_iter()
            .enumerate()
            {
                put(hit, x + 2.0 + i as f32 * BTN_SIZE, BTN_SIZE);
            }
            if !split {
                put(
                    BarHit::ViewDropdown,
                    x + 2.0 + BTN_SIZE * 4.0,
                    DROP_BTN_WIDTH,
                );
            }
            layout.separators[0] = Some(separator(x + pill + 6.0, 18.0));
            put(BarHit::NewFolder, x + pill + 13.0, BTN_SIZE);
            put(BarHit::NewDropdown, x + pill + 13.0 + BTN_SIZE, NEW_DROP);
            layout.separators[1] = Some(separator(x + left_w - 5.0, 20.0));
            let x = if layout.max_scroll == 0.0 {
                right - PADDING_X - right_w
            } else {
                x + left_w + MIN_GAP
            };
            for (i, hit) in [
                BarHit::Cut,
                BarHit::Copy,
                BarHit::Paste,
                BarHit::Rename,
                BarHit::Delete,
            ]
            .into_iter()
            .enumerate()
            {
                put(hit, x + i as f32 * (BTN_SIZE + 2.0), BTN_SIZE);
            }
            layout.separators[2] = Some(separator(x + EDIT + 4.0, 20.0));
            if !split {
                put(BarHit::SortDropdown, x + EDIT + 9.0, SORT_BTN_WIDTH);
                layout.separators[3] = Some(separator(x + EDIT + sort + 4.0, 20.0));
            }
            put(BarHit::Split, x + EDIT + sort + 9.0, BTN_SIZE);
        } else {
            let x = if layout.max_scroll == 0.0 {
                right - PADDING_X - BIN
            } else {
                x
            };
            put(BarHit::BinRestore, x, BTN_SIZE);
            put(BarHit::BinDeletePermanent, x + BTN_SIZE + 2.0, BTN_SIZE);
            let x = x + 2.0 * BTN_SIZE + 2.0;
            layout.separators[0] = Some(separator(x + 4.0, 20.0));
            put(BarHit::BinEmpty, x + 9.0, BTN_SIZE);
            layout.separators[1] = Some(separator(x + 9.0 + BTN_SIZE + 4.0, 20.0));
            put(BarHit::BinRefresh, x + 18.0 + BTN_SIZE, BTN_SIZE);
        }
        layout
    }

    pub fn rect(&self, hit: BarHit) -> Option<[f32; 4]> {
        self.buttons[hit as usize]
    }

    pub fn visible_rect(&self, hit: BarHit) -> Option<[f32; 4]> {
        let [l, t, r, b] = self.rect(hit)?;
        let [vl, vt, vr, vb] = self.viewport;
        let rect = [l.max(vl), t.max(vt), r.min(vr), b.min(vb)];
        (rect[0] < rect[2] && rect[1] < rect[3]).then_some(rect)
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<BarHit> {
        if !contains(self.viewport, x, y) {
            return None;
        }
        BarHit::ALL
            .into_iter()
            .find(|hit| self.rect(*hit).is_some_and(|r| contains(r, x, y)))
    }
}

pub fn sort_field_glyph(column: SortColumn) -> u16 {
    match column {
        SortColumn::Name => 0xE8C1,
        SortColumn::Modified => 0xE787,
        SortColumn::Size => 0xE7C6,
        SortColumn::Type => 0xE7C3,
    }
}

pub fn sort_dir_glyph(direction: SortDirection) -> u16 {
    match direction {
        SortDirection::Ascending => 0xE74A,
        SortDirection::Descending => 0xE74B,
    }
}

fn radio(strings: &Strings, cmd: Cmd, key: char, glyph: Option<u16>, checked: bool) -> Node {
    Node::Item {
        label: strings.cmd(&cmd),
        cmd,
        key: Some(key),
        shortcut: None,
        glyph,
        icon: None,
        enabled: true,
        check: if checked { Check::Radio } else { Check::None },
    }
}

pub fn view_dropdown_nodes(strings: &Strings, checked: Option<ViewMode>) -> Vec<Node> {
    use ViewMode::*;
    let view =
        |mode, key, glyph| radio(strings, Cmd::View(mode), key, glyph, checked == Some(mode));
    vec![
        view(MillerColumns, 'M', Some(0xF0E2)),
        view(Details, 'D', Some(0xE8EF)),
        Node::Separator,
        view(List, 'L', Some(0xE80A)),
        Node::Separator,
        Node::Sub {
            kind: SubKind::View,
            label: if strings.zh() { "图标" } else { "Icons" }.into(),
            key: Some('I'),
            glyph: Some(0xE91B),
            children: vec![
                view(IconExtraLarge, 'X', None),
                view(IconLarge, 'L', None),
                view(IconMedium, 'M', None),
                view(IconSmall, 'S', None),
            ],
        },
        Node::Separator,
        Node::Item {
            cmd: Cmd::OpenActionLog,
            label: strings.log_title().into(),
            key: Some('A'),
            shortcut: None,
            glyph: Some(0xE81C),
            icon: None,
            enabled: true,
            check: Check::None,
        },
    ]
}

/// The pane-header sort menu (02 §7.2: split panes have no group submenu).
pub fn sort_dropdown_nodes_without_group(strings: &Strings, sort: SortOrder) -> Vec<Node> {
    let mut nodes = sort_dropdown_nodes(strings, sort, GroupBy::default());
    // Drop the trailing separator + group submenu.
    nodes.truncate(nodes.len().saturating_sub(2));
    nodes
}

pub fn sort_dropdown_nodes(strings: &Strings, sort: SortOrder, group: GroupBy) -> Vec<Node> {
    let mut nodes: Vec<_> = [
        (SortColumn::Name, 'N'),
        (SortColumn::Modified, 'D'),
        (SortColumn::Size, 'S'),
        (SortColumn::Type, 'T'),
    ]
    .into_iter()
    .map(|(c, k)| {
        radio(
            strings,
            Cmd::Sort(c),
            k,
            Some(sort_field_glyph(c)),
            c == sort.column,
        )
    })
    .collect();
    nodes.push(Node::Separator);
    for (d, k) in [
        (SortDirection::Ascending, 'A'),
        (SortDirection::Descending, 'E'),
    ] {
        nodes.push(radio(
            strings,
            Cmd::Direction(d),
            k,
            Some(sort_dir_glyph(d)),
            d == sort.direction,
        ));
    }
    nodes.push(Node::Separator);
    nodes.push(Node::Sub {
        kind: SubKind::Group,
        label: strings.sub(SubKind::Group),
        key: Some('G'),
        glyph: Some(cm::glyph::GROUP),
        children: GroupBy::ALL
            .into_iter()
            .zip(['O', 'N', 'T', 'D', 'S'])
            .map(|(g, k)| radio(strings, Cmd::Group(g), k, None, g == group))
            .collect(),
    });
    nodes
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SavedWindow {
    pub style: isize,
    pub ex_style: isize,
    pub normal_rect: [i32; 4],
    pub maximized: bool,
    pub placement: Option<Placement>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FullscreenState {
    restore: Option<SavedWindow>,
}

impl FullscreenState {
    pub fn is_active(&self) -> bool {
        self.restore.is_some()
    }

    pub fn enter(&mut self, saved: SavedWindow) -> bool {
        if self.is_active() {
            return false;
        }
        self.restore = Some(saved);
        true
    }

    pub fn leave(&mut self) -> Option<SavedWindow> {
        self.restore.take()
    }

    pub fn placement_for_save(&self, current: Option<Placement>) -> Option<Placement> {
        self.restore.map_or(current, |saved| saved.placement)
    }
}

#[cfg(test)]
mod tests;

//! Command bar state, folding geometry, and popup models in DIPs.
use crate::{
    pane::{context_menu as cm, group::GroupBy, special::Location},
    strings::Strings,
    workspace::{tabs::TabKind, Arrangement},
};
use cm::{Check, Cmd, Labels, Node, SubKind};
use oriel_core::catalogue::Key;
use oriel_core::{settings::Placement, view_mode::ViewMode};
use oriel_fs::{SortColumn, SortDirection, SortOrder};

pub const ROW_HEIGHT: f32 = 34.0;
pub const PADDING_X: f32 = 8.0;
const SEARCH_MAX: f32 = 220.0;
const SEARCH_MIN: f32 = 120.0;
pub const BTN_SIZE: f32 = 28.0;
pub const BTN_RADIUS: f32 = crate::theme::metrics::CONTROL_RADIUS;
pub const GROUP_RADIUS: f32 = 7.0;
pub const SORT_BTN_WIDTH: f32 = 38.0;
pub const DROP_BTN_WIDTH: f32 = 24.0;
pub const MIN_GAP: f32 = 12.0;
/// Gap between buttons of one group, and between groups.
const GAP: f32 = 2.0;
const GROUP_GAP: f32 = 9.0;
/// The panel of folded buttons (IMP-011).
pub const PANEL_COLUMNS: usize = 6;
const PANEL_PADDING: f32 = 6.0;
const PANEL_OFFSET: f32 = 4.0;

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
    Extract,
    SortDropdown,
    /// 05 §ToggleSplitView: classic split on / off (M5.7).
    Split,
    Preview,
    AddPane,
    Arrangement,
    BinRestore,
    BinDeletePermanent,
    BinEmpty,
    BinRefresh,
    /// The down arrow that opens the folded buttons. Drawn only when some are folded.
    Overflow,
}

impl BarHit {
    pub(crate) const ALL: [Self; 23] = [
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
        Self::Extract,
        Self::SortDropdown,
        Self::Split,
        Self::Preview,
        Self::AddPane,
        Self::Arrangement,
        Self::BinRestore,
        Self::BinDeletePermanent,
        Self::BinEmpty,
        Self::BinRefresh,
        Self::Overflow,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolbarInput {
    pub tab_kind: TabKind,
    pub view_mode: ViewMode,
    pub has_target: bool,
    pub selected_count: usize,
    pub extract: bool,
    pub internal_clip_has_paths: bool,
    pub system_clip_has_files: bool,
    pub sort: SortOrder,
    pub group_by: GroupBy,
    /// The active tab shows pane headers.
    pub split: bool,
    pub multi: Option<MultiToolbar>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MultiToolbar {
    pub arrangement: Option<Arrangement>,
    pub add_enabled: bool,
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
    pub extract: bool,
    pub sort_enabled: bool,
    pub sort: SortOrder,
    pub group_by: GroupBy,
    pub bin_restore: bool,
    pub bin_delete: bool,
    pub bin_empty: bool,
    pub bin_refresh: bool,
    /// A split or multi-pane workspace is shown (accent glyph).
    pub split: bool,
    pub preview_enabled: bool,
    pub preview_on: bool,
    pub multi: Option<MultiToolbar>,
}

impl ToolbarState {
    pub fn enabled(&self, hit: BarHit) -> bool {
        match hit {
            BarHit::ViewDropdown => self.view_enabled && self.dropdowns(),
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
            BarHit::Extract => self.extract,
            BarHit::SortDropdown => self.sort_enabled && self.dropdowns(),
            BarHit::Split => self.mode == BarMode::FolderOrHome,
            BarHit::Preview => self.preview_enabled,
            BarHit::AddPane => self.multi.is_some_and(|m| m.add_enabled),
            BarHit::Arrangement => self.multi.is_some_and(|m| m.arrangement.is_some()),
            BarHit::BinRestore => self.bin_restore,
            BarHit::BinDeletePermanent => self.bin_delete,
            BarHit::BinEmpty => self.bin_empty,
            BarHit::BinRefresh => self.bin_refresh,
            BarHit::Overflow => true,
        }
    }
    fn dropdowns(&self) -> bool {
        !self.split || self.multi.is_some()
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
        extract: file_actions && input.extract,
        sort_enabled: target,
        sort: input.sort,
        group_by: input.group_by,
        bin_restore: bin && selected,
        bin_delete: bin && selected,
        bin_empty: bin,
        bin_refresh: bin,
        split: input.split,
        preview_enabled: input.tab_kind == TabKind::Folder && input.multi.is_none(),
        preview_on: false,
        multi: input.multi.filter(|_| !bin),
    }
}

/// Buttons that fold and move together. Offsets start at the group's left edge.
struct Group {
    /// Space before the group when it follows another one on its side.
    gap: f32,
    width: f32,
    hits: &'static [(BarHit, f32, f32)],
}

impl Group {
    const fn new(gap: f32, width: f32, hits: &'static [(BarHit, f32, f32)]) -> Option<Self> {
        Some(Self { gap, width, hits })
    }
}

const STEP: f32 = BTN_SIZE + GAP;
const VIEWS: &[(BarHit, f32, f32)] = &[
    (BarHit::DirectMiller, 2.0, BTN_SIZE),
    (BarHit::DirectDetails, 2.0 + BTN_SIZE, BTN_SIZE),
    (BarHit::DirectList, 2.0 + 2.0 * BTN_SIZE, BTN_SIZE),
    (BarHit::DirectIcons, 2.0 + 3.0 * BTN_SIZE, BTN_SIZE),
    (BarHit::ViewDropdown, 2.0 + 4.0 * BTN_SIZE, DROP_BTN_WIDTH),
];
const NEW: &[(BarHit, f32, f32)] = &[
    (BarHit::NewFolder, 0.0, BTN_SIZE),
    (BarHit::NewDropdown, BTN_SIZE, 20.0),
];
const ADD: &[(BarHit, f32, f32)] = &[(BarHit::AddPane, 0.0, 86.0)];
const ARRANGE: &[(BarHit, f32, f32)] = &[(BarHit::Arrangement, 0.0, 100.0)];

fn side_width(side: &[Option<Group>]) -> f32 {
    side.iter()
        .flatten()
        .fold(0.0, |w, g| w + g.width + if w > 0.0 { g.gap } else { 0.0 })
}

/// Keep the search field at its minimum throughout folding. Only the arrow can
/// claim space from it below that threshold. Expansion never changes the bar.
fn split_row([l, t, r, b]: [f32; 4], full: f32, expanded: bool) -> ([f32; 4], [f32; 4], f32) {
    let available = r - l - 2. * PADDING_X;
    if available < BTN_SIZE {
        return ([l, t, l, b], [l, t, l, t], 0.);
    }
    let width = (available - full)
        .clamp(SEARCH_MIN, SEARCH_MAX)
        .min((available - BTN_SIZE).max(BTN_SIZE));
    // Subtract widths before positioning. With fractional DIP origins the
    // difference of the two final edges can be just below the exact fit.
    let space = (available - width).max(0.);
    let end = r - PADDING_X;
    let viewport = [l, t, (r - (width + 2. * PADDING_X)).max(l), b];
    let width = if expanded {
        available.min(SEARCH_MAX)
    } else {
        width
    };
    let y = (t + b - BTN_SIZE) * 0.5;
    (viewport, [end - width, y, end, y + BTN_SIZE], space)
}

pub struct BarLayout {
    pub(crate) search: [f32; 4],
    pub viewport: [f32; 4],
    pub(crate) pill: Option<[f32; 4]>,
    /// Folded buttons, in toolbar order. Every button of the mode is either here or drawn.
    pub overflow: Vec<BarHit>,
    buttons: [Option<[f32; 4]>; BarHit::ALL.len()],
}

pub(crate) fn contains([l, t, r, b]: [f32; 4], x: f32, y: f32) -> bool {
    x >= l && x < r && y >= t && y < b
}

impl BarLayout {
    /// `split`: the classic split is shown — no view ▼ / sort ▼ (each pane header
    /// has them, 02 §7.2); the split button sits at the right end (folder mode).
    pub fn compute(rect: [f32; 4], mode: BarMode, split: bool) -> Self {
        Self::with_workspace(rect, mode, split, None)
    }

    pub fn with_workspace(
        rect: [f32; 4],
        mode: BarMode,
        split: bool,
        multi: Option<MultiToolbar>,
    ) -> Self {
        Self::layout(rect, mode, split, multi, None)
    }

    pub(crate) fn for_row(
        row: [f32; 4],
        mode: BarMode,
        split: bool,
        multi: Option<MultiToolbar>,
        expanded: bool,
    ) -> Self {
        Self::layout(row, mode, split, multi, Some(expanded))
    }

    fn layout(
        rect: [f32; 4],
        mode: BarMode,
        split: bool,
        multi: Option<MultiToolbar>,
        search_expanded: Option<bool>,
    ) -> Self {
        use BarHit::*;
        let dropdowns = !split || multi.is_some();
        let views = if dropdowns { VIEWS } else { &VIEWS[..4] };
        let pill = 4.0 + BTN_SIZE * 4.0 + if dropdowns { DROP_BTN_WIDTH } else { 0.0 };
        let arrange = multi.is_some_and(|m| m.arrangement.is_some());
        let button = |gap, hits| Group::new(gap, BTN_SIZE, hits);
        let (left_side, right_side): (&[_], &[_]) = match mode {
            BarMode::FolderOrHome => (
                &[
                    Group::new(0.0, pill, views),
                    Group::new(13.0, BTN_SIZE + 20.0, NEW),
                    multi.and(Group::new(6.0, 86.0, ADD)),
                    Group::new(6.0, 100.0, ARRANGE).filter(|_| arrange),
                ],
                &[
                    button(0., &[(Preview, 0., BTN_SIZE)]).filter(|_| multi.is_none()),
                    button(GAP, &[(Cut, 0., BTN_SIZE)]),
                    button(GAP, &[(Copy, 0., BTN_SIZE)]),
                    button(GAP, &[(Paste, 0., BTN_SIZE)]),
                    button(GAP, &[(Rename, 0., BTN_SIZE)]),
                    button(GAP, &[(Delete, 0., BTN_SIZE)]),
                    button(GAP, &[(Extract, 0., BTN_SIZE)]),
                    Group::new(
                        GROUP_GAP,
                        SORT_BTN_WIDTH,
                        &[(SortDropdown, 0., SORT_BTN_WIDTH)],
                    )
                    .filter(|_| dropdowns),
                    button(GROUP_GAP, &[(Split, 0., BTN_SIZE)]),
                ],
            ),
            BarMode::RecycleBin => (
                &[],
                &[
                    button(0., &[(BinRestore, 0., BTN_SIZE)]),
                    button(GAP, &[(BinDeletePermanent, 0., BTN_SIZE)]),
                    button(GROUP_GAP, &[(BinEmpty, 0., BTN_SIZE)]),
                    button(GROUP_GAP, &[(BinRefresh, 0., BTN_SIZE)]),
                ],
            ),
        };
        let required = |left: f32, right: f32| {
            let between = if left > 0.0 { GROUP_GAP + MIN_GAP } else { 0.0 };
            2.0 * PADDING_X + left + between + right
        };
        let mut lhs = left_side;
        let mut rhs = right_side;
        let mut lw = side_width(lhs);
        let mut rw = side_width(rhs);
        let full = required(lw, rw);
        let (viewport, search, space) = search_expanded
            .map_or((rect, [0.; 4], rect[2] - rect[0]), |expanded| {
                split_row(rect, full, expanded)
            });
        let mut layout = Self {
            viewport,
            search,
            pill: None,
            overflow: Vec::new(),
            buttons: [None; BarHit::ALL.len()],
        };
        let [left, top, right, bottom] = viewport;
        if bottom <= top {
            return layout;
        }
        if space < full {
            // Keep a prefix on each side. The remaining suffix is already in panel order.
            while !rhs.is_empty() || !lhs.is_empty() {
                if !rhs.is_empty() {
                    rhs = &rhs[..rhs.len() - 1];
                    rw = side_width(rhs);
                } else {
                    lhs = &lhs[..lhs.len() - 1];
                    lw = side_width(lhs);
                }
                let arrow = BTN_SIZE + if rw > 0. { GAP } else { 0. };
                if required(lw, rw + arrow) <= space {
                    break;
                }
            }
            layout.overflow.extend(
                left_side[lhs.len()..]
                    .iter()
                    .chain(&right_side[rhs.len()..])
                    .flatten()
                    .flat_map(|g| g.hits)
                    .map(|(hit, ..)| *hit),
            );
        }
        let top = (top + bottom) * 0.5 - BTN_SIZE * 0.5;
        let button = |x, w| [x, top, x + w, top + BTN_SIZE];
        let mut end = right - PADDING_X;
        if !layout.overflow.is_empty() {
            if space < BTN_SIZE {
                return layout;
            }
            // The last thing left: keep the arrow inside a bar without room for padding.
            end = right - PADDING_X.min((space - BTN_SIZE) * 0.5);
            layout.buttons[BarHit::Overflow as usize] = Some(button(end - BTN_SIZE, BTN_SIZE));
            end -= BTN_SIZE + GAP;
        }
        let mut place = |side: &[Option<Group>], start: f32| {
            let mut x = start;
            for g in side.iter().flatten() {
                if x > start {
                    x += g.gap;
                }
                if g.hits[0].0 == BarHit::DirectMiller {
                    layout.pill = Some(button(x, g.width));
                }
                for &(hit, dx, w) in g.hits {
                    layout.buttons[hit as usize] = Some(button(x + dx, w));
                }
                x += g.width;
            }
        };
        place(lhs, left + PADDING_X);
        place(rhs, end - rw);
        layout
    }

    pub fn rect(&self, hit: BarHit) -> Option<[f32; 4]> {
        self.buttons[hit as usize]
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<BarHit> {
        if !contains(self.viewport, x, y) || contains(self.search, x, y) {
            return None;
        }
        BarHit::ALL
            .into_iter()
            .find(|hit| self.rect(*hit).is_some_and(|r| contains(r, x, y)))
    }

    /// Where a menu of `hit` opens: its own button, or the arrow while it is folded
    /// (the end of the bar when even the arrow does not fit).
    pub fn anchor(&self, hit: BarHit) -> Option<[f32; 4]> {
        self.rect(hit).or_else(|| {
            let [_, t, r, b] = self.viewport;
            self.overflow
                .contains(&hit)
                .then(|| self.rect(BarHit::Overflow).unwrap_or([r, t, r, b]))
        })
    }
}

/// The folded buttons as a grid of icons below the arrow, kept inside the window.
#[derive(Clone, Debug, PartialEq)]
pub struct OverflowPanel {
    pub rect: [f32; 4],
    pub cells: Vec<(BarHit, [f32; 4])>,
}

impl OverflowPanel {
    pub fn new(bar: &BarLayout, client: [f32; 2]) -> Option<Self> {
        let arrow = bar.rect(BarHit::Overflow)?;
        let count = bar.overflow.len();
        let columns = count.min(PANEL_COLUMNS);
        let rows = count.div_ceil(PANEL_COLUMNS);
        let span = |n: usize| 2.0 * PANEL_PADDING + n as f32 * STEP - GAP;
        let (width, height) = (span(columns), span(rows));
        let x = (arrow[2] - width).min(client[0] - width).max(0.0);
        let y = (arrow[3] + PANEL_OFFSET).min(client[1] - height).max(0.0);
        let cells = bar
            .overflow
            .iter()
            .enumerate()
            .map(|(i, &hit)| {
                let l = x + PANEL_PADDING + (i % PANEL_COLUMNS) as f32 * STEP;
                let t = y + PANEL_PADDING + (i / PANEL_COLUMNS) as f32 * STEP;
                (hit, [l, t, l + BTN_SIZE, t + BTN_SIZE])
            })
            .collect();
        Some(Self {
            rect: [x, y, x + width, y + height],
            cells,
        })
    }

    pub fn cell(&self, hit: BarHit) -> Option<[f32; 4]> {
        self.cells.iter().find(|(h, _)| *h == hit).map(|(_, r)| *r)
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<BarHit> {
        self.cells
            .iter()
            .find(|(_, r)| contains(*r, x, y))
            .map(|(h, _)| *h)
    }

    /// The cell a navigation key moves to, skipping disabled ones. `None` for
    /// `from` means the panel has no focused cell yet.
    pub fn step(
        &self,
        from: Option<BarHit>,
        key: PanelKey,
        enabled: impl Fn(BarHit) -> bool,
    ) -> Option<BarHit> {
        let on: Vec<usize> = (0..self.cells.len())
            .filter(|&i| enabled(self.cells[i].0))
            .collect();
        let (first, last) = (*on.first()?, *on.last()?);
        let at = from.and_then(|hit| self.cells.iter().position(|(h, _)| *h == hit));
        let before = |i: usize| on.iter().rev().copied().find(|&n| n < i);
        let after = |i: usize| on.iter().copied().find(|&n| n > i);
        let same_column = |i: usize, n: &usize| n % PANEL_COLUMNS == i % PANEL_COLUMNS;
        let to = match (key, at) {
            (PanelKey::Home, _) => first,
            (PanelKey::End, _) => last,
            (PanelKey::Previous | PanelKey::Left | PanelKey::Up, None) => last,
            (_, None) => first,
            (PanelKey::Next, Some(i)) => after(i).unwrap_or(first),
            (PanelKey::Previous, Some(i)) => before(i).unwrap_or(last),
            (PanelKey::Right, Some(i)) => after(i).unwrap_or(i),
            (PanelKey::Left, Some(i)) => before(i).unwrap_or(i),
            (PanelKey::Up, Some(i)) => on
                .iter()
                .rev()
                .copied()
                .find(|n| *n < i && same_column(i, n))
                .unwrap_or(i),
            (PanelKey::Down, Some(i)) => on
                .iter()
                .copied()
                .find(|n| *n > i && same_column(i, n))
                .unwrap_or(i),
        };
        Some(self.cells[to].0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelKey {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    /// Tab and Shift+Tab wrap around.
    Next,
    Previous,
}

pub fn sort_field_glyph(column: SortColumn) -> u16 {
    match column {
        SortColumn::Name => 0xE8C1,
        SortColumn::Modified => 0xE787,
        SortColumn::Size => 0xE7C6,
        SortColumn::Type => 0xE7C3,
        SortColumn::Git => 0xE8A5,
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
            label: { strings.t(Key::Icons) }.into(),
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

pub(crate) fn pane_view_nodes(strings: &Strings, checked: Option<ViewMode>) -> Vec<Node> {
    use ViewMode::*;
    [
        (MillerColumns, 'M', 0xF0E2),
        (Details, 'D', 0xE8EF),
        (List, 'L', 0xE80A),
        (IconMedium, 'I', 0xE91B),
    ]
    .into_iter()
    .map(|(mode, key, glyph)| {
        let mut node = radio(
            strings,
            Cmd::View(mode),
            key,
            Some(glyph),
            checked.is_some_and(|v| v == mode || (mode == IconMedium && v.is_icon())),
        );
        if let (IconMedium, Node::Item { label, .. }) = (mode, &mut node) {
            *label = strings.pane_icon().into();
        }
        node
    })
    .collect()
}

pub(crate) fn arrangement_nodes(strings: &Strings, current: Arrangement) -> Vec<Node> {
    use Arrangement::*;
    [(Horizontal, 'H'), (Vertical, 'V'), (Grid, 'G')]
        .into_iter()
        .map(|(value, key)| radio(strings, Cmd::Arrange(value), key, None, current == value))
        .collect()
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

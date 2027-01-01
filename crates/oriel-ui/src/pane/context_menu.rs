//! App context menus (10 §8, 04 Home / bin menus, prd decision 9): pure models of
//! the native popup menus — items, order, access keys, enable / hide / check rules —
//! plus the keyboard anchor and the right-click selection rule. The window layer turns
//! a model into an HMENU (`window::popup`); the pane runs the chosen [`Cmd`].
//! Extract and compress actions belong to M8.
use crate::pane::{group::GroupBy, menu::BinAction};
use oriel_core::{sidebar_arrangement::EntryId, view_mode::ViewMode};
use oriel_fs::{SortColumn, SortDirection, SortOrder};
use oriel_shell::home::DriveKind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    RemoveRecent,
    ClearRecent,
    Favorite(bool),
    ColorTag(oriel_core::tags::FolderTagColor),
    ChangeIcon,
    OpenContainingFolder,
    OpenInNewTab,
    DiskUsage,
    Open,
    OpenWith,
    Copilot,
    RunAsAdmin,
    Cut,
    Copy,
    Paste,
    Delete,
    Rename,
    CopyPath,
    /// Of a website.
    CopyAddress,
    /// Of a command of the user.
    CopyCommandLine,
    CompressToZip,
    ExtractHere,
    ExtractToFolder,
    OpenInExplorer,
    Properties,
    /// "显示更多选项": the native Shell menu at the same anchor.
    ShellMenu,
    OpenTerminal,
    /// One of the user's own, by its place in the menu.
    CustomAction(usize),
    NewFolder,
    /// ShellNew entry by index into the cached scan.
    NewFile(usize),
    View(ViewMode),
    Arrange(crate::workspace::Arrangement),
    DownloadHistory,
    OpenActionLog,
    Sort(SortColumn),
    Direction(SortDirection),
    Group(GroupBy),
    SelectAll,
    SelectNone,
    InvertSelection,
    Refresh,
    Undo,
    /// Drive capacity row (always disabled).
    Capacity,
    Eject,
    Disconnect,
    ConnectServer,
    BrowseNetwork,
    EditConnection,
    RemoveConnection,
    Format,
    DiskCleanup,
    Bin(BinAction),
    /// Put a sidebar entry back into the group it belongs to. It names the entry,
    /// because the sidebar can change while the menu is open.
    MoveHome(EntryId),
    RestoreSidebarOrder,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    None,
    Radio,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubKind {
    ColorTag,
    New,
    View,
    Sort,
    Group,
    Select,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Item {
        cmd: Cmd,
        label: String,
        key: Option<char>,
        shortcut: Option<&'static str>,
        glyph: Option<u16>,
        /// ShellNew: the extension whose system icon is shown.
        icon: Option<String>,
        enabled: bool,
        check: Check,
    },
    Sub {
        kind: SubKind,
        label: String,
        key: Option<char>,
        glyph: Option<u16>,
        children: Vec<Node>,
    },
    /// Disabled "正在加载…" while the first ShellNew scan runs.
    Loading(String),
    Separator,
}

/// Segoe Fluent Icons / MDL2 code points (legacy glyph map, 10 §8).
pub mod glyph {
    pub const OPEN: u16 = 0xE8E5;
    pub const OPEN_WITH: u16 = 0xE7AC;
    pub const ADMIN: u16 = 0xEA18;
    pub const CUT: u16 = 0xE8C6;
    pub const COPY: u16 = 0xE8C8;
    pub const PASTE: u16 = 0xE77F;
    pub const DELETE: u16 = 0xE74D;
    pub const RENAME: u16 = 0xE8AC;
    pub const LINK: u16 = 0xE71B;
    pub const EXPLORER: u16 = 0xEC50;
    pub const INFO: u16 = 0xE946;
    pub const MORE: u16 = 0xE712;
    pub const TERMINAL: u16 = 0xE756;
    pub const NEW: u16 = 0xE710;
    pub const FOLDER: u16 = 0xE8B7;
    pub const FILE: u16 = 0xE8A5;
    pub const VIEW: u16 = 0xE890;
    pub const SORT: u16 = 0xE8CB;
    pub const GROUP: u16 = 0xE8FD;
    pub const SELECT: u16 = 0xE8B3;
    pub const REFRESH: u16 = 0xE72C;
    pub const UNDO: u16 = 0xE7A7;
    pub const EJECT: u16 = 0xF847;
    pub const DISCONNECT: u16 = 0xE8CD;
    pub const DRIVE: u16 = 0xEDA2;
    pub const PERSONALIZE: u16 = 0xE771;
}

/// Labels the model needs (the UI language's strings; tests pass their own).
pub trait Labels {
    fn cmd(&self, cmd: &Cmd) -> String;
    fn sub(&self, kind: SubKind) -> String;
    fn loading(&self) -> String;
}

fn item(labels: &dyn Labels, cmd: Cmd, key: Option<char>, glyph: Option<u16>) -> Node {
    Node::Item {
        label: labels.cmd(&cmd),
        cmd,
        key,
        shortcut: None,
        glyph,
        icon: None,
        enabled: true,
        check: Check::None,
    }
}
fn with(mut node: Node, f: impl FnOnce(&mut Option<&'static str>, &mut bool, &mut Check)) -> Node {
    if let Node::Item {
        shortcut,
        enabled,
        check,
        ..
    } = &mut node
    {
        f(shortcut, enabled, check);
    }
    node
}
fn shortcut(node: Node, text: &'static str) -> Node {
    with(node, |s, _, _| *s = Some(text))
}
fn enabled(node: Node, on: bool) -> Node {
    with(node, |_, e, _| *e = on)
}
fn radio(node: Node, on: bool) -> Node {
    with(node, |_, _, c| {
        if on {
            *c = Check::Radio
        }
    })
}

/// Drops separators at the ends and repeated separators (hidden items leave gaps).
pub fn tidy(nodes: Vec<Node>) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::with_capacity(nodes.len());
    for node in nodes {
        let node = match node {
            Node::Sub {
                kind,
                label,
                key,
                glyph,
                children,
            } => Node::Sub {
                kind,
                label,
                key,
                glyph,
                children: tidy(children),
            },
            other => other,
        };
        if node == Node::Separator && out.last().is_none_or(|n| *n == Node::Separator) {
            continue;
        }
        out.push(node);
    }
    while out.last() == Some(&Node::Separator) {
        out.pop();
    }
    out
}

/// What the clicked item is (file / folder menus).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemInfo {
    pub tag: Option<oriel_core::tags::FolderTagColor>,
    pub dir: bool,
    /// Lower-case extension without the dot.
    pub ext: String,
    pub local: bool,
    pub extract: bool,
    /// Items the menu acts on (the selection when the clicked item is part of it).
    pub count: usize,
    /// The clipboard holds files (Paste enabled).
    pub paste: bool,
}
/// `.exe/.msi/.bat/.cmd` show "以管理员身份运行" (10 §8.1).
pub fn runs_as_admin(ext: &str) -> bool {
    let programs = ["exe", "msi", "bat", "cmd"];
    programs.iter().any(|known| ext.eq_ignore_ascii_case(known))
}

pub fn provider_menu(labels: &dyn Labels, blank: bool) -> Vec<Node> {
    if blank {
        return vec![item(labels, Cmd::Refresh, None, Some(glyph::REFRESH))];
    }
    [Cmd::Open, Cmd::Copy, Cmd::CopyPath, Cmd::Properties]
        .into_iter()
        .map(|cmd| item(labels, cmd, None, None))
        .collect()
}
pub fn remote_menu(labels: &dyn Labels, blank: bool) -> Vec<Node> {
    let cmds = if blank {
        vec![Cmd::Paste, Cmd::NewFolder, Cmd::Refresh, Cmd::Properties]
    } else {
        vec![
            Cmd::Open,
            Cmd::Cut,
            Cmd::Copy,
            Cmd::CopyPath,
            Cmd::Rename,
            Cmd::Delete,
            Cmd::Properties,
        ]
    };
    cmds.into_iter()
        .map(|cmd| item(labels, cmd, None, None))
        .collect()
}
/// What a result of the search window is, as far as its menu is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchResultInfo<'a> {
    File(FoundFileInfo<'a>),
    /// The extension of the file that it starts. Programs from the Store have no file.
    Program(Option<&'a str>),
    Setting,
    Website,
    /// One of the user's own commands.
    Command,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoundFileInfo<'a> {
    pub dir: bool,
    /// Without the dot.
    pub ext: &'a str,
    /// A drive is in no folder.
    pub in_folder: bool,
    /// Not inside an archive or on a server.
    pub local: bool,
}
/// Only commands that can act on one result without a pane selection.
pub fn search_result_menu(labels: &dyn Labels, info: SearchResultInfo<'_>) -> Vec<Node> {
    match info {
        SearchResultInfo::File(file) => found_file_menu(labels, file),
        SearchResultInfo::Program(extension) => found_program_menu(labels, extension),
        SearchResultInfo::Setting => vec![open_item(labels)],
        SearchResultInfo::Website => vec![
            open_item(labels),
            Node::Separator,
            item(labels, Cmd::CopyAddress, Some('H'), Some(glyph::LINK)),
        ],
        SearchResultInfo::Command => vec![
            open_item(labels),
            item(labels, Cmd::RunAsAdmin, None, Some(glyph::ADMIN)),
            Node::Separator,
            item(labels, Cmd::CopyCommandLine, Some('H'), Some(glyph::LINK)),
        ],
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CustomActionItem<'a> {
    pub name: &'a str,
    pub enabled: bool,
}
/// They come last, so everything else stays where it is however many the user has.
pub fn append_custom_actions<'a>(
    nodes: &mut Vec<Node>,
    actions: impl Iterator<Item = CustomActionItem<'a>>,
) {
    nodes.push(Node::Separator);
    nodes.extend(actions.enumerate().map(|(place, action)| Node::Item {
        cmd: Cmd::CustomAction(place),
        label: action.name.to_owned(),
        key: None,
        shortcut: None,
        glyph: None,
        icon: None,
        enabled: action.enabled,
        check: Check::None,
    }));
    if nodes.last() == Some(&Node::Separator) {
        nodes.pop();
    }
}
fn open_item(labels: &dyn Labels) -> Node {
    item(labels, Cmd::Open, Some('O'), Some(glyph::OPEN))
}
fn found_program_menu(labels: &dyn Labels, extension: Option<&str>) -> Vec<Node> {
    use glyph::*;
    let mut nodes = vec![open_item(labels)];
    let Some(extension) = extension else {
        return nodes;
    };
    if runs_as_admin(extension) {
        nodes.push(item(labels, Cmd::RunAsAdmin, None, Some(ADMIN)));
    }
    nodes.push(item(labels, Cmd::OpenContainingFolder, None, Some(0xED53)));
    nodes.push(Node::Separator);
    nodes.push(item(labels, Cmd::CopyPath, Some('H'), Some(LINK)));
    nodes
}
fn found_file_menu(labels: &dyn Labels, info: FoundFileInfo<'_>) -> Vec<Node> {
    use glyph::*;
    let mut nodes = vec![open_item(labels)];
    if !info.dir {
        nodes.push(item(labels, Cmd::OpenWith, Some('A'), Some(OPEN_WITH)));
        if runs_as_admin(info.ext) {
            nodes.push(item(labels, Cmd::RunAsAdmin, None, Some(ADMIN)));
        }
    }
    if info.local && info.in_folder {
        nodes.push(item(labels, Cmd::OpenContainingFolder, None, Some(0xED53)));
    }
    if info.local {
        nodes.push(item(labels, Cmd::OpenTerminal, Some('E'), Some(TERMINAL)));
    }
    nodes.push(Node::Separator);
    if info.local {
        if info.in_folder {
            nodes.push(item(labels, Cmd::Cut, Some('X'), Some(CUT)));
        }
        nodes.push(item(labels, Cmd::Copy, Some('C'), Some(COPY)));
        if info.in_folder {
            nodes.push(item(labels, Cmd::Delete, Some('D'), Some(DELETE)));
        }
        nodes.push(Node::Separator);
    }
    nodes.push(item(labels, Cmd::CopyPath, Some('H'), Some(LINK)));
    if info.local {
        nodes.push(Node::Separator);
        nodes.push(item(labels, Cmd::Properties, Some('R'), Some(INFO)));
        nodes.push(Node::Separator);
        nodes.push(item(labels, Cmd::ShellMenu, None, Some(MORE)));
    }
    nodes
}
impl ItemInfo {
    pub(crate) fn menu(&self, strings: &dyn Labels, pinned: Option<bool>) -> Vec<Node> {
        if self.dir {
            folder_menu(strings, self, pinned)
        } else {
            file_menu(strings, self)
        }
    }
}
pub(crate) fn with_copilot(mut nodes: Vec<Node>, enabled: bool, labels: &dyn Labels) -> Vec<Node> {
    if enabled {
        nodes.insert(1.min(nodes.len()), item(labels, Cmd::Copilot, None, None));
    }
    nodes
}
/// Seven named colours plus the explicit clear operation.
fn color_submenu(labels: &dyn Labels, current: oriel_core::tags::FolderTagColor) -> Node {
    use oriel_core::tags::{FolderTagColor, DOT_COLORS};
    let mut children = Vec::new();
    for c in DOT_COLORS {
        if c == FolderTagColor::None {
            children.push(Node::Separator);
        }
        let mut node = item(labels, Cmd::ColorTag(c), None, None);
        if c == current {
            if let Node::Item { label, .. } = &mut node {
                label.push_str("  ✓");
            }
        }
        children.push(node);
    }
    Node::Sub {
        kind: SubKind::ColorTag,
        label: labels.sub(SubKind::ColorTag),
        key: None,
        glyph: None,
        children,
    }
}

/// 10 §8.1 file menu (local items).
pub fn file_menu(labels: &dyn Labels, info: &ItemInfo) -> Vec<Node> {
    use glyph::*;
    let single = info.count <= 1;
    let mut nodes = vec![item(labels, Cmd::Open, Some('O'), Some(OPEN))];
    if single {
        nodes.push(item(labels, Cmd::OpenWith, Some('A'), Some(OPEN_WITH)));
        if runs_as_admin(&info.ext) {
            nodes.push(item(labels, Cmd::RunAsAdmin, None, Some(ADMIN)));
        }
    }
    if let Some(c) = info.tag {
        nodes.push(color_submenu(labels, c));
    }
    nodes.extend([
        Node::Separator,
        shortcut(
            item(labels, Cmd::Cut, Some('X'), Some(CUT)),
            "span.edit.cut",
        ),
        shortcut(
            item(labels, Cmd::Copy, Some('C'), Some(COPY)),
            "span.edit.copy",
        ),
    ]);
    if info.local {
        nodes.push(item(labels, Cmd::CompressToZip, None, Some(0xE8C5)));
        if info.extract {
            nodes.push(item(labels, Cmd::ExtractHere, None, Some(FOLDER)));
            nodes.push(item(labels, Cmd::ExtractToFolder, None, Some(FOLDER)));
        }
    }
    nodes.extend([
        shortcut(
            item(labels, Cmd::Delete, Some('D'), Some(DELETE)),
            "span.edit.delete",
        ),
        shortcut(
            item(labels, Cmd::Rename, Some('M'), Some(RENAME)),
            "span.edit.rename",
        ),
        Node::Separator,
        item(labels, Cmd::CopyPath, Some('H'), Some(LINK)),
        item(labels, Cmd::OpenInExplorer, Some('L'), Some(EXPLORER)),
        shortcut(
            item(labels, Cmd::Properties, Some('R'), Some(INFO)),
            "span.window.properties",
        ),
        Node::Separator,
        item(labels, Cmd::ShellMenu, None, Some(MORE)),
    ]);
    tidy(nodes)
}

/// Adds "disk usage" to a menu of one local folder or drive.
pub fn with_disk_usage(mut nodes: Vec<Node>, labels: &dyn Labels) -> Vec<Node> {
    let at = |cmd: Cmd| {
        nodes
            .iter()
            .position(|n| matches!(n, Node::Item { cmd: c, .. } if *c == cmd))
    };
    let index = at(Cmd::OpenInNewTab)
        .map(|i| i + 1)
        .or_else(|| at(Cmd::OpenTerminal))
        .unwrap_or(0);
    nodes.insert(index, item(labels, Cmd::DiskUsage, None, Some(0xEB05)));
    nodes
}
/// Adds "change icon" to a menu of folders, drives or network places, behind
/// the ways to open them and the color label.
pub fn with_change_icon(mut nodes: Vec<Node>, labels: &dyn Labels) -> Vec<Node> {
    let opens_or_labels = |node: &&Node| match node {
        Node::Item { cmd, .. } => matches!(
            cmd,
            Cmd::Open
                | Cmd::OpenInNewTab
                | Cmd::OpenContainingFolder
                | Cmd::OpenTerminal
                | Cmd::DiskUsage
                | Cmd::Copilot
        ),
        Node::Sub { kind, .. } => *kind == SubKind::ColorTag,
        Node::Loading(_) | Node::Separator => false,
    };
    let index = nodes.iter().take_while(opens_or_labels).count();
    let change_icon = item(labels, Cmd::ChangeIcon, None, Some(glyph::PERSONALIZE));
    nodes.insert(index, change_icon);
    nodes
}
/// One item of the disk usage page.
pub fn disk_item_menu(labels: &dyn Labels, dir: bool) -> Vec<Node> {
    use glyph::*;
    let mut nodes = vec![item(labels, Cmd::Open, Some('O'), Some(OPEN))];
    if dir {
        nodes.push(item(labels, Cmd::OpenInNewTab, None, Some(OPEN)));
    }
    nodes.extend([
        item(labels, Cmd::OpenContainingFolder, None, Some(0xED53)),
        Node::Separator,
        item(labels, Cmd::CopyPath, Some('H'), Some(LINK)),
        shortcut(
            item(labels, Cmd::Delete, Some('D'), Some(DELETE)),
            "span.edit.delete",
        ),
        Node::Separator,
        shortcut(
            item(labels, Cmd::Properties, Some('R'), Some(INFO)),
            "span.window.properties",
        ),
    ]);
    tidy(nodes)
}

/// 10 §8.2 folder menu (local items).
pub fn folder_menu(labels: &dyn Labels, info: &ItemInfo, pinned: Option<bool>) -> Vec<Node> {
    use glyph::*;
    let single = info.count <= 1;
    let nodes = vec![
        item(labels, Cmd::Open, Some('O'), Some(OPEN)),
        item(labels, Cmd::OpenInNewTab, None, Some(OPEN)),
        item(labels, Cmd::OpenTerminal, Some('E'), Some(TERMINAL)),
        info.tag
            .map_or(Node::Separator, |c| color_submenu(labels, c)),
        Node::Separator,
        shortcut(
            item(labels, Cmd::Cut, Some('X'), Some(CUT)),
            "span.edit.cut",
        ),
        shortcut(
            item(labels, Cmd::Copy, Some('C'), Some(COPY)),
            "span.edit.copy",
        ),
        // Paste goes into this folder: one folder only, and only with files on the clipboard.
        enabled(
            shortcut(
                item(labels, Cmd::Paste, Some('V'), Some(PASTE)),
                "span.edit.paste",
            ),
            info.paste && single,
        ),
        if info.local {
            item(labels, Cmd::CompressToZip, None, Some(0xE8C5))
        } else {
            Node::Separator
        },
        shortcut(
            item(labels, Cmd::Delete, Some('D'), Some(DELETE)),
            "span.edit.delete",
        ),
        shortcut(
            item(labels, Cmd::Rename, Some('M'), Some(RENAME)),
            "span.edit.rename",
        ),
        pinned
            .filter(|_| single)
            .map_or(Node::Separator, |pin| favorite_action(labels, pin)),
        Node::Separator,
        item(labels, Cmd::CopyPath, Some('H'), Some(LINK)),
        item(labels, Cmd::OpenInExplorer, Some('L'), Some(EXPLORER)),
        shortcut(
            item(labels, Cmd::Properties, Some('R'), Some(INFO)),
            "span.window.properties",
        ),
        Node::Separator,
        item(labels, Cmd::ShellMenu, None, Some(MORE)),
    ];
    tidy(nodes)
}

/// ShellNew entry for the 新建 submenu: display name, extension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewEntry {
    pub name: String,
    pub ext: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellNewState<'a> {
    Disabled,
    /// The first scan is still running: a disabled "正在加载…".
    Loading,
    Loaded(&'a [NewEntry]),
}
/// What the blank (folder background) menu shows (10 §8.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlankInfo<'a> {
    pub view: ViewMode,
    pub sort: SortOrder,
    pub group: GroupBy,
    pub paste: bool,
    /// The page is a folder, and not a list of files from many folders.
    pub has_folder: bool,
    pub shellnew: ShellNewState<'a>,
}
pub const VIEW_ITEMS: [(ViewMode, char); 7] = [
    (ViewMode::MillerColumns, 'M'),
    (ViewMode::Details, 'D'),
    // List: missing in legacy (fixes 91 §04 #19); 'T' is free in this submenu.
    (ViewMode::List, 'T'),
    (ViewMode::IconExtraLarge, 'X'),
    (ViewMode::IconLarge, 'L'),
    (ViewMode::IconMedium, 'E'),
    (ViewMode::IconSmall, 'S'),
];
/// The 新建 submenu: 新建文件夹 + separator + ShellNew types (or "正在加载…").
pub fn new_submenu(labels: &dyn Labels, state: ShellNewState<'_>) -> Vec<Node> {
    let mut nodes = vec![
        shortcut(
            item(labels, Cmd::NewFolder, Some('F'), Some(glyph::FOLDER)),
            "span.edit.newFolder",
        ),
        Node::Separator,
    ];
    match state {
        ShellNewState::Disabled => return Vec::new(),
        ShellNewState::Loading => nodes.push(Node::Loading(labels.loading())),
        ShellNewState::Loaded(entries) => nodes.extend(new_submenu_entries(entries)),
    }
    tidy(nodes)
}
/// ShellNew items (no access keys, 10 §11.1; icon = the extension's system icon).
pub fn new_submenu_entries(entries: &[NewEntry]) -> Vec<Node> {
    entries
        .iter()
        .enumerate()
        .map(|(i, e)| Node::Item {
            cmd: Cmd::NewFile(i),
            label: e.name.clone(),
            key: None,
            shortcut: None,
            glyph: Some(glyph::FILE),
            icon: Some(e.ext.clone()),
            enabled: true,
            check: Check::None,
        })
        .collect()
}
/// 10 §8.3 blank-area menu.
pub fn blank_menu(labels: &dyn Labels, info: &BlankInfo<'_>) -> Vec<Node> {
    use glyph::*;
    let sub = |kind: SubKind, key: char, glyph: u16, children: Vec<Node>| Node::Sub {
        kind,
        label: labels.sub(kind),
        key: Some(key),
        glyph: Some(glyph),
        children,
    };
    let mut view: Vec<Node> = vec![];
    for (i, (mode, key)) in VIEW_ITEMS.iter().enumerate() {
        if i == 3 {
            view.push(Node::Separator);
        }
        view.push(radio(
            item(labels, Cmd::View(*mode), Some(*key), None),
            *mode == info.view,
        ));
    }
    let mut sort: Vec<Node> = [
        (SortColumn::Name, 'N'),
        (SortColumn::Modified, 'D'),
        (SortColumn::Size, 'S'),
        (SortColumn::Type, 'T'),
    ]
    .iter()
    .map(|&(c, k)| {
        radio(
            item(labels, Cmd::Sort(c), Some(k), None),
            info.sort.column == c,
        )
    })
    .collect();
    sort.push(Node::Separator);
    for (d, k) in [
        (SortDirection::Ascending, 'A'),
        (SortDirection::Descending, 'E'),
    ] {
        sort.push(radio(
            item(labels, Cmd::Direction(d), Some(k), None),
            info.sort.direction == d,
        ));
    }
    let group = [
        (GroupBy::None, 'O'),
        (GroupBy::Name, 'N'),
        (GroupBy::Type, 'T'),
        (GroupBy::Modified, 'D'),
        (GroupBy::Size, 'S'),
    ]
    .iter()
    .map(|&(g, k)| {
        enabled(
            radio(item(labels, Cmd::Group(g), Some(k), None), info.group == g),
            info.view != crate::views::ViewMode::MillerColumns,
        )
    })
    .collect();
    let select = vec![
        shortcut(
            item(labels, Cmd::SelectAll, Some('A'), None),
            "span.selection.selectAll",
        ),
        shortcut(
            item(labels, Cmd::SelectNone, Some('N'), None),
            "span.selection.selectNone",
        ),
        shortcut(
            item(labels, Cmd::InvertSelection, Some('I'), None),
            "span.selection.invert",
        ),
    ];
    tidy(vec![
        sub(SubKind::New, 'W', NEW, new_submenu(labels, info.shellnew)),
        enabled(
            shortcut(
                item(labels, Cmd::Paste, Some('V'), Some(PASTE)),
                "span.edit.paste",
            ),
            info.paste,
        ),
        Node::Separator,
        sub(SubKind::View, 'O', VIEW, view),
        sub(SubKind::Sort, 'D', SORT, sort),
        sub(SubKind::Group, 'G', GROUP, group),
        sub(SubKind::Select, 'S', SELECT, select),
        Node::Separator,
        shortcut(
            item(labels, Cmd::Refresh, Some('F'), Some(REFRESH)),
            "span.view.refresh",
        ),
        shortcut(
            item(labels, Cmd::Undo, Some('Z'), Some(UNDO)),
            "span.edit.undo",
        ),
        Node::Separator,
        enabled(
            item(labels, Cmd::OpenTerminal, Some('E'), Some(TERMINAL)),
            info.has_folder,
        ),
        enabled(
            shortcut(
                item(labels, Cmd::Properties, Some('P'), Some(INFO)),
                "span.window.properties",
            ),
            info.has_folder,
        ),
        Node::Separator,
        enabled(
            item(labels, Cmd::ShellMenu, None, Some(MORE)),
            info.has_folder,
        ),
    ])
}

/// 10 §8.4 drive menu on Home cards. `capacity` = the disabled "X 可用，共 Y" row text
/// (only for non-cloud drives with a known size).
pub fn drive_menu(
    labels: &dyn Labels,
    kind: DriveKind,
    cloud: bool,
    capacity: Option<String>,
) -> Vec<Node> {
    use glyph::*;
    let mut nodes = vec![
        item(labels, Cmd::Open, Some('O'), Some(OPEN)),
        item(labels, Cmd::OpenInNewTab, None, Some(OPEN)),
    ];
    if let Some(text) = capacity.filter(|_| !cloud) {
        nodes.push(Node::Item {
            cmd: Cmd::Capacity,
            label: text,
            key: None,
            shortcut: None,
            glyph: None,
            icon: None,
            enabled: false,
            check: Check::None,
        });
    }
    nodes.push(Node::Separator);
    let tail = |nodes: &mut Vec<Node>| {
        nodes.extend([
            item(labels, Cmd::CopyPath, Some('H'), Some(LINK)),
            item(labels, Cmd::OpenInExplorer, Some('L'), Some(EXPLORER)),
        ]);
    };
    if cloud {
        tail(&mut nodes);
        return tidy(nodes);
    }
    match kind {
        DriveKind::Removable | DriveKind::CdRom => {
            nodes.push(item(labels, Cmd::Eject, Some('J'), Some(EJECT)));
            nodes.push(Node::Separator);
            nodes.push(item(labels, Cmd::Format, None, None));
            nodes.push(item(labels, Cmd::DiskCleanup, None, None));
        }
        DriveKind::Network => {
            nodes.push(item(labels, Cmd::Disconnect, Some('N'), Some(DISCONNECT)));
        }
        DriveKind::Fixed | DriveKind::Other => {
            nodes.push(item(labels, Cmd::Format, None, None));
            nodes.push(item(labels, Cmd::DiskCleanup, None, None));
        }
    }
    nodes.push(Node::Separator);
    tail(&mut nodes);
    nodes.push(Node::Separator);
    nodes.push(item(labels, Cmd::Properties, Some('R'), Some(INFO)));
    tidy(nodes)
}

fn favorite_action(labels: &dyn Labels, pinned: bool) -> Node {
    item(
        labels,
        Cmd::Favorite(!pinned),
        Some('I'),
        Some(if pinned { 0xE735 } else { 0xE734 }),
    )
}
pub fn recent_heading_menu(labels: &dyn Labels) -> Vec<Node> {
    vec![item(labels, Cmd::ClearRecent, None, None)]
}

pub fn recent_file_menu(labels: &dyn Labels, keyboard: bool) -> Vec<Node> {
    let mut rows = vec![
        item(labels, Cmd::Open, Some('O'), Some(glyph::OPEN)),
        item(labels, Cmd::OpenContainingFolder, None, Some(0xED53)),
        item(labels, Cmd::CopyPath, Some('H'), Some(glyph::LINK)),
        Node::Separator,
        item(labels, Cmd::RemoveRecent, None, None),
    ];
    if keyboard {
        rows.extend(recent_heading_menu(labels));
    }
    rows
}

pub fn recent_menu(labels: &dyn Labels, pinned: bool, keyboard: bool) -> Vec<Node> {
    let mut rows = favorite_menu(labels, pinned, false);
    rows.push(Node::Separator);
    rows.push(item(labels, Cmd::RemoveRecent, None, None));
    if keyboard {
        rows.extend(recent_heading_menu(labels));
    }
    rows
}

pub fn favorite_menu(labels: &dyn Labels, pinned: bool, child: bool) -> Vec<Node> {
    use glyph::*;
    let mut rows = vec![
        item(labels, Cmd::Open, Some('O'), Some(OPEN)),
        Node::Separator,
        favorite_action(labels, pinned),
        Node::Separator,
        item(labels, Cmd::CopyPath, Some('H'), Some(LINK)),
        item(labels, Cmd::OpenInExplorer, Some('L'), Some(EXPLORER)),
    ];
    if !child {
        rows.extend([
            Node::Separator,
            item(labels, Cmd::Properties, Some('R'), Some(INFO)),
        ]);
    }
    rows
}

/// Appends "move back" for a misplaced sidebar entry and "restore standard
/// order" when any sidebar order was changed, sharing one separator.
pub fn append_sidebar_order(
    nodes: &mut Vec<Node>,
    labels: &dyn Labels,
    moved_entry: Option<EntryId>,
    restore_order: bool,
) {
    if moved_entry.is_none() && !restore_order {
        return;
    }
    if !nodes.is_empty() {
        nodes.push(Node::Separator);
    }
    if let Some(entry) = moved_entry {
        nodes.push(item(labels, Cmd::MoveHome(entry), None, Some(glyph::UNDO)));
    }
    if restore_order {
        nodes.push(item(labels, Cmd::RestoreSidebarOrder, None, None));
    }
}

/// 04 §回收站 右键菜单: items (`selected` > 0) or the blank area. No access keys.
pub fn bin_menu(labels: &dyn Labels, selected: usize, empty: bool) -> Vec<Node> {
    bin_menu_items(labels, selected, empty, !super::recycle_view::emptying())
}
fn bin_menu_items(labels: &dyn Labels, selected: usize, empty: bool, idle: bool) -> Vec<Node> {
    let bin =
        |a: BinAction, on: bool| enabled(item(labels, Cmd::Bin(a), None, Some(a.glyph())), on);
    if selected > 0 {
        let mut nodes = vec![bin(BinAction::Restore, idle), bin(BinAction::Delete, true)];
        if selected == 1 {
            nodes.extend([
                Node::Separator,
                bin(BinAction::OpenLocation, true),
                Node::Separator,
                bin(BinAction::Properties, true),
            ]);
        }
        tidy(nodes)
    } else {
        tidy(vec![
            bin(BinAction::Empty, !empty && idle),
            Node::Separator,
            bin(BinAction::Refresh, true),
        ])
    }
}

/// Commands in menu-id order (id = index + 1), depth first — the same walk that
/// builds the HMENU.
pub fn commands(nodes: &[Node]) -> Vec<Cmd> {
    let mut out = vec![];
    fn walk(nodes: &[Node], out: &mut Vec<Cmd>) {
        for n in nodes {
            match n {
                Node::Item { cmd, .. } => out.push(cmd.clone()),
                Node::Sub { children, .. } => walk(children, out),
                Node::Loading(_) | Node::Separator => {}
            }
        }
    }
    walk(nodes, &mut out);
    out
}

/// Native menu text: `&` escaped, the access key underlined (`打开(&O)` in Chinese,
/// `&Open` / `Format (&X)` in English) and the shortcut after a tab.
/// Allocate access keys per menu, preserving explicit keys before filling gaps.
/// The native builder also uses this for menus with dynamic/localized labels.
pub(crate) fn access_keys<'a>(
    labels: impl IntoIterator<Item = (&'a str, Option<char>)>,
) -> Vec<Option<char>> {
    let labels: Vec<_> = labels.into_iter().collect();
    let reserved: std::collections::BTreeSet<_> = labels
        .iter()
        .filter_map(|(_, key)| key.map(|c| c.to_ascii_uppercase()))
        .collect();
    let mut used = std::collections::BTreeSet::new();
    labels
        .into_iter()
        .map(|(label, preferred)| {
            if label.is_empty() {
                return None;
            }
            let key = preferred
                .map(|c| c.to_ascii_uppercase())
                .filter(|c| !used.contains(c))
                .or_else(|| {
                    label
                        .chars()
                        .filter(char::is_ascii_alphanumeric)
                        .map(|c| c.to_ascii_uppercase())
                        .chain('A'..='Z')
                        .chain('0'..='9')
                        .find(|c| !used.contains(c) && !reserved.contains(c))
                })
                .unwrap_or('A');
            used.insert(key);
            Some(key)
        })
        .collect()
}
pub(crate) fn menu_keys(nodes: &[Node]) -> Vec<Option<char>> {
    let labels: Vec<_> = nodes
        .iter()
        .map(|node| match node {
            Node::Item {
                cmd, label, key, ..
            } => (
                if matches!(cmd, Cmd::NewFile(_)) {
                    label.clone()
                } else {
                    crate::strings::EN.cmd(cmd)
                },
                *key,
            ),
            Node::Sub { kind, key, .. } => (crate::strings::EN.sub(*kind), *key),
            Node::Loading(label) => (label.clone(), None),
            Node::Separator => (String::new(), None),
        })
        .collect();
    access_keys(labels.iter().map(|(label, key)| (label.as_str(), *key)))
}

pub fn menu_text(
    label: &str,
    key: Option<char>,
    shortcut: Option<&str>,
    lang: oriel_core::language::Lang,
) -> String {
    let escaped = label.replace('&', "&&");
    let mut text = match key {
        None => escaped,
        Some(k)
            if matches!(
                lang,
                oriel_core::language::Lang::ZhHans | oriel_core::language::Lang::ZhHant
            ) =>
        {
            format!("{escaped}(&{k})")
        }
        Some(k) => match escaped
            .char_indices()
            .find(|(_, c)| c.eq_ignore_ascii_case(&k))
        {
            Some((i, _)) => format!("{}&{}", &escaped[..i], &escaped[i..]),
            None => format!("{escaped} (&{k})"),
        },
    };
    if let Some(s) = shortcut {
        text.push('\t');
        text.push_str(s);
    }
    text
}

/// Keyboard anchor (Apps key / Shift+F10): the focused item's bottom-left corner in
/// client px, from its content-space cell rect, the view body and scroll offset;
/// clamped into the body. No item → the body centre (10 §7.1).
pub fn keyboard_anchor(body: [f32; 4], scroll: [f32; 2], cell: Option<[f32; 4]>) -> [f32; 2] {
    let centre = [(body[0] + body[2]) * 0.5, (body[1] + body[3]) * 0.5];
    let Some(c) = cell else {
        return centre;
    };
    let x = body[0] + c[0] - scroll[0];
    let y = body[1] + c[3] - scroll[1];
    [
        x.clamp(body[0], body[2].max(body[0])),
        y.clamp(body[1], body[3].max(body[1])),
    ]
}

/// Right-click selection rule (Explorer): a clicked item already in the selection
/// keeps the selection; another item becomes the only selection; blank clears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightSelect {
    Keep,
    Only(u32),
    Clear,
}
pub fn right_select(
    clicked: Option<u32>,
    selected: &std::collections::BTreeSet<u32>,
) -> RightSelect {
    match clicked {
        Some(id) if selected.contains(&id) => RightSelect::Keep,
        Some(id) => RightSelect::Only(id),
        None => RightSelect::Clear,
    }
}

#[cfg(test)]
mod tests;

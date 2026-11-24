//! Toolbar and focus tree; the content slot is painted by the Details view.
//!
//! The content area hosts single, classic, and multi-pane workspaces.
//! Each pane has a bank of elements
//! (nav buttons, path / breadcrumb, content); the window selects the bank of the
//! pane it calls (`select`), so pane code keeps reading `ui.content` / `ui.path`.
use crate::{
    command::{Command, KeyChord, Keymap, Scope},
    geometry::Rect,
    input::Input,
    layout::{self, Axis, Layout, Rects, Size},
    sidebar::{DEFAULT_WIDTH, SPLITTER},
    theme,
    tree::{Element, ElementId, Kind, Tree},
    workspace::geometry::clamp_split_ratio,
    workspace::Workspace,
};
use oriel_render::{DisplayList, DrawCmd};

mod multi;
use multi::MultiHost;

pub const EDIT_FONT_DIP: f32 = 13.0;
pub(crate) const MULTI_PATH_FONT_DIP: f32 = 11.0;
/// Classic split pane header height (05 §经典分割窗格头部 / 02 §5.2).
pub const HEADER_DIP: f32 = 32.0;
/// Pane header buttons (02 §5.2: 26×26).
pub const HEADER_BUTTON_DIP: f32 = 26.0;
/// Extra hit width on each side of the 1-px classic divider.
pub const DIVIDER_GRAB_DIP: f32 = 3.0;

/// The pane's bank in the current layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Single,
    Left,
    Right,
    Multi(usize),
}

/// One pane's elements. The single bank uses the nav row; the split banks the
/// 32-DIP pane headers (which add copy path / sort ▼ / view ▼).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bank {
    pub back: ElementId,
    pub forward: ElementId,
    pub up: ElementId,
    pub refresh: ElementId,
    pub path: ElementId,
    pub content: ElementId,
    pub header: Option<HeaderIds>,
    pub multi: Option<MultiHeaderIds>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MultiHeaderIds {
    pub row: ElementId,
    pub grip: ElementId,
    pub view: ElementId,
    pub close: ElementId,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeaderIds {
    pub row: ElementId,
    pub copy: ElementId,
    pub sort: ElementId,
    pub view: ElementId,
    pub preview: ElementId,
}
impl Bank {
    pub fn contains(&self, id: ElementId) -> bool {
        [
            self.back,
            self.forward,
            self.up,
            self.refresh,
            self.path,
            self.content,
        ]
        .contains(&id)
            || self
                .header
                .is_some_and(|h| [h.row, h.copy, h.sort, h.view, h.preview].contains(&id))
            || self
                .multi
                .is_some_and(|h| [h.row, h.grip, h.view, h.close].contains(&id))
    }
    pub fn nav(&self) -> [ElementId; 4] {
        [self.back, self.forward, self.up, self.refresh]
    }
}

pub struct Demo {
    pub tree: Tree,
    pub rects: Rects,
    pub input: Input,
    pub sidebar: ElementId,
    pub splitter: ElementId,
    pub command_bar: ElementId,
    pub toolbar: ElementId,
    pub path: ElementId,
    pub back: ElementId,
    pub forward: ElementId,
    pub up: ElementId,
    pub refresh: ElementId,
    pub content: ElementId,
    /// 28-DIP status bar region below the list (02 §8.1), drawn by the window.
    pub status: ElementId,
    /// The bank the pane code currently sees (`select`).
    pub slot: Slot,
    /// Pane host (horizontal): left column, 1-px divider, right column.
    pub host: ElementId,
    pub columns: [ElementId; 2],
    pub divider: ElementId,
    single: Bank,
    classic: [Bank; 2],
    multi: MultiHost,
    /// `Some(ratio)` while the classic split is shown.
    split: Option<f64>,
    size: (i32, i32),
    keymap: Keymap,
    dpi: u32,
}
fn insert(tree: &mut Tree, parent: ElementId, kind: Kind, layout: Layout, text: &str) -> ElementId {
    let mut e = Element::new(kind);
    e.layout = layout;
    e.text = text.into();
    // Allocation exhaustion degrades to the valid root, never panics in a callback.
    tree.insert(Some(parent), e).unwrap_or(tree.root())
}
fn fixed(w: f32, h: f32) -> Layout {
    Layout {
        width: Size::Fixed(w),
        height: Size::Fixed(h),
        ..Layout::default()
    }
}
/// A 32-DIP pane header row plus a content placeholder in `column`.
fn header_bank(tree: &mut Tree, column: ElementId, content: ElementId) -> Bank {
    let row = insert(
        tree,
        column,
        Kind::Container,
        Layout {
            height: Size::Fixed(HEADER_DIP),
            axis: Axis::Horizontal,
            padding: 3.0,
            spacing: 2.0,
            ..Layout::default()
        },
        "",
    );
    if let Some(e) = tree.get_mut(row) {
        e.visible = false;
    }
    let b = HEADER_BUTTON_DIP;
    let button = |tree: &mut Tree| insert(tree, row, Kind::Button, fixed(b, b), "");
    let back = button(tree);
    let forward = button(tree);
    let up = button(tree);
    let refresh = button(tree);
    let path = insert(
        tree,
        row,
        Kind::EditHost,
        Layout {
            min_width: 40.0,
            height: Size::Fixed(b),
            ..Layout::default()
        },
        "",
    );
    let copy = button(tree);
    let sort = button(tree);
    let view = button(tree);
    let preview = button(tree);
    Bank {
        back,
        forward,
        up,
        refresh,
        path,
        content,
        header: Some(HeaderIds {
            row,
            copy,
            sort,
            view,
            preview,
        }),
        multi: None,
    }
}
impl Demo {
    pub fn new(size: (i32, i32), dpi: u32) -> Self {
        let mut shell = Element::new(Kind::Container);
        shell.layout.axis = Axis::Horizontal;
        let mut tree = Tree::new(shell);
        let root = tree.root();
        let mut column = |width| {
            insert(
                &mut tree,
                root,
                Kind::Container,
                Layout {
                    width,
                    ..Layout::default()
                },
                "",
            )
        };
        let sidebar = column(Size::Fixed(DEFAULT_WIDTH));
        let splitter = column(Size::Fixed(SPLITTER));
        let main = column(Size::Fill);
        insert(
            &mut tree,
            main,
            Kind::Container,
            Layout {
                height: Size::Fixed(40.0),
                ..Layout::default()
            },
            "",
        );
        let command_bar = insert(
            &mut tree,
            main,
            Kind::Container,
            Layout {
                height: Size::Fixed(crate::command_bar::ROW_HEIGHT),
                ..Layout::default()
            },
            "",
        );
        let toolbar = insert(
            &mut tree,
            main,
            Kind::Container,
            Layout {
                height: Size::Fixed(52.0),
                axis: Axis::Horizontal,
                padding: 8.0,
                spacing: 4.0,
                ..Layout::default()
            },
            "",
        );
        let button = |tree: &mut Tree| insert(tree, toolbar, Kind::Button, fixed(28.0, 28.0), "");
        let back = button(&mut tree);
        let forward = button(&mut tree);
        let up = button(&mut tree);
        let refresh = button(&mut tree);
        let path = insert(
            &mut tree,
            toolbar,
            Kind::EditHost,
            Layout {
                min_width: 40.0,
                height: Size::Fixed(28.0),
                ..Layout::default()
            },
            "",
        );
        let host = insert(
            &mut tree,
            main,
            Kind::Container,
            Layout {
                axis: Axis::Horizontal,
                ..Layout::default()
            },
            "",
        );
        let left = insert(&mut tree, host, Kind::Container, Layout::default(), "");
        let divider = insert(
            &mut tree,
            host,
            Kind::Container,
            Layout {
                width: Size::Fixed(1.0),
                ..Layout::default()
            },
            "",
        );
        let right = insert(&mut tree, host, Kind::Container, Layout::default(), "");
        // Headers first (top), then the content placeholders.
        let left_bank_partial = header_bank(&mut tree, left, root);
        let content = insert(&mut tree, left, Kind::Placeholder, Layout::default(), "");
        let right_bank_partial = header_bank(&mut tree, right, root);
        let right_content = insert(&mut tree, right, Kind::Placeholder, Layout::default(), "");
        for id in [divider, right] {
            if let Some(e) = tree.get_mut(id) {
                e.visible = false;
            }
        }
        let status = insert(
            &mut tree,
            main,
            Kind::Container,
            Layout {
                height: Size::Fixed(crate::details::status::HEIGHT_DIP),
                ..Layout::default()
            },
            "",
        );
        let single = Bank {
            back,
            forward,
            up,
            refresh,
            path,
            content,
            header: None,
            multi: None,
        };
        let classic = [
            Bank {
                content,
                ..left_bank_partial
            },
            Bank {
                content: right_content,
                ..right_bank_partial
            },
        ];
        let mut keymap = Keymap::default();
        for (key, command) in [
            ("Ctrl+L", Command::FocusPath),
            ("Alt+D", Command::FocusPath),
            ("F4", Command::FocusPath),
            ("Alt+Left", Command::Back),
            ("Alt+Right", Command::Forward),
            ("F5", Command::Refresh),
            ("F11", Command::ToggleFullscreen),
            ("F2", Command::Rename),
            ("Ctrl+Z", Command::Undo),
            ("Ctrl+Y", Command::Redo),
            ("Ctrl+C", Command::Copy),
            ("Ctrl+X", Command::Cut),
            ("Ctrl+V", Command::Paste),
            ("Ctrl+Shift+V", Command::PasteShortcut),
            ("Ctrl+Shift+C", Command::CopyPath),
            ("Delete", Command::Delete),
            ("Shift+Delete", Command::DeletePermanent),
            ("Ctrl+Shift+N", Command::NewFolder),
            ("Ctrl+Shift+E", Command::ToggleSplit),
            ("Ctrl+D", Command::Duplicate),
            ("Ctrl+Shift+A", Command::SelectNone),
            ("Ctrl+I", Command::InvertSelection),
            ("Alt+Enter", Command::Properties),
            ("Tab", Command::Tab(false)),
            ("Shift+Tab", Command::Tab(true)),
            ("F6", Command::CycleRegion(false)),
            ("Shift+F6", Command::CycleRegion(true)),
            ("Ctrl+H", Command::ToggleHidden),
            ("Ctrl+Shift+H", Command::ToggleExtensions),
            ("Ctrl+Shift+F", Command::ToggleFilterBar),
            ("Ctrl+1", Command::SwitchView(1)),
            ("Ctrl+2", Command::SwitchView(2)),
            ("Ctrl+3", Command::SwitchView(3)),
            ("Ctrl+4", Command::SwitchView(4)),
            ("Alt+Down", Command::ViewMenu),
            ("Alt+Shift+N", Command::NewMenu),
            ("Alt+Shift+S", Command::SortMenu),
        ] {
            if let Ok(chord) = key.parse() {
                keymap.bind(Scope::Global, chord, command);
            }
        }
        // Ctrl+` (VK_OEM_3) / Ctrl+' (VK_OEM_7): open in terminal (09 shortcut table).
        for vk in [0xC0, 0xDE] {
            keymap.bind(
                Scope::Global,
                KeyChord {
                    ctrl: true,
                    alt: false,
                    shift: false,
                    vk,
                },
                Command::OpenTerminal,
            );
        }
        for bank in [single].into_iter().chain(classic) {
            bind_bank(&mut keymap, bank);
        }
        let mut demo = Self {
            rects: Rects::default(),
            tree,
            input: Input::default(),
            sidebar,
            splitter,
            command_bar,
            toolbar,
            path,
            back,
            forward,
            up,
            refresh,
            content,
            status,
            slot: Slot::Single,
            host,
            columns: [left, right],
            divider,
            single,
            classic,
            multi: MultiHost::default(),
            split: None,
            size,
            keymap,
            dpi,
        };
        demo.relayout();
        demo.input.focus(&demo.tree, Some(content), false);
        demo
    }
    /// The elements of the pane in `slot`.
    pub fn bank(&self, slot: Slot) -> Bank {
        match slot {
            Slot::Multi(index) => self.multi.banks[index].bank,
            Slot::Single => self.single,
            Slot::Left => self.classic[0],
            Slot::Right => self.classic[1],
        }
    }
    pub(crate) fn has_bank(&self, slot: Slot) -> bool {
        match slot {
            Slot::Multi(index) => index < self.multi.count,
            _ => true,
        }
    }
    /// The bank pane code currently sees.
    pub fn current(&self) -> Bank {
        self.bank(self.slot)
    }
    /// Points `back` … `content` at the bank of `slot` (the pane being called).
    pub fn select(&mut self, slot: Slot) {
        let b = self.bank(slot);
        self.slot = slot;
        self.back = b.back;
        self.forward = b.forward;
        self.up = b.up;
        self.refresh = b.refresh;
        self.path = b.path;
        self.content = b.content;
    }
    /// The slot whose bank owns `id` (header or content of a shown pane).
    pub fn slot_of(&self, id: ElementId) -> Option<Slot> {
        if self.multi.count != 0 {
            return self.multi.banks[..self.multi.count]
                .iter()
                .position(|p| p.bank.contains(id))
                .map(Slot::Multi);
        }
        let slots: &[Slot] = if self.split.is_some() {
            &[Slot::Left, Slot::Right]
        } else {
            &[Slot::Single]
        };
        slots.iter().copied().find(|s| self.bank(*s).contains(id))
    }
    /// Whether the classic split is shown (its ratio).
    pub fn split(&self) -> Option<f64> {
        self.split
    }
    pub fn has_headers(&self) -> bool {
        self.split.is_some() || self.multi.count != 0
    }
    pub fn set_workspace(&mut self, workspace: &mut Workspace) {
        match workspace {
            Workspace::Pending(_) | Workspace::Single(_) => self.set_split(None),
            Workspace::Classic { ratio, .. } => self.set_split(Some(*ratio)),
            Workspace::Multi { panes, .. } => {
                self.split = None;
                self.set_multi_count(panes.len());
                self.set_classic_visibility();
                self.relayout();
                self.layout_multi(workspace);
            }
        }
    }
    /// Shows / hides the classic split (M5.7): the single-pane nav row is hidden
    /// while split (05 §经典分割窗格头部), both pane headers, the divider and the
    /// right column are shown. `ratio` is the tab's split ratio.
    fn set_split(&mut self, ratio: Option<f64>) {
        self.split = ratio;
        self.set_multi_count(0);
        self.set_classic_visibility();
        self.relayout();
    }
    fn set_classic_visibility(&mut self) {
        let on = self.split.is_some();
        let multi = self.multi.count != 0;
        let headers = [
            self.classic[0].header.map(|h| h.row),
            self.classic[1].header.map(|h| h.row),
        ];
        for (id, visible) in [
            (Some(self.toolbar), !on && !multi),
            (Some(self.divider), on),
            (Some(self.columns[0]), !multi),
            (Some(self.columns[1]), on),
            (headers[0], on),
            (headers[1], on),
        ] {
            if let Some(e) = id.and_then(|id| self.tree.get_mut(id)) {
                e.visible = visible;
            }
        }
        if !on {
            if let Some(e) = self.tree.get_mut(self.columns[0]) {
                e.layout.width = Size::Fill;
            }
        }
        // Focus on a now hidden element falls back to the left / single content.
        if let Some(f) = self.input.focused {
            if self.slot_of(f).is_none() {
                let content = if multi {
                    self.multi.banks[0].bank.content
                } else {
                    self.single.content
                };
                self.input.focus(&self.tree, Some(content), false);
            }
        }
    }
    pub fn set_sidebar(&mut self, width: Option<f32>) {
        if let Some(sidebar) = self.tree.get_mut(self.sidebar) {
            sidebar.visible = width.is_some();
            if let Some(width) = width {
                sidebar.layout.width = Size::Fixed(width);
            }
        }
        if let Some(splitter) = self.tree.get_mut(self.splitter) {
            splitter.visible = width.is_some();
        }
    }
    pub(crate) fn set_tool_window(&mut self) {
        self.set_sidebar(None);
        self.set_command_bar(false);
        for id in [self.toolbar, self.status] {
            if let Some(element) = self.tree.get_mut(id) {
                element.visible = false;
            }
        }
    }
    pub fn set_command_bar(&mut self, visible: bool) {
        if let Some(bar) = self.tree.get_mut(self.command_bar) {
            bar.visible = visible;
        }
    }
    pub fn resize(&mut self, size: (i32, i32), dpi: u32) {
        self.dpi = dpi;
        self.size = size;
        self.relayout();
    }
    /// Layout; with the split shown a second pass fixes the left column to
    /// `ratio × (host − 1 px)` (`ClampSplitRatio`, 05 §分割比例与尺寸计算).
    fn relayout(&mut self) {
        self.rects = layout::layout(&self.tree, self.size, self.dpi);
        let Some(ratio) = self.split else {
            return;
        };
        let Some(host) = self.rects.get(self.host) else {
            return;
        };
        let scale = self.dpi.max(96) as f64 / 96.0;
        let available = (host.right - host.left - 1).max(0) as f64;
        let ratio = clamp_split_ratio(available, ratio);
        let left = (available * ratio).round() / scale;
        if let Some(e) = self.tree.get_mut(self.columns[0]) {
            e.layout.width = Size::Fixed(left as f32);
        }
        self.rects = layout::layout(&self.tree, self.size, self.dpi);
    }
    /// Physical rect of a pane column (`Slot::Single` = the whole host).
    pub fn column_rect(&self, slot: Slot) -> Option<Rect> {
        match slot {
            Slot::Single => self.rects.get(self.host),
            Slot::Left => self.rects.get(self.columns[0]),
            Slot::Right => self.rects.get(self.columns[1]),
            Slot::Multi(index) => self
                .multi
                .banks
                .get(index)
                .and_then(|p| self.rects.get(p.column)),
        }
    }
    /// The shown pane slot under a client point (px).
    pub fn slot_at(&self, x: i32, y: i32) -> Option<Slot> {
        if self.multi.count != 0 {
            return self
                .multi
                .draw_order()
                .rev()
                .find(|slot| self.column_rect(*slot).is_some_and(|r| r.contains(x, y)));
        }
        let inside = |r: Rect| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        if self.split.is_none() {
            return self
                .column_rect(Slot::Single)
                .filter(|r| inside(*r))
                .map(|_| Slot::Single);
        }
        [Slot::Left, Slot::Right]
            .into_iter()
            .find(|s| self.column_rect(*s).is_some_and(inside))
    }
    /// Whether a client point grabs the classic divider (1 px ± `DIVIDER_GRAB_DIP`).
    pub fn divider_hit(&self, x: i32, y: i32) -> bool {
        if self.split.is_none() {
            return false;
        }
        let Some(d) = self.rects.get(self.divider) else {
            return false;
        };
        let grab = (DIVIDER_GRAB_DIP * self.dpi.max(96) as f32 / 96.0).round() as i32;
        x >= d.left - grab && x < d.right + grab && y >= d.top && y < d.bottom
    }
    pub fn dpi(&self) -> u32 {
        self.dpi
    }
    pub fn command(&self, chord: KeyChord) -> Option<Command> {
        self.keymap.dispatch(self.input.focused, chord)
    }
    pub fn button_command(&self, id: ElementId) -> Option<Command> {
        if !self
            .tree
            .get(id)
            .is_some_and(|e| e.enabled && e.kind == Kind::Button)
        {
            return None;
        }
        if id == self.back {
            Some(Command::Back)
        } else if id == self.forward {
            Some(Command::Forward)
        } else if id == self.up {
            Some(Command::Up)
        } else if id == self.refresh {
            Some(Command::Refresh)
        } else if let Some(h) = self.current().header {
            if id == h.copy {
                Some(Command::PaneCopyPath)
            } else if id == h.sort {
                Some(Command::PaneSortMenu)
            } else if id == h.view {
                Some(Command::PaneViewMenu)
            } else if id == h.preview {
                Some(Command::TogglePreview)
            } else {
                None
            }
        } else if let Some(h) = self.current().multi {
            if id == h.view {
                Some(Command::PaneViewMenu)
            } else if id == h.close {
                Some(Command::ClosePane)
            } else {
                None
            }
        } else {
            None
        }
    }
    pub(crate) fn set_preview_button(&mut self, enabled: bool) {
        if let Some(button) = self
            .current()
            .header
            .and_then(|h| self.tree.get_mut(h.preview))
        {
            button.enabled = enabled;
        }
    }
    /// Enables the current bank's header copy / sort / view buttons (split only).
    pub fn set_header(&mut self, copy: bool, sort: bool, view: bool) {
        let Some(h) = self.current().header else {
            return;
        };
        for (id, enabled) in [(h.copy, copy), (h.sort, sort), (h.view, view)] {
            if let Some(e) = self.tree.get_mut(id) {
                e.enabled = enabled;
            }
            if !enabled {
                if self.input.hovered == Some(id) {
                    self.input.hovered = None;
                }
                if self.input.pressed == Some(id) {
                    self.input.pressed = None;
                }
                if self.input.focused == Some(id) {
                    self.input.focus(&self.tree, Some(self.content), false);
                }
            }
        }
    }
    pub fn set_navigation(&mut self, back: bool, forward: bool, up: bool, refresh: bool) {
        let buttons = [
            (self.back, back),
            (self.forward, forward),
            (self.up, up),
            (self.refresh, refresh),
        ];
        let start = if self.current().multi.is_some() { 2 } else { 0 };
        for &(id, enabled) in &buttons[start..] {
            if let Some(e) = self.tree.get_mut(id) {
                e.enabled = enabled;
            }
            if !enabled {
                if self.input.hovered == Some(id) {
                    self.input.hovered = None;
                }
                if self.input.pressed == Some(id) {
                    self.input.pressed = None;
                }
                if self.input.focused == Some(id) {
                    self.input.focus(&self.tree, Some(self.content), false);
                }
            }
        }
    }
    pub fn execute_focus(&mut self, command: &Command) -> bool {
        match command {
            Command::Tab(reverse) => self.input.tab(&self.tree, *reverse),
            Command::FocusPath => self.input.focus(&self.tree, Some(self.path), true),
            Command::FocusContent => self.input.focus(&self.tree, Some(self.content), true),
            // There are two regions, so forward and reverse have the same target.
            Command::CycleRegion(_) => self.input.focus(
                &self.tree,
                Some(if self.input.focused == Some(self.path) {
                    self.content
                } else {
                    self.path
                }),
                true,
            ),
            _ => false,
        }
    }
    pub fn display_list(&self) -> DisplayList {
        let mut out = DisplayList::default();
        let scale = 96.0 / self.dpi.max(96) as f32;
        self.tree.walk_visible(|id, _| {
            if self.multi.banks.iter().any(|p| p.column == id) {
                return false;
            }
            let Some(e) = self.tree.get(id) else {
                return false;
            };
            let Some(r) = self.rects.get(id) else {
                return true;
            };
            // The first 40 DIPs belong exclusively to the frozen caption painter.
            if r.top as f32 * scale < 39.5 {
                return true;
            }
            let rect = [
                r.left as f32 * scale,
                r.top as f32 * scale,
                r.right as f32 * scale,
                r.bottom as f32 * scale,
            ];
            match e.kind {
                Kind::Container => out.0.push(DrawCmd::FillRect {
                    rect,
                    color: theme::TOOLBAR,
                }),
                Kind::Button => {
                    let color = if e.enabled && self.input.pressed == Some(id) {
                        theme::PRESSED
                    } else if e.enabled && self.input.hovered == Some(id) {
                        theme::HOVER
                    } else {
                        theme::TOOLBAR
                    };
                    out.0.push(DrawCmd::FillRoundedRect {
                        rect,
                        radius: 6.0,
                        color,
                    });
                }
                Kind::EditHost => {
                    out.0.push(DrawCmd::FillRect {
                        rect,
                        color: theme::SURFACE,
                    });
                    out.0.push(DrawCmd::StrokeRect {
                        rect,
                        color: theme::BORDER,
                    });
                }
                Kind::Placeholder => {
                    out.0.push(DrawCmd::FillRect {
                        rect,
                        color: theme::SURFACE,
                    });
                }
                Kind::Text => out.0.push(DrawCmd::Text {
                    origin: [rect[0], rect[1]],
                    text: e.text.clone(),
                    size: 13.0,
                    color: theme::TEXT,
                }),
            }
            if self.input.focused == Some(id) && self.input.active && self.input.keyboard_cues {
                let rect = if e.kind == Kind::EditHost {
                    [rect[0] - 2.0, rect[1] - 2.0, rect[2] + 2.0, rect[3] + 2.0]
                } else {
                    [rect[0] + 2.0, rect[1] + 2.0, rect[2] - 2.0, rect[3] - 2.0]
                };
                out.0.push(DrawCmd::StrokeRect {
                    rect,
                    color: theme::FOCUS,
                });
            }
            true
        });
        out
    }
}

fn bind_bank(keymap: &mut Keymap, bank: Bank) {
    let mut bind = |id, key: &str, command| {
        if let Ok(chord) = key.parse() {
            keymap.bind(Scope::Element(id), chord, command);
        }
    };
    bind(bank.path, "Esc", Command::FocusContent);
    bind(bank.path, "Enter", Command::SubmitPath);
    for id in [bank.content, bank.path].into_iter().chain(bank.nav()) {
        bind(id, "Ctrl+Shift+P", Command::TogglePreview);
    }
    let mut button = |id, command: Command| {
        bind(id, "Enter", command.clone());
        bind(id, "Space", command);
    };
    button(bank.up, Command::Up);
    button(bank.refresh, Command::Refresh);
    if let Some(h) = bank.multi {
        button(h.view, Command::PaneViewMenu);
        button(h.close, Command::ClosePane);
    } else {
        button(bank.back, Command::Back);
        button(bank.forward, Command::Forward);
    }
    if let Some(h) = bank.header {
        button(h.copy, Command::PaneCopyPath);
        button(h.sort, Command::PaneSortMenu);
        button(h.view, Command::PaneViewMenu);
    }
    if let Some(h) = bank.header {
        button(h.preview, Command::TogglePreview);
        for id in [h.copy, h.sort, h.view, h.preview] {
            bind(id, "Ctrl+Shift+P", Command::TogglePreview);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_layout_banks_and_divider_at_three_dpis() {
        for dpi in [96u32, 144, 192] {
            let s = dpi as f32 / 96.0;
            let size = ((1200.0 * s) as i32, (800.0 * s) as i32);
            let mut ui = Demo::new(size, dpi);
            // Single: one column fills the host, nav row shown, no headers.
            let host = ui.rects.get(ui.host).unwrap();
            assert_eq!(ui.column_rect(Slot::Left), Some(host));
            assert!(ui.rects.get(ui.toolbar).is_some());
            assert!(ui.rects.get(ui.columns[1]).is_none());
            assert_eq!(ui.rects.get(ui.content), Some(host));
            assert_eq!(ui.slot_at(host.left + 5, host.top + 5), Some(Slot::Single));
            ui.set_split(Some(0.5));
            assert!(ui.rects.get(ui.toolbar).is_none());
            let (l, r, d) = (
                ui.column_rect(Slot::Left).unwrap(),
                ui.column_rect(Slot::Right).unwrap(),
                ui.rects.get(ui.divider).unwrap(),
            );
            let host = ui.rects.get(ui.host).unwrap();
            assert_eq!(d.right - d.left, (1.0 * s).round() as i32);
            assert_eq!(l.left, host.left);
            assert_eq!(r.right, host.right);
            assert_eq!((l.right, d.right), (d.left, r.left));
            let avail = (host.right - host.left - 1) as f32;
            assert!(((l.right - l.left) as f32 - avail * 0.5).abs() <= 2.0);
            // Each bank: header 32 DIP on top, content below.
            for slot in [Slot::Left, Slot::Right] {
                let b = ui.bank(slot);
                let row = ui.rects.get(b.header.unwrap().row).unwrap();
                let content = ui.rects.get(b.content).unwrap();
                assert_eq!(row.bottom - row.top, (32.0 * s).round() as i32);
                assert_eq!(row.bottom, content.top);
                let back = ui.rects.get(b.back).unwrap();
                assert_eq!(back.right - back.left, (26.0 * s).round() as i32);
                assert_eq!(ui.slot_at(content.left + 3, content.top + 3), Some(slot));
                assert_eq!(ui.slot_of(b.content), Some(slot));
                assert_eq!(ui.slot_of(b.header.unwrap().sort), Some(slot));
            }
            assert!(ui.divider_hit(d.left, d.top + 10));
            assert!(ui.divider_hit(d.left - (2.0 * s) as i32, d.top + 10));
            assert!(!ui.divider_hit(d.left - (20.0 * s) as i32, d.top + 10));
            // Ratio 0.7 and the 150-px minimum.
            ui.set_split(Some(0.7));
            let (l, host) = (
                ui.column_rect(Slot::Left).unwrap(),
                ui.rects.get(ui.host).unwrap(),
            );
            let avail = (host.right - host.left - 1) as f32;
            assert!(((l.right - l.left) as f32 - avail * 0.7).abs() <= 2.0);
            ui.set_split(Some(0.999));
            let r = ui.column_rect(Slot::Right).unwrap();
            assert!(r.right - r.left >= 149, "{dpi}: {}", r.right - r.left);
            // Back to single: the left content fills the host again.
            ui.set_split(None);
            assert_eq!(
                ui.rects.get(ui.bank(Slot::Single).content),
                ui.rects.get(ui.host)
            );
            assert!(ui.rects.get(ui.toolbar).is_some());
            assert!(!ui.divider_hit(d.left, d.top + 10));
        }
    }
    #[test]
    fn select_switches_the_elements_pane_code_reads() {
        let mut ui = Demo::new((1200, 800), 96);
        ui.set_split(Some(0.5));
        let right = ui.bank(Slot::Right);
        ui.select(Slot::Right);
        assert_eq!(
            (ui.content, ui.path, ui.back),
            (right.content, right.path, right.back)
        );
        assert_eq!(
            ui.button_command(right.header.unwrap().copy),
            Some(Command::PaneCopyPath)
        );
        assert_eq!(ui.button_command(right.back), Some(Command::Back));
        // The left pane's buttons are not this pane's.
        assert_eq!(ui.button_command(ui.bank(Slot::Left).back), None);
        // Per-pane enablement (02 #9): disabling right's Back leaves left's alone.
        ui.set_navigation(false, true, true, true);
        assert!(!ui.tree.get(right.back).unwrap().enabled);
        assert!(ui.tree.get(ui.bank(Slot::Left).back).unwrap().enabled);
        ui.select(Slot::Left);
        assert_eq!(ui.content, ui.bank(Slot::Single).content);
        // Element-scoped keys exist for every bank.
        ui.input.focus(&ui.tree, Some(right.path), true);
        assert_eq!(
            ui.command("Esc".parse().unwrap()),
            Some(Command::FocusContent)
        );
        assert_eq!(
            ui.command("Ctrl+Shift+E".parse().unwrap()),
            Some(Command::ToggleSplit)
        );
        ui.input
            .focus(&ui.tree, Some(right.header.unwrap().sort), true);
        assert_eq!(
            ui.command("Enter".parse().unwrap()),
            Some(Command::PaneSortMenu)
        );
    }
}

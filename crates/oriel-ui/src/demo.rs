//! Toolbar and focus tree; the content slot is painted by the Details view.
use crate::{
    command::{Command, KeyChord, Keymap, Scope},
    input::Input,
    layout::{self, Axis, Layout, Rects, Size},
    sidebar::{DEFAULT_WIDTH, SPLITTER},
    theme,
    tree::{Element, ElementId, Kind, Tree},
};
use oriel_render::{DisplayList, DrawCmd};

pub const EDIT_FONT_DIP: f32 = 13.0;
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
    keymap: Keymap,
    dpi: u32,
}
impl Demo {
    pub fn new(size: (i32, i32), dpi: u32) -> Self {
        fn insert(
            tree: &mut Tree,
            parent: ElementId,
            kind: Kind,
            layout: Layout,
            text: &str,
        ) -> ElementId {
            let mut e = Element::new(kind);
            e.layout = layout;
            e.text = text.into();
            // Allocation exhaustion degrades to the valid root, never panics in a callback.
            tree.insert(Some(parent), e).unwrap_or(tree.root())
        }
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
        let back = insert(
            &mut tree,
            toolbar,
            Kind::Button,
            Layout {
                width: Size::Fixed(28.0),
                height: Size::Fixed(28.0),
                ..Layout::default()
            },
            "",
        );
        let mut button = || {
            insert(
                &mut tree,
                toolbar,
                Kind::Button,
                Layout {
                    width: Size::Fixed(28.0),
                    height: Size::Fixed(28.0),
                    ..Layout::default()
                },
                "",
            )
        };
        let forward = button();
        let up = button();
        let refresh = insert(
            &mut tree,
            toolbar,
            Kind::Button,
            Layout {
                width: Size::Fixed(28.0),
                height: Size::Fixed(28.0),
                ..Layout::default()
            },
            "",
        );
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
        let content = insert(&mut tree, main, Kind::Placeholder, Layout::default(), "");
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
        for (id, key, command) in [
            (path, "Esc", Command::FocusContent),
            (path, "Enter", Command::SubmitPath),
            (back, "Enter", Command::Back),
            (back, "Space", Command::Back),
            (forward, "Enter", Command::Forward),
            (forward, "Space", Command::Forward),
            (up, "Enter", Command::Up),
            (up, "Space", Command::Up),
            (refresh, "Enter", Command::Refresh),
            (refresh, "Space", Command::Refresh),
        ] {
            if let Ok(chord) = key.parse() {
                keymap.bind(Scope::Element(id), chord, command);
            }
        }
        let mut demo = Self {
            rects: layout::layout(&tree, size, dpi),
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
            keymap,
            dpi,
        };
        demo.input.focus(&demo.tree, Some(content), false);
        demo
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
        self.rects = layout::layout(&self.tree, size, dpi);
    }
    pub fn dpi(&self) -> u32 {
        self.dpi
    }
    pub fn command(&self, chord: KeyChord) -> Option<Command> {
        self.keymap.dispatch(self.input.focused, chord)
    }
    pub fn button_command(&self, id: ElementId) -> Option<Command> {
        if !self.tree.get(id).is_some_and(|e| e.enabled) {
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
        } else {
            None
        }
    }
    pub fn set_navigation(&mut self, back: bool, forward: bool, up: bool, refresh: bool) {
        for (id, enabled) in [
            (self.back, back),
            (self.forward, forward),
            (self.up, up),
            (self.refresh, refresh),
        ] {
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
        for (id, _) in self.tree.visible_order() {
            let Some(e) = self.tree.get(id) else {
                continue;
            };
            let Some(r) = self.rects.get(id) else {
                continue;
            };
            // The first 40 DIPs belong exclusively to the frozen caption painter.
            if r.top as f32 * scale < 39.5 {
                continue;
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
        }
        out
    }
}

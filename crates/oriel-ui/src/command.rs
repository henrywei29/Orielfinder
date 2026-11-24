//! Chords contain virtual keys, independent of Win32; focused scope wins.
use crate::tree::ElementId;
use std::{collections::HashMap, fmt, str::FromStr};
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    FocusPath,
    FocusContent,
    Tab(bool),
    CycleRegion(bool),
    Back,
    Forward,
    Up,
    Refresh,
    Rename,
    /// Ctrl+Z / Ctrl+Y (06 §撤销 / 重做).
    Undo,
    Redo,
    /// Edit commands (06 §键盘快捷键; M4.3).
    Copy,
    Cut,
    Paste,
    PasteShortcut,
    CopyPath,
    Delete,
    DeletePermanent,
    NewFolder,
    Duplicate,
    SelectNone,
    InvertSelection,
    Properties,
    /// View menu "Action Log" (04 §操作日志视图); no default shortcut.
    OpenActionLog,
    OpenHome,
    OpenRecycleBin,
    SubmitPath,
    NavigatePath(String),
    /// Ctrl+H / Ctrl+Shift+H (spec 03 §11.2 `span.view.toggleHidden` / `toggleExtensions`).
    ToggleHidden,
    ToggleExtensions,
    /// Ctrl+1..4 (03 §1.1 / §11.2): Miller, Details, List, last icon size.
    SwitchView(u8),
    /// Opens the command-bar view drop-down.
    ViewMenu,
    NewMenu,
    SortMenu,
    ToggleFullscreen,
    /// Ctrl+Shift+F (03 §11.2 `span.navigate.filterBar`, §3.4).
    ToggleFilterBar,
    /// Ctrl+` / Ctrl+' (09 shortcut table): terminal in the focused folder (M4.5).
    OpenTerminal,
    /// Ctrl+Shift+E / command-bar split button (05 §ToggleSplitView, M5.7).
    ToggleSplit,
    TogglePreview,
    /// Classic split pane header (05 §经典分割窗格头部): copy this pane's path,
    /// open its sort / view drop-down.
    PaneCopyPath,
    PaneSortMenu,
    PaneViewMenu,
    ClosePane,
}
impl Command {
    /// Commands an EDIT (address bar, filter, rename) handles itself when it has
    /// the focus: Ctrl+C / X / V / Z / Y, Delete, Ctrl+A-like edits.
    pub fn text_sensitive(&self) -> bool {
        matches!(
            self,
            Self::Copy
                | Self::Cut
                | Self::Paste
                | Self::PasteShortcut
                | Self::CopyPath
                | Self::Delete
                | Self::DeletePermanent
                | Self::Undo
                | Self::Redo
                | Self::SelectNone
                | Self::InvertSelection
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub vk: u16,
}
impl FromStr for KeyChord {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut chord = Self {
            ctrl: false,
            alt: false,
            shift: false,
            vk: 0,
        };
        let mut parts = s.split('+').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_some() {
                let flag = match part {
                    "Ctrl" => &mut chord.ctrl,
                    "Alt" => &mut chord.alt,
                    "Shift" => &mut chord.shift,
                    _ => return Err(format!("Invalid modifier: {part}")),
                };
                if *flag {
                    return Err(format!("Duplicate modifier: {part}"));
                }
                *flag = true;
            } else {
                chord.vk = match part {
                    "Backspace" => 8,
                    "Tab" => 9,
                    "Enter" => 13,
                    "Esc" => 27,
                    "Space" => 32,
                    "Delete" => 46,
                    "Left" => 37,
                    "Up" => 38,
                    "Right" => 39,
                    "Down" => 40,
                    p if p.len() == 1
                        && p.as_bytes()
                            .first()
                            .is_some_and(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) =>
                    {
                        u16::from(p.as_bytes().first().copied().unwrap_or(0))
                    }
                    p if p.starts_with('F') => p
                        .get(1..)
                        .and_then(|v| v.parse::<u16>().ok())
                        .filter(|v| (1..=24).contains(v))
                        .map(|v| 111 + v)
                        .ok_or_else(|| format!("Invalid key: {p}"))?,
                    _ => return Err(format!("Invalid key: {part}")),
                };
            }
        }
        if chord.vk == 0 {
            return Err("Missing key".into());
        }
        Ok(chord)
    }
}
impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
        ] {
            if on {
                f.write_str(name)?;
            }
        }
        match self.vk {
            8 => f.write_str("Backspace"),
            9 => f.write_str("Tab"),
            13 => f.write_str("Enter"),
            27 => f.write_str("Esc"),
            32 => f.write_str("Space"),
            46 => f.write_str("Delete"),
            37 => f.write_str("Left"),
            38 => f.write_str("Up"),
            39 => f.write_str("Right"),
            40 => f.write_str("Down"),
            112..=135 => write!(f, "F{}", self.vk - 111),
            48..=57 | 65..=90 => {
                write!(f, "{}", char::from_u32(u32::from(self.vk)).unwrap_or('?'))
            }
            _ => write!(f, "VK{}", self.vk),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    Global,
    Element(ElementId),
}
#[derive(Default)]
pub struct Keymap(HashMap<(Scope, KeyChord), Command>);
impl Keymap {
    pub fn bind(&mut self, scope: Scope, chord: KeyChord, command: Command) {
        self.0.insert((scope, chord), command);
    }
    pub fn dispatch(&self, focused: Option<ElementId>, chord: KeyChord) -> Option<Command> {
        focused
            .and_then(|id| self.0.get(&(Scope::Element(id), chord)))
            .or_else(|| self.0.get(&(Scope::Global, chord)))
            .cloned()
    }
}

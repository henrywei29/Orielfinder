//! Chords contain virtual keys, independent of Win32; focused scope wins.
use crate::tree::ElementId;
use std::collections::HashMap;

mod bindings;
mod chord;
pub mod palette;
mod recorder;
mod registry;
#[cfg(test)]
mod tests;

pub use bindings::{protected_in_edit, Bindings, ShortcutIndex};
pub use chord::KeyChord;
pub use palette::{
    build_catalog, filter_catalog, is_chosung_query, score_text, to_chosung, to_chosung_string,
    ItemKind, OpenTab, PaletteContext, PaletteItem, ScoredItem,
};
pub use recorder::{check_conflict, BindingEditor, Conflict, RecordOutcome, Recorder};
pub use registry::{entry, Category, CommandEntry, PALETTE_DEFAULT_KEY, REGISTRY};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingAction {
    Toggle(&'static str, bool),
    Density(&'static str),
    Language(&'static str),
    Theme(&'static str),
    IconPack(&'static str),
}

impl SettingAction {
    pub fn apply(self, settings: &mut oriel_core::settings::Settings) -> Option<bool> {
        match self {
            Self::Toggle(key, default) => {
                let value = !settings.bool_value(key).unwrap_or(default);
                settings.set_bool(key, value);
                Some(value)
            }
            Self::Density(value) => {
                settings.set_string(oriel_core::view_mode::KEY_DENSITY, value);
                None
            }
            Self::Theme(value) => {
                settings.set_string("Theme", value);
                None
            }
            Self::IconPack(value) => {
                settings.set_string("IconPack", value);
                None
            }
            Self::Language(value) => {
                settings.set_string("Language", value);
                None
            }
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShelfAction {
    Add,
    Toggle,
    MoveHere,
    CopyHere,
    Clear,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Shelf(ShelfAction),
    FocusPath,
    FocusSearch,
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
    CompressToZip,
    ExtractHere,
    ExtractToFolder,
    Delete,
    DeletePermanent,
    NewFolder,
    Duplicate,
    SelectNone,
    InvertSelection,
    Properties,
    /// View menu "Action Log" (04 §操作日志视图); no default shortcut.
    OpenActionLog,
    DownloadLink,
    OpenSettings(Option<crate::controls::Page>),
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
    ToggleSidebar,
    /// Classic split pane header (05 §经典分割窗格头部): copy this pane's path,
    /// open its sort / view drop-down.
    PaneCopyPath,
    PaneSortMenu,
    PaneViewMenu,
    ClosePane,
    SelectAll,
    EqualizeColumns,
    AutoFitColumns,
    NewTab,
    CloseTab,
    CycleTab(bool),
    OpenSelectedTabs,
    NewWindow,
    SaveWorkspace,
    OpenWorkspace,
    ToggleHelp,
    ToggleCommandPalette,
    QuickLook,
    Setting(SettingAction),
    Unavailable,
    NoAction,
}
impl Command {
    /// Commands an EDIT (address bar, filter, rename) handles itself when it has
    /// the focus: Ctrl+C / X / V / Z / Y, Delete, Ctrl+A-like edits.
    pub fn text_sensitive(&self) -> bool {
        matches!(
            self,
            Self::ToggleSidebar
                | Self::Copy
                | Self::Cut
                | Self::Paste
                | Self::PasteShortcut
                | Self::CompressToZip
                | Self::ExtractHere
                | Self::ExtractToFolder
                | Self::CopyPath
                | Self::Delete
                | Self::DeletePermanent
                | Self::Undo
                | Self::Redo
                | Self::Rename
                | Self::Duplicate
                | Self::NewFolder
                | Self::SelectAll
                | Self::OpenSelectedTabs
                | Self::SelectNone
                | Self::InvertSelection
        )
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

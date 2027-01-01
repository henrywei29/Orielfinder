use super::{Command, SettingAction};
use crate::strings::Strings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Navigation,
    Edit,
    Selection,
    View,
    Tab,
    Window,
    Help,
    QuickLook,
    Workspace,
    Shelf,
    CommandPalette,
    Settings,
    Sidebar,
    Theme,
    Density,
    Language,
    IconPack,
    SettingsSection,
}

#[derive(Debug)]
pub struct CommandEntry {
    pub id: &'static str,
    pub category: Category,
    pub display_name_key: &'static str,
    pub default_keys: &'static [&'static str],
    pub remappable: bool,
    pub settings_visible: bool,
    pub command: Command,
}

impl CommandEntry {
    pub fn display_name(&self, strings: &Strings) -> &'static str {
        strings
            .shortcut_name(self.display_name_key)
            .unwrap_or_else(|| self.id.rsplit('.').next().unwrap_or(self.id))
    }
}

pub const PALETTE_DEFAULT_KEY: &str = "Ctrl+K";

macro_rules! entry {
    ($id:literal, $category:ident, $command:expr, $keys:expr) => {
        CommandEntry {
            id: $id,
            category: Category::$category,
            display_name_key: $id,
            default_keys: $keys,
            remappable: !matches!(&$command, Command::ToggleFullscreen),
            settings_visible: !matches!(
                Category::$category,
                Category::CommandPalette
                    | Category::Settings
                    | Category::Sidebar
                    | Category::Theme
                    | Category::Density
                    | Category::Language
                    | Category::IconPack
                    | Category::SettingsSection
            ),
            command: $command,
        }
    };
}

/// Declaration order breaks ties between commands that claim the same chord.
pub static REGISTRY: &[CommandEntry] = &[
    entry!(
        "span.navigate.back",
        Navigation,
        Command::Back,
        &["Alt+Left"]
    ),
    entry!(
        "span.navigate.forward",
        Navigation,
        Command::Forward,
        &["Alt+Right"]
    ),
    entry!("span.navigate.up", Navigation, Command::Up, &["Alt+Up"]),
    entry!(
        "span.navigate.addressBar",
        Navigation,
        Command::FocusPath,
        &["Ctrl+L", "Alt+D", "F4"]
    ),
    entry!(
        "span.navigate.search",
        Navigation,
        Command::FocusSearch,
        &["Ctrl+F", "F3"]
    ),
    entry!(
        "span.navigate.filterBar",
        Navigation,
        Command::ToggleFilterBar,
        &["Ctrl+Shift+F"]
    ),
    entry!("span.edit.copy", Edit, Command::Copy, &["Ctrl+C"]),
    entry!(
        "span.edit.copyAsPath",
        Edit,
        Command::CopyPath,
        &["Ctrl+Shift+C"]
    ),
    entry!("span.edit.cut", Edit, Command::Cut, &["Ctrl+X"]),
    entry!("span.edit.paste", Edit, Command::Paste, &["Ctrl+V"]),
    entry!(
        "span.edit.pasteAsShortcut",
        Edit,
        Command::PasteShortcut,
        &["Ctrl+Shift+V"]
    ),
    entry!("span.edit.delete", Edit, Command::Delete, &["Delete"]),
    entry!(
        "span.edit.permanentDelete",
        Edit,
        Command::DeletePermanent,
        &["Shift+Delete"]
    ),
    entry!("span.edit.rename", Edit, Command::Rename, &["F2"]),
    entry!("span.edit.compressToZip", Edit, Command::CompressToZip, &[]),
    entry!("span.edit.extractHere", Edit, Command::ExtractHere, &[]),
    entry!(
        "span.edit.extractToFolder",
        Edit,
        Command::ExtractToFolder,
        &[]
    ),
    entry!("span.edit.duplicate", Edit, Command::Duplicate, &["Ctrl+D"]),
    entry!(
        "span.edit.newFolder",
        Edit,
        Command::NewFolder,
        &["Ctrl+Shift+N"]
    ),
    entry!("span.edit.undo", Edit, Command::Undo, &["Ctrl+Z"]),
    entry!("span.edit.redo", Edit, Command::Redo, &["Ctrl+Y"]),
    entry!(
        "span.selection.selectAll",
        Selection,
        Command::SelectAll,
        &["Ctrl+A"]
    ),
    entry!(
        "span.selection.selectNone",
        Selection,
        Command::SelectNone,
        &["Ctrl+Shift+A"]
    ),
    entry!(
        "span.selection.invert",
        Selection,
        Command::InvertSelection,
        &["Ctrl+I"]
    ),
    entry!(
        "span.view.miller",
        View,
        Command::SwitchView(1),
        &["Ctrl+1"]
    ),
    entry!(
        "span.view.details",
        View,
        Command::SwitchView(2),
        &["Ctrl+2"]
    ),
    entry!("span.view.list", View, Command::SwitchView(3), &["Ctrl+3"]),
    entry!("span.view.icon", View, Command::SwitchView(4), &["Ctrl+4"]),
    entry!(
        "span.view.splitView",
        View,
        Command::ToggleSplit,
        &["Ctrl+Shift+E"]
    ),
    entry!("span.view.sidebar", View, Command::ToggleSidebar, &[]),
    entry!(
        "span.view.preview",
        View,
        Command::TogglePreview,
        &["Ctrl+Shift+P"]
    ),
    entry!(
        "span.view.equalizeColumns",
        View,
        Command::EqualizeColumns,
        &["Ctrl+Shift+="]
    ),
    entry!(
        "span.view.autoFitColumns",
        View,
        Command::AutoFitColumns,
        &["Ctrl+Shift+-"]
    ),
    entry!("span.view.refresh", View, Command::Refresh, &["F5"]),
    entry!(
        "span.view.toggleHidden",
        View,
        Command::ToggleHidden,
        &["Ctrl+H"]
    ),
    entry!(
        "span.view.toggleExtensions",
        View,
        Command::ToggleExtensions,
        &["Ctrl+Shift+H"]
    ),
    entry!(
        "span.view.fullscreen",
        View,
        Command::ToggleFullscreen,
        &["F11"]
    ),
    entry!("span.tab.new", Tab, Command::NewTab, &["Ctrl+T"]),
    entry!("span.tab.close", Tab, Command::CloseTab, &["Ctrl+W"]),
    entry!(
        "span.tab.next",
        Tab,
        Command::CycleTab(false),
        &["Ctrl+Tab"]
    ),
    entry!(
        "span.tab.prev",
        Tab,
        Command::CycleTab(true),
        &["Ctrl+Shift+Tab"]
    ),
    entry!(
        "span.tab.openSelectedInNew",
        Tab,
        Command::OpenSelectedTabs,
        &["Ctrl+Enter"]
    ),
    entry!(
        "span.view.switchPane",
        View,
        Command::CycleRegion(false),
        &["F6"]
    ),
    entry!("span.window.new", Window, Command::NewWindow, &["Ctrl+N"]),
    entry!(
        "span.window.terminal",
        Window,
        Command::OpenTerminal,
        &["Ctrl+`", "Ctrl+'"]
    ),
    entry!(
        "span.window.downloadLink",
        Window,
        Command::DownloadLink,
        &[]
    ),
    entry!(
        "span.window.settings",
        Window,
        Command::OpenSettings(None),
        &["Ctrl+,"]
    ),
    entry!(
        "span.window.properties",
        Window,
        Command::Properties,
        &["Alt+Enter"]
    ),
    entry!(
        "span.window.help",
        Window,
        Command::ToggleHelp,
        &["Shift+/"]
    ),
    entry!("span.help.open", Help, Command::ToggleHelp, &["F1"]),
    entry!(
        "span.quickLook.toggle",
        QuickLook,
        Command::QuickLook,
        &["Space"]
    ),
    entry!(
        "span.workspace.save",
        Workspace,
        Command::SaveWorkspace,
        &["Ctrl+Shift+S"]
    ),
    entry!(
        "span.workspace.open",
        Workspace,
        Command::OpenWorkspace,
        &["Ctrl+Shift+W"]
    ),
    entry!(
        "span.shelf.add",
        Shelf,
        Command::Shelf(super::ShelfAction::Add),
        &["Ctrl+Shift+B"]
    ),
    entry!(
        "span.shelf.toggle",
        Shelf,
        Command::Shelf(super::ShelfAction::Toggle),
        &["Ctrl+B"]
    ),
    entry!(
        "span.shelf.moveHere",
        Shelf,
        Command::Shelf(super::ShelfAction::MoveHere),
        &[]
    ),
    entry!(
        "span.shelf.copyHere",
        Shelf,
        Command::Shelf(super::ShelfAction::CopyHere),
        &[]
    ),
    entry!(
        "span.shelf.clear",
        Shelf,
        Command::Shelf(super::ShelfAction::Clear),
        &[]
    ),
    entry!(
        "span.commandPalette.open",
        CommandPalette,
        Command::ToggleCommandPalette,
        &[PALETTE_DEFAULT_KEY]
    ),
    entry!("span.view.menu", View, Command::ViewMenu, &["Alt+Down"]),
    entry!(
        "span.view.sortMenu",
        View,
        Command::SortMenu,
        &["Alt+Shift+S"]
    ),
    entry!(
        "span.edit.newMenu",
        Edit,
        Command::NewMenu,
        &["Alt+Shift+N"]
    ),
    entry!(
        "span.view.switchPaneReverse",
        View,
        Command::CycleRegion(true),
        &["Shift+F6"]
    ),
    entry!(
        "span.settings.toggle.hidden",
        Settings,
        Command::Setting(SettingAction::Toggle("showHiddenFiles", false)),
        &[]
    ),
    entry!(
        "span.settings.toggle.extensions",
        Settings,
        Command::Setting(SettingAction::Toggle("showFileExtensions", true)),
        &[]
    ),
    entry!(
        "span.settings.toggle.checkboxes",
        Settings,
        Command::Setting(SettingAction::Toggle("ShowCheckboxes", false)),
        &[]
    ),
    entry!(
        "span.settings.toggle.thumbnails",
        Settings,
        Command::Setting(SettingAction::Toggle("showThumbnails", true)),
        &[]
    ),
    entry!(
        "span.settings.toggle.quickLook",
        Settings,
        Command::Setting(SettingAction::Toggle("EnableQuickLook", true)),
        &[]
    ),
    entry!(
        "span.settings.toggle.confirmDelete",
        Settings,
        Command::Setting(SettingAction::Toggle("ConfirmDelete", true)),
        &[]
    ),
    entry!(
        "span.settings.toggle.previewFolderInfo",
        Settings,
        Command::Setting(SettingAction::Toggle("PreviewShowFolderInfo", false)),
        &[]
    ),
    entry!(
        "span.settings.toggle.defaultPreview",
        Settings,
        Command::Setting(SettingAction::Toggle("DefaultPreviewEnabled", true)),
        &[]
    ),
    entry!(
        "span.settings.toggle.favoritesTree",
        Settings,
        Command::Setting(SettingAction::Toggle("ShowFavoritesTree", false)),
        &[]
    ),
    entry!(
        "span.settings.toggle.shelf",
        Settings,
        Command::Setting(SettingAction::Toggle(
            oriel_core::settings::KEY_SHELF_ENABLED,
            true
        )),
        &[]
    ),
    entry!(
        "span.settings.toggle.shelfSave",
        Settings,
        Command::Setting(SettingAction::Toggle(
            oriel_core::settings::KEY_SHELF_SAVE_ENABLED,
            true
        )),
        &[]
    ),
    entry!(
        "span.settings.toggle.contextMenu",
        Settings,
        Command::Setting(SettingAction::Toggle("ShowContextMenu", true)),
        &[]
    ),
    entry!(
        "span.settings.toggle.tray",
        Settings,
        Command::Setting(SettingAction::Toggle(
            "MinimizeToTray",
            oriel_core::identity::CURRENT.closes_to_tray
        )),
        &[]
    ),
    entry!(
        "span.settings.toggle.windowPosition",
        Settings,
        Command::Setting(SettingAction::Toggle("RememberWindowPosition", true)),
        &[]
    ),
    entry!(
        "span.settings.toggle.git",
        Settings,
        Command::Setting(SettingAction::Toggle("ShowGitIntegration", true)),
        &[]
    ),
    entry!(
        "span.settings.toggle.hexPreview",
        Settings,
        Command::Setting(SettingAction::Toggle("ShowHexPreview", false)),
        &[]
    ),
    entry!(
        "span.settings.toggle.fileHash",
        Settings,
        Command::Setting(SettingAction::Toggle("ShowFileHash", false)),
        &[]
    ),
    entry!(
        "span.settings.toggle.shellExt",
        Settings,
        Command::NoAction,
        &[]
    ),
    entry!(
        "span.settings.toggle.shellExtras",
        Settings,
        Command::NoAction,
        &[]
    ),
    entry!(
        "span.settings.toggle.copilot",
        Settings,
        Command::Setting(SettingAction::Toggle("ShowCopilotMenu", false)),
        &[]
    ),
    entry!(
        "span.settings.sidebar.home",
        Sidebar,
        Command::Setting(SettingAction::Toggle("SidebarShowHome", true)),
        &[]
    ),
    entry!(
        "span.settings.sidebar.favorites",
        Sidebar,
        Command::Setting(SettingAction::Toggle("SidebarShowFavorites", true)),
        &[]
    ),
    entry!(
        "span.settings.sidebar.drives",
        Sidebar,
        Command::Setting(SettingAction::Toggle("SidebarShowLocalDrives", true)),
        &[]
    ),
    entry!(
        "span.settings.sidebar.cloud",
        Sidebar,
        Command::Setting(SettingAction::Toggle("SidebarShowCloud", true)),
        &[]
    ),
    entry!(
        "span.settings.sidebar.network",
        Sidebar,
        Command::Setting(SettingAction::Toggle("SidebarShowNetwork", true)),
        &[]
    ),
    entry!(
        "span.settings.sidebar.recycleBin",
        Sidebar,
        Command::Setting(SettingAction::Toggle("SidebarShowRecycleBin", true)),
        &[]
    ),
    entry!(
        "span.settings.theme.system",
        Theme,
        Command::Setting(SettingAction::Theme("system")),
        &[]
    ),
    entry!(
        "span.settings.theme.light",
        Theme,
        Command::Setting(SettingAction::Theme("light")),
        &[]
    ),
    entry!(
        "span.settings.theme.dark",
        Theme,
        Command::Setting(SettingAction::Theme("dark")),
        &[]
    ),
    entry!(
        "span.settings.density.compact",
        Density,
        Command::Setting(SettingAction::Density("compact")),
        &[]
    ),
    entry!(
        "span.settings.density.comfortable",
        Density,
        Command::Setting(SettingAction::Density("comfortable")),
        &[]
    ),
    entry!(
        "span.settings.density.spacious",
        Density,
        Command::Setting(SettingAction::Density("spacious")),
        &[]
    ),
    entry!(
        "span.settings.language.system",
        Language,
        Command::Setting(SettingAction::Language("system")),
        &[]
    ),
    entry!(
        "span.settings.language.en",
        Language,
        Command::Setting(SettingAction::Language("en")),
        &[]
    ),
    entry!(
        "span.settings.language.ko",
        Language,
        Command::Setting(SettingAction::Language("ko")),
        &[]
    ),
    entry!(
        "span.settings.language.ja",
        Language,
        Command::Setting(SettingAction::Language("ja")),
        &[]
    ),
    entry!(
        "span.settings.language.zh-Hans",
        Language,
        Command::Setting(SettingAction::Language("zh-Hans")),
        &[]
    ),
    entry!(
        "span.settings.language.zh-Hant",
        Language,
        Command::Setting(SettingAction::Language("zh-Hant")),
        &[]
    ),
    entry!(
        "span.settings.language.de",
        Language,
        Command::Setting(SettingAction::Language("de")),
        &[]
    ),
    entry!(
        "span.settings.language.es",
        Language,
        Command::Setting(SettingAction::Language("es")),
        &[]
    ),
    entry!(
        "span.settings.language.fr",
        Language,
        Command::Setting(SettingAction::Language("fr")),
        &[]
    ),
    entry!(
        "span.settings.language.pt-BR",
        Language,
        Command::Setting(SettingAction::Language("pt-BR")),
        &[]
    ),
    entry!(
        "span.settings.iconPack.system",
        IconPack,
        Command::Setting(SettingAction::IconPack("system")),
        &[]
    ),
    entry!(
        "span.settings.iconPack.remix",
        IconPack,
        Command::Setting(SettingAction::IconPack("remix")),
        &[]
    ),
    entry!(
        "span.settings.language.pl",
        Language,
        Command::Setting(SettingAction::Language("pl")),
        &[]
    ),
    entry!(
        "span.settings.iconPack.phosphor",
        IconPack,
        Command::Setting(SettingAction::IconPack("phosphor")),
        &[]
    ),
    entry!(
        "span.settings.iconPack.tabler",
        IconPack,
        Command::Setting(SettingAction::IconPack("tabler")),
        &[]
    ),
    entry!(
        "span.settings.open.general",
        SettingsSection,
        Command::OpenSettings(Some(crate::controls::Page::General)),
        &[]
    ),
    entry!(
        "span.settings.open.recommended",
        SettingsSection,
        Command::OpenSettings(Some(crate::controls::Page::Recommended)),
        &[]
    ),
    entry!(
        "span.settings.open.appearance",
        SettingsSection,
        Command::OpenSettings(Some(crate::controls::Page::Appearance)),
        &[]
    ),
    entry!(
        "span.settings.open.browsing",
        SettingsSection,
        Command::OpenSettings(Some(crate::controls::Page::Browsing)),
        &[]
    ),
    entry!(
        "span.settings.open.sidebar",
        SettingsSection,
        Command::OpenSettings(Some(crate::controls::Page::Sidebar)),
        &[]
    ),
    entry!(
        "span.settings.open.search",
        SettingsSection,
        Command::OpenSettings(Some(crate::controls::Page::Search)),
        &[]
    ),
    entry!(
        "span.settings.open.downloads",
        SettingsSection,
        Command::OpenSettings(Some(crate::controls::Page::Downloads)),
        &[]
    ),
    entry!(
        "span.settings.open.tools",
        SettingsSection,
        Command::OpenSettings(Some(crate::controls::Page::Tools)),
        &[]
    ),
    entry!(
        "span.settings.open.shortcuts",
        SettingsSection,
        Command::OpenSettings(Some(crate::controls::Page::Shortcuts)),
        &[]
    ),
    entry!(
        "span.settings.open.advanced",
        SettingsSection,
        Command::OpenSettings(Some(crate::controls::Page::Advanced)),
        &[]
    ),
];

pub fn entry(id: &str) -> Option<&'static CommandEntry> {
    REGISTRY.iter().find(|entry| entry.id == id)
}

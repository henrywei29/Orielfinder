//! Context-menu texts (M4.5, 10 §8): item labels, submenus, Shell-menu / terminal
//! messages. Access keys are added by `context_menu::menu_text`.
use super::{Key, Strings};
use crate::pane::{
    context_menu::{Cmd, Labels, SubKind},
    group::GroupBy,
};
use oriel_fs::{SortColumn, SortDirection};

impl Labels for Strings {
    fn cmd(&self, cmd: &Cmd) -> String {
        let text = match cmd {
            Cmd::ColorTag(c) => return crate::window::tags::display_name(self, *c),
            Cmd::ChangeIcon => self.t(Key::Icon_Change),
            Cmd::Favorite(true) => self.t(Key::DragAddToFavorites),
            Cmd::RemoveRecent => self.t(Key::Home_RemoveRecent),
            Cmd::ClearRecent => self.t(Key::Home_ClearRecent),
            Cmd::Favorite(false) => self.t(Key::Ui_menu_cmd_1),
            Cmd::OpenContainingFolder => return self.open_containing_folder().into(),
            Cmd::OpenInNewTab => self.t(Key::Ui_menu_cmd_2),
            Cmd::DiskUsage => self.t(Key::Disk_Title),
            Cmd::Open => self.t(Key::Open),
            Cmd::OpenWith => self.t(Key::Ui_menu_cmd_3),
            Cmd::Copilot => self.t(Key::Settings_AskCopilot),
            Cmd::RunAsAdmin => self.t(Key::RunAsAdmin),
            Cmd::Cut => self.t(Key::Cut),
            Cmd::Copy => self.t(Key::Copy),
            Cmd::Paste => self.t(Key::Paste),
            Cmd::Delete => self.t(Key::Delete),
            Cmd::Rename => self.t(Key::Rename),
            Cmd::CopyPath => self.t(Key::CopyPath),
            Cmd::CopyAddress => self.t(Key::SearchWindow_CopyAddress),
            Cmd::CopyCommandLine => self.t(Key::SearchWindow_CopyCommandLine),
            Cmd::OpenInExplorer => self.t(Key::Ui_menu_cmd_4),
            Cmd::Properties => self.t(Key::Properties),
            Cmd::ShellMenu => self.t(Key::Ui_menu_cmd_5),
            Cmd::OpenTerminal => self.t(Key::Ui_menu_cmd_6),
            Cmd::CompressToZip => self.t(Key::CompressToZip),
            Cmd::ExtractHere => self.t(Key::ExtractHere),
            Cmd::ExtractToFolder => self.t(Key::Ui_menu_cmd_7),
            Cmd::NewFolder => self.t(Key::NewFolder),
            Cmd::NewFile(_) => self.t(Key::New),
            Cmd::View(mode) => self.view_name(*mode),
            Cmd::Arrange(arrangement) => self.pane_arrangement(*arrangement),
            Cmd::DownloadHistory => self.t(Key::Downloads_History),
            Cmd::OpenActionLog => self.log_title(),
            Cmd::Sort(column) => match column {
                SortColumn::Name => self.t(Key::Name),
                SortColumn::Modified => self.t(Key::DateModified),
                SortColumn::Size => self.t(Key::Size),
                SortColumn::Type => self.t(Key::Type),
                SortColumn::Git => "Git",
            },
            Cmd::Direction(SortDirection::Ascending) => self.t(Key::Ui_menu_cmd_8),
            Cmd::Direction(SortDirection::Descending) => self.t(Key::Ui_menu_cmd_9),
            Cmd::Group(group) => {
                let i = GroupBy::ALL.iter().position(|g| g == group).unwrap_or(0);
                self.group_by()[i]
            }
            Cmd::SelectAll => self.t(Key::SelectAll),
            Cmd::SelectNone => self.t(Key::Ui_menu_cmd_10),
            Cmd::InvertSelection => self.t(Key::InvertSelection),
            Cmd::Refresh => self.t(Key::Refresh),
            Cmd::Undo => self.t(Key::Ui_menu_cmd_11),
            // The user has given it a name.
            Cmd::CustomAction(_) => "",
            Cmd::Capacity => "",
            Cmd::Eject => self.t(Key::Eject),
            Cmd::Disconnect => self.t(Key::DisconnectDrive),
            Cmd::ConnectServer => self.t(Key::Ui_menu_cmd_12),
            Cmd::BrowseNetwork => self.t(Key::Ui_menu_cmd_13),
            Cmd::EditConnection => self.t(Key::Ui_menu_cmd_14),
            Cmd::RemoveConnection => self.t(Key::Ui_menu_cmd_15),
            Cmd::Format => self.t(Key::Ui_menu_cmd_16),
            Cmd::DiskCleanup => self.t(Key::DiskCleanup),
            Cmd::Bin(action) => self.bin_menu()[action.index()],
            Cmd::MoveHome(_) => self.t(Key::Sidebar_MoveHome),
            Cmd::RestoreSidebarOrder => self.t(Key::Settings_SidebarRestore),
        };
        text.to_string()
    }
    fn sub(&self, kind: SubKind) -> String {
        match kind {
            SubKind::New => self.t(Key::New),
            SubKind::View => self.t(Key::View),
            SubKind::Sort => self.t(Key::Ui_menu_sub_1),
            SubKind::Group => self.t(Key::GroupBy),
            SubKind::ColorTag => self.t(Key::Ui_menu_sub_2),
            SubKind::Select => self.t(Key::Select),
        }
        .to_string()
    }
    fn loading(&self) -> String {
        self.loading.to_string()
    }
}

impl Strings {
    pub fn tag_name(&self, c: oriel_core::tags::FolderTagColor) -> &'static str {
        use oriel_core::tags::FolderTagColor::*;
        match c {
            None => self.t(Key::None),
            Red => self.t(Key::Tag_Red),
            Orange => self.t(Key::Tag_Orange),
            Yellow => self.t(Key::Tag_Yellow),
            Green => self.t(Key::Tag_Green),
            Blue => self.t(Key::Tag_Blue),
            Purple => self.t(Key::Tag_Purple),
            Gray => self.t(Key::Tag_Gray),
        }
    }
    pub fn color_labels(&self) -> &'static str {
        self.t(Key::Ui_menu_color_labels_1)
    }
    pub fn path_not_found_short(&self) -> &'static str {
        self.t(Key::Op_PathNotFoundShort)
    }

    /// Windows is still building the menu; it appears by itself.
    pub fn shell_menu_loading(&self) -> &'static str {
        self.t(Key::Ui_menu_shell_menu_loading_1)
    }
    /// Earlier menus still occupy every Shell thread; this one will not appear.
    pub fn shell_menu_busy(&self) -> &'static str {
        self.t(Key::Ui_menu_shell_menu_busy_1)
    }
    pub fn shell_menu_failed(&self) -> &'static str {
        self.t(Key::Ui_menu_shell_menu_failed_1)
    }
    /// A Shell action failed (open with, run as administrator, Explorer, drive verbs).
    pub fn shell_action_failed(&self, detail: &str) -> String {
        self.fmt(Key::Ui_menu_shell_action_failed_1, &[&(detail)])
    }
    /// The terminal could not start (legacy was silent, 10 §12.1).
    pub fn terminal_failed(&self, program: &str) -> String {
        self.fmt(Key::Ui_menu_terminal_failed_1, &[&(program)])
    }
    /// ShellNew's `.txt` fallback entry.
    pub fn text_document(&self) -> &'static str {
        self.t(Key::NewTextDocument)
    }
    pub fn plain_path_copied(&self) -> &'static str {
        self.t(Key::Ui_menu_plain_path_copied_1)
    }
}

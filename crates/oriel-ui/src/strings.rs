//! Immutable UI strings from the shared compiled catalogue.
use oriel_core::{
    catalogue::{self, Key},
    language::Lang,
};
mod icons;
mod ink;
mod menu;
mod ocr;
mod office;
mod ops;
mod palette;
mod preview;
mod search;
pub(crate) mod shelf;
mod shortcuts;
mod workspaces;
pub use ops::{file_size, speed, OpKind};
pub(crate) use workspaces::WorkspaceNotice;
pub struct Strings {
    /// CloudStatus_Online / new always-available state / CloudStatus_Local.
    cloud_status: [&'static str; 3],
    /// Details column headers, indexed by `views::details::columns::Column`.
    pub headers: [&'static str; 8],
    pub folder: &'static str,
    pub file: &'static str,
    pub loading: &'static str,
    pub empty: &'static str,
    pub filter_empty: &'static str,
    pub view_details: &'static str,
    pub navigation: [&'static str; 4],
    pub retry: &'static str,
    lang: Lang,
    pseudo: bool,
}
// Share the field/key mapping between const normal views and lazy Dev pseudo
// views; only the latter may call the runtime catalogue lookup.
macro_rules! string_view {
    ($lang:expr, $pseudo:expr, $lookup:path) => {{
        let lang = $lang;
        let pseudo = $pseudo;
        Strings {
            lang,
            pseudo,
            cloud_status: [
                $lookup(lang, Key::CloudStatus_Online, pseudo),
                $lookup(lang, Key::Text_AlwaysAvailableOnThisDevice, pseudo),
                $lookup(lang, Key::CloudStatus_Local, pseudo),
            ],
            retry: $lookup(lang, Key::Retry, pseudo),
            headers: [
                $lookup(lang, Key::Name, pseudo),
                $lookup(lang, Key::DateModified, pseudo),
                $lookup(lang, Key::Type, pseudo),
                $lookup(lang, Key::Size, pseudo),
                $lookup(lang, Key::Text_Location, pseudo),
                $lookup(lang, Key::ColumnCloudStatus, pseudo),
                $lookup(lang, Key::Text_Tags, pseudo),
                $lookup(lang, Key::Preview_Git, pseudo),
            ],
            folder: $lookup(lang, Key::Text_FileFolder, pseudo),
            file: $lookup(lang, Key::FileType_File, pseudo),
            loading: $lookup(lang, Key::Text_Loading, pseudo),
            empty: $lookup(lang, Key::Text_ThisFolderIsEmpty, pseudo),
            filter_empty: $lookup(lang, Key::Text_NoItemsMatchTheFilter, pseudo),
            view_details: $lookup(lang, Key::Details, pseudo),
            navigation: [
                $lookup(lang, Key::Text_BackAltLeftArrow, pseudo),
                $lookup(lang, Key::Text_ForwardAltRightArrow, pseudo),
                $lookup(lang, Key::Text_UpAltUpArrow, pseudo),
                $lookup(lang, Key::Text_RefreshF, pseudo),
            ],
        }
    }};
}
const fn normal_lookup(lang: Lang, key: Key, _pseudo: bool) -> &'static str {
    catalogue::t(lang, key)
}
impl Strings {
    const fn new(lang: Lang) -> Self {
        string_view!(lang, false, normal_lookup)
    }
    pub const fn lang(&self) -> Lang {
        self.lang
    }
    pub(crate) fn t(&self, key: Key) -> &'static str {
        catalogue::lookup(self.lang, key, self.pseudo)
    }
    pub(crate) fn fmt(&self, key: Key, values: &[&dyn std::fmt::Display]) -> String {
        catalogue::format_pattern(self.t(key), values)
    }
    fn count(
        &self,
        one: Key,
        few: Key,
        other: Key,
        n: u64,
        value: &dyn std::fmt::Display,
    ) -> String {
        // CLDR integer cardinals. Polish "many" uses the existing plural pattern.
        let key = if n == 1 {
            one
        } else if self.lang == Lang::Pl && matches!(n % 10, 2..=4) && !matches!(n % 100, 12..=14) {
            few
        } else {
            other
        };
        self.fmt(key, &[value])
    }
}
pub const EN: Strings = Strings::new(Lang::En);
pub const ZH: Strings = Strings::new(Lang::ZhHans);
pub const KO: Strings = Strings::new(Lang::Ko);
const fn tables() -> [Strings; 10] {
    [
        Strings::new(Lang::En),
        Strings::new(Lang::Ko),
        Strings::new(Lang::Ja),
        Strings::new(Lang::ZhHans),
        Strings::new(Lang::ZhHant),
        Strings::new(Lang::De),
        Strings::new(Lang::Es),
        Strings::new(Lang::Fr),
        Strings::new(Lang::PtBr),
        Strings::new(Lang::Pl),
    ]
}
static STRINGS: [Strings; 10] = tables();
#[cfg(not(feature = "release"))]
static PSEUDO: [std::sync::OnceLock<Strings>; 10] = [const { std::sync::OnceLock::new() }; 10];
pub fn for_language(lang: Lang) -> &'static Strings {
    &STRINGS[lang.index()]
}
pub(crate) fn for_language_preview(lang: Lang, pseudo: bool) -> &'static Strings {
    #[cfg(not(feature = "release"))]
    if pseudo {
        return PSEUDO[lang.index()].get_or_init(|| string_view!(lang, true, catalogue::lookup));
    }
    #[cfg(feature = "release")]
    let _ = pseudo;
    for_language(lang)
}

impl Strings {
    pub(crate) fn pdf_loading(&self) -> &'static str {
        self.t(Key::Ui_strings_pdf_loading_1)
    }

    pub(crate) fn pdf_drawing(&self, page: usize) -> String {
        self.fmt(Key::Ui_strings_pdf_drawing_1, &[&(page)])
    }

    pub(crate) fn pdf_reloading(&self) -> &'static str {
        self.t(Key::Ui_strings_pdf_reloading_1)
    }

    pub(crate) fn pdf_too_large(&self) -> &'static str {
        self.t(Key::Ui_strings_pdf_too_large_1)
    }

    pub(crate) fn pdf_corrupt(&self) -> &'static str {
        self.t(Key::Ui_strings_pdf_corrupt_1)
    }

    pub(crate) fn pdf_unavailable(&self) -> &'static str {
        self.t(Key::Ui_strings_pdf_unavailable_1)
    }

    pub(crate) fn pdf_pages(&self) -> &'static str {
        self.t(Key::Ui_strings_pdf_pages_1)
    }

    pub(crate) fn quick_look_title_with_name(&self, name: &str) -> String {
        self.fmt(Key::Ui_strings_quick_look_title_with_name_1, &[&(name)])
    }

    pub(crate) fn quick_look_csv_footer(
        &self,
        footer: oriel_preview::csv::Footer,
        truncated: bool,
    ) -> String {
        let count = footer.total;
        let shown = footer.displayed;
        match (footer.has_more, truncated) {
            (true, _) => self.fmt(
                Key::Ui_strings_quick_look_csv_footer_1,
                &[&(count), &(shown)],
            ),
            (false, true) => self.fmt(
                Key::Ui_strings_quick_look_csv_footer_2,
                &[&(count), &(self.preview_truncated())],
            ),
            (false, false) => self.fmt(Key::Ui_strings_quick_look_csv_footer_3, &[&(count)]),
        }
    }

    pub(crate) fn quick_look_more_items(&self, count: usize) -> String {
        self.fmt(Key::Ui_strings_quick_look_more_items_1, &[&(count)])
    }

    pub(crate) fn tray_menu(&self) -> [&'static str; 2] {
        {
            [
                self.t(Key::Ui_strings_tray_menu_1),
                self.t(Key::Ui_strings_tray_menu_2),
            ]
        }
    }
    pub(crate) fn recent_folders_category(&self) -> &'static str {
        self.t(Key::Ui_strings_recent_folders_category_1)
    }
    pub(crate) fn jump_list_new_window(&self) -> &'static str {
        self.t(Key::Shortcut_NewWindow)
    }

    pub(crate) fn pane_arrangement(&self, value: crate::workspace::Arrangement) -> &'static str {
        use crate::workspace::Arrangement::*;
        match value {
            Horizontal => self.t(Key::Ui_strings_pane_arrangement_1),
            Vertical => self.t(Key::Ui_strings_pane_arrangement_2),
            Grid => self.t(Key::Ui_strings_pane_arrangement_3),
        }
    }

    pub(crate) fn add_pane(&self) -> &'static str {
        self.t(Key::Workspace_AddPane)
    }

    pub(crate) fn arrangement_tooltip(&self) -> &'static str {
        self.t(Key::Ui_strings_arrangement_tooltip_1)
    }

    pub(crate) fn pane_grip(&self) -> &'static str {
        self.t(Key::Ui_strings_pane_grip_1)
    }

    pub(crate) fn pane_view(&self) -> &'static str {
        self.t(Key::Ui_strings_pane_view_1)
    }

    pub(crate) fn pane_icon(&self) -> &'static str {
        self.t(Key::Settings_ViewIcon)
    }

    pub(crate) fn close_pane(&self) -> &'static str {
        self.t(Key::Ui_strings_close_pane_1)
    }

    pub(crate) fn pane_path_error(&self, path: &str) -> String {
        self.fmt(Key::Ui_strings_pane_path_error_1, &[&(path)])
    }
}

impl Strings {
    pub(crate) fn cloud_status(&self, state: oriel_fs::cloud::CloudState) -> &'static str {
        use oriel_fs::cloud::CloudState::*;
        self.cloud_status[match state {
            CloudOnly => 0,
            AlwaysAvailable => 1,
            Synced => 2,
        }]
    }
    pub fn sidebar_local_disks(&self) -> &'static str {
        self.t(Key::Ui_strings_sidebar_local_disks_1)
    }
    pub fn sidebar_workspaces(&self) -> &'static str {
        self.t(Key::Workspace_PaletteTitle)
    }
    pub fn move_to_recycle_bin(&self) -> &'static str {
        self.t(Key::Ui_strings_move_to_recycle_bin_1)
    }
    pub fn new_tab(&self) -> &'static str {
        self.t(Key::Ui_strings_new_tab_1)
    }
    pub fn tab_menu(&self) -> [&'static str; 6] {
        {
            [
                self.t(Key::Ui_strings_tab_menu_1),
                self.t(Key::Ui_strings_tab_menu_2),
                self.t(Key::Ui_strings_tab_menu_3),
                self.t(Key::Ui_strings_tab_menu_4),
                self.t(Key::Ui_strings_tab_menu_5),
                self.workspace_save_item(),
            ]
        }
    }
    pub(crate) fn favorite_name<'a>(
        &self,
        kind: Option<oriel_shell::quick_access::KnownFolder>,
        fallback: &'a str,
    ) -> &'a str {
        use oriel_shell::quick_access::KnownFolder::*;
        match kind {
            Some(Desktop) => self.t(Key::KnownFolder_Desktop),
            Some(Downloads) => self.t(Key::KnownFolder_Downloads),
            Some(Documents) => self.t(Key::KnownFolder_Documents),
            Some(Pictures) => self.t(Key::KnownFolder_Pictures),
            Some(Music) => self.t(Key::KnownFolder_Music),
            Some(Videos) => self.t(Key::KnownFolder_Videos),
            None => fallback,
        }
    }
    pub fn home_sections(&self) -> [&'static str; 5] {
        {
            [
                self.t(Key::DevicesAndDrives),
                self.t(Key::CloudStorage),
                self.t(Key::NetworkLocations),
                self.t(Key::Ui_strings_home_sections_1),
                self.t(Key::Home_Recent),
            ]
        }
    }
    pub fn drive_kind(&self, kind: oriel_shell::home::DriveKind) -> &'static str {
        use oriel_shell::home::DriveKind::*;
        match kind {
            Fixed | Other => self.t(Key::Drive_LocalDisk),
            Removable => self.t(Key::Ui_strings_drive_kind_1),
            CdRom => self.t(Key::Ui_strings_drive_kind_2),
            Network => self.t(Key::Drive_Network),
        }
    }
    pub fn home_size(&self, free: &str, total: &str) -> String {
        self.fmt(Key::Ui_strings_home_size_1, &[&(free), &(total)])
    }
    pub fn rename_description(&self, old: &str, new: &str) -> String {
        self.fmt(Key::Op_Rename, &[&(old), &(new)])
    }
    pub fn rename_error(&self, error: &oriel_ops::rename::RenameError, name: &str) -> String {
        use oriel_ops::{name::NameError, rename::RenameError::*};
        match error {
            Invalid(NameError::Empty | NameError::Dots) => {
                self.t(Key::Ui_strings_rename_error_1).into()
            }
            Invalid(NameError::IllegalChar(_)) => self.t(Key::Ui_strings_rename_error_2).into(),
            Invalid(NameError::Reserved) => self.fmt(Key::Ui_strings_rename_error_3, &[&(name)]),
            Invalid(NameError::TrailingDot) => self.t(Key::Ui_strings_rename_error_4).into(),
            Invalid(NameError::TooLong) | PathTooLong => {
                self.t(Key::Ui_strings_rename_error_5).into()
            }
            NameTaken | UndoNameTaken => self.fmt(Key::Ui_strings_rename_error_6, &[&(name)]),
            AccessDenied => self.t(Key::Ui_strings_rename_error_7).into(),
            InUse(_) => self.t(Key::Ui_strings_rename_error_8).into(),
            SourceMissing | UndoItemMissing => self.t(Key::Ui_strings_rename_error_9).into(),
            RollbackFailed { temporary_path, .. } => self.fmt(
                Key::Ui_strings_rename_error_10,
                &[&(temporary_path.display())],
            ),
            _ => self.fmt(
                Key::Ui_strings_rename_error_11,
                &[&(error.code().unwrap_or(1))],
            ),
        }
    }
    pub fn write_refusal(&self, reason: oriel_fs::route::WriteRefusal) -> &'static str {
        use oriel_fs::route::WriteRefusal::*;
        match reason {
            ArchiveReadOnly => self.t(Key::Toast_ArchiveReadOnly),
            RootReadOnly => self.t(Key::Toast_NetworkRootReadOnly),
            Unsupported => self.t(Key::Ui_strings_write_refusal_1),
        }
    }
    pub fn archive_staging(&self) -> &'static str {
        self.t(Key::Ui_strings_archive_staging_1)
    }
    pub fn archive_entry_error(&self, e: oriel_fs::archive::staging::Error) -> &'static str {
        use oriel_fs::archive::staging::Error::*;
        match e {
            ArchiveCorrupt => self.preview_archive_error(),
            ArchiveEncrypted | WrongPassword => self.preview_archive_encrypted(),
            Folder(kind) => self.folder_error(kind),
            NotFound => self.t(Key::Ui_strings_archive_entry_error_1),
            _ => self.preview_archive_io_error(),
        }
    }
    pub fn archive_properties(
        &self,
        p: &oriel_fs::archive::staging::EntryProperties,
    ) -> (String, String) {
        let [title, name, size, compressed, modified, path] = {
            [
                self.t(Key::Ui_strings_archive_properties_1),
                self.t(Key::Name),
                self.t(Key::Ui_strings_archive_properties_2),
                self.t(Key::Ui_strings_archive_properties_3),
                self.t(Key::Ui_strings_archive_properties_4),
                self.t(Key::Ui_strings_archive_properties_5),
            ]
        };
        let mut lines = vec![format!("{name}: {}", p.name), format!("{size}: {}", p.size)];
        // Some formats do not record these per entry.
        lines.extend(p.compressed.map(|n| format!("{compressed}: {n}")));
        lines.push(format!(
            "{modified}: {}",
            crate::window::preview::date(p.modified)
        ));
        lines.extend(p.crc.map(|crc| format!("CRC32: {crc:08X}")));
        lines.push(format!("{path}: {}", p.display_path));
        (title.into(), lines.join("\n"))
    }
    pub fn network_path(&self, path: &std::path::Path) -> String {
        let label = crate::pane::navigation::path_label(path);
        self.fmt(Key::Error_NetworkPath, &[&label])
    }
    pub fn folder_error(&self, kind: oriel_fs::ErrorKind) -> &'static str {
        use oriel_fs::ErrorKind::*;
        match kind {
            ConnectionNotFound => self.t(Key::Ui_strings_folder_error_1),
            RemoteNotBuiltYet => self.t(Key::Ui_strings_folder_error_2),
            RemoteAuthentication => self.t(Key::Ui_strings_folder_error_3),
            RemoteKeyNotFound => self.t(Key::Ui_strings_folder_error_4),
            RemoteKeyPassphrase => self.t(Key::Ui_strings_folder_error_5),
            RemoteKeyUnsupported => self.t(Key::Ui_strings_folder_error_6),
            RemoteKeyInvalid => self.t(Key::Ui_strings_folder_error_7),
            RemoteKeyAuthentication => self.t(Key::Ui_strings_folder_error_8),
            RemoteCannotConnect => self.t(Key::Ui_strings_folder_error_9),
            RemoteTimeout => self.t(Key::Ui_strings_folder_error_10),
            RemoteTls => self.t(Key::Ui_strings_folder_error_11),
            RemoteFingerprintChanged => self.t(Key::Ui_strings_folder_error_12),
            RemoteFailed => self.t(Key::Ui_strings_folder_error_13),
            ArchiveCorrupt => self.t(Key::Ui_strings_folder_error_14),
            ArchiveEncrypted => self.t(Key::Ui_strings_folder_error_15),
            ArchiveTooLarge => self.t(Key::Ui_strings_folder_error_16),
            ArchiveLocked => self.t(Key::Ui_strings_folder_error_17),
            ArchiveMissingVolume => self.t(Key::Op_ArchiveMissingVolume),
            ArchiveUnsupported => self.t(Key::Op_ArchiveUnsupported),
            ArchiveDiskFull => self.t(Key::Op_ArchiveDiskFull),
            ProviderUnavailable => self.t(Key::Ui_strings_folder_error_18),
            AccessDenied => self.t(Key::Ui_strings_folder_error_19),
            PathTooLong => self.t(Key::Ui_strings_folder_error_20),
            FolderNotFound => self.t(Key::Ui_strings_folder_error_21),
            NetworkPathNotFound => self.t(Key::Ui_strings_folder_error_22),
            NetworkDisconnected => self.t(Key::Ui_strings_folder_error_23),
            ServerNoAnswer => self.t(Key::Ui_strings_folder_error_24),
            LoadFailed => self.t(Key::Ui_strings_folder_error_25),
        }
    }
    pub fn file_type(&self, extension: &[u16], folder: bool) -> String {
        if folder {
            return self.folder.into();
        }
        if extension.is_empty() {
            return self.file.into();
        }
        format!(
            "{} {}",
            String::from_utf16_lossy(extension).to_uppercase(),
            self.file
        )
    }
    /// `count` is already grouped with the locale separator.
    pub fn items(&self, count: u64, grouped: &str) -> String {
        self.count(
            Key::Text_Item,
            Key::FolderItemCount_Few,
            Key::FolderItemCount,
            count,
            &grouped,
        )
    }
    pub fn selected(&self, grouped: &str, size: Option<&str>) -> String {
        let head = self.fmt(Key::Ui_strings_selected_1, &[&(grouped)]);
        match size {
            Some(size) => format!("{head} ({size})"),
            None => head,
        }
    }
    pub fn disk(&self, free: &str, total: &str) -> String {
        self.fmt(Key::Ui_strings_disk_1, &[&(free), &(total)])
    }
    pub fn open_failed(&self, name: &str, error: &str) -> String {
        self.fmt(Key::Ui_strings_open_failed_1, &[&(name), &(error)])
    }
    /// View display names (03 §1.1); ActionLog / RecycleBin return the enum name.
    pub fn view_name(&self, mode: oriel_core::view_mode::ViewMode) -> &'static str {
        use oriel_core::view_mode::ViewMode::*;
        match mode {
            MillerColumns => self.t(Key::Ui_strings_view_name_1),
            Details => self.t(Key::Details),
            IconSmall => self.t(Key::SmallIcons),
            IconMedium => self.t(Key::Ui_strings_view_name_2),
            IconLarge => self.t(Key::LargeIcons),
            IconExtraLarge => self.t(Key::ExtraLargeIcons),
            Home => self.t(Key::Home),
            Settings => self.t(Key::Help_Settings),
            List => self.t(Key::ViewMode_List),
            ActionLog => self.t(Key::Tooltip_Log),
            RecycleBin => self.t(Key::Settings_RecycleBin),
        }
    }
    /// Placeholder text for views that arrive in later M3 steps.
    pub fn view_coming(&self, mode: oriel_core::view_mode::ViewMode) -> String {
        self.fmt(Key::Ui_strings_view_coming_1, &[&(self.view_name(mode))])
    }
    /// View menu labels: (density title, compact, comfortable, spacious, text size, smaller, larger).
    pub fn menu(&self) -> [&'static str; 7] {
        {
            [
                self.t(Key::Ui_strings_menu_1),
                self.t(Key::Ui_strings_menu_2),
                self.t(Key::Ui_strings_menu_3),
                self.t(Key::Ui_strings_menu_4),
                self.t(Key::Ui_strings_menu_5),
                self.t(Key::Ui_strings_menu_6),
                self.t(Key::Ui_strings_menu_7),
            ]
        }
    }
    /// Group labels (03 §8): 7 date buckets, 7 size buckets, Folder, Unknown.
    pub fn groups(&self) -> [&'static str; 16] {
        {
            [
                self.t(Key::Group_Today),
                self.t(Key::Group_Yesterday),
                self.t(Key::Group_ThisWeek),
                self.t(Key::Group_LastWeek),
                self.t(Key::Group_ThisMonth),
                self.t(Key::Group_LastMonth),
                self.t(Key::Group_Older),
                self.t(Key::Group_Folders),
                self.t(Key::Group_Empty),
                self.t(Key::Group_Tiny),
                self.t(Key::Group_Small),
                self.t(Key::Group_Medium),
                self.t(Key::Group_Large),
                self.t(Key::Group_Huge),
                self.t(Key::FileType_Folder),
                self.t(Key::Group_Unknown),
            ]
        }
    }
    /// Group-by menu rows: None, Name, Type, Date modified, Size.
    pub fn group_by(&self) -> [&'static str; 5] {
        {
            [
                self.t(Key::None),
                self.t(Key::Name),
                self.t(Key::Type),
                self.t(Key::DateModified),
                self.t(Key::Size),
            ]
        }
    }
    /// Ctrl+Shift+F in Miller (03 §3.4 / 90: not available there).
    pub fn filter_unavailable(&self) -> &'static str {
        self.t(Key::Ui_strings_filter_unavailable_1)
    }
    /// Details header menu group titles: (show columns, group by).
    pub fn header_menu(&self) -> [&'static str; 2] {
        {
            [self.t(Key::ShowColumns), self.t(Key::GroupBy)]
        }
    }
    /// Action Log page (04 §操作日志视图): title, Clear, empty state, read failure.
    pub fn log_title(&self) -> &'static str {
        self.t(Key::Tooltip_Log)
    }
    pub fn log_clear(&self) -> &'static str {
        self.t(Key::Log_Clear)
    }
    pub fn log_empty(&self) -> &'static str {
        self.t(Key::Log_Empty)
    }
    pub fn log_failed(&self) -> &'static str {
        self.t(Key::Ui_strings_log_failed_1)
    }
    /// Filter list labels: All, Copy, Move, Delete, Rename, Errors.
    pub fn log_filters(&self) -> [&'static str; 6] {
        {
            [
                self.t(Key::FilterAll),
                self.t(Key::Copy),
                self.t(Key::Move),
                self.t(Key::Delete),
                self.t(Key::Rename),
                self.t(Key::FilterError),
            ]
        }
    }
    pub fn log_yesterday(&self, time: &str) -> String {
        self.fmt(Key::Log_Yesterday, &[&(time)])
    }
    pub fn log_more(&self, count: usize) -> String {
        self.fmt(Key::LogMore, &[&(count)])
    }
    pub fn view_button(&self) -> &'static str {
        self.t(Key::Ui_strings_view_button_1)
    }
    pub fn folder_failed(&self, path: &str, error: &str) -> String {
        self.fmt(Key::Ui_strings_folder_failed_1, &[&(path), &(error)])
    }
}

/// Recycle Bin view (04 § 回收站视图, M3.7).
impl Strings {
    /// Column headers: icon (empty), Name, Original location, Date deleted, Size, Type.
    pub fn bin_headers(&self) -> [&'static str; 6] {
        {
            [
                "",
                self.t(Key::Name),
                self.t(Key::Ui_strings_bin_headers_2),
                self.t(Key::Ui_strings_bin_headers_3),
                self.t(Key::Size),
                self.t(Key::Type),
            ]
        }
    }
    pub fn bin_empty(&self) -> &'static str {
        self.t(Key::RecycleBin_EmptyState)
    }
    pub fn bin_no_match(&self) -> &'static str {
        self.t(Key::Ui_strings_bin_no_match_1)
    }
    pub fn bin_failed(&self) -> &'static str {
        self.t(Key::Ui_strings_bin_failed_1)
    }
    /// Context menu: Restore, Delete permanently, Open original location,
    /// Properties, Empty Recycle Bin, Refresh.
    pub fn bin_menu(&self) -> [&'static str; 6] {
        {
            [
                self.t(Key::Settings_DefaultFMExportRestore),
                self.t(Key::Ui_strings_bin_menu_1),
                self.t(Key::Ui_strings_bin_menu_2),
                self.t(Key::Properties),
                self.t(Key::RecycleBin_Empty),
                self.t(Key::Refresh),
            ]
        }
    }
    /// Status count segment; `visible` / `total` grouped, `size` = visible items' size.
    pub fn bin_items(
        &self,
        count: u64,
        visible: &str,
        total: Option<&str>,
        size: Option<&str>,
    ) -> String {
        let head = match total {
            Some(total) => self.fmt(Key::Ui_strings_bin_items_1, &[&(visible), &(total)]),
            None => self.items(count, visible),
        };
        // Same "(size)" style as the selection segment.
        match size {
            Some(size) => format!("{head} ({size})"),
            None => head,
        }
    }
    /// Names of failed items: at most three, then "…".
    fn bin_names(&self, names: &[String]) -> String {
        let shown: Vec<&str> = names.iter().take(3).map(String::as_str).collect();
        let mut text = shown.join(self.t(Key::Ui_strings_bin_names_1));
        if names.len() > 3 {
            text.push('…');
        }
        text
    }
    pub fn bin_restored(&self, ok: usize, failed: &[String]) -> String {
        let mut text = self.count(
            Key::Text_ItemRestored,
            Key::Text_ItemsRestored_Few,
            Key::Text_ItemsRestored,
            ok as u64,
            &ok,
        );
        if !failed.is_empty() {
            let names = self.bin_names(failed);
            text = self.fmt(
                Key::Ui_strings_bin_restored_1,
                &[&(text), &(failed.len()), &(names)],
            );
        }
        text
    }
    pub fn bin_deleted(&self, ok: usize, failed: &[String]) -> String {
        let mut text = self.count(
            Key::Text_ItemPermanentlyDeleted,
            Key::Text_ItemsPermanentlyDeleted_Few,
            Key::Text_ItemsPermanentlyDeleted,
            ok as u64,
            &ok,
        );
        if !failed.is_empty() {
            let names = self.bin_names(failed);
            text = self.fmt(
                Key::Ui_strings_bin_deleted_1,
                &[&(text), &(failed.len()), &(names)],
            );
        }
        text
    }
    pub fn bin_emptying(&self) -> &'static str {
        self.t(Key::RecycleBin_Emptying)
    }
    pub fn bin_emptied(&self, error: Option<i32>) -> String {
        match error {
            None => self.t(Key::RecycleBin_Emptied).into(),
            Some(code) => self.fmt(
                Key::Ui_strings_bin_emptied_1,
                &[&(format_args!("{:08X}", code as u32))],
            ),
        }
    }
    pub fn bin_location_missing(&self, folder: &str) -> String {
        self.fmt(Key::Ui_strings_bin_location_missing_1, &[&(folder)])
    }
    pub fn bin_properties_failed(&self) -> &'static str {
        self.t(Key::Ui_strings_bin_properties_failed_1)
    }
    pub fn bin_unavailable(&self) -> &'static str {
        self.t(Key::Ui_strings_bin_unavailable_1)
    }
    /// Permanent-delete confirmation: (title, instruction, content, primary button, cancel).
    pub fn bin_delete_dialog(&self, names: &[&str]) -> [String; 5] {
        let (instruction, content) = match names {
            [one] => (
                self.t(Key::Ui_strings_bin_delete_dialog_1).to_string(),
                self.fmt(Key::Ui_strings_bin_delete_dialog_2, &[&(one)]),
            ),
            many => (
                self.fmt(Key::Ui_strings_bin_delete_dialog_3, &[&(many.len())]),
                self.t(Key::Ui_strings_bin_delete_dialog_4).to_string(),
            ),
        };
        let menu = self.bin_menu();
        [
            menu[1].into(),
            instruction,
            content,
            self.t(Key::Delete).into(),
            self.t(Key::Cancel).into(),
        ]
    }
    pub fn bin_empty_dialog(&self) -> [String; 5] {
        let menu = self.bin_menu();
        {
            [
                menu[4].into(),
                self.t(Key::Ui_strings_bin_empty_dialog_1).into(),
                self.t(Key::Ui_strings_bin_empty_dialog_2).into(),
                self.t(Key::RecycleBin_Empty).into(),
                self.t(Key::Cancel).into(),
            ]
        }
    }
}

#[test]
fn unc_display_in_network_errors_keeps_the_full_folder_path() {
    use std::path::Path;

    for (path, expected) in [
        (r"\\192.0.2.1\x\", r"\\192.0.2.1\x"),
        (r"\\server\share", r"\\server\share"),
        (r"\\server\share\目录\", r"\\server\share\目录"),
        (r"\\?\UNC\server\share\", r"\\?\UNC\server\share"),
        (r"C:\", r"C:\"),
        (r"\\?\C:\", r"\\?\C:\"),
    ] {
        assert_eq!(
            ZH.network_path(Path::new(path)),
            ZH.fmt(Key::Error_NetworkPath, &[&expected])
        );
    }
}

#[test]
fn s2_polish_count_forms() {
    let pl = Strings::new(Lang::Pl);
    for n in [
        0, 1, 2, 3, 4, 5, 11, 12, 13, 14, 21, 22, 24, 25, 102, 112, 114,
    ] {
        let word = match n {
            1 => "element",
            2..=4 | 22 | 24 | 102 => "elementy",
            _ => "elementów",
        };
        assert_eq!(pl.items(n, &n.to_string()), format!("{n} {word}"));
        assert!(pl.bin_restored(n as usize, &[]).ends_with(word));
        assert!(pl.bin_deleted(n as usize, &[]).ends_with(word));
    }
    assert_eq!(pl.workspace_tab_count(3), "3 karty");
    assert_eq!(pl.workspace_tab_count(13), "13 kart");
    assert_eq!(pl.items(1002, "1 002"), "1 002 elementy");
    assert_eq!(EN.items(2, "2"), "2 items");
}

#[test]
fn missing_volume_uses_the_same_message_for_folders_and_entries() {
    use oriel_fs::{archive::staging::Error, ErrorKind::ArchiveMissingVolume};
    for strings in [ZH, EN] {
        let expected = strings.t(Key::Op_ArchiveMissingVolume);
        assert_eq!(strings.folder_error(ArchiveMissingVolume), expected);
        assert_eq!(
            strings.archive_entry_error(Error::Folder(ArchiveMissingVolume)),
            expected
        );
    }
}

//! One UI string table (English + Simplified Chinese); callers choose the user UI
//! language once at window creation. Full localization is M9.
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
    zh: bool,
}
pub const EN: Strings = Strings {
    cloud_status: [
        "Online only",
        "Always available on this device",
        "Available locally",
    ],
    retry: "Retry",
    headers: [
        "Name",
        "Date modified",
        "Type",
        "Size",
        "Location",
        "Status",
        "Tags",
        "Git",
    ],
    folder: "File folder",
    file: "File",
    loading: "Loading…",
    empty: "This folder is empty",
    filter_empty: "No items match the filter",
    view_details: "Details",
    navigation: [
        "Back (Alt+Left Arrow)",
        "Forward (Alt+Right Arrow)",
        "Up (Alt+Up Arrow)",
        "Refresh (F5)",
    ],
    zh: false,
};

impl Strings {
    pub(crate) fn pdf_loading(&self) -> &'static str {
        if self.zh {
            "正在读取文档…"
        } else {
            "Reading document…"
        }
    }

    pub(crate) fn pdf_drawing(&self, page: usize) -> String {
        if self.zh {
            format!("正在绘制第 {page} 页")
        } else {
            format!("Rendering page {page}")
        }
    }

    pub(crate) fn pdf_reloading(&self) -> &'static str {
        if self.zh {
            "重新加载…"
        } else {
            "Reloading…"
        }
    }

    pub(crate) fn pdf_too_large(&self) -> &'static str {
        if self.zh {
            "文档超过 100 MB 预览大小限制。"
        } else {
            "This document exceeds the 100 MB preview limit."
        }
    }

    pub(crate) fn pdf_corrupt(&self) -> &'static str {
        if self.zh {
            "无法显示此 PDF，文件可能受密码保护或已损坏。"
        } else {
            "This PDF could not be displayed. It may be password protected or corrupt."
        }
    }

    pub(crate) fn pdf_unavailable(&self) -> &'static str {
        if self.zh {
            "PDF 预览组件不可用。"
        } else {
            "The PDF preview component is unavailable."
        }
    }

    pub(crate) fn pdf_pages(&self) -> &'static str {
        if self.zh {
            "页面"
        } else {
            "Pages"
        }
    }

    pub(crate) fn quick_look_title_with_name(&self, name: &str) -> String {
        if self.zh() {
            format!("快速查看 — {name}")
        } else {
            format!("Quick Look — {name}")
        }
    }

    pub(crate) fn quick_look_csv_footer(
        &self,
        footer: oriel_preview::csv::Footer,
        truncated: bool,
    ) -> String {
        let count = footer.total;
        let shown = footer.displayed;
        match (self.zh(), footer.has_more, truncated) {
            (true, true, _) => format!("… {count}+ 行（仅显示前 {shown} 行）"),
            (false, true, _) => format!("… {count}+ rows (showing first {shown})"),
            (true, false, true) => format!("{count}+ 行 · {}", self.preview_truncated()),
            (false, false, true) => format!("{count}+ rows · {}", self.preview_truncated()),
            (true, false, false) => format!("{count} 行"),
            (false, false, false) => format!("{count} rows"),
        }
    }

    pub(crate) fn quick_look_more_items(&self, count: usize) -> String {
        if self.zh() {
            format!("… 还有 {count} 项")
        } else {
            format!("… {count} more items")
        }
    }

    pub(crate) fn tray_menu(&self) -> [&'static str; 2] {
        if self.zh() {
            ["显示(&S)", "退出(&X)"]
        } else {
            ["&Show", "E&xit"]
        }
    }
    pub(crate) fn recent_folders_category(&self) -> &'static str {
        if self.zh() {
            "最近的文件夹"
        } else {
            "Recent folders"
        }
    }
    pub(crate) fn jump_list_new_window(&self) -> &'static str {
        if self.zh() {
            "新窗口"
        } else {
            "New window"
        }
    }

    pub(crate) fn pane_arrangement(&self, value: crate::workspace::Arrangement) -> &'static str {
        use crate::workspace::Arrangement::*;
        match (self.zh(), value) {
            (true, Horizontal) => "水平",
            (true, Vertical) => "垂直",
            (true, Grid) => "网格",
            (false, Horizontal) => "Horizontal",
            (false, Vertical) => "Vertical",
            (false, Grid) => "Grid",
        }
    }

    pub(crate) fn add_pane(&self) -> &'static str {
        if self.zh() {
            "添加窗格"
        } else {
            "Add pane"
        }
    }

    pub(crate) fn arrangement_tooltip(&self) -> &'static str {
        if self.zh() {
            "窗格排列"
        } else {
            "Arrange panes"
        }
    }

    pub(crate) fn pane_grip(&self) -> &'static str {
        if self.zh() {
            "移动窗格"
        } else {
            "Move pane"
        }
    }

    pub(crate) fn pane_view(&self) -> &'static str {
        if self.zh() {
            "窗格视图"
        } else {
            "Pane view"
        }
    }

    pub(crate) fn pane_icon(&self) -> &'static str {
        if self.zh() {
            "图标"
        } else {
            "Icon"
        }
    }

    pub(crate) fn close_pane(&self) -> &'static str {
        if self.zh() {
            "关闭窗格"
        } else {
            "Close pane"
        }
    }

    pub(crate) fn pane_path_error(&self, path: &str) -> String {
        if self.zh() {
            format!("找不到文件夹：{path}")
        } else {
            format!("Folder not found: {path}")
        }
    }
}
pub const ZH: Strings = Strings {
    cloud_status: ["仅联机可用", "始终在此设备上保留", "已下载，可在本机使用"],
    retry: "重试",
    headers: [
        "名称",
        "修改日期",
        "类型",
        "大小",
        "位置",
        "状态",
        "标签",
        "Git",
    ],
    folder: "文件夹",
    file: "文件",
    loading: "正在加载…",
    empty: "此文件夹为空",
    filter_empty: "没有与筛选条件匹配的项目",
    view_details: "详细信息",
    navigation: [
        "后退 (Alt+向左键)",
        "前进 (Alt+向右键)",
        "向上 (Alt+向上键)",
        "刷新 (F5)",
    ],
    zh: true,
};
// Legacy LocalizationData.cs also uses English for the Korean CloudStatus
// strings; keep those texts while adding the new pinned-state distinction.
pub const KO: Strings = Strings {
    cloud_status: ["Online only", "이 장치에 항상 유지", "Available locally"],
    ..EN
};
pub fn for_language(language: u16) -> &'static Strings {
    // Simplified Chinese (PRC/Singapore), rather than all Chinese locales.
    if matches!(language, 0x0804 | 0x1004) {
        &ZH
    } else if language & 0x3ff == 0x12 {
        &KO
    } else {
        &EN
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
        self.pick("本地磁盘", "Local Disks")
    }
    pub fn sidebar_workspaces(&self) -> &'static str {
        self.pick("工作区", "Workspaces")
    }
    pub fn move_to_recycle_bin(&self) -> &'static str {
        self.pick("移动到回收站", "Move to Recycle Bin")
    }
    pub fn new_tab(&self) -> &'static str {
        self.pick("新建标签", "New tab")
    }
    pub fn tab_menu(&self) -> [&'static str; 6] {
        if self.zh {
            [
                "关闭标签",
                "关闭其他标签",
                "关闭右侧标签",
                "移到新窗口",
                "复制标签",
                self.workspace_save_item(),
            ]
        } else {
            [
                "Close tab",
                "Close other tabs",
                "Close tabs to the right",
                "Move to new window",
                "Duplicate tab",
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
            Some(Desktop) => self.pick("桌面", "Desktop"),
            Some(Downloads) => self.pick("下载", "Downloads"),
            Some(Documents) => self.pick("文档", "Documents"),
            Some(Pictures) => self.pick("图片", "Pictures"),
            Some(Music) => self.pick("音乐", "Music"),
            Some(Videos) => self.pick("视频", "Videos"),
            None => fallback,
        }
    }
    pub fn home_sections(&self) -> [&'static str; 4] {
        if self.zh {
            ["设备和驱动器", "云存储", "网络位置", "收藏"]
        } else {
            [
                "Devices and drives",
                "Cloud storage",
                "Network locations",
                "Favorites",
            ]
        }
    }
    pub fn drive_kind(&self, kind: oriel_shell::home::DriveKind) -> &'static str {
        use oriel_shell::home::DriveKind::*;
        match (self.zh, kind) {
            (false, Fixed | Other) => "Local Disk",
            (true, Fixed | Other) => "本地磁盘",
            (false, Removable) => "USB Drive",
            (true, Removable) => "U 盘",
            (false, CdRom) => "CD Drive",
            (true, CdRom) => "CD 驱动器",
            (false, Network) => "Network Drive",
            (true, Network) => "网络驱动器",
        }
    }
    pub fn home_size(&self, free: &str, total: &str) -> String {
        if self.zh {
            format!("可用 {free}，共 {total}")
        } else {
            format!("{free} free of {total}")
        }
    }
    pub fn rename_description(&self, old: &str, new: &str) -> String {
        if self.zh {
            format!("将“{old}”重命名为“{new}”")
        } else {
            format!("Rename '{old}' to '{new}'")
        }
    }
    pub fn rename_error(&self, error: &oriel_ops::rename::RenameError, name: &str) -> String {
        use oriel_ops::{name::NameError, rename::RenameError::*};
        match (self.zh, error) {
            (false, Invalid(NameError::Empty | NameError::Dots)) => {
                "Enter a file or folder name".into()
            }
            (true, Invalid(NameError::Empty | NameError::Dots)) => "请输入文件或文件夹名称".into(),
            (false, Invalid(NameError::IllegalChar(_))) => {
                "The name cannot contain any of the following characters: \\ / : * ? \" < > |"
                    .into()
            }
            (true, Invalid(NameError::IllegalChar(_))) => {
                "名称不能包含以下字符：\\ / : * ? \" < > |".into()
            }
            (false, Invalid(NameError::Reserved)) => format!("'{name}' is a reserved device name"),
            (true, Invalid(NameError::Reserved)) => format!("“{name}”是保留的设备名称"),
            (false, Invalid(NameError::TrailingDot)) => "The name cannot end with a period".into(),
            (true, Invalid(NameError::TrailingDot)) => "名称不能以句点结尾".into(),
            (false, Invalid(NameError::TooLong) | PathTooLong) => "The name is too long".into(),
            (true, Invalid(NameError::TooLong) | PathTooLong) => "名称过长".into(),
            (false, NameTaken | UndoNameTaken) => {
                format!("A file or folder with the name '{name}' already exists")
            }
            (true, NameTaken | UndoNameTaken) => format!("已存在名为“{name}”的文件或文件夹"),
            (false, AccessDenied) => "Access is denied".into(),
            (true, AccessDenied) => "访问被拒绝".into(),
            (false, InUse(_)) => "The file is in use".into(),
            (true, InUse(_)) => "文件正在使用中".into(),
            (false, SourceMissing | UndoItemMissing) => "The item no longer exists".into(),
            (true, SourceMissing | UndoItemMissing) => "该项目已不存在".into(),
            (false, RollbackFailed { temporary_path, .. }) => format!(
                "Could not restore the original name. The item is preserved at {}",
                temporary_path.display()
            ),
            (true, RollbackFailed { temporary_path, .. }) => {
                format!("无法恢复原名称，项目已保留在 {}", temporary_path.display())
            }
            (false, _) => format!("Could not rename: error {}", error.code().unwrap_or(1)),
            (true, _) => format!("无法重命名：错误 {}", error.code().unwrap_or(1)),
        }
    }
    pub fn write_refusal(&self, reason: oriel_fs::route::WriteRefusal) -> &'static str {
        use oriel_fs::route::WriteRefusal::*;
        match (self.zh, reason) {
            (true, ArchiveReadOnly) => "归档文件为只读",
            (false, ArchiveReadOnly) => "Archive is read-only",
            (true, RootReadOnly) => "请先打开共享文件夹 — 无法保存到此处",
            (false, RootReadOnly) => "Open a shared folder first — you cannot save here",
            (true, Unsupported) => "暂不支持此操作",
            (false, Unsupported) => "This operation is not supported yet",
        }
    }
    pub fn archive_staging(&self) -> &'static str {
        if self.zh {
            "正在提取归档条目…"
        } else {
            "Extracting archive entries…"
        }
    }
    pub fn archive_entry_error(&self, e: oriel_fs::archive::staging::Error) -> &'static str {
        use oriel_fs::archive::staging::Error::*;
        match e {
            ArchiveCorrupt => self.preview_archive_error(),
            ArchiveEncrypted => self.preview_archive_encrypted(),
            NotFound => {
                if self.zh {
                    "找不到归档条目"
                } else {
                    "Archive entry not found"
                }
            }
            _ => self.preview_archive_io_error(),
        }
    }
    pub fn archive_properties(
        &self,
        p: &oriel_fs::archive::staging::EntryProperties,
    ) -> (String, String) {
        let [title, name, size, compressed, modified, path] = if self.zh {
            [
                "归档条目属性",
                "名称",
                "大小（字节）",
                "压缩大小（字节）",
                "修改时间",
                "路径",
            ]
        } else {
            [
                "Archive entry properties",
                "Name",
                "Size (bytes)",
                "Compressed size (bytes)",
                "Modified",
                "Path",
            ]
        };
        (title.into(),format!("{name}: {}\n{size}: {}\n{compressed}: {}\n{modified}: {}\nCRC32: {:08X}\n{path}: {}",p.name,p.size,p.compressed,crate::window::preview::date(p.modified),p.crc,p.display_path))
    }
    pub fn network_path(&self, path: &std::path::Path) -> String {
        if self.zh {
            format!("无法访问网络路径: {}", path.display())
        } else {
            format!("Cannot access network path: {}", path.display())
        }
    }
    pub fn folder_error(&self, kind: oriel_fs::ErrorKind) -> &'static str {
        use oriel_fs::ErrorKind::*;
        match (self.zh, kind) {
            (true, ConnectionNotFound) => "未连接到服务器，请先连接",
            (false, ConnectionNotFound) => "Not connected to the server. Connect first.",
            (true, RemoteNotBuiltYet) => "SFTP 传输尚未构建",
            (false, RemoteNotBuiltYet) => "SFTP transport is not built yet.",
            (true, RemoteAuthentication) => "认证失败，请检查用户名和密码",
            (false, RemoteAuthentication) => "Authentication failed. Check your credentials.",
            (true, RemoteKeyNotFound) => "SSH 密钥文件不存在或尚未指定",
            (false, RemoteKeyNotFound) => "SSH key file is missing or not specified.",
            (true, RemoteKeyPassphrase) => "SSH 密钥口令缺失或错误",
            (false, RemoteKeyPassphrase) => "SSH key passphrase is missing or incorrect.",
            (true, RemoteKeyUnsupported) => "不支持此 SSH 密钥类型或格式",
            (false, RemoteKeyUnsupported) => "Unsupported SSH key type or format.",
            (true, RemoteKeyInvalid) => "SSH 密钥文件无效",
            (false, RemoteKeyInvalid) => "The SSH key file is invalid.",
            (true, RemoteKeyAuthentication) => "SSH 密钥认证失败，请检查用户名和密钥",
            (false, RemoteKeyAuthentication) => {
                "SSH key authentication failed. Check the user and key."
            }
            (true, RemoteCannotConnect) => "无法连接到服务器，请检查网络、主机和端口",
            (false, RemoteCannotConnect) => "Cannot connect. Check the network, host and port.",
            (true, RemoteTimeout) => "连接超时，请检查服务器",
            (false, RemoteTimeout) => "Connection timed out. Check the server.",
            (true, RemoteTls) => "TLS 连接失败",
            (false, RemoteTls) => "TLS connection failed.",
            (true, RemoteFingerprintChanged) => "服务器指纹已改变",
            (false, RemoteFingerprintChanged) => "The server fingerprint has changed.",
            (true, RemoteFailed) => "连接失败，请检查服务器",
            (false, RemoteFailed) => "Connection failed. Check the server.",
            (false, ArchiveCorrupt) => {
                "The ZIP is damaged or uses an unsupported multi-disk format."
            }
            (true, ArchiveCorrupt) => "ZIP 文件已损坏或使用了不支持的分卷格式。",
            (false, ArchiveEncrypted) => "This ZIP is encrypted.",
            (true, ArchiveEncrypted) => "ZIP 文件已加密。",
            (false, ArchiveTooLarge) => "The ZIP directory exceeds the browsing limit.",
            (true, ArchiveTooLarge) => "ZIP 目录超过浏览上限。",
            (false, ArchiveLocked) => "The ZIP file is in use.",
            (true, ArchiveLocked) => "ZIP 文件正被占用。",
            (false, ProviderUnavailable) => "This location is not available yet.",
            (true, ProviderUnavailable) => "暂不支持此位置。",
            (false, AccessDenied) => "You don't have permission to access this folder.",
            (false, PathTooLong) => "This folder's path is too long.",
            (false, FolderNotFound) => "This folder couldn't be found.",
            (false, NetworkPathNotFound) => "This network path couldn't be found.",
            (false, NetworkDisconnected) => "The network connection is unavailable.",
            (false, ServerNoAnswer) => "The server is not responding.",
            (false, LoadFailed) => "This folder couldn't be loaded.",
            (true, AccessDenied) => "你没有访问此文件夹的权限。",
            (true, PathTooLong) => "此文件夹的路径过长。",
            (true, FolderNotFound) => "找不到此文件夹。",
            (true, NetworkPathNotFound) => "找不到此网络路径。",
            (true, NetworkDisconnected) => "网络连接不可用。",
            (true, ServerNoAnswer) => "服务器没有响应",
            (true, LoadFailed) => "无法加载此文件夹。",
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
        match (self.zh, count) {
            (true, _) => format!("{grouped} 个项目"),
            (false, 1) => "1 item".into(),
            (false, _) => format!("{grouped} items"),
        }
    }
    pub fn selected(&self, grouped: &str, size: Option<&str>) -> String {
        let head = if self.zh {
            format!("已选择 {grouped} 项")
        } else {
            format!("{grouped} selected")
        };
        match size {
            Some(size) => format!("{head} ({size})"),
            None => head,
        }
    }
    pub fn disk(&self, free: &str, total: &str) -> String {
        if self.zh {
            format!("{free} 可用，共 {total}")
        } else {
            format!("{free} free of {total}")
        }
    }
    pub fn open_failed(&self, name: &str, error: &str) -> String {
        if self.zh {
            format!("无法打开“{name}”：{error}")
        } else {
            format!("Couldn't open \"{name}\": {error}")
        }
    }
    /// View display names (03 §1.1); ActionLog / RecycleBin return the enum name.
    pub fn view_name(&self, mode: oriel_core::view_mode::ViewMode) -> &'static str {
        use oriel_core::view_mode::ViewMode::*;
        match (self.zh, mode) {
            (false, MillerColumns) => "Miller columns",
            (false, Details) => "Details",
            (false, IconSmall) => "Small icons",
            (false, IconMedium) => "Medium icons",
            (false, IconLarge) => "Large icons",
            (false, IconExtraLarge) => "Extra large icons",
            (false, Home) => "Home",
            (false, Settings) => "Settings",
            (false, List) => "List",
            (true, MillerColumns) => "Miller 列",
            (true, Details) => "详细信息",
            (true, IconSmall) => "小图标",
            (true, IconMedium) => "中图标",
            (true, IconLarge) => "大图标",
            (true, IconExtraLarge) => "超大图标",
            (true, Home) => "主页",
            (true, Settings) => "设置",
            (true, List) => "列表",
            (false, ActionLog) => "Action Log",
            (true, ActionLog) => "操作日志",
            (false, RecycleBin) => "Recycle Bin",
            (true, RecycleBin) => "回收站",
        }
    }
    /// Placeholder text for views that arrive in later M3 steps.
    pub fn view_coming(&self, mode: oriel_core::view_mode::ViewMode) -> String {
        if self.zh {
            format!("{}视图将在后续步骤提供", self.view_name(mode))
        } else {
            format!("{} view — coming in a later step", self.view_name(mode))
        }
    }
    /// View menu labels: (density title, compact, comfortable, spacious, text size, smaller, larger).
    pub fn menu(&self) -> [&'static str; 7] {
        if self.zh {
            ["布局密度", "紧凑", "舒适", "宽松", "字号", "缩小", "放大"]
        } else {
            [
                "Density",
                "Compact",
                "Comfortable",
                "Spacious",
                "Text size",
                "Smaller",
                "Larger",
            ]
        }
    }
    /// Group labels (03 §8): 7 date buckets, 7 size buckets, Folder, Unknown.
    pub fn groups(&self) -> [&'static str; 16] {
        if self.zh {
            [
                "今天",
                "昨天",
                "本周早些时候",
                "上周",
                "本月早些时候",
                "上个月",
                "很久以前",
                "文件夹",
                "空 (0 B)",
                "极小 (< 16 KB)",
                "小 (< 1 MB)",
                "中等 (< 128 MB)",
                "大 (< 1 GB)",
                "超大 (> 1 GB)",
                "文件夹",
                "未知",
            ]
        } else {
            [
                "Today",
                "Yesterday",
                "Earlier this week",
                "Last week",
                "Earlier this month",
                "Last month",
                "A long time ago",
                "Folders",
                "Empty (0 B)",
                "Tiny (< 16 KB)",
                "Small (< 1 MB)",
                "Medium (< 128 MB)",
                "Large (< 1 GB)",
                "Huge (> 1 GB)",
                "Folder",
                "Unknown",
            ]
        }
    }
    /// Group-by menu rows: None, Name, Type, Date modified, Size.
    pub fn group_by(&self) -> [&'static str; 5] {
        if self.zh {
            ["无", "名称", "类型", "修改日期", "大小"]
        } else {
            ["None", "Name", "Type", "Date modified", "Size"]
        }
    }
    /// Ctrl+Shift+F in Miller (03 §3.4 / 90: not available there).
    pub fn filter_unavailable(&self) -> &'static str {
        if self.zh {
            "过滤栏在 Miller 列视图中不可用"
        } else {
            "The filter bar is not available in Miller columns"
        }
    }
    /// Details header menu group titles: (show columns, group by).
    pub fn header_menu(&self) -> [&'static str; 2] {
        if self.zh {
            ["显示列", "分组依据"]
        } else {
            ["Show columns", "Group by"]
        }
    }
    /// Action Log page (04 §操作日志视图): title, Clear, empty state, read failure.
    pub fn log_title(&self) -> &'static str {
        if self.zh {
            "操作日志"
        } else {
            "Action Log"
        }
    }
    pub fn log_clear(&self) -> &'static str {
        if self.zh {
            "清除"
        } else {
            "Clear"
        }
    }
    pub fn log_empty(&self) -> &'static str {
        if self.zh {
            "尚无操作记录。"
        } else {
            "No actions yet."
        }
    }
    pub fn log_failed(&self) -> &'static str {
        if self.zh {
            "无法读取操作日志"
        } else {
            "Could not read the action log"
        }
    }
    /// Filter list labels: All, Copy, Move, Delete, Rename, Errors.
    pub fn log_filters(&self) -> [&'static str; 6] {
        if self.zh {
            ["全部", "复制", "移动", "删除", "重命名", "错误"]
        } else {
            ["All", "Copy", "Move", "Delete", "Rename", "Errors"]
        }
    }
    pub fn log_yesterday(&self, time: &str) -> String {
        if self.zh {
            format!("昨天 {time}")
        } else {
            format!("Yesterday {time}")
        }
    }
    pub fn log_more(&self, count: usize) -> String {
        if self.zh {
            format!("... 及其他{count}个")
        } else {
            format!("... and {count} more")
        }
    }
    pub fn view_button(&self) -> &'static str {
        if self.zh {
            "视图 (Ctrl+1…4 / Ctrl+滚轮)"
        } else {
            "View (Ctrl+1…4 / Ctrl+wheel)"
        }
    }
    pub fn folder_failed(&self, path: &str, error: &str) -> String {
        if self.zh {
            format!("无法打开文件夹“{path}”：{error}")
        } else {
            format!("Couldn't open folder \"{path}\": {error}")
        }
    }
}

/// Recycle Bin view (04 § 回收站视图, M3.7).
impl Strings {
    /// Column headers: icon (empty), Name, Original location, Date deleted, Size, Type.
    pub fn bin_headers(&self) -> [&'static str; 6] {
        if self.zh {
            ["", "名称", "原位置", "删除日期", "大小", "类型"]
        } else {
            [
                "",
                "Name",
                "Original location",
                "Date deleted",
                "Size",
                "Type",
            ]
        }
    }
    pub fn bin_empty(&self) -> &'static str {
        if self.zh {
            "回收站为空"
        } else {
            "Recycle Bin is empty"
        }
    }
    pub fn bin_no_match(&self) -> &'static str {
        if self.zh {
            "没有匹配的项目"
        } else {
            "No matching items"
        }
    }
    pub fn bin_failed(&self) -> &'static str {
        if self.zh {
            "无法访问回收站"
        } else {
            "Cannot access the Recycle Bin"
        }
    }
    /// Context menu: Restore, Delete permanently, Open original location,
    /// Properties, Empty Recycle Bin, Refresh.
    pub fn bin_menu(&self) -> [&'static str; 6] {
        if self.zh {
            [
                "还原",
                "永久删除",
                "打开原位置",
                "属性",
                "清空回收站",
                "刷新",
            ]
        } else {
            [
                "Restore",
                "Delete permanently",
                "Open original location",
                "Properties",
                "Empty Recycle Bin",
                "Refresh",
            ]
        }
    }
    /// Status count segment; `visible` / `total` grouped, `size` = visible items' size.
    pub fn bin_items(&self, visible: &str, total: Option<&str>, size: Option<&str>) -> String {
        let head = match (self.zh, total) {
            (true, Some(total)) => format!("{visible} / {total} 个项目"),
            (true, None) => format!("{visible} 个项目"),
            (false, Some(total)) => format!("{visible} of {total} items"),
            (false, None) => format!("{visible} items"),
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
        let mut text = shown.join(if self.zh { "、" } else { ", " });
        if names.len() > 3 {
            text.push('…');
        }
        text
    }
    pub fn bin_restored(&self, ok: usize, failed: &[String]) -> String {
        let mut text = if self.zh {
            format!("已还原 {ok} 项")
        } else if ok == 1 {
            "1 item restored".to_string()
        } else {
            format!("{ok} items restored")
        };
        if !failed.is_empty() {
            let names = self.bin_names(failed);
            text = if self.zh {
                format!("{text}；{} 项无法还原：{names}", failed.len())
            } else {
                format!("{text}; {} could not be restored: {names}", failed.len())
            };
        }
        text
    }
    pub fn bin_deleted(&self, ok: usize, failed: &[String]) -> String {
        let mut text = if self.zh {
            format!("已永久删除 {ok} 项")
        } else if ok == 1 {
            "1 item permanently deleted".to_string()
        } else {
            format!("{ok} items permanently deleted")
        };
        if !failed.is_empty() {
            let names = self.bin_names(failed);
            text = if self.zh {
                format!("{text}；{} 项无法删除：{names}", failed.len())
            } else {
                format!("{text}; {} could not be deleted: {names}", failed.len())
            };
        }
        text
    }
    pub fn bin_emptied(&self, error: Option<i32>) -> String {
        match (self.zh, error) {
            (true, None) => "回收站已清空".into(),
            (false, None) => "Recycle Bin emptied".into(),
            (true, Some(code)) => format!("无法清空回收站（错误 0x{:08X}）", code as u32),
            (false, Some(code)) => {
                format!(
                    "Could not empty the Recycle Bin (error 0x{:08X})",
                    code as u32
                )
            }
        }
    }
    pub fn bin_location_missing(&self, folder: &str) -> String {
        if self.zh {
            format!("找不到原位置：{folder}")
        } else {
            format!("Original location not found: {folder}")
        }
    }
    pub fn bin_properties_failed(&self) -> &'static str {
        if self.zh {
            "无法显示属性"
        } else {
            "Cannot show the properties"
        }
    }
    pub fn bin_unavailable(&self) -> &'static str {
        if self.zh {
            "回收站不可用"
        } else {
            "The Recycle Bin is unavailable"
        }
    }
    /// Permanent-delete confirmation: (title, instruction, content, primary button, cancel).
    pub fn bin_delete_dialog(&self, names: &[&str]) -> [String; 5] {
        let (instruction, content) = match (self.zh, names) {
            (true, [one]) => (
                "永久删除此项？".to_string(),
                format!("“{one}”将被永久删除，此操作无法撤销。"),
            ),
            (true, many) => (
                format!("永久删除这 {} 项？", many.len()),
                "这些项目将被永久删除，此操作无法撤销。".to_string(),
            ),
            (false, [one]) => (
                "Permanently delete this item?".to_string(),
                format!("\"{one}\" will be deleted permanently. This cannot be undone."),
            ),
            (false, many) => (
                format!("Permanently delete {} items?", many.len()),
                "These items will be deleted permanently. This cannot be undone.".to_string(),
            ),
        };
        let menu = self.bin_menu();
        [
            menu[1].into(),
            instruction,
            content,
            if self.zh { "删除" } else { "Delete" }.into(),
            if self.zh { "取消" } else { "Cancel" }.into(),
        ]
    }
    pub fn bin_empty_dialog(&self) -> [String; 5] {
        let menu = self.bin_menu();
        if self.zh {
            [
                menu[4].into(),
                "清空回收站？".into(),
                "回收站中的所有项目都将被永久删除，此操作无法撤销。".into(),
                "清空回收站".into(),
                "取消".into(),
            ]
        } else {
            [
                menu[4].into(),
                "Empty the Recycle Bin?".into(),
                "All items in the Recycle Bin will be deleted permanently. This cannot be undone."
                    .into(),
                "Empty Recycle Bin".into(),
                "Cancel".into(),
            ]
        }
    }
}

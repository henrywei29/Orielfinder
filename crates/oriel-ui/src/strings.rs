//! One UI string table (English + Simplified Chinese); callers choose the user UI
//! language once at window creation. Full localization is M9.
pub struct Strings {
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
pub const ZH: Strings = Strings {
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
pub fn for_language(language: u16) -> &'static Strings {
    // Simplified Chinese (PRC/Singapore), rather than all Chinese locales.
    if matches!(language, 0x0804 | 0x1004) {
        &ZH
    } else {
        &EN
    }
}
impl Strings {
    pub fn folder_error(&self, kind: oriel_fs::ErrorKind) -> &'static str {
        use oriel_fs::ErrorKind::*;
        match (self.zh, kind) {
            (false, AccessDenied) => "You don't have permission to access this folder.",
            (false, PathTooLong) => "This folder's path is too long.",
            (false, FolderNotFound) => "This folder couldn't be found.",
            (false, NetworkPathNotFound) => "This network path couldn't be found.",
            (false, NetworkDisconnected) => "The network connection is unavailable.",
            (false, LoadFailed) => "This folder couldn't be loaded.",
            (true, AccessDenied) => "你没有访问此文件夹的权限。",
            (true, PathTooLong) => "此文件夹的路径过长。",
            (true, FolderNotFound) => "找不到此文件夹。",
            (true, NetworkPathNotFound) => "找不到此网络路径。",
            (true, NetworkDisconnected) => "网络连接不可用。",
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
            (_, ActionLog) => "ActionLog",
            (_, RecycleBin) => "RecycleBin",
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

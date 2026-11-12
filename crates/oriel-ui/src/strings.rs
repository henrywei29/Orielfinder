//! One UI string table (English + Simplified Chinese); callers choose the user UI
//! language once at window creation. Full localization is M9.
pub struct Strings {
    pub headers: [&'static str; 4],
    pub folder: &'static str,
    pub file: &'static str,
    pub loading: &'static str,
    pub empty: &'static str,
    pub view_details: &'static str,
    zh: bool,
}
pub const EN: Strings = Strings {
    headers: ["Name", "Date modified", "Type", "Size"],
    folder: "File folder",
    file: "File",
    loading: "Loading…",
    empty: "This folder is empty",
    view_details: "Details",
    zh: false,
};
pub const ZH: Strings = Strings {
    headers: ["名称", "修改日期", "类型", "大小"],
    folder: "文件夹",
    file: "文件",
    loading: "正在加载…",
    empty: "此文件夹为空",
    view_details: "详细信息",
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
    pub fn folder_failed(&self, path: &str, error: &str) -> String {
        if self.zh {
            format!("无法打开文件夹“{path}”：{error}")
        } else {
            format!("Couldn't open folder \"{path}\": {error}")
        }
    }
}

//! Context-menu texts (M4.5, 10 §8): item labels, submenus, Shell-menu / terminal
//! messages. Access keys are added by `context_menu::menu_text`.
use super::Strings;
use crate::pane::{
    context_menu::{Cmd, Labels, SubKind},
    group::GroupBy,
};
use oriel_fs::{SortColumn, SortDirection};

impl Labels for Strings {
    fn cmd(&self, cmd: &Cmd) -> String {
        let text = match cmd {
            Cmd::ColorTag(c) => return crate::window::tags::display_name(self, *c),
            Cmd::Favorite(true) => self.pick("添加到收藏夹", "Add to Favorites"),
            Cmd::Favorite(false) => self.pick("从收藏夹移除", "Remove from Favorites"),
            Cmd::OpenContainingFolder => return self.open_containing_folder().into(),
            Cmd::OpenInNewTab => self.pick("在新标签中打开", "Open in new tab"),
            Cmd::Open => self.pick("打开", "Open"),
            Cmd::OpenWith => self.pick("打开方式", "Open with"),
            Cmd::RunAsAdmin => self.pick("以管理员身份运行", "Run as administrator"),
            Cmd::Cut => self.pick("剪切", "Cut"),
            Cmd::Copy => self.pick("复制", "Copy"),
            Cmd::Paste => self.pick("粘贴", "Paste"),
            Cmd::Delete => self.pick("删除", "Delete"),
            Cmd::Rename => self.pick("重命名", "Rename"),
            Cmd::CopyPath => self.pick("复制路径", "Copy path"),
            Cmd::OpenInExplorer => self.pick("在资源管理器中打开", "Open in File Explorer"),
            Cmd::Properties => self.pick("属性", "Properties"),
            Cmd::ShellMenu => self.pick("显示更多选项", "Show more options"),
            Cmd::OpenTerminal => self.pick("在终端中打开", "Open in Terminal"),
            Cmd::CompressToZip => self.pick("压缩为 ZIP", "Compress to ZIP"),
            Cmd::ExtractHere => self.pick("解压到此处", "Extract here"),
            Cmd::ExtractToFolder => self.pick("解压到文件夹…", "Extract to folder…"),
            Cmd::NewFolder => self.pick("新建文件夹", "New folder"),
            Cmd::NewFile(_) => self.pick("新建", "New"),
            Cmd::View(mode) => self.view_name(*mode),
            Cmd::Arrange(arrangement) => self.pane_arrangement(*arrangement),
            Cmd::OpenActionLog => self.log_title(),
            Cmd::Sort(column) => match column {
                SortColumn::Name => self.pick("名称", "Name"),
                SortColumn::Modified => self.pick("修改日期", "Date modified"),
                SortColumn::Size => self.pick("大小", "Size"),
                SortColumn::Type => self.pick("类型", "Type"),
                SortColumn::Git => "Git",
            },
            Cmd::Direction(SortDirection::Ascending) => self.pick("递增", "Ascending"),
            Cmd::Direction(SortDirection::Descending) => self.pick("递减", "Descending"),
            Cmd::Group(group) => {
                let i = GroupBy::ALL.iter().position(|g| g == group).unwrap_or(0);
                self.group_by()[i]
            }
            Cmd::SelectAll => self.pick("全选", "Select all"),
            Cmd::SelectNone => self.pick("全不选", "Select none"),
            Cmd::InvertSelection => self.pick("反向选择", "Invert selection"),
            Cmd::Refresh => self.pick("刷新", "Refresh"),
            Cmd::Undo => self.pick("撤销", "Undo"),
            Cmd::Capacity => "",
            Cmd::Eject => self.pick("弹出", "Eject"),
            Cmd::Disconnect => self.pick("断开连接", "Disconnect"),
            Cmd::ConnectServer => self.pick("连接到服务器…", "Connect to server…"),
            Cmd::BrowseNetwork => self.pick("浏览网络…", "Browse network…"),
            Cmd::EditConnection => self.pick("编辑连接…", "Edit connection…"),
            Cmd::RemoveConnection => self.pick("删除连接…", "Delete connection…"),
            Cmd::Format => self.pick("格式化…", "Format…"),
            Cmd::DiskCleanup => self.pick("磁盘清理", "Disk Cleanup"),
            Cmd::Bin(action) => self.bin_menu()[action.index()],
        };
        text.to_string()
    }
    fn sub(&self, kind: SubKind) -> String {
        match kind {
            SubKind::New => self.pick("新建", "New"),
            SubKind::View => self.pick("查看", "View"),
            SubKind::Sort => self.pick("排序方式", "Sort by"),
            SubKind::Group => self.pick("分组依据", "Group by"),
            SubKind::ColorTag => self.pick("颜色标签", "Colour labels"),
            SubKind::Select => self.pick("选择", "Select"),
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
        self.pick(
            match c {
                None => "无",
                Red => "红色",
                Orange => "橙色",
                Yellow => "黄色",
                Green => "绿色",
                Blue => "蓝色",
                Purple => "紫色",
                Gray => "灰色",
            },
            c.as_str(),
        )
    }
    pub fn color_labels(&self) -> &'static str {
        self.pick("颜色分类", "Colour labels")
    }
    pub fn path_not_found_short(&self) -> &'static str {
        self.pick("找不到路径", "Path not found")
    }

    /// Shell STA slots all busy for 500 ms (10 §9.1).
    pub fn shell_menu_busy(&self) -> &'static str {
        self.pick("无法打开 Windows 菜单", "Cannot open the Windows menu")
    }
    pub fn shell_menu_failed(&self) -> &'static str {
        self.pick("Windows 菜单出错", "The Windows menu failed")
    }
    /// A Shell action failed (open with, run as administrator, Explorer, drive verbs).
    pub fn shell_action_failed(&self, detail: &str) -> String {
        if self.zh {
            format!("操作失败：{detail}")
        } else {
            format!("The action failed: {detail}")
        }
    }
    /// The terminal could not start (legacy was silent, 10 §12.1).
    pub fn terminal_failed(&self, program: &str) -> String {
        if self.zh {
            format!("无法打开终端（{program}）")
        } else {
            format!("Cannot open the terminal ({program})")
        }
    }
    /// ShellNew's `.txt` fallback entry.
    pub fn text_document(&self) -> &'static str {
        self.pick("文本文档", "Text Document")
    }
    pub fn plain_path_copied(&self) -> &'static str {
        self.pick("已复制路径", "Path copied")
    }
}

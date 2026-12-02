use super::Strings;
use crate::command::Category;

impl Strings {
    pub(crate) fn palette_placeholder(&self) -> &'static str {
        self.pick("输入命令或搜索...", "Type a command or search...")
    }

    pub(crate) fn palette_no_results(&self) -> &'static str {
        self.pick("未找到结果", "No results found")
    }

    pub(crate) fn palette_not_available(&self) -> &'static str {
        self.pick(
            "当前命令在当前上下文不可用",
            "Not available in this context",
        )
    }

    pub(crate) fn palette_tabs_group(&self) -> &'static str {
        self.pick("标签页", "Tabs")
    }

    pub(crate) fn palette_tab_fallback(&self) -> &'static str {
        self.pick("标签页", "Tab")
    }

    pub(crate) fn palette_state(&self, on: bool) -> &'static str {
        if on {
            self.pick("开", "ON")
        } else {
            self.pick("关", "OFF")
        }
    }

    pub(crate) fn palette_category(&self, category: Category) -> &'static str {
        match category {
            Category::Navigation => self.pick("导航", "Navigation"),
            Category::Edit => self.pick("编辑", "Edit"),
            Category::Selection => self.pick("选择", "Selection"),
            Category::View => self.pick("视图", "View"),
            Category::Tab => self.pick("标签页", "Tab"),
            Category::Window => self.pick("窗口", "Window"),
            Category::Help => self.pick("帮助", "Help"),
            Category::QuickLook => self.pick("快速预览", "Quick Look"),
            Category::Workspace => self.pick("工作区", "Workspace"),
            Category::Shelf => self.pick("暂存架", "Shelf"),
            Category::CommandPalette => self.pick("命令面板", "Command Palette"),
            Category::Settings => self.pick("设置", "Settings"),
            Category::Sidebar => self.pick("侧边栏", "Sidebar"),
            Category::Theme => self.pick("主题", "Theme"),
            Category::Density => self.pick("布局密度", "Density"),
            Category::Language => self.pick("语言", "Language"),
            Category::IconPack => self.pick("图标包", "Icon Pack"),
            Category::SettingsSection => self.pick("转到设置", "Go to Settings"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{EN, ZH};
    use crate::command::Category;

    #[test]
    fn palette_strings_and_categories_localized_in_both_languages() {
        for strings in [&ZH, &EN] {
            assert!(!strings.palette_placeholder().is_empty());
            assert!(!strings.palette_no_results().is_empty());
            assert!(!strings.palette_not_available().is_empty());
            assert!(!strings.palette_tabs_group().is_empty());
            assert!(!strings.palette_tab_fallback().is_empty());
            assert!(!strings.palette_state(true).is_empty());
            assert!(!strings.palette_state(false).is_empty());
        }
        assert_eq!(ZH.palette_no_results(), "未找到结果");
        assert_eq!(EN.palette_no_results(), "No results found");
        assert_eq!(ZH.palette_category(Category::Sidebar), "侧边栏");
        assert_eq!(EN.palette_category(Category::Sidebar), "Sidebar");
        assert_eq!(ZH.palette_tabs_group(), "标签页");
        assert_eq!(EN.palette_tabs_group(), "Tabs");
    }
}

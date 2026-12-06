use super::{Key, Strings};
use crate::command::Category;

impl Strings {
    pub(crate) fn palette_placeholder(&self) -> &'static str {
        self.t(Key::CommandPalette_Placeholder)
    }

    pub(crate) fn palette_no_results(&self) -> &'static str {
        self.t(Key::Search_NoResults)
    }

    pub(crate) fn palette_not_available(&self) -> &'static str {
        self.t(Key::Ui_palette_palette_not_available_1)
    }

    pub(crate) fn palette_tabs_group(&self) -> &'static str {
        self.t(Key::CommandPalette_Tabs)
    }

    pub(crate) fn palette_tab_fallback(&self) -> &'static str {
        self.t(Key::Shortcuts_Tab)
    }

    pub(crate) fn palette_state(&self, on: bool) -> &'static str {
        if on {
            self.t(Key::Cmd_StateOn)
        } else {
            self.t(Key::Cmd_StateOff)
        }
    }

    pub(crate) fn palette_category(&self, category: Category) -> &'static str {
        match category {
            Category::Navigation => self.t(Key::Help_Navigation),
            Category::Edit => self.t(Key::Help_Edit),
            Category::Selection => self.t(Key::Help_Selection),
            Category::View => self.t(Key::Ui_palette_palette_category_1),
            Category::Tab => self.t(Key::Shortcuts_Tab),
            Category::Window => self.t(Key::Shortcuts_Window),
            Category::Help => self.t(Key::Help_Help),
            Category::QuickLook => self.t(Key::QuickLook_Title),
            Category::Workspace => self.t(Key::Shortcuts_Workspace),
            Category::Shelf => self.t(Key::Ui_palette_palette_category_2),
            Category::CommandPalette => self.t(Key::Shortcuts_CommandPalette),
            Category::Settings => self.t(Key::Help_Settings),
            Category::Sidebar => self.t(Key::Settings_SidebarNav),
            Category::Theme => self.t(Key::Shortcuts_Theme),
            Category::Density => self.t(Key::Ui_strings_menu_1),
            Category::Language => self.t(Key::Shortcuts_Language),
            Category::IconPack => self.t(Key::Shortcuts_IconPack),
            Category::SettingsSection => self.t(Key::Cmd_Group_GoToSettings),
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

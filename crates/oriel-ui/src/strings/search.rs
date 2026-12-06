use super::{Key, Strings};
impl Strings {
    pub fn search_placeholder(&self, home: bool, log: bool) -> &'static str {
        if home {
            self.t(Key::HomeSearch)
        } else if log {
            self.t(Key::Ui_search_search_placeholder_1)
        } else {
            self.t(Key::Ui_search_search_placeholder_2)
        }
    }
    pub fn search_tooltip(&self) -> &'static str {
        self.t(Key::Ui_search_search_tooltip_1)
    }
    pub fn search_title(&self, root: &std::path::Path) -> String {
        let root = root
            .file_name()
            .unwrap_or(root.as_os_str())
            .to_string_lossy();
        format!("{}: {root}", self.t(Key::Ui_search_search_title_1))
    }
    pub fn search_status(&self, done: bool, total: usize, folders: usize, _capped: bool) -> String {
        if !done {
            self.fmt(Key::Ui_search_search_status_1, &[&(total), &(folders)])
        } else if total == 0 {
            self.t(Key::Search_NoResults).into()
        } else {
            self.fmt(Key::Ui_search_search_status_2, &[&(total)])
        }
    }
    pub fn search_limited(&self, total: usize) -> String {
        self.fmt(Key::Ui_search_search_limited_1, &[&(total)])
    }
    pub fn search_corpus_cap(&self) -> &'static str {
        self.t(Key::Ui_search_search_corpus_cap_1)
    }
    pub fn open_containing_folder(&self) -> &'static str {
        self.t(Key::Label_OpenContainingFolder)
    }
}
#[cfg(test)]
mod tests {
    use super::super::{EN, ZH};
    #[test]
    fn localized_search_states() {
        assert_eq!(ZH.search_status(true, 0, 0, false), "未找到结果");
        assert_eq!(
            ZH.search_status(false, 3, 1, false),
            "搜索中... 找到3个 (1个文件夹)"
        );
        assert!(EN.search_limited(10001).contains("10000"));
        assert!(ZH.search_corpus_cap().contains("1000000"));
    }
}

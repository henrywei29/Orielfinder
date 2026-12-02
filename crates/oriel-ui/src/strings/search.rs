use super::Strings;
impl Strings {
    pub fn search_placeholder(&self, home: bool, log: bool) -> &'static str {
        if home {
            self.pick("搜索主页", "Search Home")
        } else if log {
            self.pick("此页面不支持搜索", "Search unavailable on this page")
        } else {
            self.pick(
                "搜索 (kind: size: ext: date: content:)",
                "Search (kind: size: ext: date: content:)",
            )
        }
    }
    pub fn search_tooltip(&self) -> &'static str {
        self.pick("输入即搜索当前文件夹及子文件夹\nEnter / ↓ 聚焦结果 · Ctrl+Enter 从第一列根搜索\nEsc / 空 Enter 取消并恢复\n示例: kind:doc size:>1mb ext:pdf date:thisyear content:预算", "Type to search this folder and its subfolders\nEnter / Down: focus results · Ctrl+Enter: first column root\nEsc / empty Enter: cancel and restore\nExample: kind:doc size:>1mb ext:pdf date:thisyear content:budget")
    }
    pub fn search_title(&self, root: &std::path::Path) -> String {
        let root = root
            .file_name()
            .unwrap_or(root.as_os_str())
            .to_string_lossy();
        format!("{}: {root}", self.pick("搜索结果", "Search results"))
    }
    pub fn search_status(&self, done: bool, total: usize, folders: usize, _capped: bool) -> String {
        if !done {
            if self.zh() {
                format!("搜索中... 找到{total}个 ({folders}个文件夹)")
            } else {
                format!("Searching... Found {total} ({folders} folders)")
            }
        } else if total == 0 {
            self.pick("未找到结果", "No results found").into()
        } else if self.zh() {
            format!("搜索完成: 找到{total}个")
        } else {
            format!("Search complete: Found {total}")
        }
    }
    pub fn search_limited(&self, total: usize) -> String {
        if self.zh() {
            format!("搜索完成: 找到{total}个 (限制: 最多10000个)")
        } else {
            format!("Search complete: Found {total} (limit: 10000 shown)")
        }
    }
    pub fn search_corpus_cap(&self) -> &'static str {
        self.pick(
            " · 已达扫描上限: 1000000项",
            " · Corpus cap reached: 1000000 entries",
        )
    }
    pub fn open_containing_folder(&self) -> &'static str {
        self.pick("打开所在文件夹", "Open containing folder")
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

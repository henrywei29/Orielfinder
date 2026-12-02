use super::Strings;

#[derive(Clone, Copy)]
pub(crate) enum Label {
    Title,
    KeepOpen,
    AutoCollapse,
    Clear,
    Close,
    Empty,
    Move,
    Copy,
    Pin,
    Unpin,
    Remove,
    Open,
    Source,
    Cap,
    Kept,
    Drop,
}
impl Strings {
    pub(crate) fn shelf(&self, label: Label) -> &'static str {
        use Label::*;
        let (zh, en) = match label {
            Title => ("暂存架", "Shelf"),
            KeepOpen => (
                "自动收缩（点击保持展开）",
                "Auto-collapse (click to keep open)",
            ),
            AutoCollapse => (
                "保持展开（点击切回自动收缩）",
                "Keep open (click to auto-collapse)",
            ),
            Clear => ("清除未固定项目", "Clear unpinned items"),
            Close => ("关闭暂存架", "Close Shelf"),
            Empty => ("将文件拖到这里", "Drop files here"),
            Move => ("移动到这里", "Move here"),
            Copy => ("复制到这里", "Copy here"),
            Pin => ("固定", "Pin"),
            Unpin => ("取消固定", "Unpin"),
            Remove => ("移除", "Remove"),
            Open => ("打开", "Open"),
            Source => ("转到源文件夹", "Go to source folder"),
            Cap => ("收集架已满（最多50项）", "Shelf is full (50 items maximum)"),
            Kept => ("已保留固定项目", "Pinned items kept"),
            Drop => ("添加到暂存架", "Add to Shelf"),
        };
        self.pick(zh, en)
    }
}
#[cfg(test)]
mod tests {
    use super::{
        super::{EN, ZH},
        Label::*,
    };
    #[test]
    fn every_shelf_label_has_both_languages() {
        for label in [
            Title,
            KeepOpen,
            AutoCollapse,
            Clear,
            Close,
            Empty,
            Move,
            Copy,
            Pin,
            Unpin,
            Remove,
            Open,
            Source,
            Cap,
            Kept,
            Drop,
        ] {
            assert!(!EN.shelf(label).is_empty());
            assert!(!ZH.shelf(label).is_ascii());
        }
    }
}

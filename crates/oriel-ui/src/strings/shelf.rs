use super::{Key, Strings};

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
        match label {
            Title => self.t(Key::Ui_palette_palette_category_2),
            KeepOpen => self.t(Key::Text_AutoCollapseClickToKeepOpen),
            AutoCollapse => self.t(Key::Text_KeepOpenClickToAutoCollapse),
            Clear => self.t(Key::Text_ClearUnpinnedItems),
            Close => self.t(Key::Text_CloseShelf),
            Empty => self.t(Key::Text_DropFilesHere),
            Move => self.t(Key::ShelfMoveHere),
            Copy => self.t(Key::ShelfCopyHere),
            Pin => self.t(Key::Text_Pin),
            Unpin => self.t(Key::Text_Unpin),
            Remove => self.t(Key::ShelfRemove),
            Open => self.t(Key::Open),
            Source => self.t(Key::ShelfGoToSource),
            Cap => self.t(Key::Text_ShelfIsFullItemsMaximum),
            Kept => self.t(Key::ShelfPinnedKept),
            Drop => self.t(Key::Text_AddToShelf),
        }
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

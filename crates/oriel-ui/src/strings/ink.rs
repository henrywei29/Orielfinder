use super::{Key, Strings};
use oriel_preview::annotate::{prefs::Group, Tool};

impl Strings {
    pub(crate) fn ink_tool(&self, tool: Tool) -> &'static str {
        const LABELS: [Key; 10] = [
            Key::Text_SelectText,
            Key::Text_Hand,
            Key::Text_Pen,
            Key::Text_Rectangle,
            Key::Text_Highlighter,
            Key::Text_Text,
            Key::Text_MosaicRectangle,
            Key::Text_MosaicBrush,
            Key::Text_BlackRedactionRectangle,
            Key::Text_BlackRedactionBrush,
        ];
        self.t(LABELS[tool.index()])
    }

    pub(crate) fn ink_group(&self, group: Group) -> &'static str {
        match group {
            Group::Navigation => self.t(Key::Ui_ink_ink_group_1),
            Group::Brushes => self.t(Key::Ui_ink_ink_group_2),
            Group::Rectangles => self.t(Key::Ui_ink_ink_group_3),
            Group::Colors => self.t(Key::Ui_ink_ink_group_4),
            Group::Width => self.t(Key::Ui_ink_ink_group_5),
            Group::Opacity => self.t(Key::Ui_ink_ink_group_6),
            Group::Labels => self.t(Key::Ui_ink_ink_group_7),
            Group::Actions => self.t(Key::CommandPalette_Actions),
        }
    }

    /// Fixed panel texts: toggle, presets, no presets, undo, copy image, export, custom
    /// colour, settings, drag hint, order saved, order not saved.
    pub(crate) fn ink_text(&self, index: usize) -> &'static str {
        const LABELS: [Key; 11] = [
            Key::Text_AnnotationTools,
            Key::Text_SavedLabels,
            Key::Text_NoSavedLabels,
            Key::Ui_menu_cmd_11,
            Key::Text_CopyImage,
            Key::Text_ExportPdf,
            Key::Text_CustomColour,
            Key::Text_ToolSettingsDragGroupsToReorder,
            Key::Text_DragGroupsToReorderInsideThePanel,
            Key::Text_OrderSaved,
            Key::Text_OrderNotSavedTryAgain,
        ];
        LABELS
            .get(index)
            .map(|key| self.t(*key))
            .unwrap_or_default()
    }

    /// Toasts: copied, copy failed, export failed, busy, exporting, copying.
    pub(crate) fn ink_toast(&self, index: usize) -> &'static str {
        const LABELS: [Key; 6] = [
            Key::Text_ImageCopied,
            Key::Text_CopyingTheImageFailedTryAgain,
            Key::Text_ExportingThePdfFailedTryAgain,
            Key::Text_ThePreviousCopyOrExportIsStillRunning,
            Key::Text_ExportingPdf,
            Key::Text_CopyingImage,
        ];
        LABELS
            .get(index)
            .map(|key| self.t(*key))
            .unwrap_or_default()
    }

    pub(crate) fn ink_exported(&self, path: &str) -> String {
        self.fmt(Key::Ui_ink_ink_exported_1, &[&(path)])
    }

    /// PR-29: button on the export toast.
    pub(crate) fn ink_reveal(&self) -> &'static str {
        self.t(Key::Ui_ink_ink_reveal_1)
    }
}

use super::Strings;
use oriel_preview::annotate::{prefs::Group, Tool};

impl Strings {
    pub(crate) fn ink_tool(&self, tool: Tool) -> &'static str {
        const ZH: [&str; 10] = [
            "选字",
            "抓手",
            "画笔",
            "矩形",
            "荧光笔",
            "文字",
            "矩形马赛克",
            "马赛克画笔",
            "矩形黑色遮挡",
            "黑色遮挡画笔",
        ];
        const EN: [&str; 10] = [
            "Select text",
            "Hand",
            "Pen",
            "Rectangle",
            "Highlighter",
            "Text",
            "Mosaic rectangle",
            "Mosaic brush",
            "Black redaction rectangle",
            "Black redaction brush",
        ];
        (if self.zh { ZH } else { EN })[tool.index()]
    }

    pub(crate) fn ink_group(&self, group: Group) -> &'static str {
        match (self.zh, group) {
            (true, Group::Navigation) => "导航",
            (true, Group::Brushes) => "画笔",
            (true, Group::Rectangles) => "矩形",
            (true, Group::Colors) => "颜色",
            (true, Group::Width) => "粗细",
            (true, Group::Opacity) => "不透明度",
            (true, Group::Labels) => "标签",
            (true, Group::Actions) => "操作",
            (false, Group::Navigation) => "Navigate",
            (false, Group::Brushes) => "Brushes",
            (false, Group::Rectangles) => "Shapes",
            (false, Group::Colors) => "Colour",
            (false, Group::Width) => "Width",
            (false, Group::Opacity) => "Opacity",
            (false, Group::Labels) => "Labels",
            (false, Group::Actions) => "Actions",
        }
    }

    /// Fixed panel texts: toggle, presets, no presets, undo, copy image, export, custom
    /// colour, settings, drag hint, order saved, order not saved.
    pub(crate) fn ink_text(&self, index: usize) -> &'static str {
        const ZH: [&str; 11] = [
            "标注工具",
            "常用标签",
            "（无常用标签）",
            "撤销",
            "复制图片",
            "导出 PDF",
            "自定义颜色",
            "工具设置：拖动分组排序",
            "拖动分组调整顺序（仅框内）",
            "顺序已保存",
            "顺序未保存，请重试",
        ];
        const EN: [&str; 11] = [
            "Annotation tools",
            "Saved labels",
            "(No saved labels)",
            "Undo",
            "Copy image",
            "Export PDF",
            "Custom colour",
            "Tool settings: drag groups to reorder",
            "Drag groups to reorder (inside the panel)",
            "Order saved",
            "Order not saved, try again",
        ];
        (if self.zh { ZH } else { EN })
            .get(index)
            .copied()
            .unwrap_or_default()
    }

    /// Toasts: copied, copy failed, export failed, busy, exporting, copying.
    pub(crate) fn ink_toast(&self, index: usize) -> &'static str {
        const ZH: [&str; 6] = [
            "已复制图片。",
            "复制图片失败，请重试。",
            "导出 PDF 失败，请重试。",
            "正在处理上一项复制或导出操作，请稍候。",
            "正在导出 PDF…",
            "正在复制图片…",
        ];
        const EN: [&str; 6] = [
            "Image copied.",
            "Copying the image failed. Try again.",
            "Exporting the PDF failed. Try again.",
            "The previous copy or export is still running. Please wait.",
            "Exporting PDF…",
            "Copying image…",
        ];
        (if self.zh { ZH } else { EN })
            .get(index)
            .copied()
            .unwrap_or_default()
    }

    pub(crate) fn ink_exported(&self, path: &str) -> String {
        if self.zh {
            format!("已导出：{path}")
        } else {
            format!("Exported: {path}")
        }
    }

    /// PR-29: button on the export toast.
    pub(crate) fn ink_reveal(&self) -> &'static str {
        if self.zh {
            "打开所在文件夹"
        } else {
            "Show in folder"
        }
    }
}

use super::Strings;
use oriel_preview::PreviewType;

impl Strings {
    pub(crate) fn preview_toggle(&self) -> &'static str {
        if self.zh() {
            "预览面板"
        } else {
            "Preview pane"
        }
    }

    pub(crate) fn preview_empty(&self) -> &'static str {
        if self.zh() {
            "选择文件后显示预览"
        } else {
            "Select a file to preview"
        }
    }

    pub(crate) fn preview_copy(&self) -> &'static str {
        if self.zh() {
            "复制"
        } else {
            "Copy"
        }
    }

    pub(crate) fn preview_item_count(&self, count: usize) -> String {
        if self.zh() {
            format!("{count} 个项目")
        } else if count == 1 {
            "1 item".into()
        } else {
            format!("{count} items")
        }
    }

    pub(crate) fn preview_rows(&self) -> [&'static str; 8] {
        if self.zh() {
            [
                "类型",
                "大小",
                "创建",
                "修改",
                "分辨率",
                "时长",
                "艺术家",
                "专辑",
            ]
        } else {
            [
                "Type",
                "Size",
                "Created",
                "Modified",
                "Resolution",
                "Duration",
                "Artist",
                "Album",
            ]
        }
    }

    pub(crate) fn preview_type(&self, kind: PreviewType) -> &'static str {
        use PreviewType::*;
        let (en, zh) = match kind {
            None => ("", ""),
            Image => ("Image", "图片"),
            Text => ("Text", "文本"),
            Pdf => ("PDF", "PDF"),
            Media => ("Media", "媒体"),
            Folder => ("Folder", "文件夹"),
            HexBinary => ("Hex", "十六进制"),
            Font => ("Font", "字体"),
            Archive => ("Archive", "压缩包"),
            Markdown => ("Markdown", "Markdown"),
            Csv => ("CSV / TSV", "CSV / TSV"),
            Generic => ("File", "文件"),
            Office => ("Office", "Office 文档"),
        };
        if self.zh() {
            zh
        } else {
            en
        }
    }
}

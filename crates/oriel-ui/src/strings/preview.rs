use super::Strings;
use oriel_preview::PreviewType;

impl Strings {
    pub(crate) fn preview_media_loading(&self) -> &'static str {
        if self.zh() {
            "正在打开媒体…"
        } else {
            "Opening media…"
        }
    }

    pub(crate) fn preview_media_error(
        &self,
        problem: crate::window::preview::media_engine::Problem,
    ) -> &'static str {
        use crate::window::preview::media_engine::Problem::*;
        let (zh, en) = match problem {
            Unsupported => (
                "不支持的媒体格式或缺少解码器",
                "Unsupported media or missing codec",
            ),
            AudioDevice => ("音频设备不可用", "Audio device unavailable"),
            File => ("文件无法读取或正被占用", "File unavailable or in use"),
            Empty => ("媒体文件为空", "Media file is empty"),
            Graphics => (
                "视频预览所需的图形设备不可用",
                "Graphics device unavailable for video",
            ),
            Playback => ("无法播放媒体", "Cannot play media"),
        };
        if self.zh() {
            zh
        } else {
            en
        }
    }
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

    pub(crate) fn preview_rows(&self) -> [&'static str; 10] {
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
                "码率",
                "最后提交",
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
                "Bitrate",
                "Last commit",
            ]
        }
    }

    pub(crate) fn preview_truncated(&self) -> &'static str {
        if self.zh() {
            "[预览已截断...]"
        } else {
            "[Preview truncated...]"
        }
    }

    pub(crate) fn preview_hex_empty(&self) -> &'static str {
        if self.zh() {
            "[空文件]"
        } else {
            "[Empty file]"
        }
    }

    pub(crate) fn preview_hex_showing(&self, shown: usize, size: u64) -> String {
        if self.zh() {
            format!("显示{size}字节中的前{shown}字节")
        } else {
            format!("Showing first {shown} bytes of {size} bytes")
        }
    }

    pub(crate) fn preview_archive_cannot_read(&self) -> &'static str {
        if self.zh() {
            "无法读取归档文件"
        } else {
            "Cannot read archive"
        }
    }

    pub(crate) fn preview_archive_error(&self) -> &'static str {
        if self.zh() {
            "无法读取压缩文件"
        } else {
            "Cannot read archive"
        }
    }

    pub(crate) fn preview_archive_encrypted(&self) -> &'static str {
        if self.zh() {
            "压缩文件已加密，无法列出内容"
        } else {
            "Archive is encrypted; contents cannot be listed"
        }
    }

    pub(crate) fn preview_archive_io_error(&self) -> &'static str {
        if self.zh() {
            "读取归档文件错误"
        } else {
            "Error reading archive"
        }
    }

    pub(crate) fn preview_archive_sizes(&self, file_size: u64, original: Option<u64>) -> String {
        let (compressed_label, original_label) = if self.zh() {
            ("压缩大小", "原始大小")
        } else {
            ("Compressed", "Original")
        };
        let compressed = archive_size(file_size);
        let original = original.map_or_else(|| "-".into(), archive_size);
        format!("{compressed_label}  {compressed}\n{original_label}  {original}")
    }

    pub(crate) fn preview_archive(
        &self,
        archive: &oriel_preview::archive::Archive,
        file_size: u64,
    ) -> String {
        use std::fmt::Write;
        let files = grouped(archive.files);
        let folders = grouped(archive.folders);
        let ratio = if file_size > 0 && file_size < archive.original {
            let ratio = (1.0 - file_size as f64 / archive.original as f64) * 100.0;
            format!("{ratio:.1}%")
        } else {
            "-".into()
        };
        let stats = if self.zh() {
            format!("{files}个文件、{folders}个文件夹")
        } else {
            format!("{files} files, {folders} folders")
        };
        let mut text = format!(
            "{stats}  {ratio}\n{}",
            self.preview_archive_sizes(file_size, Some(archive.original))
        );
        for row in &archive.rows {
            text.push('\n');
            if row.depth > 0 {
                text.push_str("└ ");
            }
            let name = row.name.replace(['\r', '\n'], " ");
            if let Some(count) = row.children {
                let _ = write!(text, "📁 {name}  ({count})");
            } else {
                let _ = write!(text, "📄 {name}  {}", archive_size(row.size));
            }
        }
        let remaining = archive.files + archive.folders - archive.rows.len();
        if remaining > 0 {
            let remaining = grouped(remaining);
            if self.zh() {
                let _ = write!(text, "\n… +{remaining}个");
            } else {
                let _ = write!(text, "\n… +{remaining} more");
            }
        }
        text
    }

    /// Image viewer "fit to the area" button (spec 08 §5.6 适应窗口).
    pub(crate) fn preview_zoom_fit(&self) -> &'static str {
        if self.zh() {
            "适应"
        } else {
            "Fit"
        }
    }

    /// Font card note when the file could not be loaded privately (08 #19 fix).
    pub(crate) fn preview_font_fallback(&self) -> &'static str {
        if self.zh() {
            "无法加载此字体文件，以下用系统字体显示。"
        } else {
            "This font file could not be loaded; samples use the system font."
        }
    }

    pub(crate) fn preview_hash_calculating(&self) -> &'static str {
        if self.zh() {
            "计算中..."
        } else {
            "Calculating..."
        }
    }

    /// Quick Look action tooltips (08 §9.5): rotate, save rotation, copy text, copy path,
    /// open, open with, properties, open in new tab, open terminal.
    pub(crate) fn quick_look_tips(&self) -> [&'static str; 11] {
        if self.zh() {
            [
                "旋转",
                "保存旋转",
                "复制文本",
                "复制路径",
                "用默认程序打开",
                "打开方式",
                "属性",
                "在新标签页打开",
                "打开终端",
                "解压到此处",
                "解压到文件夹…",
            ]
        } else {
            [
                "Rotate",
                "Save rotation",
                "Copy text",
                "Copy path",
                "Open",
                "Open with",
                "Properties",
                "Open in new tab",
                "Open terminal",
                "Extract here",
                "Extract to folder…",
            ]
        }
    }

    /// Quick Look toasts: rotation saved, rotation failed, text copied, path copied, copy failed.
    pub(crate) fn quick_look_toasts(&self) -> [&'static str; 5] {
        if self.zh() {
            [
                "旋转已保存",
                "保存旋转失败",
                "已复制文本",
                "已复制路径",
                "复制失败",
            ]
        } else {
            [
                "Rotation saved",
                "Could not save the rotation",
                "Text copied",
                "Path copied",
                "Copy failed",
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

fn grouped(value: usize) -> String {
    let digits = value.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.bytes().enumerate() {
        if i != 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(char::from(digit));
    }
    text
}

fn archive_size(bytes: u64) -> String {
    for (size, unit) in [(1 << 30, "GB"), (1 << 20, "MB"), (1 << 10, "KB")] {
        if bytes >= size {
            return format!("{:.1} {unit}", bytes as f64 / size as f64);
        }
    }
    format!("{bytes} B")
}

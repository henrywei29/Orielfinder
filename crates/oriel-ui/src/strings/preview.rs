use super::{Key, Strings};
use oriel_preview::PreviewType;

impl Strings {
    pub(crate) fn preview_archive_error(&self) -> &'static str {
        self.t(Key::Preview_ArchiveError)
    }
    pub(crate) fn preview_archive_encrypted(&self) -> &'static str {
        self.t(Key::Ui_preview_preview_archive_encrypted_1)
    }
    pub(crate) fn preview_archive_io_error(&self) -> &'static str {
        self.t(Key::Preview_ErrorReadingArchive)
    }
    pub(crate) fn preview_media_loading(&self) -> &'static str {
        self.t(Key::Ui_preview_preview_media_loading_1)
    }

    pub(crate) fn preview_media_error(
        &self,
        problem: crate::window::preview::media_engine::Problem,
    ) -> &'static str {
        use crate::window::preview::media_engine::Problem::*;
        match problem {
            MissingComponents => self.t(Key::Text_MissingMediaComponents),
            Unsupported => self.t(Key::Text_UnsupportedMediaOrMissingCodec),
            AudioDevice => self.t(Key::Text_AudioDeviceUnavailable),
            File => self.t(Key::Text_FileUnavailableOrInUse),
            Empty => self.t(Key::Text_MediaFileIsEmpty),
            Graphics => self.t(Key::Text_GraphicsDeviceUnavailableForVideo),
            Playback => self.t(Key::Text_CannotPlayMedia),
        }
    }
    pub(crate) fn preview_toggle(&self) -> &'static str {
        self.t(Key::Ui_preview_preview_toggle_1)
    }

    pub(crate) fn preview_empty(&self) -> &'static str {
        self.t(Key::Ui_preview_preview_empty_1)
    }

    pub(crate) fn preview_copy(&self) -> &'static str {
        self.t(Key::Copy)
    }

    pub(crate) fn preview_item_count(&self, count: usize) -> String {
        self.count(
            Key::Text_Item,
            Key::FolderItemCount_Few,
            Key::FolderItemCount,
            count as u64,
            &count,
        )
    }

    pub(crate) fn preview_rows(&self) -> [&'static str; 10] {
        {
            [
                self.t(Key::Type),
                self.t(Key::Size),
                self.t(Key::Ui_preview_preview_rows_1),
                self.t(Key::Ui_preview_preview_rows_2),
                self.t(Key::Preview_Resolution),
                self.t(Key::Preview_Duration),
                self.t(Key::Preview_Artist),
                self.t(Key::Preview_Album),
                self.t(Key::Ui_preview_preview_rows_3),
                self.t(Key::Ui_preview_preview_rows_4),
            ]
        }
    }

    pub(crate) fn preview_truncated(&self) -> &'static str {
        self.t(Key::Preview_Truncated)
    }

    pub(crate) fn preview_hex_empty(&self) -> &'static str {
        self.t(Key::Preview_EmptyFile)
    }

    pub(crate) fn preview_hex_showing(&self, shown: usize, size: u64) -> String {
        self.fmt(Key::Preview_BytesShowing, &[&(shown), &(size)])
    }

    pub(crate) fn preview_archive_sizes(&self, file_size: u64, original: Option<u64>) -> String {
        let (compressed_label, original_label) = {
            (
                self.t(Key::Preview_Compressed),
                self.t(Key::Preview_Original),
            )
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
        let stats = self.fmt(Key::Preview_ArchiveFiles, &[&(files), &(folders)]);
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
            {
                text.push_str(&self.fmt(Key::Ui_mod_flyout_4, &[&remaining]));
            }
        }
        text
    }

    /// Image viewer "fit to the area" button (spec 08 §5.6 适应窗口).
    pub(crate) fn preview_zoom_fit(&self) -> &'static str {
        self.t(Key::Ui_preview_preview_zoom_fit_1)
    }

    /// Font card note when the file could not be loaded privately (08 #19 fix).
    pub(crate) fn preview_font_fallback(&self) -> &'static str {
        self.t(Key::Ui_preview_preview_font_fallback_1)
    }

    pub(crate) fn preview_hash_calculating(&self) -> &'static str {
        self.t(Key::Preview_HashCalculating)
    }

    /// Quick Look action tooltips (08 §9.5): rotate, save rotation, copy text, copy path,
    /// open, open with, properties, open in new tab, open terminal.
    pub(crate) fn quick_look_tips(&self) -> [&'static str; 11] {
        {
            [
                self.t(Key::QuickLook_Rotate),
                self.t(Key::QuickLook_SaveRotation),
                self.t(Key::QuickLook_CopyText),
                self.t(Key::CopyPath),
                self.t(Key::Ui_preview_quick_look_tips_1),
                self.t(Key::Ui_menu_cmd_3),
                self.t(Key::Properties),
                self.t(Key::Ui_preview_quick_look_tips_2),
                self.t(Key::OpenTerminal),
                self.t(Key::ExtractHere),
                self.t(Key::Ui_menu_cmd_7),
            ]
        }
    }

    /// Quick Look toasts: rotation saved, rotation failed, text copied, path copied, copy failed.
    pub(crate) fn quick_look_toasts(&self) -> [&'static str; 5] {
        {
            [
                self.t(Key::Ui_preview_quick_look_toasts_1),
                self.t(Key::Ui_preview_quick_look_toasts_2),
                self.t(Key::Ui_preview_quick_look_toasts_3),
                self.t(Key::Ui_menu_plain_path_copied_1),
                self.t(Key::Ui_preview_quick_look_toasts_4),
            ]
        }
    }

    pub(crate) fn preview_type(&self, kind: PreviewType) -> &'static str {
        use PreviewType::*;
        match kind {
            None => "",
            Image => self.t(Key::Text_Image),
            Text => self.t(Key::Text_Text_2),
            Pdf => self.t(Key::Text_Pdf),
            Media => self.t(Key::Text_Media),
            Folder => self.t(Key::FileType_Folder),
            HexBinary => self.t(Key::Text_Hex),
            Font => self.t(Key::Settings_Font),
            Archive => self.t(Key::Text_Archive),
            Markdown => self.t(Key::Text_Markdown),
            Csv => self.t(Key::Text_CsvTsv),
            Generic => self.t(Key::FileType_File),
            Office => self.t(Key::Text_Office),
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
    for (size, unit) in [
        (1 << 30, Key::Unit_GB),
        (1 << 20, Key::Unit_MB),
        (1 << 10, Key::Unit_KB),
    ] {
        if bytes >= size {
            return format!(
                "{:.1} {}",
                bytes as f64 / size as f64,
                oriel_core::catalogue::current(unit)
            );
        }
    }
    format!("{bytes} {}", oriel_core::catalogue::current(Key::Unit_B))
}

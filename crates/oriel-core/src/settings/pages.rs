//! Typed readers shared by the three settings pages and their feature consumers.
use super::Settings;

impl Settings {
    pub fn preview_zoom_modifier(&self) -> u8 {
        self.get_i64("PreviewZoomModifier").unwrap_or(0) as u8
    }
    pub fn miller_folder_open_alignment(&self) -> u8 {
        self.get_i64("millerFolderOpenAlignment").unwrap_or(2) as u8
    }
    pub fn undo_history_size(&self) -> usize {
        self.get_i64("UndoHistorySize").unwrap_or(50) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_mode::{ViewMode, ViewPrefs};

    #[test]
    fn page_readers_normalize_unknown_values_and_clamp() {
        let mut s = Settings::default();
        for (key, value, expected) in [
            ("UndoHistorySize", 12, 50),
            ("UndoHistorySize", 100, 100),
            ("ZipLegacyCodePage", 123, 0),
            ("ZipLegacyCodePage", 932, 932),
            ("PreviewZoomModifier", -1, 0),
            ("PreviewZoomModifier", 8, 2),
            ("millerFolderOpenAlignment", -1, 0),
            ("millerFolderOpenAlignment", 8, 2),
        ] {
            s.set_json(key, value.into());
            assert_eq!(s.get_i64(key), Some(expected), "{key}");
        }
        assert_eq!(s.preview_zoom_modifier(), 2);
        assert_eq!(s.miller_folder_open_alignment(), 2);
        assert_eq!(s.undo_history_size(), 100);
    }

    #[test]
    fn default_view_maps_ui_list_and_follow_last_without_overriding_memory() {
        let mut s = Settings::default();
        for (value, mode) in [
            (0, ViewMode::MillerColumns),
            (1, ViewMode::Details),
            (2, ViewMode::List),
            (3, ViewMode::IconMedium),
            (4, ViewMode::MillerColumns),
        ] {
            s.set_json("DefaultViewMode", value.into());
            assert_eq!(ViewPrefs::home_fallback(&s), mode);
        }
        s.set_json("lastUsedFolderViewMode", 5.into());
        assert_eq!(ViewPrefs::home_fallback(&s), ViewMode::IconExtraLarge);
        s.set_json("lastUsedFolderViewMode", 9.into());
        assert_eq!(ViewPrefs::home_fallback(&s), ViewMode::MillerColumns);
    }
    #[test]
    fn startup_view_reads_existing_v2_key_before_the_legacy_left_value() {
        let mut s = Settings::default();
        s.set_json("LeftViewMode", 8.into());
        assert_eq!(ViewPrefs::load(&s).mode, ViewMode::List);
        s.set_json("viewMode", 1.into());
        assert_eq!(ViewPrefs::load(&s).mode, ViewMode::Details);
        s.set_json("iconSize", 5.into());
        assert_eq!(ViewPrefs::load(&s).icon_size, ViewMode::IconExtraLarge);
    }

    #[test]
    fn startup_path_validation_preserves_plain_paths_and_refuses_userinfo() {
        for path in [
            r"D:\A folder\ ",
            r"\\server\share",
            "sftp://server:22/a",
            "ftp://host/",
            "smb://host/share",
        ] {
            assert!(super::super::schema::valid_startup_path(path), "{path}");
            let spec = super::super::schema::find("Tab1StartupPath").unwrap();
            assert_eq!(spec.normalize(path.into()), crate::json::Value::from(path));
        }
        for path in [
            "sftp://user:pass@host/a",
            "ftp://user@host/",
            "smb://user@host/share",
            "a\0b",
        ] {
            assert!(!super::super::schema::valid_startup_path(path));
        }
    }
}

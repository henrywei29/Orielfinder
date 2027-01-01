//! Portable configuration, compatible with the legacy backup validator. No startup work.
mod validate;
pub(crate) use validate::validate_imported_workspaces;
pub use validate::{parse, AdjustedPreference, ImportPlan, InvalidReason};

use crate::{
    named_workspaces::NamedWorkspace,
    settings::{
        schema::{self, SettingSpec},
        Settings,
    },
    view_mode::ViewMode,
};
use serde_json::{Map, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

pub const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;
const FORMAT: &str = "OrielFolder Configuration";

#[derive(Clone, Copy)]
enum LegacyType {
    Bool,
    Int,
    Double,
    String,
}
use LegacyType::{Bool, Double, Int, String as Text};

// Taken from the 1.x configuration backup (ConfigurationBackupService.BuildPreferenceTypes),
// so its exported files stay importable. Keep the entire whitelist, including validated-but-ignored dead keys.
static LEGACY_TYPES: &[(&str, LegacyType)] = &[
    ("UseCustomAccent", Bool),
    ("FolderCustomIconsEnabled", Bool),
    ("FolderTagsEnabled", Bool),
    ("ColorLabelsExpanded", Bool),
    ("SkipOfficeTemporaryFilesDuringCopy", Bool),
    ("VerifyAfterCopy", Bool),
    ("AnimationsEnabled", Bool),
    ("ShowHiddenFiles", Bool),
    ("ShowFileExtensions", Bool),
    ("ShowCheckboxes", Bool),
    ("ShowThumbnails", Bool),
    ("UseIsolatedThumbnails", Bool),
    ("EnableQuickLook", Bool),
    ("EnableWasdNavigation", Bool),
    ("ConfirmDelete", Bool),
    ("PreviewShowFolderInfo", Bool),
    ("ShowContextMenu", Bool),
    ("MinimizeToTray", Bool),
    ("RememberWindowPosition", Bool),
    ("ShowFavoritesTree", Bool),
    ("SidebarShowHome", Bool),
    ("SidebarShowFavorites", Bool),
    ("SidebarShowLocalDrives", Bool),
    ("SidebarShowCloud", Bool),
    ("SidebarShowNetwork", Bool),
    ("SidebarShowRecycleBin", Bool),
    ("ShowDeveloperMenu", Bool),
    ("ShowGitIntegration", Bool),
    ("ShowHexPreview", Bool),
    ("ShowFileHash", Bool),
    ("EnableCrashReporting", Bool),
    ("ShowShellExtensions", Bool),
    ("ShowWindowsShellExtras", Bool),
    ("ShowCopilotMenu", Bool),
    ("ExecutableIconsEnabled", Bool),
    ("AutoFitColumnWidth", Bool),
    ("DefaultPreviewEnabled", Bool),
    ("ShelfSaveEnabled", Bool),
    ("ShelfEnabled", Bool),
    ("ListShowSize", Bool),
    ("ListShowDate", Bool),
    ("OnboardingDisabled", Bool),
    ("MillerSortAsc", Bool),
    ("ProductIcon", Text),
    ("Theme", Text),
    ("MillerColumnWidthsJson", Text),
    ("CustomAccentColor", Text),
    ("Density", Text),
    ("FontFamily", Text),
    ("IconPack", Text),
    ("IconFontScale", Text),
    ("MillerClickBehavior", Text),
    ("DefaultTerminal", Text),
    ("Tab1StartupPath", Text),
    ("Tab2StartupPath", Text),
    ("Language", Text),
    ("KeyBindingsJson", Text),
    ("FavoritesOrderJson", Text),
    ("MillerSortBy", Text),
    ("ViewGroupBy", Text),
    ("ExplicitViewGroupBy", Text),
    ("PreviewLabelPresetsJson", Text),
    ("PreviewToolbarOrderJson", Text),
    ("UndoHistorySize", Int),
    ("StartupBehavior", Int),
    ("DefaultViewMode", Int),
    ("LastUsedFolderViewMode", Int),
    ("MillerFolderOpenAlignment", Int),
    ("MultiPaneLayoutMode", Int),
    ("MultiPaneTileArrangement", Int),
    ("Tab1StartupBehavior", Int),
    ("Tab2StartupBehavior", Int),
    ("Tab1StartupViewMode", Int),
    ("Tab2StartupViewMode", Int),
    ("ListColumnWidth", Int),
    ("PreviewZoomModifier", Int),
    ("ZipLegacyCodePage", Int),
    ("CustomSidebarWidth", Double),
];

fn export_name(spec: &SettingSpec) -> (&'static str, Option<LegacyType>) {
    LEGACY_TYPES
        .iter()
        .find(|(key, _)| *key == spec.key || spec.legacy_keys.contains(key))
        .map_or((spec.key, None), |(key, kind)| (*key, Some(*kind)))
}

/// Prepared portable fields. Construct on a worker: schema normalization may
/// parse JSON-valued preferences. `into_document` only moves these owned values.
pub struct ExportSnapshot {
    preferences: Map<String, Value>,
    workspaces: Vec<Value>,
}

impl ExportSnapshot {
    /// Pure preparation on already captured settings/workspace snapshots.
    pub fn prepare(settings: &Settings, workspaces: &[NamedWorkspace]) -> Self {
        let preferences: Map<_, _> = schema::SETTINGS
            .iter()
            .filter(|s| s.backup)
            .map(|spec| {
                let (name, kind) = export_name(spec);
                let mut value = settings
                    .get(spec.key)
                    .unwrap_or_else(|| spec.default_value());
                if matches!(kind, Some(Text)) && !value.is_string() {
                    value = Value::String(
                        value
                            .as_f64()
                            .map_or_else(|| value.to_string(), |n| n.to_string()),
                    );
                }
                (name.into(), value)
            })
            .collect();
        Self {
            preferences,
            workspaces: workspace_values(workspaces),
        }
    }

    /// Cheap UI-thread model construction: no I/O, parsing, validation or serialization.
    pub fn into_document(self) -> Value {
        let mut doc = Map::new();
        doc.insert("format".into(), FORMAT.into());
        doc.insert("version".into(), 1.into());
        doc.insert("preferences".into(), Value::Object(self.preferences));
        doc.insert("workspaces".into(), Value::Array(self.workspaces));
        Value::Object(doc)
    }
}

/// Pure export convenience API. Preparation may parse JSON-valued preferences;
/// UI callers should prepare ExportSnapshot on a worker, then call into_document.
/// write_document performs full validation before a backup can reach disk.
pub fn export_document(settings: &Settings, workspaces: &[NamedWorkspace]) -> Value {
    ExportSnapshot::prepare(settings, workspaces).into_document()
}

pub(crate) fn workspace_values(workspaces: &[NamedWorkspace]) -> Vec<Value> {
    workspaces
        .iter()
        .filter(|w| w.id != "_autosave")
        .map(|w| {
            let mut value = w.to_json();
            if let Some(tabs) = value["tabs"].as_array_mut() {
                for (value, tab) in tabs.iter_mut().zip(&w.session.tabs) {
                    value["path"] = tab.path.as_deref().unwrap_or("").into();
                    // Legacy TabStateDto.IconSize is an enum, while v2 persists pixels.
                    // The extension is ignored by legacy readers and makes v2 round trips lossless.
                    value["iconSize"] = match tab.icon_size {
                        0..=16 => ViewMode::IconSmall,
                        17..=48 => ViewMode::IconMedium,
                        49..=96 => ViewMode::IconLarge,
                        _ => ViewMode::IconExtraLarge,
                    }
                    .value()
                    .into();
                    value["iconPixelSize"] = tab.icon_size.into();
                }
            }
            value
        })
        .collect()
}

/// Worker-only: serialize, self-parse with full validation, then atomically replace.
/// An invalid model never opens the destination or creates a temporary file.
pub fn write_document(path: &Path, doc: &Value) -> io::Result<u64> {
    let bytes = serde_json::to_vec_pretty(doc)?;
    parse(&bytes).map_err(|reason| io::Error::new(io::ErrorKind::InvalidData, reason.kind()))?;
    write_bytes_atomic(path, &bytes)?;
    Ok(bytes.len() as u64)
}

/// Local wall-clock filename; called only when a backup is requested.
pub fn suggested_export_name() -> String {
    format!("OrielFolder-config-{}.json", local_stamp())
}

/// A safety copy lives next to the file being imported, with an independent GUID suffix.
pub fn safety_copy_path(imported: &Path) -> io::Result<PathBuf> {
    Ok(imported.with_file_name(format!(
        "OrielFolder-before-import-{}-{}.json",
        local_stamp(),
        guid8()?
    )))
}

fn local_stamp() -> String {
    // SAFETY: GetLocalTime returns an initialized SYSTEMTIME by value.
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

fn guid8() -> io::Result<String> {
    windows::core::GUID::new()
        .map(|id| format!("{:08x}", id.data1))
        .map_err(io::Error::other)
}

/// Also used for the import and its byte-identical rollback. Own only this unique temp.
pub(crate) fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", guid8()?));
    let temp = path.with_file_name(name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        crate::settings::replace_file(&temp, path)
    })();
    if result.is_err() {
        // Only our create_new file is removed; never remove a pre-existing temp.
        match fs::remove_file(&temp) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_backup_entry_has_one_unique_export_name_and_legacy_type() {
        let doc = export_document(&Settings::default(), &[]);
        let mut names = std::collections::HashSet::new();
        let mut whitelist = std::collections::HashSet::new();
        for (name, _) in LEGACY_TYPES {
            assert!(whitelist.insert(name));
        }
        for spec in schema::SETTINGS.iter().filter(|s| s.backup) {
            let matches = LEGACY_TYPES
                .iter()
                .filter(|(name, _)| *name == spec.key || spec.legacy_keys.contains(name))
                .count();
            assert!(matches <= 1, "ambiguous export {}", spec.key);
            let (name, kind) = export_name(spec);
            assert!(names.insert(name), "collision {name}");
            let value = &doc["preferences"][name];
            assert!(match kind {
                Some(Bool) => value.is_boolean(),
                Some(Int) => value.as_i64().is_some(),
                Some(Double) => value.as_f64().is_some(),
                Some(Text) => value.is_string(),
                None => !value.is_null(),
            });
        }
        assert_eq!(names.len(), doc["preferences"].as_object().unwrap().len());
        parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
    }
    #[test]
    fn backup_names_use_local_stamp_guid8_and_import_directory() {
        let name = suggested_export_name();
        assert!(name.starts_with("OrielFolder-config-"));
        assert_eq!(name.len(), "OrielFolder-config-yyyyMMdd-HHmmss.json".len());
        let file = Path::new(r"C:\Example\backup.json");
        let first = safety_copy_path(file).unwrap();
        let second = safety_copy_path(file).unwrap();
        assert_eq!(first.parent(), file.parent());
        assert_ne!(first, second);
        let name = first.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("OrielFolder-before-import-"));
        let suffix = name
            .strip_suffix(".json")
            .unwrap()
            .rsplit('-')
            .next()
            .unwrap();
        assert_eq!(suffix.len(), 8);
        assert!(suffix.bytes().all(|c| c.is_ascii_hexdigit()));
    }
}

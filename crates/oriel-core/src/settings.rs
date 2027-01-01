//! Versioned JSON, unknown-key preservation, atomic Windows replacement and DIP placement.
mod changes;
mod import;
mod index_paths;
mod pages;
mod recovery;
pub mod schema;
use crate::{
    custom_action::{actions_from_json, CustomAction},
    custom_command::{commands_from_json, usual_commands, CustomCommand},
    language::Lang,
    search_filter::{filters_from_json, SearchFilter},
    web_search::{searches_from_json, usual_searches, WebSearch},
};
pub use changes::ChangeRecord;
pub use import::{ImportAttempt, ImportOutcome, ImportPreview};
pub use index_paths::{index_folders, is_network_folder, valid_index_path, IndexFolders};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{
            ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, ERROR_UNABLE_TO_REMOVE_REPLACED, HANDLE,
        },
        Storage::FileSystem::{
            FlushFileBuffers, MoveFileExW, ReplaceFileW, FILE_FLAG_DELETE_ON_CLOSE,
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, REPLACE_FILE_FLAGS,
        },
    },
};

pub const SETTINGS_VERSION: u64 = 1;

pub const KEY_PERSISTENT_INDEX_ENABLED: &str = "PersistentIndexEnabled";
pub const KEY_INDEX_EXTERNAL_DRIVES_ENABLED: &str = "IndexExternalDrivesEnabled";
pub const KEY_INDEX_ROOTS_JSON: &str = "IndexRootsJson";
pub const KEY_INDEX_EXCLUDED_PATHS_JSON: &str = "IndexExcludedPathsJson";
pub const KEY_SEARCH_WINDOW_ENABLED: &str = "SearchWindowEnabled";
pub const KEY_SEARCH_WINDOW_SHORTCUT: &str = "SearchWindowShortcut";
pub const KEY_SEARCH_WINDOW_IGNORE_FULLSCREEN: &str = "SearchWindowIgnoreFullscreen";
pub const KEY_SEARCH_WINDOW_POSITION: &str = "SearchWindowPosition";
pub const KEY_SEARCH_WINDOW_IGNORED_PROGRAMS_JSON: &str = "SearchWindowIgnoredProgramsJson";
pub const KEY_SEARCH_WINDOW_WEB_ENABLED: &str = "SearchWindowWebEnabled";
pub const KEY_SEARCH_WINDOW_SUGGESTIONS: &str = "SearchWindowSuggestions";
pub const KEY_SEARCH_WINDOW_WEB_JSON: &str = "SearchWindowWebJson";
pub const KEY_SEARCH_WINDOW_COMMANDS_JSON: &str = "SearchWindowCommandsJson";
pub const KEY_SEARCH_WINDOW_ACTIONS_JSON: &str = "SearchWindowActionsJson";
pub const KEY_DOWNLOAD_RULES_JSON: &str = "DownloadRulesJson";
pub const KEY_DOWNLOAD_RULES_ENABLED: &str = "DownloadRulesEnabled";
pub const KEY_DOWNLOAD_TAKEOVER: &str = "DownloadTakeover";
pub const KEY_DOWNLOAD_EXCLUDED_JSON: &str = "DownloadTakeoverExcludedJson";
pub const KEY_SEARCH_FILTERS_JSON: &str = "SearchFiltersJson";

impl Settings {
    pub fn zip_legacy_code_page(&self) -> u32 {
        oriel_archive::normalize_zip_code_page(
            self.json(KEY_ZIP_LEGACY_CODE_PAGE)
                .and_then(Value::as_i64)
                .unwrap_or(0),
        )
    }
    pub fn persistent_index_enabled(&self) -> bool {
        self.bool_value(KEY_PERSISTENT_INDEX_ENABLED)
            .unwrap_or(true)
    }
    pub fn index_external_drives_enabled(&self) -> bool {
        self.bool_value(KEY_INDEX_EXTERNAL_DRIVES_ENABLED)
            .unwrap_or(true)
    }
    pub fn search_window_enabled(&self) -> bool {
        self.bool_value(KEY_SEARCH_WINDOW_ENABLED).unwrap_or(false)
    }
    pub fn search_window_shortcut(&self) -> &str {
        self.string_value(KEY_SEARCH_WINDOW_SHORTCUT)
            .unwrap_or("DoubleCtrl")
    }
    pub fn search_window_ignore_fullscreen(&self) -> bool {
        self.bool_value(KEY_SEARCH_WINDOW_IGNORE_FULLSCREEN)
            .unwrap_or(true)
    }
    pub fn search_window_position(&self) -> Option<[f64; 2]> {
        schema::search_position(self.json(KEY_SEARCH_WINDOW_POSITION)?)
    }
    pub fn search_window_ignored_programs(&self) -> Vec<String> {
        self.json(KEY_SEARCH_WINDOW_IGNORED_PROGRAMS_JSON)
            .and_then(schema::ignored_programs)
            .unwrap_or_default()
    }
    fn change_ignored_program(&mut self, path: &Path, add: bool) {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return;
        };
        if !executable_name(name) {
            return;
        }
        let mut programs = self.search_window_ignored_programs();
        let lower = name.to_lowercase();
        let found = programs
            .iter()
            .position(|item| item.to_lowercase() == lower);
        match (add, found) {
            (true, None) => programs.push(name.to_owned()),
            (false, Some(index)) => {
                programs.remove(index);
            }
            _ => return,
        }
        self.set_json(
            KEY_SEARCH_WINDOW_IGNORED_PROGRAMS_JSON,
            Value::String(Value::from(programs).to_string()),
        );
    }
    pub fn search_window_web_enabled(&self) -> bool {
        self.bool_value(KEY_SEARCH_WINDOW_WEB_ENABLED)
            .unwrap_or(true)
    }
    pub fn search_window_suggestions_enabled(&self) -> bool {
        self.bool_value(KEY_SEARCH_WINDOW_SUGGESTIONS)
            .unwrap_or(true)
    }
    /// All of them, no matter whether they are switched on.
    pub fn web_searches(&self, language: Lang) -> Vec<WebSearch> {
        self.string_value(KEY_SEARCH_WINDOW_WEB_JSON)
            .and_then(searches_from_json)
            .unwrap_or_else(|| usual_searches(language))
    }
    pub fn custom_commands(&self) -> Vec<CustomCommand> {
        self.string_value(KEY_SEARCH_WINDOW_COMMANDS_JSON)
            .and_then(commands_from_json)
            .unwrap_or_else(usual_commands)
    }
    /// There are none until the user adds some.
    pub fn custom_actions(&self) -> Vec<CustomAction> {
        self.string_value(KEY_SEARCH_WINDOW_ACTIONS_JSON)
            .and_then(actions_from_json)
            .unwrap_or_default()
    }

    pub fn download_rules(&self) -> crate::download_rules::Rules {
        crate::download_rules::Rules::from_json(
            self.string_value(KEY_DOWNLOAD_RULES_JSON)
                .unwrap_or_default(),
        )
    }

    pub fn download_excluded_sites(&self) -> crate::download_rules::ExcludedSites {
        self.json(KEY_DOWNLOAD_EXCLUDED_JSON)
            .map(crate::download_rules::ExcludedSites::from_value)
            .unwrap_or_default()
    }

    pub fn search_filters(&self) -> Vec<SearchFilter> {
        self.string_value(KEY_SEARCH_FILTERS_JSON)
            .and_then(filters_from_json)
            .unwrap_or_default()
    }
    fn index_paths(&self, key: &str) -> Option<Vec<PathBuf>> {
        let parsed;
        let mut value = self.json(key)?;
        if let Some(text) = value.as_str() {
            parsed = serde_json::from_str(text).ok()?;
            value = &parsed;
        }
        value
            .as_array()?
            .iter()
            .map(|v| {
                let s = v.as_str()?.trim();
                (!s.is_empty() && !s.contains('\0')).then(|| Path::new(s).components().collect())
            })
            .collect()
    }
    pub fn index_roots(&self) -> Option<Vec<PathBuf>> {
        self.index_paths(KEY_INDEX_ROOTS_JSON)
    }
    pub fn index_excluded_paths(&self) -> Vec<PathBuf> {
        self.index_paths(KEY_INDEX_EXCLUDED_PATHS_JSON)
            .unwrap_or_default()
    }
}
fn executable_name(name: &str) -> bool {
    !name.contains(['/', '\\', ':', '\0', '*', '?', '"', '<', '>', '|'])
        && Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

pub fn parse_env_index_roots(raw: &str) -> Vec<PathBuf> {
    raw.split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .collect()
}
pub fn effective_index_roots(settings: &Settings) -> Option<Vec<PathBuf>> {
    #[cfg(not(feature = "release"))]
    if let Ok(raw) = std::env::var("ORIEL_INDEX_ROOTS") {
        return Some(parse_env_index_roots(&raw));
    }
    // An empty list stays behind when the user removes the last folder.
    settings.index_roots().filter(|paths| !paths.is_empty())
}

pub fn uses_default_index_scope(settings: &Settings) -> bool {
    let folders = index_folders(effective_index_roots(settings));
    folders.local.is_none()
}

#[cfg(test)]
mod index_settings_tests {
    use super::*;
    #[test]
    fn network_only_keeps_automatic_local_drives() {
        let mut settings = Settings::default();
        settings.set_json(KEY_INDEX_ROOTS_JSON, serde_json::json!([r"\\localhost\D$"]));
        if effective_index_roots(&settings) == settings.index_roots() {
            assert!(uses_default_index_scope(&settings));
        }
    }

    #[test]
    fn removing_the_final_share_keeps_the_local_index() {
        let mut settings = Settings::default();
        settings.set_string(KEY_INDEX_ROOTS_JSON, "[]");
        assert_eq!(
            effective_index_roots(&settings),
            effective_index_roots(&Settings::default())
        );
    }

    #[test]
    fn effective_roots_use_dev_override_and_release_settings() {
        let mut s = Settings::default();
        s.set_json(KEY_INDEX_ROOTS_JSON, serde_json::json!(["D:/settings"]));
        if let Ok(mode) = std::env::var("ORIEL_TEST_INDEX_ENV_CASE") {
            let expected = if mode == "override" && !cfg!(feature = "release") {
                vec![PathBuf::from("D:/env"), PathBuf::from("E:/env")]
            } else {
                s.index_roots().unwrap()
            };
            assert_eq!(effective_index_roots(&s), Some(expected));
            assert!(!uses_default_index_scope(&s));
            assert_eq!(
                uses_default_index_scope(&Settings::default()),
                mode == "absent" || cfg!(feature = "release")
            );
            return;
        }
        for mode in ["absent", "override"] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["--exact","settings::index_settings_tests::effective_roots_use_dev_override_and_release_settings"])
                .env("ORIEL_TEST_INDEX_ENV_CASE",mode).env_remove("ORIEL_INDEX_ROOTS");
            if mode == "override" {
                child.env("ORIEL_INDEX_ROOTS", " D:/env ; E:/env ");
            }
            assert!(child.status().unwrap().success());
        }
    }
    #[test]
    fn automatic_external_indexing_defaults_on_and_can_be_disabled() {
        let mut settings = Settings::default();
        assert!(settings.index_external_drives_enabled());
        assert_eq!(
            settings.get(KEY_INDEX_EXTERNAL_DRIVES_ENABLED),
            Some(true.into())
        );
        settings.set_json(KEY_INDEX_EXTERNAL_DRIVES_ENABLED, false.into());
        assert!(!settings.index_external_drives_enabled());
    }

    #[test]
    fn settings_and_override_path_lists() {
        let mut s = Settings::default();
        assert!(s.persistent_index_enabled());
        assert_eq!(s.index_roots(), None);
        assert!(s.index_excluded_paths().is_empty());
        s.set_json(KEY_PERSISTENT_INDEX_ENABLED, false.into());
        s.set_json(KEY_INDEX_ROOTS_JSON, serde_json::json!(["D:/tree"]));
        s.set_string(KEY_INDEX_EXCLUDED_PATHS_JSON, r#"[" D:/tree/./skip "]"#);
        assert!(!s.persistent_index_enabled());
        assert_eq!(s.index_roots(), Some(vec![PathBuf::from("D:/tree")]));
        assert_eq!(s.index_excluded_paths(), [PathBuf::from("D:/tree/skip")]);
        for value in [
            serde_json::json!([""]),
            serde_json::json!([3]),
            "broken".into(),
        ] {
            s.set_json(KEY_INDEX_ROOTS_JSON, value);
            assert!(s.index_roots().is_none());
        }
        assert_eq!(
            parse_env_index_roots(" D:/a; ; E:/b;"),
            [PathBuf::from("D:/a"), PathBuf::from("E:/b")]
        );
    }
}

/// LRU pairs [normalised query, corpus-relative path], oldest first; at most 256.
pub const SEARCH_PICKS_JSON: &str = "SearchPicksJson";
pub const SEARCH_WINDOW_PICKS_JSON: &str = "SearchWindowPicksJson";
pub fn decode_search_picks(json: &str) -> Vec<(String, String)> {
    serde_json::from_str::<Vec<(String, String)>>(json)
        .unwrap_or_default()
        .into_iter()
        .filter(|(query, path)| !query.is_empty() && !path.is_empty())
        .rev()
        .take(256)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

#[cfg(test)]
#[test]
fn zip_code_page_store_round_trip() {
    let dir = crate::test_root::TestDir::new("m82-settings", "zip");
    let path = dir.path().join("settings.json");
    let mut settings = Settings::default();
    for cp in [0, 949, 936, 950, 932, 1252, -1, 437, 65001] {
        settings.set_json(KEY_ZIP_LEGACY_CODE_PAGE, cp.into());
        assert_eq!(
            settings.zip_legacy_code_page(),
            if matches!(cp, 949 | 936 | 950 | 932 | 1252) {
                cp as u32
            } else {
                0
            }
        );
    }
    settings.set_bool("keep", true);
    let store = SettingsStore::new(&settings, path.clone());
    for (raw, effective) in [(936, 936), (999, 0)] {
        assert_eq!(store.set_zip_legacy_code_page(raw).unwrap(), effective);
        assert_eq!(store.zip_legacy_code_page(), effective);
        let (loaded, _) = Settings::load(&path).unwrap();
        assert_eq!(loaded.zip_legacy_code_page(), effective);
        assert_eq!(loaded.bool_value("keep"), Some(true));
    }
    fs::remove_file(path).unwrap();
}

#[cfg(test)]
mod favorites_order_tests {
    use super::*;

    #[test]
    fn order_round_trips_without_losing_unrelated_keys() {
        let dir = crate::test_root::TestDir::new("m75-tmp", "favorites");
        let file = dir.path().join("favorites.json");
        let mut settings = Settings::default();
        settings.set_json("unrelated", serde_json::json!({"nested": [1, 2]}));
        let store = SettingsStore::new(&settings, file.clone());
        let paths = [PathBuf::from(r"D:\第二"), PathBuf::from(r"D:\First")];
        store.save_favorites_order(&paths).unwrap();
        let (loaded, warning) = Settings::load(&file).unwrap();
        assert!(warning.is_none());
        assert_eq!(loaded.json("unrelated"), settings.json("unrelated"));
        assert_eq!(
            serde_json::from_str::<Vec<PathBuf>>(
                loaded.string_value("FavoritesOrderJson").unwrap()
            )
            .unwrap(),
            paths
        );
        assert_eq!(SettingsStore::new(&loaded, file).favorites_order(), paths);
        assert_eq!(store.favorites_order(), paths);
    }

    #[test]
    fn failed_load_denies_order_save_and_preserves_file() {
        let dir = crate::test_root::TestDir::new("m75-tmp", "favorites");
        let file = dir.path().join("favorites.json");
        fs::write(&file, b"unread settings").unwrap();
        let (settings, _) = Settings::from_load_result(Err(io::ErrorKind::PermissionDenied.into()));
        let store = SettingsStore::new(&settings, file.clone());
        assert!(!settings.can_save());
        assert_eq!(
            store
                .save_favorites_order(&["folder".into()])
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(store.favorites_order().is_empty());
        assert_eq!(fs::read(file).unwrap(), b"unread settings");
    }
}

#[cfg(test)]
mod search_picks_tests {
    use super::*;
    #[test]
    fn bounded_pick_save_merges_windows_and_preserves_other_settings() {
        let root_guard = oriel_core::test_root::TestDir::new("m74/picks-tests", "picks");
        let root = root_guard.path().to_owned();
        let mut settings = Settings::default();
        settings.set_string("unrelated", "preserve");
        let records: Vec<_> = (0..256)
            .map(|i| (format!("Q{i}"), format!("folder\\{i}.txt")))
            .collect();
        settings.set_string(SEARCH_PICKS_JSON, &serde_json::to_string(&records).unwrap());
        let store = SettingsStore::new(&settings, root.join("settings.json"));
        let other = store.clone();
        store.save_search_pick("FIRST", "a\\report.pdf").unwrap();
        other.save_search_pick("SECOND", "report.pdf").unwrap();
        let saved = store.snapshot();
        let records = decode_search_picks(saved.string_value(SEARCH_PICKS_JSON).unwrap());
        assert_eq!(records.len(), 256);
        assert_eq!(records[254], ("FIRST".into(), "a\\report.pdf".into()));
        assert_eq!(records[255], ("SECOND".into(), "report.pdf".into()));
        assert_eq!(saved.string_value("unrelated"), Some("preserve"));
        assert!(decode_search_picks("broken").is_empty());
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub maximized: bool,
}

impl Placement {
    pub fn clamp(self, work: [f64; 4]) -> Self {
        let finite = |v: f64, fallback| if v.is_finite() { v } else { fallback };
        let width = finite(self.width, 1120.0)
            .max(320.0)
            .min((work[2] - work[0]).max(1.0));
        let height = finite(self.height, 740.0)
            .max(200.0)
            .min((work[3] - work[1]).max(1.0));
        Self {
            x: finite(self.x, work[0]).clamp(work[0], work[2] - width),
            y: finite(self.y, work[1]).clamp(work[1], work[3] - height),
            width,
            height,
            maximized: self.maximized,
        }
    }
}

const MILLER_WIDTHS: &str = "millerColumnWidthsJson";

#[derive(Default, PartialEq)]
pub struct MillerWidths(BTreeMap<String, f32>);

impl MillerWidths {
    fn key(path: &Path) -> Option<String> {
        Some(
            path.to_str()?
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_lowercase(),
        )
    }

    pub fn get(&self, path: &Path) -> Option<f32> {
        self.0.get(&Self::key(path)?).copied()
    }

    pub fn set(&mut self, path: &Path, width: f32) {
        if let Some(key) = Self::key(path).filter(|_| (120.0..=600.0).contains(&width)) {
            self.0.insert(key, width);
        }
    }
}

#[derive(Clone)]
pub struct Settings {
    values: Map<String, Value>,
    applied_generation: u64,
    save_allowed: bool,
    // All window snapshots and the lazy writer share a single pending backup.
    newer: Option<Arc<Mutex<Option<u64>>>>,
    /// The values this snapshot started from (load / last merge): a merge
    /// writes only the keys that differ from it (M5.3, several windows).
    base: Map<String, Value>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            values: Map::new(),
            applied_generation: 0,
            save_allowed: true,
            newer: None,
            base: Map::new(),
        }
    }
}

/// Process-wide settings (M5.3 decision 1): one `settings.json` shared by every
/// window thread. Each window works on its own snapshot and saves through
/// [`SettingsStore::save_merged`], which merges only the keys that window
/// changed (one level into objects) under the lock and writes atomically.
#[derive(Clone)]
pub struct SettingsStore {
    inner: Arc<Mutex<Settings>>,
    io_lock: Arc<Mutex<()>>,
    changes: Arc<Mutex<changes::Changes>>,
    recent: Arc<Mutex<RecentFolders>>,
    named_workspaces: Arc<crate::named_workspaces::NamedWorkspaceStore>,
    path: PathBuf,
}

pub const KEY_ZIP_LEGACY_CODE_PAGE: &str = "ZipLegacyCodePage";
pub const KEY_SHELF_ENABLED: &str = "ShelfEnabled";
pub const KEY_SHELF_SAVE_ENABLED: &str = "ShelfSaveEnabled";
pub const KEY_SHELF_AUTO_COLLAPSE: &str = "ShelfAutoCollapse";
pub const KEY_SHELF_ITEMS_JSON: &str = "ShelfItemsJson";
pub const KEY_ANIMATIONS_ENABLED: &str = "AnimationsEnabled";
pub const KEY_ANIMATIONS_ENABLED_LEGACY: &str = "animationsEnabled";
pub const KEY_BINDINGS_JSON: &str = "KeyBindingsJson";
pub const KEY_RECENT_COMMAND_IDS: &str = "RecentCommandIds";
pub const MAX_RECENT_COMMAND_IDS: usize = 8;

/// Decodes `|`-delimited command IDs in MRU-first order, skipping empties,
/// deduplicating while preserving first occurrence, and capping at 8 entries.
pub fn decode_recent_command_ids(raw: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(MAX_RECENT_COMMAND_IDS);
    for id in raw.split('|').map(str::trim).filter(|s| !s.is_empty()) {
        if !out.iter().any(|existing| existing == id) {
            out.push(id.to_owned());
            if out.len() == MAX_RECENT_COMMAND_IDS {
                break;
            }
        }
    }
    out
}

/// Inserts `id` at the front of the `|`-delimited MRU list, deduplicates, and caps at 8.
pub fn record_recent_command_id(raw: &str, id: &str) -> String {
    let id = id.trim();
    if id.is_empty() {
        return decode_recent_command_ids(raw).join("|");
    }
    let mut entries = decode_recent_command_ids(raw);
    entries.retain(|existing| existing != id);
    entries.insert(0, id.to_owned());
    entries.truncate(MAX_RECENT_COMMAND_IDS);
    entries.join("|")
}

pub mod key_bindings_json {
    use serde_json::Value;
    use std::io;

    pub fn decode(json: &str) -> io::Result<Vec<(String, Vec<String>)>> {
        if json.is_empty() {
            return Ok(Vec::new());
        }
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid shortcut overrides");
        let doc: Value = serde_json::from_str(json)?;
        if doc.get("version").and_then(Value::as_u64) != Some(1) {
            return Err(invalid());
        }
        doc.get("overrides")
            .and_then(Value::as_array)
            .ok_or_else(invalid)?
            .iter()
            .map(|row| {
                let id = row
                    .get("command")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let keys = match row.get("keys") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(Value::Array(keys)) => keys
                        .iter()
                        .map(|key| key.as_str().map(str::to_owned).ok_or_else(invalid))
                        .collect::<io::Result<_>>()?,
                    _ => return Err(invalid()),
                };
                Ok((id.into(), keys))
            })
            .collect()
    }

    pub fn encode(overrides: &[(&str, Vec<String>)]) -> String {
        if overrides.is_empty() {
            return String::new();
        }
        let rows: Vec<_> = overrides
            .iter()
            .map(|(id, keys)| {
                format!(
                    "{{\"command\":{},\"keys\":{}}}",
                    Value::from(*id),
                    Value::from(keys.clone()),
                )
            })
            .collect();
        format!("{{\"version\":1,\"overrides\":[{}]}}", rows.join(","))
    }
}

mod recent;
pub use recent::{RecentItem, RecentItems, RECENT_ITEMS};
pub const RECENT_FOLDERS: &str = "RecentFoldersJson";

#[derive(Default)]
struct RecentFolders {
    history: RecentItems,
    entries: Vec<String>,
    generation: u64,
    listeners: Vec<Arc<mpsc::SyncSender<()>>>,
}

impl RecentFolders {
    fn valid(path: &str) -> bool {
        if crate::location::VirtualLocation::parse(path).is_some()
            || path
                .get(..9)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("labels://"))
        {
            return false;
        }
        let path = Path::new(path);
        path.as_os_str().len() > 3
            && path.is_absolute()
            && path.parent().is_some_and(|parent| parent != Path::new(""))
    }

    fn key(path: &str) -> String {
        path.trim_end_matches(['\\', '/'])
            .replace('/', "\\")
            .to_lowercase()
    }

    fn load(value: Option<&Value>, items: Option<&Value>) -> Self {
        let mut recent = Self::default();
        let legacy = value
            .and_then(Value::as_str)
            .and_then(|text| serde_json::from_str::<Value>(text).ok());
        if let Some(entries) = legacy.as_ref().or(value).and_then(Value::as_array) {
            for path in entries
                .iter()
                .filter_map(Value::as_str)
                .filter(|p| Self::valid(p))
            {
                let key = Self::key(path);
                if recent.entries.iter().all(|entry| Self::key(entry) != key) {
                    recent.entries.push(path.into());
                    if recent.entries.len() == 20 {
                        break;
                    }
                }
            }
        }
        recent.history = RecentItems::load(items, &recent.entries);
        recent
    }
}

impl SettingsStore {
    pub fn zip_legacy_code_page(&self) -> u32 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .zip_legacy_code_page()
    }
    pub fn set_zip_legacy_code_page(&self, cp: u32) -> io::Result<u32> {
        let cp = oriel_archive::normalize_zip_code_page(cp.into());
        self.set(KEY_ZIP_LEGACY_CODE_PAGE, cp.into())?;
        self.flush_current()?;
        Ok(cp)
    }
    pub fn new(settings: &Settings, path: PathBuf) -> Self {
        let mut shared = settings.clone();
        shared.base = shared.values.clone();
        Self {
            inner: Arc::new(Mutex::new(shared)),
            io_lock: Arc::default(),
            changes: Arc::default(),
            recent: Arc::new(Mutex::new(RecentFolders::load(
                settings.json(RECENT_FOLDERS),
                settings.json(RECENT_ITEMS),
            ))),
            named_workspaces: Arc::new(crate::named_workspaces::NamedWorkspaceStore::new(
                path.parent().unwrap_or_else(|| Path::new("")),
            )),
            path,
        }
    }

    pub fn named_workspaces(&self) -> Arc<crate::named_workspaces::NamedWorkspaceStore> {
        self.named_workspaces.clone()
    }

    pub fn recent_folders(&self) -> Vec<PathBuf> {
        let recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        recent.entries.iter().map(PathBuf::from).collect()
    }

    pub fn recent_folders_generation(&self) -> u64 {
        self.recent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generation
    }

    /// Coalesced wake-up. Read the generation and current list after receiving.
    pub fn subscribe_recent_folders(&self) -> mpsc::Receiver<()> {
        self.subscribe_recent_folders_with_trigger().1
    }

    /// The sender can also wake this subscriber for an explicit rebuild.
    pub fn subscribe_recent_folders_with_trigger(
        &self,
    ) -> (mpsc::SyncSender<()>, mpsc::Receiver<()>) {
        let (tx, rx) = mpsc::sync_channel(1);
        self.recent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .listeners
            .push(Arc::new(tx.clone()));
        (tx, rx)
    }

    /// Called for a successful folder listing. No disk I/O or blocking send.
    pub fn note_recent_folder(&self, path: &Path) -> Option<usize> {
        let path = path.to_str().filter(|p| RecentFolders::valid(p))?;
        let key = RecentFolders::key(path);
        self.update_recent(|recent| {
            recent.history.note(path, true);
            let entries = &mut recent.entries;
            if entries.first().is_some_and(|entry| entry == path) {
                return false;
            }
            entries.retain(|entry| RecentFolders::key(entry) != key);
            entries.insert(0, path.into());
            entries.truncate(20);
            true
        })
    }

    pub fn remove_recent_folder(&self, path: &Path) -> bool {
        let Some(path) = path.to_str() else {
            return false;
        };
        let key = RecentFolders::key(path);
        self.update_recent(|recent| {
            let entries = &mut recent.entries;
            let before = entries.len();
            entries.retain(|entry| RecentFolders::key(entry) != key);
            if before == entries.len() {
                return false;
            }
            recent.history.hide(path);
            true
        })
        .is_some()
    }

    pub fn clear_recent_folders(&self) -> bool {
        self.update_recent(|recent| {
            if recent.entries.is_empty() {
                return false;
            }
            recent.entries.clear();
            recent.history.clear();
            true
        })
        .is_some()
    }

    fn update_recent(&self, change: impl FnOnce(&mut RecentFolders) -> bool) -> Option<usize> {
        let (count, listeners) = {
            let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
            if !change(&mut recent) {
                return None;
            }
            recent.generation += 1;
            (recent.entries.len(), recent.listeners.clone())
        };
        for sender in listeners {
            if let Err(mpsc::TrySendError::Disconnected(())) = sender.try_send(()) {
                self.recent
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .listeners
                    .retain(|listener| !Arc::ptr_eq(listener, &sender));
            }
        }
        Some(count)
    }
    pub fn explorer_takeover(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .bool_value("ExplorerTakeover")
            .unwrap_or(false)
    }
    pub fn minimize_to_tray(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .bool_value("MinimizeToTray")
            .unwrap_or(crate::identity::CURRENT.closes_to_tray)
    }

    /// A fresh snapshot for a new window (its base = the store now).
    pub fn snapshot(&self) -> Settings {
        let shared = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = shared.clone();
        s.base = s.values.clone();
        s
    }

    /// Read saved favorite paths in the order selected by the user.
    pub fn favorites_order(&self) -> Vec<PathBuf> {
        let shared = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        serde_json::from_str(shared.string_value("FavoritesOrderJson").unwrap_or("[]"))
            .unwrap_or_default()
    }

    /// Worker-only. Serialize writes with other windows' settings merges.
    pub fn save_favorites_order(&self, paths: &[PathBuf]) -> io::Result<()> {
        if !self.snapshot().can_save() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "settings save disabled after failed load",
            ));
        }
        self.set("FavoritesOrderJson", serde_json::to_string(paths)?.into())?;
        self.flush_current()
    }

    pub fn key_bindings_json(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .string_value(KEY_BINDINGS_JSON)
            .map(str::to_owned)
    }

    /// Publish a shortcut preference against the process-wide settings atomically.
    /// The caller schedules persistence off the UI thread.
    pub fn edit_shortcut_preference<R>(&self, edit: impl FnOnce(&mut Settings) -> R) -> R {
        self.edit_globals(edit).0
    }

    /// Persist just the shortcut overrides. The store changes only on a successful write.
    pub fn save_key_bindings_json(&self, json: &str) -> io::Result<()> {
        if !self.snapshot().can_save() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "settings save disabled after failed load",
            ));
        }
        self.set(KEY_BINDINGS_JSON, json.into())?;
        self.flush_current()
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Worker-only persistence. Merge each pick into the latest shared value so
    /// another window's picks and unrelated settings cannot be overwritten.
    pub fn save_search_pick(&self, query: &str, path: &str) -> io::Result<()> {
        self.save_pick_under(SEARCH_PICKS_JSON, query, path)
    }

    /// Worker-only persistence for picks made inside the global search window.
    pub fn save_search_window_pick(&self, query: &str, path: &str) -> io::Result<()> {
        self.save_pick_under(SEARCH_WINDOW_PICKS_JSON, query, path)
    }

    pub fn set_search_window_position(&self, position: Option<[f64; 2]>) -> io::Result<()> {
        let value = position.map_or_else(|| Value::from(""), |xy| serde_json::json!(xy));
        self.set(KEY_SEARCH_WINDOW_POSITION, value)?;
        Ok(())
    }

    pub fn change_search_window_ignored_program(
        &self,
        path: &Path,
        add: bool,
    ) -> io::Result<Option<ChangeRecord>> {
        self.ensure_open()?;
        // A picker can stay open while another settings window changes the list.
        let (_, change) = self.edit_globals(|settings| settings.change_ignored_program(path, add));
        Ok(change)
    }

    fn save_pick_under(&self, key: &str, query: &str, path: &str) -> io::Result<()> {
        let mut shared = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut entries = decode_search_picks(shared.string_value(key).unwrap_or("[]"));
        entries.retain(|(q, _)| q != query);
        entries.push((query.to_owned(), path.to_owned()));
        if entries.len() > 256 {
            entries.drain(..entries.len() - 256);
        }
        shared.set_string(key, &serde_json::to_string(&entries)?);
        drop(shared);
        self.flush_current()
    }

    /// Reads the current MRU command IDs from the shared in-memory store (zero disk I/O).
    pub fn recent_command_ids(&self) -> Vec<String> {
        let shared = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        decode_recent_command_ids(
            shared
                .string_value(KEY_RECENT_COMMAND_IDS)
                .unwrap_or_default(),
        )
    }

    /// Updates the shared in-memory `RecentCommandIds` under lock without disk I/O.
    /// Returns the encoded string when persistence is allowed.
    pub fn push_recent_command_id(&self, id: &str) -> Option<String> {
        let mut shared = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let current = shared
            .string_value(KEY_RECENT_COMMAND_IDS)
            .unwrap_or_default();
        let next = record_recent_command_id(current, id);
        shared.set_string(KEY_RECENT_COMMAND_IDS, &next);
        shared.can_save().then_some(next)
    }

    /// Worker-only persistence for `RecentCommandIds`; saves the latest shared state atomically.
    pub fn save_recent_command_ids(&self) -> io::Result<()> {
        self.flush_current()
    }
    /// Refresh selected values and their merge base before capturing new
    /// values for keys whose ownership can change between windows.
    pub fn refresh_merge_keys(&self, window: &mut Settings, keys: &[&str]) {
        let shared = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for &key in keys {
            if let Some(value) = shared.values.get(key) {
                window.values.insert(key.into(), value.clone());
                window.base.insert(key.into(), value.clone());
            } else {
                window.values.remove(key);
                window.base.remove(key);
            }
        }
    }

    /// Merge the keys `window` changed since its base (except `skip`) into the
    /// store and write it; afterwards the window sees the other windows' keys.
    pub fn save_merged(&self, window: &mut Settings, skip: &[&str]) -> io::Result<()> {
        self.merge_window(window, skip, true)
    }

    /// Publish an owner's final session before ownership transfers. The process
    /// writer flushes the current shared values, so an old window cannot write
    /// an obsolete session after its successor.
    pub fn publish_merged(&self, window: &mut Settings, skip: &[&str]) -> io::Result<()> {
        self.merge_window(window, skip, false)
    }

    pub fn flush_current(&self) -> io::Result<()> {
        let _disk = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut snapshot = self.inner.lock().unwrap_or_else(|e| e.into_inner()).clone();
        snapshot.save(&self.path)
    }

    /// Final local flush. All clones stop writing before the instance token is released.
    pub fn close(&self) -> io::Result<()> {
        self.close_writer();
        let _disk = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut shared = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let result = if shared.can_save() {
            shared.save(&self.path)
        } else {
            Ok(())
        };
        shared.save_allowed = false;
        drop(shared);
        self.named_workspaces.close();
        result
    }

    fn merge_window(&self, window: &mut Settings, skip: &[&str], write: bool) -> io::Result<()> {
        let mut shared = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if write && (!window.save_allowed || !shared.save_allowed) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "settings save disabled after failed load",
            ));
        }
        let before = shared.clone();
        merge_changes(&mut shared.values, &window.base, &window.values, skip);
        if before.get("iconFontScale") != shared.get("iconFontScale") {
            shared.remove("CustomSidebarWidth");
        }
        for spec in schema::SETTINGS {
            if shared.values.get(spec.key) != before.values.get(spec.key) {
                if let Some(value) = shared.values.get(spec.key).cloned() {
                    shared.values.insert(spec.key.into(), spec.normalize(value));
                }
            }
        }
        {
            let recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
            if recent.history.generation != 0
                || shared.json(RECENT_ITEMS).is_some()
                || !recent.entries.is_empty()
            {
                shared.set_json(RECENT_ITEMS, recent.history.json());
            }
            if recent.generation != 0 || shared.json(RECENT_FOLDERS).is_some() {
                shared.set_json(RECENT_FOLDERS, serde_json::json!(recent.entries));
            }
        }
        // Re-base: keys this window skipped keep their local value.
        let mut next = shared.values.clone();
        for key in skip {
            match window.values.get(*key) {
                Some(v) => next.insert((*key).into(), v.clone()),
                None => next.remove(*key),
            };
        }
        window.base = shared.values.clone();
        window.values = next;
        let after = shared.clone();
        drop(shared);
        self.publish_changes(&before, &after);
        if write {
            self.flush_current()?;
        }
        Ok(())
    }
}

/// Apply `current - base` to `target`: changed / added keys are written,
/// removed keys removed; objects on both sides merge one level deep.
fn merge_changes(
    target: &mut Map<String, Value>,
    base: &Map<String, Value>,
    current: &Map<String, Value>,
    skip: &[&str],
) {
    for (key, value) in current {
        if skip.contains(&key.as_str()) || base.get(key) == Some(value) {
            continue;
        }
        match (base.get(key), value, target.get_mut(key)) {
            (Some(Value::Object(b)), Value::Object(c), Some(Value::Object(t))) => {
                for (k, v) in c {
                    if b.get(k) != Some(v) {
                        t.insert(k.clone(), v.clone());
                    }
                }
                for k in b.keys() {
                    if !c.contains_key(k) {
                        t.remove(k);
                    }
                }
            }
            _ => {
                target.insert(key.clone(), value.clone());
            }
        }
    }
    for key in base.keys() {
        if !current.contains_key(key) && !skip.contains(&key.as_str()) {
            target.remove(key);
        }
    }
}

impl Settings {
    pub fn json(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
    }

    pub fn set_json(&mut self, key: &str, value: Value) {
        self.values.insert(key.into(), value);
    }

    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let spec = schema::find(key);
        if let Some(spec) = spec {
            for alias in spec.legacy_keys {
                self.values.remove(*alias);
            }
        }
        self.values.remove(spec.map_or(key, |s| s.key))
    }

    /// Failed reads/backup renames degrade to defaults without granting permission
    /// to overwrite the unread file later in this session.
    pub fn from_load_result(result: io::Result<(Self, Option<String>)>) -> (Self, Option<String>) {
        match result {
            Ok(loaded) => loaded,
            Err(error) => (
                Self {
                    save_allowed: false,
                    ..Self::default()
                },
                Some(format!(
                    "settings load failed; saving disabled for this session: {error}"
                )),
            ),
        }
    }
    pub fn can_save(&self) -> bool {
        self.save_allowed
    }
    pub fn load(path: &Path) -> io::Result<(Self, Option<String>)> {
        Self::load_with_wait(path, std::thread::sleep)
    }
    /// Only the main app opts new profiles out. Helpers and recovery keep schema defaults.
    pub fn load_for_app(path: &Path) -> io::Result<(Self, Option<String>)> {
        Self::read_with_wait(path, std::thread::sleep, Self::for_new_user)
    }
    fn for_new_user() -> Self {
        let mut settings = Self::default();
        for key in [
            "DefaultPreviewEnabled",
            "ShelfEnabled",
            "ExplorerTakeover",
            "MinimizeToTray",
            "EnableQuickLook",
            "PersistentIndexEnabled",
            "FolderTagsEnabled",
        ] {
            settings.set_bool(key, false);
        }
        settings
    }
    fn load_with_wait(
        path: &Path,
        wait: impl FnMut(Duration),
    ) -> io::Result<(Self, Option<String>)> {
        Self::read_with_wait(path, wait, Self::default)
    }
    fn read_with_wait(
        path: &Path,
        mut wait: impl FnMut(Duration),
        missing: fn() -> Self,
    ) -> io::Result<(Self, Option<String>)> {
        // ReplaceFileW may briefly hide the destination. Never parse the writer's
        // temporary file or forget evidence of a writer if it later disappears.
        let markers = std::cell::LazyCell::new(|| [lock_path(path), temp_path(path)]);
        let mut replacing = false;
        let mut delays = [1, 2, 4].into_iter();
        let mut extra = [8, 16, 32, 32].into_iter();
        let bytes = loop {
            let error = match fs::read(path) {
                Ok(bytes) => break bytes,
                Err(error) => error,
            };
            if error.kind() == io::ErrorKind::NotFound {
                // A first save owns the lock before it creates the temporary file.
                replacing = replacing || markers.iter().any(|p| p.try_exists().unwrap_or(true));
            } else if error.raw_os_error().is_some_and(|code| {
                code as u32 == ERROR_SHARING_VIOLATION.0 || code as u32 == ERROR_LOCK_VIOLATION.0
            }) {
                replacing = true;
            } else {
                return Err(error);
            }
            let delay = delays
                .next()
                .or_else(|| if replacing { extra.next() } else { None });
            if let Some(ms) = delay {
                wait(Duration::from_millis(ms));
            } else {
                // Publication may have consumed the temp between the two probes.
                match fs::read(path) {
                    Ok(bytes) => break bytes,
                    Err(e) if !replacing && e.kind() == io::ErrorKind::NotFound => {
                        return Ok((missing(), None))
                    }
                    Err(e) => return Err(e),
                }
            }
        };
        let parsed = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .filter(|v| v.get("version").is_none_or(|v| v.as_u64().is_some()));
        if let Some(mut values) = parsed {
            let version = values.get("version").and_then(Value::as_u64).unwrap_or(0);
            if version <= SETTINGS_VERSION {
                values.insert("version".into(), SETTINGS_VERSION.into());
            }
            return Ok((
                Self {
                    newer: (version > SETTINGS_VERSION)
                        .then(|| Arc::new(Mutex::new(Some(version)))),
                    base: values.clone(),
                    values,
                    applied_generation: 0,
                    save_allowed: true,
                },
                None,
            ));
        }
        recovery::recover(path, &bytes)
    }
    pub fn placement(&self) -> Option<Placement> {
        self.placement_at("placement")
    }
    pub fn placement_at(&self, key: &str) -> Option<Placement> {
        let p = self.values.get(key)?;
        let p = Placement {
            x: p.get("x")?.as_f64()?,
            y: p.get("y")?.as_f64()?,
            width: p.get("width")?.as_f64()?,
            height: p.get("height")?.as_f64()?,
            maximized: p.get("maximized")?.as_bool()?,
        };
        (p.x.is_finite()
            && p.y.is_finite()
            && p.width.is_finite()
            && p.height.is_finite()
            && p.width > 0.0
            && p.height > 0.0)
            .then_some(p)
    }
    pub fn set_placement(&mut self, p: Placement) {
        self.set_placement_at("placement", p);
    }
    pub fn set_placement_at(&mut self, key: &str, p: Placement) {
        let placement = self
            .values
            .entry(key)
            .or_insert_with(|| Value::Object(Map::new()));
        if !placement.is_object() {
            *placement = Value::Object(Map::new());
        }
        if let Some(values) = placement.as_object_mut() {
            for (key, value) in [
                ("x", Value::from(p.x)),
                ("y", p.y.into()),
                ("width", p.width.into()),
                ("height", p.height.into()),
                ("maximized", p.maximized.into()),
            ] {
                values.insert(key.into(), value);
            }
        }
    }
    /// Flat typed values; a key holding another JSON type reads as absent and is
    /// replaced on the next set. Unrelated and unknown keys are never touched.
    pub fn shelf_enabled(&self) -> bool {
        self.bool_value(KEY_SHELF_ENABLED).unwrap_or(true)
    }
    pub fn shelf_save_enabled(&self) -> bool {
        self.bool_value(KEY_SHELF_SAVE_ENABLED).unwrap_or(true)
    }
    pub fn shelf_auto_collapse(&self) -> bool {
        self.bool_value(KEY_SHELF_AUTO_COLLAPSE).unwrap_or(true)
    }
    pub fn shelf_items_json(&self) -> &str {
        self.string_value(KEY_SHELF_ITEMS_JSON).unwrap_or("[]")
    }
    pub fn animations_enabled(&self) -> bool {
        self.bool_value(KEY_ANIMATIONS_ENABLED)
            .or_else(|| self.bool_value(KEY_ANIMATIONS_ENABLED_LEGACY))
            .unwrap_or(true)
    }
    pub fn folder_tags_enabled(&self) -> bool {
        self.bool_value("FolderTagsEnabled").unwrap_or(false)
    }
    pub fn color_labels_expanded(&self) -> bool {
        self.bool_value("ColorLabelsExpanded").unwrap_or(true)
    }
    pub fn show_favorites_tree(&self) -> bool {
        self.bool_value("ShowFavoritesTree").unwrap_or(false)
    }
    pub fn sidebar_show_favorites(&self) -> bool {
        self.bool_value("SidebarShowFavorites").unwrap_or(true)
    }
    pub fn folder_custom_icons_enabled(&self) -> bool {
        self.bool_value("FolderCustomIconsEnabled").unwrap_or(false)
    }

    pub fn bool_value(&self, key: &str) -> Option<bool> {
        self.values.get(key)?.as_bool()
    }
    pub fn set_bool(&mut self, key: &str, value: bool) {
        self.values.insert(key.into(), value.into());
    }
    pub fn string_value(&self, key: &str) -> Option<&str> {
        self.values.get(key)?.as_str()
    }
    pub fn set_string(&mut self, key: &str, value: &str) {
        self.values.insert(key.into(), value.into());
    }
    pub fn object_string(&self, object: &str, key: &str) -> Option<&str> {
        self.values.get(object)?.get(key)?.as_str()
    }
    pub fn set_object_string(&mut self, object: &str, key: &str, value: &str) {
        self.object_mut(object).insert(key.into(), value.into());
    }
    pub fn object_bool(&self, object: &str, key: &str) -> Option<bool> {
        self.values.get(object)?.get(key)?.as_bool()
    }
    pub fn set_object_bool(&mut self, object: &str, key: &str, value: bool) {
        self.object_mut(object).insert(key.into(), value.into());
    }
    fn object_mut(&mut self, key: &str) -> &mut Map<String, Value> {
        let value = self.values.entry(key).or_insert(Value::Null);
        if !value.is_object() {
            *value = Value::Object(Map::new());
        }
        value.as_object_mut().expect("object initialized above")
    }
    pub fn number_value(&self, key: &str) -> Option<f64> {
        self.values.get(key)?.as_f64()
    }
    /// Integral values are stored as JSON integers; non-finite values are ignored.
    pub fn set_number(&mut self, key: &str, value: f64) {
        let value = if value.fract() == 0.0 && value.abs() < 9.0e15 {
            Value::from(value as i64)
        } else if let Some(n) = serde_json::Number::from_f64(value) {
            Value::Number(n)
        } else {
            return;
        };
        self.values.insert(key.into(), value);
    }
    pub fn miller_widths(&self) -> MillerWidths {
        let mut widths = MillerWidths::default();
        if let Some(values) = self
            .string_value(MILLER_WIDTHS)
            .or_else(|| self.string_value("MillerColumnWidthsJson"))
            .and_then(|json| serde_json::from_str::<BTreeMap<String, Value>>(json).ok())
        {
            for (path, value) in values {
                if let Some(width) = value.as_f64().filter(|v| (120.0..=600.0).contains(v)) {
                    widths.set(Path::new(&path), width as f32);
                }
            }
        }
        widths
    }

    pub fn set_miller_widths(&mut self, widths: &MillerWidths) {
        if *widths == self.miller_widths() {
            return;
        }
        if let Ok(json) = serde_json::to_string(&widths.0) {
            self.set_string(MILLER_WIDTHS, &json);
        }
    }

    fn preserve_newer(&self, path: &Path) -> io::Result<()> {
        if let Some(pending) = &self.newer {
            let mut pending = pending.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(version) = *pending {
                recovery::backup_newer(path, version)?;
                *pending = None;
            }
        }
        Ok(())
    }

    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        self.save_with_wait(path, std::thread::sleep)
    }

    fn save_with_wait(&mut self, path: &Path, mut wait: impl FnMut(Duration)) -> io::Result<()> {
        if !self.save_allowed {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "settings save disabled after failed load",
            ));
        }
        // ReplaceFileW needs the exclusive .tmp handle closed. Keep ownership
        // across that gap and every retry, including in other app instances.
        let _writer = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
            .open(lock_path(path))?;
        self.preserve_newer(path)?;
        self.values
            .entry("version")
            .or_insert(SETTINGS_VERSION.into());
        let temp = write_temp(path, &serde_json::to_vec(&self.values)?)?;
        publish_file(&temp, path, Some(&mut wait))
    }
}

fn retry_settings_replace(
    mut replace: impl FnMut() -> windows::core::Result<()>,
    mut wait: impl FnMut(Duration),
) -> windows::core::Result<()> {
    for ms in [1, 2, 4] {
        let Err(error) = replace() else {
            return Ok(());
        };
        // 1175 leaves both names intact. Other replacement failures (notably
        // 1176/1177) may have moved a file, so never replay them.
        if ![
            ERROR_UNABLE_TO_REMOVE_REPLACED,
            ERROR_SHARING_VIOLATION,
            ERROR_LOCK_VIOLATION,
        ]
        .iter()
        .any(|code| code.to_hresult() == error.code())
        {
            return Err(error);
        }
        wait(Duration::from_millis(ms));
    }
    replace()
}

fn lock_path(path: &Path) -> PathBuf {
    let mut lock = path.as_os_str().to_os_string();
    lock.push(".lock");
    lock.into()
}

fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = write_temp(path, bytes)?;
    replace_file(&temp, path)
}

fn write_temp(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let temp = temp_path(path);
    let mut file = OpenOptions::new()
        .write(true)
        // Exclude other writers and deny renaming while a write is live.
        // A concurrent bypass instance reports a save error instead of
        // truncating this temp or modifying an already-published file.
        .share_mode(0)
        .create(true)
        .truncate(true)
        .open(&temp)?;
    file.write_all(bytes)?;
    // SAFETY: borrowed handle of the live file, synchronous flush, no ownership transfer.
    unsafe {
        FlushFileBuffers(HANDLE(file.as_raw_handle())).map_err(io::Error::other)?;
    }
    drop(file);
    Ok(temp)
}

pub(crate) fn replace_file(temp: &Path, path: &Path) -> io::Result<()> {
    publish_file(temp, path, None)
}

fn publish_file(
    temp: &Path,
    path: &Path,
    wait: Option<&mut dyn FnMut(Duration)>,
) -> io::Result<()> {
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let src = wide(temp);
    let dst = wide(path);
    // Choose the operation once. Never fall back to MoveFileExW on retry.
    let exists = if wait.is_some() {
        path.try_exists()?
    } else {
        path.exists()
    };
    if exists {
        // SAFETY: NUL-terminated paths stay live through synchronous atomic replacement.
        let replace = || unsafe {
            ReplaceFileW(
                PCWSTR(dst.as_ptr()),
                PCWSTR(src.as_ptr()),
                PCWSTR::null(),
                REPLACE_FILE_FLAGS(0),
                None,
                None,
            )
        };
        match wait {
            Some(wait) => retry_settings_replace(replace, wait),
            None => replace(),
        }
    } else {
        // SAFETY: both NUL-terminated paths stay live through the move.
        unsafe {
            MoveFileExW(
                PCWSTR(src.as_ptr()),
                PCWSTR(dst.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
    }
    .map_err(io::Error::other)
}

#[cfg(test)]
mod settings_save_tests {
    use super::*;
    use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

    fn blocked_target() -> (crate::test_root::TestDir, PathBuf, fs::File, Settings) {
        let dir = crate::test_root::TestDir::new("tmp", "settings");
        let path = dir.path().join("settings.json");
        fs::write(&path, r#"{"showHiddenFiles":false}"#).unwrap();
        let reader = OpenOptions::new()
            .read(true)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .open(&path)
            .unwrap();
        let mut settings = Settings::default();
        settings.set_bool("showHiddenFiles", true);
        (dir, path, reader, settings)
    }

    #[test]
    fn publishes_new_value_after_reader_releases_target() {
        let (_dir, path, reader, mut settings) = blocked_target();
        let mut reader = Some(reader);
        let result = settings.save_with_wait(&path, |_| drop(reader.take().unwrap()));
        assert!(result.is_ok(), "transient conflict: {result:?}");
        assert!(reader.is_none());
        let (loaded, warning) = Settings::load(&path).unwrap();
        assert!(warning.is_none());
        assert_eq!(loaded.bool_value("showHiddenFiles"), Some(true));
        assert!(!temp_path(&path).exists());
    }

    #[test]
    fn persistent_conflict_returns_error_and_preserves_target() {
        let (_dir, path, reader, mut settings) = blocked_target();
        let mut waits = Vec::new();
        let result = settings.save_with_wait(&path, |delay| waits.push(delay.as_millis()));
        assert!(result.is_err());
        assert_eq!(waits, [1, 2, 4]);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            r#"{"showHiddenFiles":false}"#
        );
        drop(reader);
        settings.save(&path).unwrap(); // failure also releases the writer lock
    }

    #[test]
    fn competing_save_cannot_take_over_temp_during_retry() {
        let (_dir, path, reader, mut settings) = blocked_target();
        let mut reader = Some(reader);
        let mut other = Settings::default();
        other.set_bool("showHiddenFiles", false);
        settings
            .save_with_wait(&path, |_| {
                drop(reader.take().unwrap());
                let pending = fs::read(temp_path(&path)).unwrap();
                assert!(other.save(&path).is_err());
                assert_eq!(fs::read(temp_path(&path)).unwrap(), pending);
            })
            .unwrap();
        assert!(reader.is_none());
        assert_eq!(
            Settings::load(&path)
                .unwrap()
                .0
                .bool_value("showHiddenFiles"),
            Some(true)
        );
        other.save(&path).unwrap();
    }

    #[test]
    fn only_safe_replacement_errors_retry() {
        for code in [1175, 32, 33, 5, 112, 1176, 1177] {
            let mut calls = 0;
            let result = retry_settings_replace(
                || {
                    calls += 1;
                    if calls == 1 {
                        Err(windows::core::Error::from_hresult(
                            windows::core::HRESULT::from_win32(code),
                        ))
                    } else {
                        Ok(())
                    }
                },
                |_| {},
            );
            let retry = matches!(code, 1175 | 32 | 33);
            assert_eq!(calls, if retry { 2 } else { 1 }, "Win32 {code}");
            assert_eq!(result.is_ok(), retry, "Win32 {code}");
        }
    }
}

#[cfg(test)]
#[test]
fn settings_replacement_no_writer_keeps_first_run_short() {
    let dir = crate::test_root::TestDir::new("tmp", "settings");
    let path = dir.path().join("settings.json");
    let mut waits = Vec::new();
    let (settings, warning) =
        Settings::load_with_wait(&path, |delay| waits.push(delay.as_millis())).unwrap();
    assert!(settings.can_save() && warning.is_none());
    assert_eq!(waits, [1, 2, 4]);
}

#[cfg(test)]
#[test]
fn settings_replacement_reads_after_slow_release() {
    let dir = crate::test_root::TestDir::new("tmp", "settings");
    let path = dir.path().join("settings.json");
    fs::write(&path, r#"{"showHiddenFiles":true}"#).unwrap();
    let mut holder = Some(
        OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap(),
    );
    let mut elapsed = Duration::ZERO;
    let (settings, warning) = Settings::load_with_wait(&path, |delay| {
        elapsed += delay;
        if elapsed >= Duration::from_millis(65) {
            drop(holder.take());
        }
    })
    .unwrap();
    assert!(warning.is_none() && settings.can_save());
    assert_eq!(settings.bool_value("showHiddenFiles"), Some(true));
}

#[cfg(test)]
#[test]
fn settings_replacement_persistent_sharing_conflict_preserves_data() {
    let dir = crate::test_root::TestDir::new("tmp", "settings");
    let path = dir.path().join("settings.json");
    let original = r#"{"showHiddenFiles":true}"#;
    fs::write(&path, original).unwrap();
    let holder = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    let (mut settings, warning) =
        Settings::from_load_result(Settings::load_with_wait(&path, |_| {}));
    drop(holder);
    assert!(!settings.can_save() && warning.is_some());
    assert!(settings.save(&path).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
}

#[cfg(test)]
#[test]
fn settings_replacement_lock_alone_prevents_writable_defaults() {
    let dir = crate::test_root::TestDir::new("tmp", "settings");
    let path = dir.path().join("settings.json");
    let _writer = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
        .open(lock_path(&path))
        .unwrap();
    let mut waits = Vec::new();
    let result = Settings::load_with_wait(&path, |delay| waits.push(delay.as_millis()));
    let (settings, warning) = Settings::from_load_result(result);
    assert!(!settings.can_save() && warning.is_some());
    assert_eq!(waits, [1, 2, 4, 8, 16, 32, 32]);
}

#[cfg(test)]
#[test]
fn settings_replacement_published_during_retry() {
    let dir = crate::test_root::TestDir::new("tmp", "settings");
    let path = dir.path().join("settings.json");
    let pending = temp_path(&path);
    fs::write(&pending, r#"{"showHiddenFiles":false}"#).unwrap();
    let (settings, warning) = Settings::load_with_wait(&path, |_| {
        fs::write(&pending, r#"{"showHiddenFiles":true}"#).unwrap();
        fs::rename(&pending, &path).unwrap();
    })
    .unwrap();
    assert!(warning.is_none());
    assert_eq!(settings.bool_value("showHiddenFiles"), Some(true));
}

#[cfg(test)]
#[test]
fn settings_replacement_remembers_a_sharing_violation_after_the_target_disappears() {
    let dir = crate::test_root::TestDir::new("tmp", "settings");
    let path = dir.path().join("settings.json");
    let mut writer = Some(
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&path)
            .unwrap(),
    );
    let result = Settings::load_with_wait(&path, |_| {
        if writer.take().is_some() {
            fs::rename(&path, path.with_extension("old")).unwrap();
        }
    });
    assert!(writer.is_none(), "sharing violation must retry");
    assert!(
        result.is_err(),
        "a missing target after contention is not first run"
    );
}

#[cfg(test)]
mod placement_key_tests {
    use super::*;

    #[test]
    fn tool_placement_round_trips_independently_of_main_placement() {
        let mut settings = Settings::default();
        let main = Placement {
            x: 0.0,
            y: 0.0,
            width: 1100.0,
            height: 700.0,
            maximized: false,
        };
        let tool = Placement {
            x: -1200.5,
            y: 100.0,
            width: 900.0,
            height: 640.0,
            maximized: true,
        };
        let key = "ActionLogWindowPlacement";
        assert!(settings.placement_at(key).is_none());
        settings.set_placement(main);
        settings.set_placement_at(key, tool);
        assert_eq!(settings.placement(), Some(main));
        assert_eq!(settings.placement_at(key), Some(tool));
        assert_eq!(settings.values[key]["x"].as_f64(), Some(tool.x));
        assert_eq!(settings.values[key]["maximized"].as_bool(), Some(true));
        settings.set_placement_at(key, Placement { width: 0.0, ..tool });
        assert!(settings.placement_at(key).is_none());
    }

    #[test]
    fn animations_enabled_and_shelf_auto_collapse_honor_defaults_and_legacy_key() {
        let mut settings = Settings::default();
        assert!(settings.animations_enabled());
        assert!(settings.shelf_auto_collapse());

        settings.set_bool(KEY_ANIMATIONS_ENABLED_LEGACY, false);
        assert!(!settings.animations_enabled());

        settings.set_bool(KEY_ANIMATIONS_ENABLED, true);
        assert!(settings.animations_enabled());

        settings.set_bool(KEY_ANIMATIONS_ENABLED, false);
        assert!(!settings.animations_enabled());

        settings.set_bool(KEY_SHELF_AUTO_COLLAPSE, false);
        assert!(!settings.shelf_auto_collapse());
    }
}

#[cfg(test)]
mod recent_command_ids_tests {
    use super::*;

    #[test]
    fn decode_and_record_dedup_and_cap_at_eight() {
        assert!(decode_recent_command_ids("").is_empty());
        assert_eq!(
            decode_recent_command_ids("|a||b|a|c|d|e|f|g|h|i|"),
            vec!["a", "b", "c", "d", "e", "f", "g", "h"]
        );

        let mut raw = String::new();
        for i in 1..=10 {
            raw = record_recent_command_id(&raw, &format!("cmd.{i}"));
        }
        assert_eq!(
            decode_recent_command_ids(&raw),
            vec!["cmd.10", "cmd.9", "cmd.8", "cmd.7", "cmd.6", "cmd.5", "cmd.4", "cmd.3"]
        );

        raw = record_recent_command_id(&raw, "cmd.6");
        assert_eq!(
            decode_recent_command_ids(&raw),
            vec!["cmd.6", "cmd.10", "cmd.9", "cmd.8", "cmd.7", "cmd.5", "cmd.4", "cmd.3"]
        );
    }

    #[test]
    fn recent_command_store_saves_without_losing_unrelated_keys() {
        let root_guard = oriel_core::test_root::TestDir::new("m78/recent-tests", "recent");
        let root = root_guard.path().to_owned();
        let file = root.join("settings.json");
        let mut settings = Settings::default();
        settings.set_string("unrelated", "keep");
        let store = SettingsStore::new(&settings, file.clone());
        let other = store.clone();

        assert!(store.push_recent_command_id("span.edit.copy").is_some());
        assert!(other.push_recent_command_id("span.view.details").is_some());
        store.save_recent_command_ids().unwrap();

        let (loaded, warning) = Settings::load(&file).unwrap();
        assert!(warning.is_none());
        assert_eq!(loaded.string_value("unrelated"), Some("keep"));
        assert_eq!(
            decode_recent_command_ids(loaded.string_value(KEY_RECENT_COMMAND_IDS).unwrap()),
            vec!["span.view.details", "span.edit.copy"]
        );
    }
}

#[cfg(test)]
mod search_window_settings_tests {
    use super::*;

    #[test]
    fn a_missing_or_invalid_position_uses_the_original_placement() {
        let mut settings = Settings::default();
        assert_eq!(settings.search_window_position(), None);
        for raw in [
            "",
            "bad",
            "[]",
            "[1]",
            "[0,1,2]",
            "[false,1]",
            "[-0.1,1]",
            "[0,1.01]",
        ] {
            settings.set_string(KEY_SEARCH_WINDOW_POSITION, raw);
            assert_eq!(settings.search_window_position(), None);
        }
    }

    #[test]
    fn position_accepts_both_edges_and_fractional_values() {
        let mut settings = Settings::default();
        for position in [[0., 1.], [0.5, 0.22]] {
            settings.set_json(KEY_SEARCH_WINDOW_POSITION, serde_json::json!(position));
            assert_eq!(settings.search_window_position(), Some(position));
        }
    }

    #[test]
    fn position_round_trips_through_the_schema_and_resets_to_empty() {
        let spec = schema::find(KEY_SEARCH_WINDOW_POSITION).unwrap();
        let mut settings = Settings::default();
        let value = spec.normalize(serde_json::json!([0.5, 0.22]));
        settings.set_json(spec.key, value);
        assert_eq!(settings.search_window_position(), Some([0.5, 0.22]));
        assert_eq!(spec.normalize(Value::from("[0,2]")), spec.default_value());
        settings.set_json(spec.key, spec.default_value());
        assert_eq!(settings.search_window_position(), None);
    }

    #[test]
    fn two_paths_with_the_same_executable_add_one_name() {
        let mut settings = Settings::default();
        settings.change_ignored_program(Path::new(r"D:\Games\Game.exe"), true);
        settings.change_ignored_program(Path::new(r"E:\Other\GAME.EXE"), true);
        assert_eq!(settings.search_window_ignored_programs(), ["Game.exe"]);
    }

    #[test]
    fn a_name_in_other_letters_removes_only_its_own_row() {
        let mut settings = Settings::default();
        for name in ["one.exe", "two.exe", "three.exe"] {
            settings.change_ignored_program(Path::new(name), true);
        }
        settings.change_ignored_program(Path::new("TWO.exe"), false);
        assert_eq!(
            settings.search_window_ignored_programs(),
            ["one.exe", "three.exe"]
        );
    }

    #[test]
    fn a_manually_typed_non_executable_is_ignored() {
        let mut settings = Settings::default();
        settings.change_ignored_program(Path::new("file.exe.txt"), true);
        assert!(settings.search_window_ignored_programs().is_empty());
    }

    #[test]
    fn invalid_program_lists_are_empty() {
        let mut settings = Settings::default();
        for raw in [
            "bad",
            "{}",
            r#"["ok.exe",3]"#,
            r#"["D:\\game.exe"]"#,
            r#"["doc.txt"]"#,
        ] {
            settings.set_string(KEY_SEARCH_WINDOW_IGNORED_PROGRAMS_JSON, raw);
            assert!(settings.search_window_ignored_programs().is_empty());
        }
    }

    #[test]
    fn search_window_defaults_readers_and_schema_flags() {
        let mut settings = Settings::default();
        assert!(!settings.search_window_enabled());
        assert_eq!(settings.search_window_shortcut(), "DoubleCtrl");
        assert!(settings.search_window_ignore_fullscreen());

        settings.set_bool(KEY_SEARCH_WINDOW_ENABLED, true);
        settings.set_string(KEY_SEARCH_WINDOW_SHORTCUT, "Ctrl+Alt+Space");
        settings.set_bool(KEY_SEARCH_WINDOW_IGNORE_FULLSCREEN, false);
        assert!(settings.search_window_enabled());
        assert_eq!(settings.search_window_shortcut(), "Ctrl+Alt+Space");
        assert!(!settings.search_window_ignore_fullscreen());

        let enabled = schema::find(KEY_SEARCH_WINDOW_ENABLED).unwrap();
        assert!(enabled.backup);
        assert_eq!(enabled.effect, schema::Effect::Instant);

        let shortcut = schema::find(KEY_SEARCH_WINDOW_SHORTCUT).unwrap();
        assert!(shortcut.backup);
        assert_eq!(shortcut.effect, schema::Effect::Instant);
        assert_eq!(
            shortcut.normalize(serde_json::json!("Ctrl+Alt+Space")),
            serde_json::json!("Ctrl+Alt+Space")
        );

        let fullscreen = schema::find(KEY_SEARCH_WINDOW_IGNORE_FULLSCREEN).unwrap();
        assert!(fullscreen.backup);
        assert_eq!(fullscreen.effect, schema::Effect::Instant);

        let picks = schema::find(SEARCH_WINDOW_PICKS_JSON).unwrap();
        assert!(!picks.backup);
        assert_eq!(picks.effect, schema::Effect::NextUse);
    }

    #[test]
    fn web_searches_are_on_and_the_usual_ones_until_the_user_changes_them() {
        let mut settings = Settings::default();
        assert!(settings.search_window_web_enabled());
        assert!(settings.search_window_suggestions_enabled());
        settings.set_bool(KEY_SEARCH_WINDOW_SUGGESTIONS, false);
        assert!(!settings.search_window_suggestions_enabled());
        assert_eq!(settings.web_searches(Lang::En), usual_searches(Lang::En));

        let usual = usual_searches(Lang::En).len();
        let own = r#"["d https://duckduckgo.com/?q={query}"]"#;
        for (saved, expected) in [(own, 1), ("[]", 0), ("", usual)] {
            let spec = schema::find(KEY_SEARCH_WINDOW_WEB_JSON).unwrap();
            assert_eq!(spec.normalize(saved.into()), saved);
            settings.set_string(KEY_SEARCH_WINDOW_WEB_JSON, saved);
            assert_eq!(settings.web_searches(Lang::En).len(), expected);
        }
        settings.set_bool(KEY_SEARCH_WINDOW_WEB_ENABLED, false);
        assert!(!settings.search_window_web_enabled());
    }

    #[test]
    fn the_usual_commands_are_there_until_the_user_changes_them() {
        let mut settings = Settings::default();
        let usual = usual_commands();
        assert_eq!(settings.custom_commands(), usual);
        let spec = schema::find(KEY_SEARCH_WINDOW_COMMANDS_JSON).unwrap();
        assert!(spec.backup);
        for (saved, expected) in [
            (r#"[["ed","notepad.exe"]]"#, 1),
            ("[]", 0),
            ("", usual.len()),
        ] {
            assert_eq!(spec.normalize(saved.into()), saved);
            settings.set_string(KEY_SEARCH_WINDOW_COMMANDS_JSON, saved);
            assert_eq!(settings.custom_commands().len(), expected);
        }
    }

    #[test]
    fn search_filters_default_to_empty_and_keep_nonempty_pairs() {
        let mut settings = Settings::default();
        let spec = schema::find(KEY_SEARCH_FILTERS_JSON).unwrap();
        assert!(spec.backup);
        assert!(settings.search_filters().is_empty());
        let saved = r#"[["图纸","D:\\工程\\ ext:dwg"],[" ","x"],["ext","plain"],["ok"," "],7]"#;
        assert_eq!(spec.normalize(saved.into()), saved);
        settings.set_string(KEY_SEARCH_FILTERS_JSON, saved);
        let filters = settings.search_filters();
        assert_eq!(filters.len(), 2);
        assert_eq!(filters[0].fields(), ["图纸", r"D:\工程\ ext:dwg"]);
        assert!(filters[1].is_called("EXT"));
        let json = crate::search_filter::filters_to_json(&filters);
        assert_eq!(filters_from_json(&json), Some(filters));
        assert_eq!(filters_from_json(""), None);
    }

    #[test]
    fn download_settings_round_trip_through_backup_and_import() {
        let dir = crate::test_root::TestDir::new("downloads", "settings");
        let file = dir.path().join("settings.json");
        let defaults = Settings::default();
        assert_eq!(defaults.get("DownloadRulesEnabled"), Some(false.into()));
        assert_eq!(defaults.get("DownloadTakeover"), Some(false.into()));
        assert_eq!(
            defaults.get("DownloadTakeoverExcludedJson"),
            Some("[]".into())
        );
        assert_eq!(defaults.get("DownloadHistoryDays"), Some(7.into()));
        assert_eq!(defaults.get("DownloaderMaxActive"), Some(10.into()));
        assert_eq!(defaults.get("DownloaderSpeedLimit"), Some(0.into()));
        let active = schema::find("DownloaderMaxActive").unwrap();
        assert_eq!(active.normalize(0.into()), 1);
        assert_eq!(active.normalize(11.into()), 10);
        let days = schema::find("DownloadHistoryDays").unwrap();
        assert_eq!(days.normalize(91.into()), 90);
        assert_eq!(days.normalize(0.into()), 1);
        assert_eq!(days.normalize(90.into()), 90);
        let store = SettingsStore::new(&defaults, file.clone());
        let mut settings = Settings::default();
        settings.set_bool("DownloadRulesEnabled", true);
        settings.set_bool("DownloadTakeover", true);
        settings.set_number("DownloadHistoryDays", 25.);
        let rows = r#"[["portal.test",["D:\\one"],true]]"#;
        settings.set_string("DownloadRulesJson", rows);
        settings.set_string(
            "DownloadTakeoverExcludedJson",
            r#"["https://www.portal.test/private?key"]"#,
        );
        let doc = crate::config_backup::export_document(&settings, &[]);
        let plan = crate::config_backup::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
        store.import_batch(&plan.prefs, &[]).unwrap();
        store.close().unwrap();
        let (saved, _) = Settings::load(&file).unwrap();
        assert_eq!(saved.bool_value("DownloadRulesEnabled"), Some(true));
        assert_eq!(saved.bool_value("DownloadTakeover"), Some(true));
        assert_eq!(
            saved.string_value("DownloadTakeoverExcludedJson"),
            Some(r#"["portal.test"]"#)
        );
        assert_eq!(saved.number_value("DownloadHistoryDays"), Some(25.));
        assert_eq!(saved.string_value("DownloadRulesJson"), Some(rows));
        assert_eq!(saved.download_rules().entries()[0].host(), "portal.test");
    }

    #[test]
    fn there_are_no_actions_until_the_user_adds_some() {
        let mut settings = Settings::default();
        assert!(settings.custom_actions().is_empty());
        let spec = schema::find(KEY_SEARCH_WINDOW_ACTIONS_JSON).unwrap();
        assert!(spec.backup);
        for (saved, expected) in [
            (
                r#"[["Hex","hex.exe {path}"],["VS Code","code.exe {path}"]]"#,
                2,
            ),
            ("[]", 0),
            ("", 0),
        ] {
            assert_eq!(spec.normalize(saved.into()), saved);
            settings.set_string(KEY_SEARCH_WINDOW_ACTIONS_JSON, saved);
            assert_eq!(settings.custom_actions().len(), expected);
        }
    }

    #[test]
    fn search_window_picks_stay_isolated_cap_at_256_and_treat_bad_json_as_empty() {
        let dir = crate::test_root::TestDir::new("imp019-settings", "search-window-picks");
        let file = dir.path().join("settings.json");

        let mut initial = Settings::default();
        initial.set_string(SEARCH_WINDOW_PICKS_JSON, "{broken json");
        let store = SettingsStore::new(&initial, file.clone());

        assert!(decode_search_picks(
            store
                .snapshot()
                .string_value(SEARCH_WINDOW_PICKS_JSON)
                .unwrap()
        )
        .is_empty());

        // Saving into a corrupt value treats it as empty and leaves SearchPicksJson untouched.
        store
            .save_search_pick("IN_WINDOW", r"docs\local.pdf")
            .unwrap();
        store
            .save_search_window_pick("GLOBAL", r"D:\Docs\global.pdf")
            .unwrap();

        let (loaded, warning) = Settings::load(&file).unwrap();
        assert!(warning.is_none());
        assert_eq!(
            decode_search_picks(loaded.string_value(SEARCH_PICKS_JSON).unwrap()),
            vec![("IN_WINDOW".into(), r"docs\local.pdf".into())]
        );
        assert_eq!(
            decode_search_picks(loaded.string_value(SEARCH_WINDOW_PICKS_JSON).unwrap()),
            vec![("GLOBAL".into(), r"D:\Docs\global.pdf".into())]
        );

        // Overflow past 256 evicts the oldest entries, refreshes duplicates, and never touches SearchPicksJson.
        for i in 0..260 {
            store
                .save_search_window_pick(&format!("W{i}"), &format!(r"D:\Items\{i}.txt"))
                .unwrap();
        }
        store
            .save_search_window_pick("W10", r"D:\Items\10-updated.txt")
            .unwrap();

        let (reloaded, _) = Settings::load(&file).unwrap();
        assert_eq!(
            decode_search_picks(reloaded.string_value(SEARCH_PICKS_JSON).unwrap()),
            vec![("IN_WINDOW".into(), r"docs\local.pdf".into())]
        );
        let window_picks =
            decode_search_picks(reloaded.string_value(SEARCH_WINDOW_PICKS_JSON).unwrap());
        assert_eq!(window_picks.len(), 256);
        assert!(!window_picks.iter().any(|(q, _)| q == "GLOBAL"));
        assert!(!window_picks.iter().any(|(q, _)| q == "W0" || q == "W3"));
        assert_eq!(window_picks[0], ("W4".into(), r"D:\Items\4.txt".into()));
        assert_eq!(
            window_picks[255],
            ("W10".into(), r"D:\Items\10-updated.txt".into())
        );
        assert_eq!(window_picks.iter().filter(|(q, _)| q == "W10").count(), 1);
    }
}

//! Global preferences. Session, placement, pane/view snapshots and caches stay outside this table.
use crate::identity::CURRENT;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Instant,
    NextUse,
    Restart,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Global,
}
#[derive(Clone, Copy)]
pub enum Kind {
    Bool,
    Int {
        min: i64,
        max: i64,
        allowed: &'static [i64],
    },
    F64 {
        min: f64,
        max: f64,
    },
    Str {
        allowed: &'static [&'static str],
    },
    Json {
        validate: fn(&Value) -> bool,
    },
}
#[derive(Clone, Copy)]
pub enum DefaultValue {
    Bool(bool),
    Int(i64),
    F64(f64),
    Str(&'static str),
    Null,
}
#[derive(Clone, Copy)]
pub enum Normalizer {
    Typed,
    Language,
    Density,
    Scale,
    ProductIcon,
    Color,
    Path,
}

pub struct SettingSpec {
    pub key: &'static str,
    pub legacy_keys: &'static [&'static str],
    pub kind: Kind,
    pub default: DefaultValue,
    pub normalizer: Normalizer,
    pub effect: Effect,
    pub backup: bool,
    pub scope: Scope,
}
impl SettingSpec {
    pub fn default_value(&self) -> Value {
        match self.default {
            DefaultValue::Bool(v) => v.into(),
            DefaultValue::Int(v) => v.into(),
            DefaultValue::F64(v) => v.into(),
            DefaultValue::Str(v) => v.into(),
            DefaultValue::Null => Value::Null,
        }
    }
    pub fn normalize(&self, value: Value) -> Value {
        let default = || self.default_value();
        match self.normalizer {
            Normalizer::Language => {
                return match value.as_str() {
                    Some("zh") => value,
                    Some("pt") => "pt-BR".into(),
                    Some(code)
                        if code == "system"
                            || crate::language::Lang::ALL
                                .iter()
                                .any(|lang| lang.code() == code) =>
                    {
                        value
                    }
                    Some(_) => "en".into(),
                    None => default(),
                };
            }
            Normalizer::Density => {
                let number = value.as_f64().map(|n| n.to_string());
                return value
                    .as_str()
                    .or(number.as_deref())
                    .map(|s| {
                        crate::view_mode::density_spacing(Some(s))
                            .to_string()
                            .into()
                    })
                    .unwrap_or_else(default);
            }
            Normalizer::Scale => {
                let n = value
                    .as_f64()
                    .or_else(|| value.as_str()?.parse::<f64>().ok());
                return n
                    .filter(|v| v.is_finite())
                    .map(|v| Value::from(v.clamp(0., 5.)))
                    .unwrap_or_else(default);
            }
            Normalizer::ProductIcon => {
                return if value.as_str() == Some("classic") {
                    value
                } else {
                    default()
                }
            }
            Normalizer::Color
                if !value.as_str().is_some_and(|s| {
                    let hex = s.strip_prefix('#').unwrap_or(s);
                    s.is_empty()
                        || matches!(hex.len(), 6 | 8) && hex.bytes().all(|c| c.is_ascii_hexdigit())
                }) =>
            {
                return default()
            }
            Normalizer::Path if !value.as_str().is_some_and(valid_startup_path) => {
                return default()
            }
            _ => {}
        }
        match self.kind {
            Kind::Bool if value.is_boolean() => value,
            Kind::Int { min, max, allowed } => value
                .as_i64()
                .filter(|n| allowed.is_empty() || allowed.contains(n))
                .map(|n| Value::from(n.clamp(min, max)))
                .unwrap_or_else(default),
            Kind::F64 { min, max } => value
                .as_f64()
                .filter(|n| n.is_finite())
                .map(|n| Value::from(n.clamp(min, max)))
                .unwrap_or_else(default),
            Kind::Str { allowed }
                if value
                    .as_str()
                    .is_some_and(|s| allowed.is_empty() || allowed.contains(&s)) =>
            {
                value
            }
            Kind::Json { validate } if validate(&value) => {
                if self.key == super::KEY_DOWNLOAD_RULES_JSON {
                    // Imports also pass here. Never persist credentials or URL paths.
                    return crate::download_rules::Rules::from_value(&value)
                        .to_json()
                        .into();
                }
                if self.key == super::KEY_DOWNLOAD_EXCLUDED_JSON {
                    return crate::download_rules::ExcludedSites::from_value(&value)
                        .to_json()
                        .into();
                }
                if matches!(self.default, DefaultValue::Str(_)) && !value.is_string() {
                    Value::String(value.to_string())
                } else {
                    value
                }
            }
            _ => default(),
        }
    }
}
#[test]
fn verify_after_copy_defaults_off_and_is_backed_up() {
    let spec = find("VerifyAfterCopy").unwrap();
    assert_eq!(spec.default_value(), Value::Bool(false));
    assert!(spec.backup);
}

pub fn find(key: &str) -> Option<&'static SettingSpec> {
    SETTINGS
        .iter()
        .find(|s| s.key == key)
        .or_else(|| SETTINGS.iter().find(|s| s.legacy_keys.contains(&key)))
}
/// Keep path text verbatim; URI authorities may not contain user information.
pub fn valid_startup_path(s: &str) -> bool {
    !s.contains('\0')
        && !s.split_once("://").is_some_and(|(_, rest)| {
            rest.split(['/', '\\', '?', '#'])
                .next()
                .is_some_and(|host| host.contains('@'))
        })
}
fn parsed(value: &Value) -> Option<Value> {
    value
        .as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .or_else(|| (!value.is_string()).then(|| value.clone()))
}
pub(super) fn search_position(value: &Value) -> Option<[f64; 2]> {
    let position: [f64; 2] = serde_json::from_value(parsed(value)?).ok()?;
    position
        .iter()
        .all(|n| (0.0..=1.0).contains(n))
        .then_some(position)
}

pub(super) fn ignored_programs(value: &Value) -> Option<Vec<String>> {
    let mut programs: Vec<String> = serde_json::from_value(parsed(value)?).ok()?;
    if !programs.iter().all(|name| super::executable_name(name)) {
        return None;
    }
    let mut seen = std::collections::BTreeSet::new();
    programs.retain(|name| seen.insert(name.to_lowercase()));
    Some(programs)
}

fn valid_position(value: &Value) -> bool {
    value.as_str() == Some("") || search_position(value).is_some()
}

fn valid_programs(value: &Value) -> bool {
    ignored_programs(value).is_some()
}

fn array(value: &Value) -> bool {
    parsed(value).is_some_and(|v| v.is_array())
}
fn labels(value: &Value) -> bool {
    parsed(value).is_some_and(|v| {
        v.as_array().is_some_and(|a| {
            a.iter().all(|item| {
                item.get("text")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty() && s.chars().count() <= 2000)
                    && item.get("color").and_then(Value::as_str).is_some_and(|s| {
                        s.len() == 7
                            && s.starts_with('#')
                            && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
                    })
            })
        })
    })
}
fn toolbar(value: &Value) -> bool {
    let groups = [
        "group-navigation",
        "group-brushes",
        "group-rectangles",
        "group-colors",
        "group-width",
        "group-opacity",
        "group-labels",
        "group-actions",
    ];
    let legacy = [
        "tool-select",
        "tool-pan",
        "tool-pen",
        "tool-highlighter",
        "tool-mosaicPen",
        "tool-redactPen",
        "tool-rect",
        "tool-mosaicRect",
        "tool-redactRect",
        "tool-text",
        "undoAnnotation",
        "copyImage",
        "exportPdf",
    ];
    parsed(value).is_some_and(|v| {
        v.as_array().is_some_and(|a| {
            let ids: Option<Vec<_>> = a.iter().map(Value::as_str).collect();
            ids.is_some_and(|ids| {
                ids.iter().collect::<std::collections::HashSet<_>>().len() == ids.len()
                    && (ids.iter().all(|s| groups.contains(s))
                        || ids.iter().all(|s| legacy.contains(s)))
            })
        })
    })
}
fn paths(value: &Value) -> bool {
    parsed(value).is_some_and(|v| {
        v.as_array().is_some_and(|a| {
            a.iter().all(|p| {
                p.as_str()
                    .is_some_and(|s| !s.trim().is_empty() && valid_startup_path(s))
            })
        })
    })
}
fn sidebar_layout(value: &Value) -> bool {
    parsed(value).is_some_and(|v| crate::sidebar_arrangement::is_valid(&v))
}
fn roots(value: &Value) -> bool {
    value.is_null() || paths(value)
}
/// An empty text stands for the usual entries.
fn usual_or_own(value: &Value) -> bool {
    value.as_str() == Some("") || array(value)
}
fn bindings(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.is_empty()
            || super::key_bindings_json::decode(s).is_ok_and(|rows| {
                rows.iter().all(|(id, keys)| {
                    !id.trim().is_empty() && keys.iter().all(|k| !k.trim().is_empty())
                })
            })
    })
}
fn widths(value: &Value) -> bool {
    parsed(value).is_some_and(|v| {
        v.as_object().is_some_and(|o| {
            o.values().all(|v| {
                v.as_f64()
                    .is_some_and(|n| n.is_finite() && (120.0..=600.0).contains(&n))
            })
        })
    })
}

use DefaultValue::{Bool, Int, Str, F64};
use Effect::{Instant, NextUse, Restart};
macro_rules! s {
    ($key:literal, [$($alias:literal),*], $kind:expr, $default:expr, $normal:ident, $effect:ident, $backup:literal) => {
        SettingSpec { key: $key, legacy_keys: &[$($alias),*], kind: $kind, default: $default, normalizer: Normalizer::$normal, effect: $effect, backup: $backup, scope: Scope::Global }
    };
}
macro_rules! b {
    ($key:literal, $default:expr, $effect:ident, $backup:literal) => {
        s!(
            $key,
            [],
            Kind::Bool,
            Bool($default),
            Typed,
            $effect,
            $backup
        )
    };
}
macro_rules! i { ($key:literal, $default:literal, $min:literal, $max:literal, [$($allowed:literal),*], $effect:ident, $backup:literal) => { s!($key, [], Kind::Int {min:$min, max:$max, allowed:&[$($allowed),*]}, Int($default), Typed, $effect, $backup) }; }
macro_rules! t { ($key:literal, $default:literal, [$($allowed:literal),*], $effect:ident, $backup:literal) => { s!($key, [], Kind::Str {allowed:&[$($allowed),*]}, Str($default), Typed, $effect, $backup) }; }
macro_rules! j {
    ($key:literal, $default:literal, $validate:ident, $effect:ident, $backup:literal) => {
        s!(
            $key,
            [],
            Kind::Json {
                validate: $validate
            },
            Str($default),
            Typed,
            $effect,
            $backup
        )
    };
}

/// Spec 11 A/B/C, existing v2 spelling retained; future M9 preferences are data only.
pub static SETTINGS: &[SettingSpec] = &[
    s!(
        "Language",
        [],
        Kind::Str {
            allowed: &[
                "system", "en", "ko", "ja", "zh-Hans", "zh-Hant", "de", "es", "fr", "pt-BR", "pl",
                "zh", "pt"
            ]
        },
        Str("system"),
        Language,
        Instant,
        true
    ),
    i!("DefaultViewMode", 0, 0, 4, [], NextUse, true),
    s!(
        "autoFitColumnWidth",
        ["AutoFitColumnWidth"],
        Kind::Bool,
        Bool(false),
        Typed,
        NextUse,
        true
    ),
    s!(
        "millerFolderOpenAlignment",
        ["MillerFolderOpenAlignment"],
        Kind::Int {
            min: 0,
            max: 2,
            allowed: &[]
        },
        Int(2),
        Typed,
        NextUse,
        true
    ),
    i!("MultiPaneLayoutMode", 0, 0, 2, [], Instant, true),
    i!("MultiPaneTileArrangement", 2, 0, 2, [], Instant, true),
    i!("Tab1StartupBehavior", 0, 0, 2, [], Restart, true),
    i!("Tab2StartupBehavior", 0, 0, 2, [], Restart, true),
    s!(
        "Tab1StartupPath",
        [],
        Kind::Str { allowed: &[] },
        Str(""),
        Path,
        Restart,
        true
    ),
    s!(
        "Tab2StartupPath",
        [],
        Kind::Str { allowed: &[] },
        Str(""),
        Path,
        Restart,
        true
    ),
    i!(
        "Tab1StartupViewMode",
        0,
        0,
        8,
        [0, 1, 2, 3, 4, 5, 8],
        Restart,
        true
    ),
    i!(
        "Tab2StartupViewMode",
        0,
        0,
        8,
        [0, 1, 2, 3, 4, 5, 8],
        Restart,
        true
    ),
    b!("DefaultPreviewEnabled", true, Restart, true),
    i!("PreviewZoomModifier", 0, 0, 2, [], Instant, true),
    b!("ShelfSaveEnabled", true, NextUse, true),
    b!("SkipOfficeTemporaryFilesDuringCopy", true, NextUse, true),
    b!("VerifyAfterCopy", false, NextUse, true),
    b!("MinimizeToTray", CURRENT.closes_to_tray, Instant, true),
    b!("StartupShowWindow", false, NextUse, true),
    // The program the logon task was created for; only this PC's registration.
    t!("AutostartTaskExe", "", [], NextUse, false),
    // Closing external windows requires a local opt-in, even after importing preferences.
    b!("ExplorerTakeover", false, Instant, false),
    b!("RememberWindowPosition", true, NextUse, true),
    s!(
        "ProductIcon",
        [],
        Kind::Str {
            allowed: &["blue", "classic"]
        },
        Str("blue"),
        ProductIcon,
        Instant,
        true
    ),
    t!(
        "Theme",
        "system",
        [
            "system",
            "light",
            "dark",
            "solarized-light",
            "nord",
            "onedark",
            "dracula",
            "tokyonight",
            "catppuccin",
            "gruvbox",
            "monokai"
        ],
        Instant,
        true
    ),
    b!("UseCustomAccent", false, Instant, true),
    s!(
        "CustomAccentColor",
        [],
        Kind::Str { allowed: &[] },
        Str(""),
        Color,
        Instant,
        true
    ),
    s!(
        "density",
        ["Density"],
        Kind::Str { allowed: &[] },
        Str("2"),
        Density,
        Instant,
        true
    ),
    s!(
        "iconFontScale",
        ["IconFontScale"],
        Kind::F64 { min: 0., max: 5. },
        F64(0.),
        Scale,
        Instant,
        true
    ),
    s!(
        "listColumnWidth",
        ["ListColumnWidth"],
        Kind::Int {
            min: 150,
            max: 500,
            allowed: &[]
        },
        Int(250),
        Typed,
        Instant,
        true
    ),
    t!(
        "IconPack",
        "system",
        ["system", "remix", "phosphor", "tabler"],
        Instant,
        true
    ),
    b!("FolderCustomIconsEnabled", false, Instant, true),
    b!("FolderTagsEnabled", false, Instant, true),
    s!(
        "AnimationsEnabled",
        ["animationsEnabled"],
        Kind::Bool,
        Bool(true),
        Typed,
        Instant,
        true
    ),
    t!(
        "FontFamily",
        "Segoe UI Variable",
        [
            "Segoe UI Variable",
            "Inter",
            "Geist",
            "Noto Sans SC",
            "Pretendard",
            "Arial",
            "Verdana",
            "Calibri",
            "Cascadia Code",
            "Consolas",
            "Courier New",
            "Malgun Gothic",
            "Microsoft YaHei UI",
            "Yu Gothic UI"
        ],
        Instant,
        true
    ),
    s!(
        "showHiddenFiles",
        ["ShowHiddenFiles"],
        Kind::Bool,
        Bool(false),
        Typed,
        Instant,
        true
    ),
    s!(
        "showFileExtensions",
        ["ShowFileExtensions"],
        Kind::Bool,
        Bool(true),
        Typed,
        Instant,
        true
    ),
    b!("ShowCheckboxes", false, Instant, true),
    s!(
        "millerClickBehavior",
        ["MillerClickBehavior"],
        Kind::Str {
            allowed: &["single", "double"]
        },
        Str("single"),
        Typed,
        Instant,
        true
    ),
    i!(
        "ZipLegacyCodePage",
        0,
        0,
        1252,
        [0, 949, 936, 950, 932, 1252],
        Instant,
        true
    ),
    s!(
        "showThumbnails",
        ["ShowThumbnails"],
        Kind::Bool,
        Bool(true),
        Typed,
        Instant,
        true
    ),
    b!("EnableQuickLook", true, NextUse, true),
    b!("PreviewShowFolderInfo", false, NextUse, true),
    b!("ConfirmDelete", true, NextUse, true),
    i!(
        "UndoHistorySize",
        50,
        10,
        100,
        [10, 20, 50, 100],
        Instant,
        true
    ),
    b!("SidebarCollapsed", false, Instant, true),
    b!("SidebarAutoReveal", true, Instant, true),
    b!("SidebarShowHome", true, Instant, true),
    b!("SidebarShowFavorites", true, Instant, true),
    b!("SidebarShowLocalDrives", true, Instant, true),
    b!("SidebarShowCloud", true, Instant, true),
    b!("SidebarShowNetwork", true, Instant, true),
    b!("SidebarShowRecycleBin", true, Instant, true),
    b!("ShowFavoritesTree", false, Instant, true),
    b!("ShelfEnabled", true, Instant, true),
    b!("ShelfAutoCollapse", true, Instant, false),
    b!("ShowCopilotMenu", false, NextUse, true),
    b!("ShowContextMenu", true, Instant, true),
    j!("KeyBindingsJson", "", bindings, Instant, true),
    t!(
        "DefaultTerminal",
        "wt",
        ["wt", "powershell", "cmd"],
        NextUse,
        true
    ),
    b!("ShowGitIntegration", true, Instant, true),
    b!("ShowHexPreview", false, NextUse, true),
    b!("ShowFileHash", false, NextUse, true),
    b!("UseIsolatedThumbnails", true, NextUse, true),
    b!("OnboardingDisabled", false, Restart, true),
    b!("OnboardingCompleted", false, Restart, false),
    b!("ExecutableIconsEnabled", true, NextUse, true),
    b!("ShowShellExtensions", false, NextUse, true),
    b!("ShowWindowsShellExtras", true, NextUse, true),
    s!(
        "lastUsedFolderViewMode",
        ["LastUsedFolderViewMode"],
        Kind::Int {
            min: 0,
            max: 8,
            allowed: &[0, 1, 2, 3, 4, 5, 8]
        },
        Int(0),
        Typed,
        Instant,
        true
    ),
    s!(
        "millerColumnWidthsJson",
        ["MillerColumnWidthsJson"],
        Kind::Json { validate: widths },
        Str("{}"),
        Typed,
        Instant,
        true
    ),
    b!("ColorLabelsExpanded", true, Instant, true),
    b!("SidebarLocalExpanded", true, Instant, false),
    b!("SidebarCloudExpanded", true, Instant, false),
    b!("SidebarNetworkExpanded", true, Instant, false),
    j!("FavoritesOrderJson", "[]", paths, Instant, true),
    j!("SidebarLayoutJson", "[]", sidebar_layout, Instant, true),
    j!("SidebarSectionOrderJson", "[]", paths, Instant, true),
    j!("SidebarLabelOrderJson", "[]", paths, Instant, true),
    j!("SidebarDriveOrderJson", "[]", paths, Instant, true),
    j!("SidebarCloudOrderJson", "[]", paths, Instant, true),
    j!("SidebarNetworkOrderJson", "[]", paths, Instant, true),
    j!("PreviewLabelPresetsJson", "[]", labels, NextUse, true),
    j!("PreviewToolbarOrderJson", "[]", toolbar, NextUse, true),
    s!(
        "CustomSidebarWidth",
        [],
        Kind::F64 {
            min: 120.,
            max: 600.
        },
        F64(200.),
        Typed,
        Instant,
        true
    ),
    b!("PersistentIndexEnabled", true, Instant, false),
    b!("IndexExternalDrivesEnabled", true, Instant, false),
    s!(
        "IndexRootsJson",
        [],
        Kind::Json { validate: roots },
        DefaultValue::Null,
        Typed,
        Instant,
        false
    ),
    j!("IndexExcludedPathsJson", "[]", paths, Instant, false),
    b!("SearchWindowEnabled", false, Instant, true),
    t!("SearchWindowShortcut", "DoubleCtrl", [], Instant, true),
    t!(
        "SearchWindowShortcutMode",
        "Single",
        ["Single", "Both", "None"],
        Instant,
        true
    ),
    t!("SearchWindowLastShortcut", "", [], Instant, true),
    b!("SearchWindowIgnoreFullscreen", true, Instant, true),
    j!("SearchWindowPosition", "", valid_position, Instant, true),
    j!(
        "SearchWindowIgnoredProgramsJson",
        "[]",
        valid_programs,
        Instant,
        true
    ),
    b!("SearchWindowWebEnabled", true, NextUse, true),
    b!("SearchWindowSuggestions", true, Instant, true),
    j!("SearchWindowWebJson", "", usual_or_own, NextUse, true),
    j!("SearchWindowCommandsJson", "", usual_or_own, NextUse, true),
    j!("SearchWindowActionsJson", "", usual_or_own, NextUse, true),
    // Download rules and their global switch.
    j!("DownloadRulesJson", "[]", usual_or_own, Instant, true),
    b!("DownloadRulesEnabled", false, Instant, true),
    b!("DownloadTakeover", false, Instant, true),
    j!("DownloadTakeoverExcludedJson", "[]", array, Instant, true),
    // Completed download organization tasks, in days.
    i!("DownloadHistoryDays", 7, 1, 90, [], Instant, true),
    // Built-in downloader. A zero byte rate is unlimited.
    i!("DownloaderMaxActive", 10, 1, 10, [], Instant, true),
    i!(
        "DownloaderSpeedLimit",
        0,
        0,
        9_007_199_254_740_991,
        [],
        Instant,
        true
    ),
    j!("SearchFiltersJson", "", usual_or_own, NextUse, true),
    s!(
        "RecentItemsJson",
        [],
        Kind::Json {
            validate: super::RecentItems::valid
        },
        DefaultValue::Null,
        Typed,
        NextUse,
        false
    ),
    t!("RecentCommandIds", "", [], NextUse, false),
    j!("SearchPicksJson", "[]", array, NextUse, false),
    j!("SearchWindowPicksJson", "[]", array, NextUse, false),
    s!(
        "MillerHorizontalWheelZoneDip",
        [],
        Kind::F64 { min: 0., max: 240. },
        F64(64.),
        Typed,
        NextUse,
        false
    ),
    s!(
        "millerSortColumn",
        ["MillerSortBy"],
        Kind::Str {
            allowed: &["Name", "Modified", "Type", "Size", "Git"]
        },
        Str("Name"),
        Typed,
        NextUse,
        true
    ),
    s!(
        "millerSortAscending",
        ["MillerSortAsc"],
        Kind::Bool,
        Bool(true),
        Typed,
        NextUse,
        true
    ),
    t!(
        "ExplicitViewGroupBy",
        "None",
        ["None", "Name", "DateModified", "Type", "Size"],
        NextUse,
        true
    ),
    b!("UpdateAutoCheck", true, Instant, true),
    // Unix epoch milliseconds of the last update check (0 = never checked).
    i!(
        "UpdateLastCheck",
        0,
        0,
        9_000_000_000_000_000,
        [],
        Instant,
        false
    ),
    t!("UpdateNotifiedVersion", "", [], Instant, false),
];

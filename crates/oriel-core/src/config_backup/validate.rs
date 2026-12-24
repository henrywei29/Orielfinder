use super::*;
use crate::{
    session::{Session, TabKind, TabRecord},
    settings::schema::Kind,
};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidReason {
    TooLarge,
    Encoding,
    Json,
    Envelope,
    Format,
    Version,
    UnknownPreference,
    PreferenceType,
    PreferenceValue,
    DuplicatePreference,
    Workspace,
    Tab,
    UnsafePath,
}
impl InvalidReason {
    /// Stable, non-sensitive log/perf kind; never includes keys, paths or file contents.
    pub const fn kind(self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::Encoding => "encoding",
            Self::Json => "json",
            Self::Envelope => "envelope",
            Self::Format => "format",
            Self::Version => "version",
            Self::UnknownPreference => "unknown_preference",
            Self::PreferenceType => "preference_type",
            Self::PreferenceValue => "preference_value",
            Self::DuplicatePreference => "duplicate_preference",
            Self::Workspace => "workspace",
            Self::Tab => "tab",
            Self::UnsafePath => "unsafe_path",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AdjustedPreference {
    pub key: String,
    pub from: Value,
    pub to: Value,
}

#[derive(Clone, Debug)]
pub struct ImportPlan {
    pub format_was_legacy_name: bool,
    pub prefs: Vec<(String, Value)>,
    pub ignored: Vec<String>,
    pub adjusted: Vec<AdjustedPreference>,
    pub workspaces: Vec<NamedWorkspace>,
}

/// Full validation and normalization. No writes or filesystem probes occur here.
/// A legacy-typed spelling of an equal value (e.g. `"IconFontScale": "2.5"` for
/// the v2 number 2.5, as this app itself exports it) is not an adjustment.
fn same_value(file: &Value, normalized: &Value) -> bool {
    let number = |v: &Value| {
        v.as_f64()
            .or_else(|| v.as_str()?.trim().parse::<f64>().ok())
    };
    file == normalized || matches!((number(file), number(normalized)), (Some(a), Some(b)) if a == b)
}

pub fn parse(bytes: &[u8]) -> Result<ImportPlan, InvalidReason> {
    use InvalidReason::*;
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Err(TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Encoding)?;
    let doc: Value =
        serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).map_err(|_| Json)?;
    let object = doc.as_object().ok_or(Envelope)?;
    let format = object
        .get("format")
        .and_then(Value::as_str)
        .ok_or(Envelope)?;
    if !matches!(format, FORMAT | "SPAN Dev Configuration") {
        return Err(Format);
    }
    if object.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(Version);
    }
    let preferences = object
        .get("preferences")
        .and_then(Value::as_object)
        .ok_or(Envelope)?;
    let workspaces = object
        .get("workspaces")
        .and_then(Value::as_array)
        .ok_or(Envelope)?;
    let mut plan = ImportPlan {
        format_was_legacy_name: format != FORMAT,
        prefs: vec![],
        ignored: vec![],
        adjusted: vec![],
        workspaces: vec![],
    };
    let mut prefs = BTreeMap::new();
    for (key, value) in preferences {
        let spec = schema::find(key).filter(|s| s.backup);
        let legacy = LEGACY_TYPES
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, t)| *t)
            .or_else(|| spec.and_then(|s| export_name(s).1));
        if spec.is_none() && legacy.is_none() {
            return Err(UnknownPreference);
        }
        let legacy_type = legacy.is_some_and(|kind| match kind {
            Bool => value.is_boolean(),
            Int => value.as_i64().is_some(),
            Double => value.as_f64().is_some(),
            Text => value.is_string(),
        });
        let v2_type = spec.is_some_and(|s| match s.kind {
            Kind::Bool => value.is_boolean(),
            Kind::Int { .. } => value.as_i64().is_some(),
            Kind::F64 { .. } => value.as_f64().is_some(),
            Kind::Str { .. } => value.is_string(),
            Kind::Json { validate } => value.is_string() || validate(value),
        });
        if !legacy_type && !v2_type {
            return Err(PreferenceType);
        }
        let rule_key = spec.map_or(key.as_str(), |s| export_name(s).0);
        validate_value(rule_key, value, spec)?;
        if let Some(spec) = spec {
            let normalized = spec.normalize(value.clone());
            if !same_value(value, &normalized) {
                plan.adjusted.push(AdjustedPreference {
                    key: spec.key.into(),
                    from: value.clone(),
                    to: normalized.clone(),
                });
            }
            if prefs.insert(spec.key.to_string(), normalized).is_some() {
                return Err(DuplicatePreference);
            }
        } else {
            plan.ignored.push(key.clone());
        }
    }
    plan.prefs = prefs.into_iter().collect();
    plan.ignored.sort();
    plan.workspaces = parse_workspaces(workspaces)?;
    Ok(plan)
}

fn validate_value(
    key: &str,
    value: &Value,
    spec: Option<&SettingSpec>,
) -> Result<(), InvalidReason> {
    use InvalidReason::*;
    if let Some(n) = value.as_i64() {
        if !(0..=100000).contains(&n)
            || matches!(
                key,
                "PreviewZoomModifier"
                    | "MillerFolderOpenAlignment"
                    | "MultiPaneLayoutMode"
                    | "MultiPaneTileArrangement"
                    | "StartupBehavior"
                    | "Tab1StartupBehavior"
                    | "Tab2StartupBehavior"
            ) && n > 2
            || key == "ZipLegacyCodePage" && ![0, 949, 936, 950, 932, 1252].contains(&n)
            || key == "DefaultViewMode" && n > 4
            || key == "LastUsedFolderViewMode" && ![0, 1, 2, 3, 4, 5, 8].contains(&n)
            || (key.ends_with("ViewMode") || key == "IconSize") && ViewMode::from_i64(n).is_none()
        {
            return Err(PreferenceValue);
        }
    }
    if value.is_number()
        && !value
            .as_f64()
            .is_some_and(|n| n.is_finite() && (0.0..=100000.0).contains(&n))
    {
        return Err(PreferenceValue);
    }
    if key.ends_with("Path")
        && value
            .as_str()
            .is_some_and(|p| !schema::valid_startup_path(p))
    {
        return Err(UnsafePath);
    }
    if matches!(key, "PreviewLabelPresetsJson" | "PreviewToolbarOrderJson") {
        if let Some(SettingSpec {
            kind: Kind::Json { validate },
            ..
        }) = spec
        {
            if !validate(value) {
                return Err(PreferenceValue);
            }
        }
    }
    if matches!(key, "KeyBindingsJson" | "FavoritesOrderJson") {
        if value.as_str() == Some("") {
            return Ok(());
        }
        let parsed;
        let nested = if let Some(text) = value.as_str() {
            parsed = serde_json::from_str::<Value>(text).map_err(|_| PreferenceValue)?;
            &parsed
        } else {
            value
        };
        if key == "FavoritesOrderJson" {
            for path in nested.as_array().ok_or(PreferenceValue)? {
                if !schema::valid_startup_path(path.as_str().ok_or(PreferenceValue)?) {
                    return Err(UnsafePath);
                }
            }
        } else {
            if nested.get("version").and_then(Value::as_u64) != Some(1) {
                return Err(PreferenceValue);
            }
            for row in nested
                .get("overrides")
                .and_then(Value::as_array)
                .ok_or(PreferenceValue)?
            {
                if !row
                    .get("command")
                    .and_then(Value::as_str)
                    .is_some_and(nonempty)
                    || !row
                        .get("keys")
                        .and_then(Value::as_array)
                        .is_some_and(|keys| {
                            keys.iter().all(|key| key.as_str().is_some_and(nonempty))
                        })
                {
                    return Err(PreferenceValue);
                }
            }
        }
    }
    Ok(())
}

fn nonempty(s: &str) -> bool {
    !s.trim().is_empty()
}

pub(super) fn parse_workspaces(values: &[Value]) -> Result<Vec<NamedWorkspace>, InvalidReason> {
    use InvalidReason::*;
    let mut ids = HashSet::new();
    values
        .iter()
        .map(|w| {
            let id = w
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| nonempty(id) && *id != "_autosave")
                .ok_or(Workspace)?;
            if !ids.insert(id) {
                return Err(Workspace);
            }
            let name = w
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| nonempty(s))
                .ok_or(Workspace)?;
            let tabs = w
                .get("tabs")
                .and_then(Value::as_array)
                .filter(|t| !t.is_empty())
                .ok_or(Workspace)?;
            let active = w
                .get("activeTabIndex")
                .and_then(Value::as_u64)
                .filter(|i| *i < tabs.len() as u64)
                .ok_or(Workspace)? as usize;
            let mut tab_ids = HashSet::new();
            let tabs = tabs
                .iter()
                .map(|tab| {
                    let id = tab
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|s| nonempty(s))
                        .ok_or(Tab)?;
                    if !tab_ids.insert(id) {
                        return Err(Tab);
                    }
                    let path = tab.get("path").and_then(Value::as_str).ok_or(Tab)?;
                    let header = tab.get("header").and_then(Value::as_str).ok_or(Tab)?;
                    if !schema::valid_startup_path(path) {
                        return Err(UnsafePath);
                    }
                    let view = tab
                        .get("viewMode")
                        .and_then(Value::as_i64)
                        .and_then(ViewMode::from_i64)
                        .ok_or(Tab)?;
                    let icon = tab
                        .get("iconSize")
                        .and_then(Value::as_i64)
                        .and_then(ViewMode::from_i64)
                        .ok_or(Tab)?;
                    let icon_size = match tab.get("iconPixelSize") {
                        None => icon.icon_pixel_size(),
                        Some(value) => value
                            .as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .filter(|n| *n > 0)
                            .ok_or(Tab)?,
                    };
                    let kind = match tab.get("kind").and_then(Value::as_str) {
                        Some("folder") => TabKind::Folder,
                        Some("home") => TabKind::Home,
                        Some("bin") => TabKind::Bin,
                        Some("disk") => TabKind::Disk,
                        None if !tab.as_object().is_some_and(|o| o.contains_key("kind")) => {
                            match view {
                                ViewMode::Home => TabKind::Home,
                                ViewMode::RecycleBin => TabKind::Bin,
                                _ => TabKind::Folder,
                            }
                        }
                        _ => return Err(Tab),
                    };
                    Ok(TabRecord {
                        id: id.into(),
                        header: header.into(),
                        path: matches!(kind, TabKind::Folder | TabKind::Disk).then(|| path.into()),
                        view,
                        icon_size,
                        kind,
                    })
                })
                .collect::<Result<_, _>>()?;
            let date = |key| match w.get(key) {
                None => Ok("0001-01-01T00:00:00Z".to_string()),
                Some(v) => v
                    .as_str()
                    .filter(|s| nonempty(s))
                    .map(str::to_owned)
                    .ok_or(Workspace),
            };
            Ok(NamedWorkspace {
                id: id.into(),
                name: name.into(),
                session: Session { tabs, active },
                created_at: date("createdAt")?,
                last_used_at: date("lastUsedAt")?,
            })
        })
        .collect()
}

pub(crate) fn validate_imported_workspaces(incoming: &[NamedWorkspace]) -> io::Result<()> {
    if incoming.iter().any(|w| w.id == "_autosave") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "reserved workspace",
        ));
    }
    parse_workspaces(&workspace_values(incoming))
        .map(|_| ())
        .map_err(|r| io::Error::new(io::ErrorKind::InvalidInput, r.kind()))
}

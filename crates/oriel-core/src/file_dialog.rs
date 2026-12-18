//! File picker wire format and platform-independent rules (one-based filter indices).
use crate::json::{json, Value};
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

/// Client sends this byte after connecting and before receiving its request frame.
pub const PICKER_READY: u8 = 1;
/// Maximum length of a UTF-8 payload, excluding the u32 little-endian length.
pub const MAX_FRAME: usize = 4 * 1024 * 1024;

pub const CLSID_FILE_SAVE_DIALOG_STR: &str = "{C0B4E2F3-BA21-4773-8DBA-335EC946EB8B}";
pub const CLSID_FILE_OPEN_DIALOG_STR: &str = "{DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerMode {
    Save,
    OpenSingle,
    OpenMulti,
    PickFolders,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTypeFilter {
    pub label: String,
    pub spec: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerRequest {
    pub mode: PickerMode,
    pub options: u32,
    pub title: Option<String>,
    pub ok_label: Option<String>,
    pub file_name_label: Option<String>,
    pub initial_folder: Option<PathBuf>,
    pub initial_file_name: String,
    pub default_ext: Option<String>,
    pub file_types: Vec<FileTypeFilter>,
    pub file_type_index: u32,
    pub owner_hwnd: isize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerResponse {
    Accepted {
        paths: Vec<PathBuf>,
        file_type_index: u32,
    },
    Cancelled,
    FallbackToNative {
        folder: Option<PathBuf>,
        file_name: String,
        file_type_index: u32,
    },
}

type Decode<T> = Result<T, &'static str>;

// Ordinary paths are JSON strings. Preserve unpaired Windows surrogates as UTF-16 units.
fn path_value(path: &Path) -> Value {
    match path.to_str() {
        Some(s) => Value::from(s),
        None => json!({"wide":path.as_os_str().encode_wide().collect::<Vec<_>>()}),
    }
}
fn decode_path(value: &Value) -> Decode<PathBuf> {
    if let Some(s) = value.as_str() {
        return Ok(s.into());
    }
    let units = value["wide"]
        .as_array()
        .ok_or("expected path")?
        .iter()
        .map(|u| {
            u.as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .ok_or("invalid path unit")
        })
        .collect::<Decode<Vec<_>>>()?;
    Ok(OsString::from_wide(&units).into())
}
fn optional<T>(v: &Value, key: &str, read: impl FnOnce(&Value) -> Decode<T>) -> Decode<Option<T>> {
    match v.get(key).ok_or("missing field")? {
        Value::Null => Ok(None),
        x => read(x).map(Some),
    }
}
fn string(v: &Value) -> Decode<String> {
    v.as_str().map(str::to_owned).ok_or("expected string")
}
fn number(v: &Value) -> Decode<u32> {
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or("expected u32")
}

impl PickerRequest {
    pub fn to_json_string(&self) -> String {
        let types = self
            .file_types
            .iter()
            .map(|f| json!({"label":f.label,"spec":f.spec}))
            .collect::<Vec<_>>();
        let mode = match self.mode {
            PickerMode::Save => "Save",
            PickerMode::OpenSingle => "OpenSingle",
            PickerMode::OpenMulti => "OpenMulti",
            PickerMode::PickFolders => "PickFolders",
        };
        json!({"mode":mode,"options":self.options,"title":self.title,"ok_label":self.ok_label,
            "file_name_label":self.file_name_label,"initial_folder":self.initial_folder.as_deref().map(path_value),
            "initial_file_name":self.initial_file_name,"default_ext":self.default_ext,"file_types":types,
            "file_type_index":self.file_type_index,"owner_hwnd":self.owner_hwnd}).to_string()
    }
    pub fn from_json_str(input: &str) -> Decode<Self> {
        let v: Value = crate::json::from_str(input).map_err(|_| "invalid JSON")?;
        Ok(Self {
            mode: match v["mode"].as_str() {
                Some("Save") => PickerMode::Save,
                Some("OpenSingle") => PickerMode::OpenSingle,
                Some("OpenMulti") => PickerMode::OpenMulti,
                Some("PickFolders") => PickerMode::PickFolders,
                _ => return Err("invalid mode"),
            },
            options: number(&v["options"])?,
            title: optional(&v, "title", string)?,
            ok_label: optional(&v, "ok_label", string)?,
            file_name_label: optional(&v, "file_name_label", string)?,
            initial_folder: optional(&v, "initial_folder", decode_path)?,
            initial_file_name: string(&v["initial_file_name"])?,
            default_ext: optional(&v, "default_ext", string)?,
            file_types: v["file_types"]
                .as_array()
                .ok_or("expected filters")?
                .iter()
                .map(|f| {
                    Ok(FileTypeFilter {
                        label: string(&f["label"])?,
                        spec: string(&f["spec"])?,
                    })
                })
                .collect::<Decode<_>>()?,
            file_type_index: number(&v["file_type_index"])?,
            owner_hwnd: v["owner_hwnd"]
                .as_i64()
                .and_then(|x| isize::try_from(x).ok())
                .ok_or("invalid owner")?,
        })
    }
}
impl PickerResponse {
    pub fn to_json_string(&self) -> String {
        match self {
            Self::Cancelled=>json!({"kind":"Cancelled"}),
            Self::Accepted{paths,file_type_index}=>json!({"kind":"Accepted","paths":paths.iter().map(|p|path_value(p)).collect::<Vec<_>>(),"file_type_index":file_type_index}),
            Self::FallbackToNative{folder,file_name,file_type_index}=>json!({"kind":"FallbackToNative","folder":folder.as_deref().map(path_value),"file_name":file_name,"file_type_index":file_type_index})
        }.to_string()
    }
    pub fn from_json_str(input: &str) -> Decode<Self> {
        let v: Value = crate::json::from_str(input).map_err(|_| "invalid JSON")?;
        match v["kind"].as_str() {
            Some("Cancelled") => Ok(Self::Cancelled),
            Some("Accepted") => Ok(Self::Accepted {
                paths: v["paths"]
                    .as_array()
                    .ok_or("expected paths")?
                    .iter()
                    .map(decode_path)
                    .collect::<Decode<_>>()?,
                file_type_index: number(&v["file_type_index"])?,
            }),
            Some("FallbackToNative") => Ok(Self::FallbackToNative {
                folder: optional(&v, "folder", decode_path)?,
                file_name: string(&v["file_name"])?,
                file_type_index: number(&v["file_type_index"])?,
            }),
            _ => Err("invalid response"),
        }
    }
}

pub fn parse_filter_patterns(spec: &str) -> Vec<String> {
    spec.split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn matches_filter_spec(file_name: &str, spec: &str) -> bool {
    let name: Vec<_> = file_name.to_uppercase().chars().collect();
    parse_filter_patterns(spec).iter().any(|pat| {
        if matches!(pat.as_str(), "*" | "*.*") {
            return true;
        }
        let pattern: Vec<_> = pat.to_uppercase().chars().collect();
        // Retry only the most recent star, without recursion or exponential branching.
        let (mut i, mut j, mut star, mut start) = (0, 0, None, 0);
        while i < name.len() {
            match pattern.get(j) {
                Some('*') => {
                    j += 1;
                    star = Some(j);
                    start = i;
                }
                Some(ch) if *ch == '?' || *ch == name[i] => {
                    i += 1;
                    j += 1;
                }
                _ => {
                    if let Some(next) = star {
                        start += 1;
                        i = start;
                        j = next;
                    } else {
                        return false;
                    }
                }
            }
        }
        pattern[j..].iter().all(|&ch| ch == '*')
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    Invalid,
    Reserved,
}

fn invalid(c: char) -> bool {
    c.is_control() || r#"/\:<>"|?*"#.contains(c)
}
fn validate(name: &str) -> Result<(), NameError> {
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.ends_with(['.', ' ']) || name.chars().any(invalid) {
        return Err(NameError::Invalid);
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches!(
            stem.as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        )
    {
        return Err(NameError::Reserved);
    }
    Ok(())
}

fn extensions<'a>(
    types: &'a [FileTypeFilter],
    index: u32,
    default: Option<&'a str>,
) -> Vec<&'a str> {
    let concrete = |s: &&str| !s.is_empty() && !s.ends_with(['.', ' ']) && !s.chars().any(invalid);
    let mut exts: Vec<_> = index
        .checked_sub(1)
        .and_then(|i| types.get(i as usize))
        .into_iter()
        .flat_map(|f| f.spec.split(';'))
        .filter_map(|p| p.trim().strip_prefix("*."))
        .filter(concrete)
        .collect();
    if exts.is_empty() {
        exts.extend(
            default
                .map(|s| s.trim().trim_start_matches('.'))
                .filter(concrete),
        )
    }
    exts
}

fn stem<'a>(name: &'a str, exts: &[&str]) -> Option<&'a str> {
    name.match_indices('.').find_map(|(pos, _)| {
        let suffix = &name[pos + 1..];
        exts.iter()
            .any(|ext| ext.to_uppercase() == suffix.to_uppercase())
            .then_some(&name[..pos])
    })
}
pub fn resolve_save_file_name(
    raw_input: &str,
    default_ext: Option<&str>,
    file_types: &[FileTypeFilter],
    file_type_index: u32,
) -> Result<String, NameError> {
    let input = raw_input.trim();
    if let Some(literal) = input.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        validate(literal)?;
        return Ok(literal.into());
    }
    validate(input)?;
    let exts = extensions(file_types, file_type_index, default_ext);
    if let Some(ext) = exts.first().filter(|_| stem(input, &exts).is_none()) {
        return Ok(format!("{input}.{ext}"));
    }
    Ok(input.into())
}

pub fn switch_filter_file_name(
    current_input: &str,
    old_index: u32,
    new_index: u32,
    default_ext: Option<&str>,
    file_types: &[FileTypeFilter],
) -> String {
    let input = current_input.trim();
    let new = extensions(file_types, new_index, default_ext);
    if new.is_empty()
        || old_index == new_index
        || validate(input).is_err()
        || stem(input, &new).is_some()
    {
        return current_input.into();
    }
    let old = extensions(file_types, old_index, default_ext);
    let base = stem(input, &old).unwrap_or(input);
    resolve_save_file_name(base, default_ext, file_types, new_index)
        .unwrap_or_else(|_| current_input.into())
}

/// Snapshot translated labels and format patterns when opening a picker or its settings.
pub struct PickerText {
    pub title_save: &'static str,
    pub title_open: &'static str,
    pub title_pick_folder: &'static str,
    pub current_folder: &'static str,
    pub current_folder_tip: &'static str,
    pub no_active_window: &'static str,
    pub new_folder: &'static str,
    pub new_folder_placeholder: &'static str,
    pub native_dialog: &'static str,
    pub native_dialog_tip: &'static str,
    pub file_name: &'static str,
    pub save_as_type: &'static str,
    pub file_type: &'static str,
    pub save: &'static str,
    pub open: &'static str,
    pub select_folder: &'static str,
    pub cancel: &'static str,
    pub overwrite_title: &'static str,
    pub overwrite_body: &'static str,
    pub file_not_found: &'static str,
    pub path_not_found: &'static str,
    pub invalid_file_name: &'static str,
    pub file_dialog_takeover: &'static str,
    pub file_dialog_takeover_checking: &'static str,
    pub file_dialog_takeover_on: &'static str,
    pub file_dialog_takeover_off: &'static str,
    pub file_dialog_takeover_conflict: &'static str,
    pub file_dialog_takeover_failed: &'static str,
}
impl PickerText {
    pub fn current() -> Self {
        use crate::catalogue::{current, Key};
        Self {
            title_save: current(Key::FileDialog_TitleSave),
            title_open: current(Key::FileDialog_TitleOpen),
            title_pick_folder: current(Key::FileDialog_TitlePickFolder),
            current_folder: current(Key::FileDialog_CurrentFolder),
            current_folder_tip: current(Key::FileDialog_CurrentFolderTip),
            no_active_window: current(Key::FileDialog_NoActiveWindow),
            new_folder: current(Key::FileDialog_NewFolder),
            new_folder_placeholder: current(Key::FileDialog_NewFolderPlaceholder),
            native_dialog: current(Key::FileDialog_NativeDialog),
            native_dialog_tip: current(Key::FileDialog_NativeDialogTip),
            file_name: current(Key::FileDialog_FileName),
            save_as_type: current(Key::FileDialog_SaveAsType),
            file_type: current(Key::FileDialog_FileType),
            save: current(Key::FileDialog_Save),
            open: current(Key::FileDialog_Open),
            select_folder: current(Key::FileDialog_SelectFolder),
            cancel: current(Key::FileDialog_Cancel),
            overwrite_title: current(Key::FileDialog_OverwriteTitle),
            overwrite_body: current(Key::FileDialog_OverwriteBody),
            file_not_found: current(Key::FileDialog_FileNotFound),
            path_not_found: current(Key::FileDialog_PathNotFound),
            invalid_file_name: current(Key::FileDialog_InvalidFileName),
            file_dialog_takeover: current(Key::Settings_FileDialogTakeover),
            file_dialog_takeover_checking: current(Key::Settings_FileDialogTakeoverChecking),
            file_dialog_takeover_on: current(Key::Settings_FileDialogTakeoverOn),
            file_dialog_takeover_off: current(Key::Settings_FileDialogTakeoverOff),
            file_dialog_takeover_conflict: current(Key::Settings_FileDialogTakeoverConflict),
            file_dialog_takeover_failed: current(Key::Settings_FileDialogTakeoverFailed),
        }
    }
}

#[cfg(test)]
mod tests;

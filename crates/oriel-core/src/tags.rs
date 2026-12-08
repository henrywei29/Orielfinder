//! Identity-scoped colour labels. Only load, lookup and mutation perform I/O.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf, Prefix},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, MutexGuard,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum FolderTagColor {
    #[default]
    None,
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Gray,
}
use FolderTagColor::{Blue, Gray, Green, Orange, Purple, Red, Yellow};
pub const COLORS: [FolderTagColor; 7] = [Red, Orange, Yellow, Green, Blue, Purple, Gray];
pub const DOT_COLORS: [FolderTagColor; 8] = [
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Gray,
    FolderTagColor::None,
];
impl FolderTagColor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "None",
            Red => "Red",
            Orange => "Orange",
            Yellow => "Yellow",
            Green => "Green",
            Blue => "Blue",
            Purple => "Purple",
            Gray => "Gray",
        }
    }
    pub fn rgb(self) -> u32 {
        match self {
            Red => 0xE84855,
            Orange => 0xF5922A,
            Yellow => 0xE2B714,
            Green => 0x3DAA5A,
            Blue => 0x2F8CE0,
            Purple => 0x9B6CD8,
            Gray | Self::None => 0x8D949E,
        }
    }
}
pub fn parse_color(s: &str) -> Option<FolderTagColor> {
    DOT_COLORS
        .into_iter()
        .find(|c| c.as_str().eq_ignore_ascii_case(s))
}
pub fn validate_name(name: &str) -> Result<String, &'static str> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.chars().count() > 40 || name.chars().any(char::is_control) {
        return Err("Invalid colour label name");
    }
    Ok(trimmed.to_owned())
}
/// Settings EDIT policy: trim, then truncate by Unicode scalar count (not UTF-16).
/// Retain the store's existing rejection of control characters.
pub fn editor_name(name: &str) -> Result<String, &'static str> {
    if name.chars().any(char::is_control) {
        return Err("Invalid colour label name");
    }
    validate_name(&name.trim().chars().take(40).collect::<String>())
}
pub fn parse_label_uri(input: &str) -> Option<FolderTagColor> {
    let s = input.trim_matches(|c: char| c.is_whitespace() || c == '"' || c == '\'');
    s.get(..9)?
        .eq_ignore_ascii_case("labels://")
        .then_some(())?;
    let color = s[9..].trim_end_matches('/');
    if color.is_empty() {
        Some(FolderTagColor::None)
    } else {
        parse_color(color).filter(|c| *c != FolderTagColor::None)
    }
}
pub fn label_uri(color: FolderTagColor) -> String {
    if color == FolderTagColor::None {
        "labels://".into()
    } else {
        format!("labels://{}", color.as_str())
    }
}

pub fn normalize_path(value: &str) -> Option<PathBuf> {
    if value.contains("://") || value.contains('\0') {
        return None;
    }
    let s = value.replace('/', "\\");
    let path = Path::new(&s);
    if !path.is_absolute() {
        return None;
    }
    let mut parts = path.components();
    let Component::Prefix(prefix) = parts.next()? else {
        return None;
    };
    match prefix.kind() {
        Prefix::Disk(_) => {}
        Prefix::UNC(server, share)
            if !server.is_empty()
                && !share.is_empty()
                && server != "."
                && server != ".."
                && share != "."
                && share != ".." => {}
        _ => return None,
    }
    let mut out = PathBuf::from(prefix.as_os_str());
    out.push(r"\");
    for part in parts {
        match part {
            Component::Normal(name) if !name.to_str()?.contains(':') => out.push(name),
            Component::Normal(_) => return None,
            Component::ParentDir => {
                out.pop();
            }
            Component::RootDir | Component::CurDir => {}
            Component::Prefix(_) => return None,
        }
    }
    Some(out)
}
pub fn path_key(path: &Path) -> Option<String> {
    Some(normalize_path(path.to_str()?)?.to_str()?.to_lowercase())
}
pub fn is_drive_root(path: &Path) -> bool {
    path.to_str()
        .and_then(normalize_path)
        .is_some_and(|p| p.parent().is_none())
}
pub fn is_taggable(path: &Path) -> bool {
    path.to_str()
        .and_then(normalize_path)
        .and_then(|p| p.metadata().ok())
        .is_some_and(|m| m.is_file() || m.is_dir())
}

type Tags = BTreeMap<String, (PathBuf, FolderTagColor)>;
#[derive(Default)]
struct Index {
    tags: Tags,
    names: BTreeMap<FolderTagColor, String>,
}
impl Index {
    fn read(path: &Path) -> Result<Self, String> {
        match fs::read(path) {
            Ok(data) => Self::parse(&data),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        let invalid = "Invalid folder-tags.json";
        let value: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let root = value
            .as_object()
            .filter(|o| o.len() == 3 && o.get("Version").and_then(Value::as_u64) == Some(1))
            .ok_or(invalid)?;
        let tags = root.get("Tags").and_then(Value::as_object).ok_or(invalid)?;
        let names = root
            .get("Names")
            .and_then(Value::as_object)
            .ok_or(invalid)?;
        // Value coalesces identical JSON keys. In this validated three-object
        // schema every member has exactly one colon outside string literals.
        let (mut quoted, mut escaped, mut members) = (false, false, 0);
        for &b in bytes {
            if escaped {
                escaped = false;
            } else if quoted && b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                quoted = !quoted;
            } else if !quoted && b == b':' {
                members += 1;
            }
        }
        if members != 3 + tags.len() + names.len() {
            return Err(invalid.into());
        }
        let mut result = Self::default();
        for (path, color) in tags {
            let p = normalize_path(path).ok_or(invalid)?;
            let c = color.as_str().and_then(parse_color).ok_or(invalid)?;
            if result
                .tags
                .insert(path_key(&p).ok_or(invalid)?, (p, c))
                .is_some()
            {
                return Err(invalid.into());
            }
        }
        for (color, name) in names {
            let c = parse_color(color)
                .filter(|c| *c != FolderTagColor::None)
                .ok_or(invalid)?;
            let n = validate_name(name.as_str().ok_or(invalid)?)?;
            if result.names.insert(c, n).is_some() {
                return Err(invalid.into());
            }
        }
        Ok(result)
    }
    fn write(&self, path: &Path) -> io::Result<()> {
        let tags: BTreeMap<_, _> = self.tags.values().map(|(p, c)| (p, c.as_str())).collect();
        let names: BTreeMap<_, _> = self.names.iter().map(|(c, n)| (c.as_str(), n)).collect();
        let bytes = serde_json::to_vec_pretty(&json!({"Version":1,"Tags":tags,"Names":names}))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let (temp, mut file) = loop {
            let mut name = path.as_os_str().to_owned();
            name.push(format!(
                ".{}.{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let temp = PathBuf::from(name);
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .open(&temp)
            {
                Ok(f) => break (temp, f),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        let written = file.write_all(&bytes).and_then(|()| file.sync_all());
        drop(file);
        let result = written.and_then(|()| crate::settings::replace_file(&temp, path));
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
}
#[derive(Default)]
struct State {
    index: Index,
    cache: Tags,
    load_error: Option<String>,
}
pub struct FolderTagStore {
    path: PathBuf,
    writer: Mutex<()>,
    persistence: Mutex<bool>,
    state: Mutex<State>,
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
impl FolderTagStore {
    pub fn load(path: PathBuf) -> Self {
        let state = match Index::read(&path) {
            Ok(index) => State {
                index,
                ..Default::default()
            },
            Err(e) => State {
                load_error: Some(e),
                ..Default::default()
            },
        };
        Self {
            path,
            state: Mutex::new(state),
            writer: Mutex::new(()),
            persistence: Mutex::new(false),
        }
    }
    pub fn load_error(&self) -> Option<String> {
        lock(&self.state).load_error.clone()
    }
    pub fn entries(&self) -> usize {
        lock(&self.state).index.tags.len()
    }
    pub fn get_name(&self, c: FolderTagColor) -> Option<String> {
        lock(&self.state)
            .index
            .names
            .get(&c)
            .filter(|n| !n.is_empty())
            .cloned()
    }
    pub fn get_cached_tag(&self, p: &Path) -> Option<FolderTagColor> {
        let key = path_key(p)?;
        let s = lock(&self.state);
        s.index
            .tags
            .get(&key)
            .or_else(|| s.cache.get(&key))
            .map(|v| v.1)
    }
    pub fn get_tag(&self, p: &Path) -> FolderTagColor {
        if let Some(c) = self.get_cached_tag(p) {
            return c;
        }
        let _serial = lock(&self.writer);
        if self.load_error().is_some() {
            return FolderTagColor::None;
        }
        if let Some(c) = self.get_cached_tag(p) {
            return c;
        }
        let Some(path) = p.to_str().and_then(normalize_path) else {
            return FolderTagColor::None;
        };
        let color = path
            .is_dir()
            .then(|| fs::read(path.join("desktop.ini")).ok())
            .flatten()
            .and_then(|b| ini_color(&b))
            .unwrap_or_default();
        lock(&self.state)
            .cache
            .insert(path.to_string_lossy().to_lowercase(), (path, color));
        color
    }

    /// Wait only for local tag persistence, never a legacy desktop.ini/network lookup.
    pub fn close(&self) {
        *lock(&self.persistence) = true;
    }
    pub fn get_tagged_paths(&self, c: FolderTagColor) -> Vec<PathBuf> {
        if c == FolderTagColor::None {
            return vec![];
        }
        let s = lock(&self.state);
        let mut paths: Vec<_> = s
            .index
            .tags
            .iter()
            .chain(
                s.cache
                    .iter()
                    .filter(|(k, _)| !s.index.tags.contains_key(*k)),
            )
            .filter(|(_, (_, color))| *color == c)
            .collect();
        paths.sort_unstable_by(|a, b| a.0.cmp(b.0));
        paths.into_iter().map(|(_, v)| v.0.clone()).collect()
    }
    pub fn existing_tagged_paths(&self, c: FolderTagColor) -> Vec<PathBuf> {
        self.get_tagged_paths(c)
            .into_iter()
            .filter(|p| is_taggable(p))
            .collect()
    }
    fn change(
        &self,
        apply: impl FnOnce(&mut Index) -> Result<bool, String>,
        clear: &[String],
    ) -> Result<bool, String> {
        let _serial = lock(&self.writer);
        let closed = lock(&self.persistence);
        if *closed {
            return Err("Tag store closed".into());
        }
        if let Some(e) = self.load_error() {
            return Err(e);
        }
        let mut index = Index::read(&self.path).inspect_err(|e| {
            *lock(&self.state) = State {
                load_error: Some(e.clone()),
                ..Default::default()
            };
        })?;
        let changed = apply(&mut index)?;
        if changed {
            index.write(&self.path).map_err(|e| e.to_string())?;
        }
        let mut s = lock(&self.state);
        s.index = index;
        if !clear.is_empty() {
            s.cache
                .retain(|k, _| !clear.iter().any(|old| below(k, old)));
        }
        Ok(changed)
    }
    pub fn set_tag(&self, path: &Path, color: FolderTagColor) -> Result<(), String> {
        // Reachability may block; keep it outside the local persistence lifetime lock.
        let path = path
            .to_str()
            .and_then(normalize_path)
            .filter(|p| is_taggable(p))
            .ok_or("Path not found")?;
        self.change(
            |idx| {
                idx.tags
                    .insert(path.to_string_lossy().to_lowercase(), (path, color));
                Ok(true)
            },
            &[],
        )
        .map(|_| ())
    }
    pub fn set_name(&self, c: FolderTagColor, name: &str) -> Result<(), String> {
        self.change(
            |idx| {
                if c == FolderTagColor::None {
                    return Err("Cannot rename None".into());
                }
                let name = validate_name(name)?;
                if name.is_empty() {
                    idx.names.remove(&c);
                } else {
                    idx.names.insert(c, name);
                }
                Ok(true)
            },
            &[],
        )
        .map(|_| ())
    }
    pub fn move_path(&self, old: &Path, new: &Path) -> Result<bool, String> {
        self.move_paths(&[(old.to_owned(), new.to_owned())])
    }

    /// A two-phase batch rename may swap names. Remove all source records
    /// before publishing any destinations, including legacy tags in moved subtrees.
    pub fn move_paths(&self, pairs: &[(PathBuf, PathBuf)]) -> Result<bool, String> {
        if let Some(error) = self.load_error() {
            return Err(error);
        }
        let mut roots = Vec::with_capacity(pairs.len());
        let mut keys = Vec::with_capacity(pairs.len());
        for (old, new) in pairs {
            let old = old
                .to_str()
                .and_then(normalize_path)
                .filter(|p| !is_drive_root(p))
                .ok_or("Invalid source path")?;
            let new = new
                .to_str()
                .and_then(normalize_path)
                .filter(|p| is_taggable(p))
                .ok_or("Path not found")?;
            keys.push(old.to_string_lossy().to_lowercase());
            roots.push((old.components().count(), new));
        }
        self.change(
            |idx| {
                let mut moved = Vec::new();
                for (key, (depth, new)) in keys.iter().zip(roots) {
                    let state = lock(&self.state);
                    for (k, v) in state
                        .cache
                        .range(key.clone()..)
                        .take_while(|(k, _)| k.starts_with(key))
                    {
                        if below(k, key) && v.1 != FolderTagColor::None {
                            idx.tags.entry(k.clone()).or_insert_with(|| v.clone());
                        }
                    }
                    drop(state);
                    let sources: Vec<_> = idx
                        .tags
                        .range(key.clone()..)
                        .take_while(|(k, _)| k.starts_with(key))
                        .filter(|(k, _)| below(k, key))
                        .map(|(k, _)| k.clone())
                        .collect();
                    for source in sources {
                        if let Some((path, c)) = idx.tags.remove(&source) {
                            let mut dest = new.clone();
                            dest.extend(path.components().skip(depth));
                            moved.push((dest.to_string_lossy().to_lowercase(), (dest, c)));
                        }
                    }
                }
                let changed = !moved.is_empty();
                idx.tags.extend(moved);
                Ok(changed)
            },
            &keys,
        )
    }
}
fn below(key: &str, root: &str) -> bool {
    key == root || key.strip_prefix(root).is_some_and(|s| s.starts_with('\\'))
}
fn ini_color(bytes: &[u8]) -> Option<FolderTagColor> {
    let text = if let Some(bytes) = bytes.strip_prefix(&[0xff, 0xfe]) {
        String::from_utf16_lossy(
            &bytes
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect::<Vec<_>>(),
        )
    } else {
        String::from_utf8_lossy(bytes)
            .trim_start_matches('\u{feff}')
            .to_owned()
    };
    let mut section = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            section = line.eq_ignore_ascii_case("[Orielfolder]");
        } else if section {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim().eq_ignore_ascii_case("Tag") {
                    return parse_color(v.trim());
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closing_local_persistence_does_not_wait_for_a_legacy_tag_lookup() {
        let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../build/m87-tmp")
            .join(format!("r2-tag-lookup-release-{}.json", std::process::id()));
        let store = FolderTagStore::load(file.clone());
        // A stalled desktop.ini lookup owns this lock, but has no state-file handle.
        let lookup = lock(&store.writer);
        let before = std::time::Instant::now();
        store.close();
        assert!(before.elapsed() < std::time::Duration::from_millis(100));
        drop(lookup);
        assert!(store.set_name(FolderTagColor::Red, "late lookup").is_err());
        assert!(!file.exists());
    }
    #[test]
    fn palette_paths_and_names() {
        for c in DOT_COLORS {
            assert_eq!(parse_color(&c.as_str().to_uppercase()), Some(c));
        }
        assert_eq!(
            COLORS.map(FolderTagColor::rgb),
            [0xE84855, 0xF5922A, 0xE2B714, 0x3DAA5A, 0x2F8CE0, 0x9B6CD8, 0x8D949E]
        );
        assert_eq!(parse_label_uri(" \"LABELS://gREen///\" "), Some(Green));
        for bad in ["labels://None", "labels://7", "labels://red/child"] {
            assert_eq!(parse_label_uri(bad), None);
        }
        for bad in [
            "",
            r"C:relative",
            r"C:\a\D:relative",
            r"\root",
            r"\\server",
            r"archive://a",
            r"\\?\C:\x",
        ] {
            assert_eq!(normalize_path(bad), None, "{bad}");
        }
        assert_eq!(normalize_path("C:/a/./b/../"), Some(PathBuf::from(r"C:\a")));
        assert!(is_drive_root(Path::new(r"\\server\share\a\..")));
        assert_eq!(validate_name("  工作  "), Ok("工作".into()));
        assert!(validate_name(&"🎨".repeat(40)).is_ok());
        assert!(validate_name(&"🎨".repeat(41)).is_err());
        assert!(validate_name("a\nb").is_err());
        assert!(validate_name("Work\t").is_err());
    }
    #[test]
    fn schema_rejects_duplicates_and_invalid_values() {
        for s in [
            r#"{"Version":1,"Names":{},"what":{}}"#,
            r#"{"Version":1,"Tags":{},"Names":{},"Version":1}"#,
            r#"{"Version":1.0,"Tags":{},"Names":{}}"#,
            r#"{"Version":1,"Tags":{"c:/A":"red","C:\\a":"Blue"},"Names":{}}"#,
            r#"{"Version":1,"Tags":{"C:/a":1},"Names":{}}"#,
            r#"{"Version":1,"Tags":{},"Names":{"red":"x","RED":"y"}}"#,
            r#"{"Version":1,"Tags":{},"Names":{"None":"n"}}"#,
        ] {
            assert!(Index::parse(s.as_bytes()).is_err(), "{s}");
        }
    }
    #[test]
    fn a_two_phase_batch_swap_keeps_both_labels() {
        let dir = std::env::temp_dir().join(format!("oriel-tag-swap-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let a = dir.join("a");
        let b = dir.join("b");
        fs::write(&a, []).unwrap();
        fs::write(&b, []).unwrap();
        let store = FolderTagStore::load(dir.join("tags.json"));
        store.set_tag(&a, Red).unwrap();
        store.set_tag(&b, Green).unwrap();
        assert!(store
            .move_paths(&[(a.clone(), b.clone()), (b.clone(), a.clone())])
            .unwrap());
        assert_eq!(store.get_tag(&a), Green);
        assert_eq!(store.get_tag(&b), Red);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn legacy_shadow_move_and_external_corruption() {
        let dir = std::env::temp_dir().join(format!("oriel-tag-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let old = dir.join("old");
        let child = old.join("child");
        let sibling = dir.join("old2");
        let dest = dir.join("new");
        fs::create_dir_all(&child).unwrap();
        fs::create_dir(&sibling).unwrap();
        let ini = child.join("desktop.ini");
        fs::write(&ini, ";ignore\n[oRIELFolder]\n;Tag=Red\nTAG=blue\n").unwrap();
        let file = dir.join("data/folder-tags.json");
        let store = FolderTagStore::load(file.clone());
        assert_eq!(store.get_cached_tag(&child), None);
        assert_eq!(store.get_tag(&child), Blue);
        store.set_tag(&sibling, Green).unwrap();
        store.set_tag(&old, Orange).unwrap();
        assert!(store.move_path(Path::new(r"C:\"), &old).is_err());
        fs::rename(&old, &dest).unwrap();
        assert!(store.move_path(&old, &dest).unwrap());
        assert_eq!(store.get_tagged_paths(Blue), vec![dest.join("child")]);
        assert_eq!(store.get_cached_tag(&child), None);
        store
            .set_tag(&dest.join("child"), FolderTagColor::None)
            .unwrap();
        store.set_name(Blue, "  Work ").unwrap();
        let reopened = FolderTagStore::load(file.clone());
        assert_eq!(reopened.get_name(Blue).as_deref(), Some("Work"));
        assert_eq!(reopened.get_tag(&dest.join("child")), FolderTagColor::None);
        reopened.set_name(Blue, " ").unwrap();
        assert_eq!(reopened.get_name(Blue), None);
        fs::remove_dir(&sibling).unwrap();
        assert_eq!(reopened.get_tagged_paths(Green), vec![sibling]);
        assert!(reopened.existing_tagged_paths(Green).is_empty());
        fs::write(&file, "future or damaged").unwrap();
        assert!(store.set_tag(&dest, Red).is_err());
        assert!(store.load_error().is_some());
        assert_eq!(store.get_cached_tag(&dest), None);
        assert_eq!(fs::read(&file).unwrap(), b"future or damaged");
        fs::remove_dir_all(dir).unwrap();
    }
}

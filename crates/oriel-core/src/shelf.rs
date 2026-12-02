//! Shelf metadata operations run on the caller's filesystem worker.
use crate::favorites::path_key;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

pub const MAX_SHELF_ITEMS: usize = 50;
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShelfItem {
    pub id: String,
    pub path: PathBuf,
    pub name: String,
    pub source_folder: String,
    pub is_dir: bool,
    pub file_size: u64,
    pub is_pinned: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedShelfItem {
    pub path: String,
    pub is_pinned: bool,
}

pub fn parse_items_json(json: &str) -> Vec<SavedShelfItem> {
    let Ok(Value::Array(values)) = serde_json::from_str(json) else {
        return vec![];
    };
    values
        .into_iter()
        .filter_map(|v| {
            let path = v
                .as_str()
                .or_else(|| v.get("Path").or_else(|| v.get("path"))?.as_str())?;
            if path.trim().is_empty() {
                return None;
            }
            Some(SavedShelfItem {
                path: path.to_owned(),
                is_pinned: v
                    .get("IsPinned")
                    .or_else(|| v.get("is_pinned"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect()
}
/// Closing while validation is outstanding must not discard an offline share's
/// old entries or the files the user has just added.
pub fn serialize_pending_restore(items: &[ShelfItem], previous: &str, pinned_only: bool) -> String {
    let mut seen: HashSet<_> = items.iter().map(|i| path_key(&i.path)).collect();
    let rows = items
        .iter()
        .map(|i| (i.path.to_string_lossy().into_owned(), i.is_pinned))
        .chain(
            parse_items_json(previous)
                .into_iter()
                .filter(|i| {
                    (!pinned_only || i.is_pinned) && seen.insert(path_key(Path::new(&i.path)))
                })
                .map(|i| (i.path, i.is_pinned)),
        );
    Value::Array(
        rows.take(MAX_SHELF_ITEMS)
            .map(|(path, pin)| json!({"Path":path,"IsPinned":pin}))
            .collect(),
    )
    .to_string()
}

pub fn serialize_items_json(items: &[ShelfItem], save_enabled: bool) -> String {
    if !save_enabled {
        return "[]".into();
    }
    Value::Array(
        items
            .iter()
            .map(|i| json!({"Path":i.path.to_string_lossy(),"IsPinned":i.is_pinned}))
            .collect(),
    )
    .to_string()
}
impl ShelfItem {
    fn set_path(&mut self, path: &Path) {
        self.path = path.to_owned();
        self.refresh_labels();
    }
    fn refresh_labels(&mut self) {
        let path = &self.path;
        self.name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        self.source_folder = path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
    }
    fn metadata(&mut self, m: fs::Metadata) {
        self.is_dir = m.is_dir();
        self.file_size = if self.is_dir { 0 } else { m.len() };
    }
    fn read(path: &Path, is_pinned: bool) -> Option<Self> {
        let m = fs::symlink_metadata(path).ok()?;
        let mut item = Self {
            id: format!("{:08x}", NEXT_ID.fetch_add(1, Ordering::Relaxed)),
            path: PathBuf::new(),
            name: String::new(),
            source_folder: String::new(),
            is_dir: false,
            file_size: 0,
            is_pinned,
        };
        item.set_path(path);
        item.metadata(m);
        Some(item)
    }
}

pub fn validate_saved_items(saved: Vec<SavedShelfItem>) -> Vec<ShelfItem> {
    let mut seen = HashSet::new();
    saved
        .into_iter()
        .filter_map(|s| {
            let path = Path::new(&s.path);
            let key = path_key(path);
            if seen.contains(&key) {
                return None;
            }
            let item = ShelfItem::read(path, s.is_pinned)?;
            seen.insert(key);
            Some(item)
        })
        .take(MAX_SHELF_ITEMS)
        .collect()
}
pub fn validate_existing_items(items: &mut Vec<ShelfItem>) {
    let mut seen = HashSet::new();
    items.retain_mut(|item| {
        let Ok(m) = fs::symlink_metadata(&item.path) else {
            return false;
        };
        item.metadata(m);
        item.refresh_labels();
        seen.len() < MAX_SHELF_ITEMS && seen.insert(path_key(&item.path))
    });
}
#[derive(Default, Debug)]
pub struct AddResult {
    pub added: usize,
    pub hit_cap: bool,
}

/// Merge worker-validated items into the current UI collection. This same check at
/// delivery time handles two drops racing each other or a slow session restore.
pub fn merge_items(
    items: &mut Vec<ShelfItem>,
    incoming: impl IntoIterator<Item = ShelfItem>,
) -> AddResult {
    let mut seen: HashSet<_> = items.iter().map(|i| path_key(&i.path)).collect();
    let mut result = AddResult::default();
    for i in incoming {
        if !seen.insert(path_key(&i.path)) {
            continue;
        }
        if items.len() >= MAX_SHELF_ITEMS {
            result.hit_cap = true;
            break;
        }
        items.push(i);
        result.added += 1;
    }
    result
}
pub fn add_items(items: &mut Vec<ShelfItem>, paths: &[PathBuf]) -> AddResult {
    merge_items(
        items,
        paths.iter().filter_map(|p| ShelfItem::read(p, false)),
    )
}
#[derive(Default, Debug)]
pub struct ApplyMoveOutcome {
    pub removed: usize,
    pub pinned_updated: usize,
}
pub fn apply_move_results(
    items: &mut Vec<ShelfItem>,
    moved_pairs: &[(PathBuf, PathBuf)],
) -> ApplyMoveOutcome {
    apply_move_paths(items, moved_pairs, |item| {
        if let Ok(m) = fs::symlink_metadata(&item.path) {
            item.metadata(m);
        }
    })
}

/// Update logical paths immediately after M4 finishes. A window can defer
/// disk metadata reads until after the close/session snapshot is safe.
pub fn apply_move_paths(
    items: &mut Vec<ShelfItem>,
    moved_pairs: &[(PathBuf, PathBuf)],
    mut pinned: impl FnMut(&mut ShelfItem),
) -> ApplyMoveOutcome {
    let mut result = ApplyMoveOutcome::default();
    let destinations: std::collections::HashMap<_, _> = moved_pairs
        .iter()
        .map(|(from, to)| (path_key(from), to))
        .collect();
    items.retain_mut(|item| {
        let key = path_key(&item.path);
        let Some(to) = destinations.get(&key) else {
            return true;
        };
        if !item.is_pinned {
            result.removed += 1;
            return false;
        }
        item.set_path(to);
        pinned(item);
        result.pinned_updated += 1;
        true
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn accepts_both_saved_formats_and_ignores_bad_entries() {
        let rows = parse_items_json(
            r#"[{"Path":"A","IsPinned":true},"B",{"path":"C","is_pinned":true},null,42," ",{}]"#,
        );
        assert_eq!(
            rows.iter()
                .map(|r| (r.path.as_str(), r.is_pinned))
                .collect::<Vec<_>>(),
            [("A", true), ("B", false), ("C", true)]
        );
        assert!(parse_items_json("{").is_empty());
        let settings = crate::settings::Settings::default();
        assert!(
            settings.shelf_enabled()
                && settings.shelf_save_enabled()
                && settings.animations_enabled()
        );
        assert_eq!(settings.shelf_items_json(), "[]");
    }

    #[test]
    fn early_close_preserves_pending_pins_after_clear() {
        let previous = r#"[{"Path":"A","IsPinned":true},"B","a"]"#;
        let saved = parse_items_json(&serialize_pending_restore(&[], previous, true));
        assert_eq!(
            saved,
            vec![SavedShelfItem {
                path: "A".into(),
                is_pinned: true
            }]
        );
        assert_eq!(
            parse_items_json(&serialize_pending_restore(&[], previous, false)).len(),
            2
        );
    }
    #[test]
    fn validates_caps_deduplicates_and_applies_only_completed_moves() {
        let dir = std::env::temp_dir().join(format!("oriel-shelf-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let paths: Vec<_> = (0..52).map(|i| dir.join(format!("File{i}"))).collect();
        for p in &paths {
            fs::write(p, b"abc").unwrap();
        }
        let mut items = vec![];
        assert_eq!(add_items(&mut items, &paths[..1]).added, 1);
        assert_eq!(
            add_items(&mut items, &[dir.join("FILE0"), paths[0].clone()]).added,
            0
        );
        let result = add_items(&mut items, &paths);
        assert_eq!((result.added, result.hit_cap), (49, true));
        assert!(items.iter().all(|item| item.id.len() == 8));
        assert_eq!(
            items
                .iter()
                .map(|item| &item.id)
                .collect::<HashSet<_>>()
                .len(),
            50
        );
        items[0].is_pinned = true;
        let id = items[0].id.clone();
        let json = serialize_items_json(&items, true);
        assert_eq!(serialize_items_json(&items, false), "[]");
        let mut saved = parse_items_json(&json);
        saved.insert(
            0,
            SavedShelfItem {
                path: dir.join("missing").display().to_string(),
                is_pinned: false,
            },
        );
        let restored = validate_saved_items(saved);
        assert_eq!(restored.len(), 50);
        assert!(restored[0].is_pinned);
        let dest = dir.join("destination");
        fs::create_dir_all(&dest).unwrap();
        let renamed = dest.join("File0 (2)");
        fs::rename(&paths[0], &renamed).unwrap();
        fs::rename(&paths[1], dest.join("File1")).unwrap();
        apply_move_results(
            &mut items,
            &[
                (paths[1].clone(), dest.join("File1")),
                (paths[0].clone(), renamed.clone()),
            ],
        );
        assert_eq!(items.len(), 49);
        assert_eq!((&items[0].path, &items[0].id), (&renamed, &id));
        assert_eq!(items[0].name, "File0 (2)");
        assert_eq!(items[0].source_folder, dest.display().to_string());
        assert_eq!(items[0].file_size, 3);
        assert_eq!(items[1].path, paths[2]);
        fs::remove_file(&renamed).unwrap();
        items[1].name.clear();
        items[1].source_folder.clear();
        validate_existing_items(&mut items);
        assert_eq!(items.len(), 48);
        assert_eq!(items[0].name, "File2");
        assert_eq!(items[0].source_folder, dir.display().to_string());
        fs::remove_dir_all(dir).unwrap();
    }
}

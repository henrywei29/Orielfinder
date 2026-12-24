//! The v2 favorites snapshot contains only the display name and filesystem path.
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickFolder {
    pub path: PathBuf,
    pub name: String,
}

pub fn path_key(path: &Path) -> String {
    let mut normalized = PathBuf::new();
    for part in path.components() {
        if part == std::path::Component::ParentDir && normalized.file_name().is_some() {
            normalized.pop();
        } else {
            normalized.push(part.as_os_str());
        }
    }
    normalized
        .to_string_lossy()
        .trim_end_matches('\\')
        .to_uppercase()
}

pub fn parse_snapshot(json: &str) -> Option<Vec<QuickFolder>> {
    let values: Vec<serde_json::Value> = serde_json::from_str(json).ok()?;
    let items: Vec<_> = values
        .iter()
        .filter_map(|v| {
            let path = v.get("Path")?.as_str()?;
            (!path.trim().is_empty()).then(|| QuickFolder {
                path: path.into(),
                name: v["Name"].as_str().unwrap_or_default().into(),
            })
        })
        .collect();
    (!items.is_empty()).then_some(items)
}

pub fn serialize_snapshot(items: &[QuickFolder]) -> String {
    serde_json::Value::Array(
        items
            .iter()
            .map(|item| {
                serde_json::json!({
                    "Name":item.name, "Path":item.path
                })
            })
            .collect(),
    )
    .to_string()
}

pub fn save_snapshot(path: &Path, items: &[QuickFolder]) -> io::Result<()> {
    crate::settings::write_atomic(path, serialize_snapshot(items).as_bytes())
}

pub fn same_entries(a: &[QuickFolder], b: &[QuickFolder]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.name == b.name && path_key(&a.path) == path_key(&b.path))
}

pub fn apply_saved_order(items: &mut [QuickFolder], saved: &[PathBuf]) {
    let mut ranks = std::collections::HashMap::new();
    for (index, path) in saved.iter().enumerate() {
        ranks.entry(path_key(path)).or_insert(index);
    }
    items.sort_by_cached_key(|f| ranks.get(&path_key(&f.path)).copied().unwrap_or(usize::MAX));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_and_order_preserve_new_items_and_ignore_missing_ones() {
        for bad in ["", "null", "[]", "{", r#"[{"Path":"  "}]"#] {
            assert!(parse_snapshot(bad).is_none());
        }
        let mut items = parse_snapshot(r#"[{"Path":"C:\\one","Name":"One"},{"Path":"D:\\two","Name":"Two"},{"Path":"D:\\three","Name":null}]"#).unwrap();
        assert!(same_entries(
            &items,
            &parse_snapshot(&serialize_snapshot(&items)).unwrap()
        ));
        apply_saved_order(&mut items, &[r"Z:\missing".into(), r"d:\TWO\".into()]);
        assert_eq!(
            items.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
            ["Two", "One", ""]
        );
        let mut other = items.clone();
        other[0].path = r"d:\TWO\".into();
        assert!(same_entries(&items, &other));
        other[0].name = "two".into();
        assert!(!same_entries(&items, &other));
        other.swap(0, 1);
        assert!(!same_entries(&items, &other));
    }
}

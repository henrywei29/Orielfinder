//! Home history is shared across windows. Windows links are merged only for display.
use super::{RecentFolders, SettingsStore};
use crate::identity::{DEV, DEV_DATA_ROOT, RELEASE};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const RECENT_ITEMS: &str = "RecentItemsJson";
const LIMIT: usize = 20;
const HIDDEN_LIMIT: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentItem {
    pub path: PathBuf,
    pub time: u64,
    pub is_dir: bool,
}

#[derive(Clone, Default)]
pub struct RecentItems {
    items: Vec<RecentItem>,
    hidden: Vec<(String, u64)>,
    cleared: u64,
    pub(super) generation: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
impl RecentItem {
    pub fn key(path: &Path) -> String {
        RecentFolders::key(&path.to_string_lossy())
    }
}

fn allowed(path: &str) -> bool {
    if !RecentFolders::valid(path) || path.contains('\0') {
        return false;
    }
    let normalized = RecentFolders::key(path);
    let path = Path::new(normalized.strip_prefix(r"\\?\").unwrap_or(&normalized));
    if path.starts_with(DEV_DATA_ROOT.to_lowercase()) {
        return false;
    }
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    for id in [DEV, RELEASE] {
        if local
            .as_ref()
            .is_some_and(|root| path.starts_with(RecentItem::key(&root.join(id.data_dir_name))))
        {
            return false;
        }
        let prefix = id.archive_staging_prefix.to_lowercase();
        if path.components().any(|component| {
            let name = component.as_os_str().to_string_lossy();
            name.eq_ignore_ascii_case(id.archive_open_dir)
                || name.eq_ignore_ascii_case(id.archive_preview_dir)
                || name.strip_prefix(&prefix).is_some_and(|suffix| {
                    suffix.len() == 8 && suffix.bytes().all(|b| b.is_ascii_hexdigit())
                })
        }) {
            return false;
        }
    }
    true
}

impl RecentItems {
    fn parse(value: &Value) -> Option<Self> {
        let mut data = Self {
            cleared: value.get("cleared")?.as_u64()?,
            ..Default::default()
        };
        for entry in value.get("hidden")?.as_array()? {
            data.hidden.push((
                entry.get("path")?.as_str()?.into(),
                entry.get("time")?.as_u64()?,
            ));
        }
        data.hidden.sort_by_key(|h| std::cmp::Reverse(h.1));
        data.hidden.truncate(HIDDEN_LIMIT);
        let mut items = Vec::new();
        for entry in value.get("items")?.as_array()? {
            let path = entry.get("path")?.as_str()?;
            let item = RecentItem {
                path: path.into(),
                time: entry.get("time")?.as_u64()?,
                is_dir: entry.get("is_dir")?.as_bool()?,
            };
            if allowed(path) {
                items.push(item);
            }
        }
        data.items = Self::top(items);
        Some(data)
    }
    pub(super) fn valid(value: &Value) -> bool {
        Self::parse(value).is_some()
    }
    pub(super) fn load(value: Option<&Value>, legacy: &[String]) -> Self {
        if let Some(value) = value {
            return Self::parse(value).unwrap_or_default();
        }
        Self {
            items: legacy
                .iter()
                .filter(|p| allowed(p))
                .map(|path| RecentItem {
                    path: path.into(),
                    time: 0,
                    is_dir: true,
                })
                .collect(),
            ..Default::default()
        }
    }
    pub(super) fn json(&self) -> Value {
        let items: Vec<_> = self
            .items
            .iter()
            .map(|i| json!({"path":i.path,"time":i.time,"is_dir":i.is_dir}))
            .collect();
        let hidden: Vec<_> = self
            .hidden
            .iter()
            .map(|(path, time)| json!({"path":path,"time":time}))
            .collect();
        json!({"items":items,"hidden":hidden,"cleared":self.cleared})
    }
    pub(super) fn note(&mut self, path: &str, is_dir: bool) -> bool {
        if !allowed(path) {
            return false;
        }
        let k = RecentFolders::key(path);
        let item = RecentItem {
            path: path.into(),
            time: now(),
            is_dir,
        };
        if self.items.first() == Some(&item) {
            return false;
        }
        self.items.retain(|i| RecentItem::key(&i.path) != k);
        self.items.insert(0, item);
        self.items.truncate(LIMIT);
        self.generation += 1;
        true
    }
    pub(super) fn hide(&mut self, path: &str) {
        let k = RecentFolders::key(path);
        self.items.retain(|i| RecentItem::key(&i.path) != k);
        self.hidden.retain(|(p, _)| RecentFolders::key(p) != k);
        self.hidden.insert(0, (path.into(), now()));
        self.hidden.truncate(HIDDEN_LIMIT);
        self.generation += 1;
    }
    pub(super) fn clear(&mut self) {
        self.items.clear();
        self.hidden.clear();
        self.cleared = now();
        self.generation += 1;
    }
    pub fn accepts_link(&self, path: &Path, time: u64) -> bool {
        if time <= self.cleared || !path.to_str().is_some_and(allowed) {
            return false;
        }
        let k = RecentItem::key(path);
        !self
            .hidden
            .iter()
            .any(|(p, t)| time <= *t && RecentFolders::key(p) == k)
    }
    fn top(mut items: Vec<RecentItem>) -> Vec<RecentItem> {
        items.sort_by_key(|i| std::cmp::Reverse(i.time));
        let mut seen = std::collections::HashSet::new();
        items.retain(|i| seen.insert(RecentItem::key(&i.path)));
        items.truncate(LIMIT);
        items
    }
    pub fn local(&self) -> &[RecentItem] {
        &self.items
    }
    pub fn retain_local(&mut self, keep: impl FnMut(&RecentItem) -> bool) {
        self.items.retain(keep);
    }
    pub fn merged(&self, links: Vec<RecentItem>) -> Vec<RecentItem> {
        let mut items = self.items.clone();
        items.extend(
            links
                .into_iter()
                .filter(|i| self.accepts_link(&i.path, i.time)),
        );
        Self::top(items)
    }
}

impl SettingsStore {
    pub fn recent_items_generation(&self) -> u64 {
        self.recent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .history
            .generation
    }
    pub fn recent_items(&self) -> RecentItems {
        self.recent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .history
            .clone()
    }
    pub fn note_recent_file(&self, path: &Path) -> bool {
        let Some(path) = path.to_str() else {
            return false;
        };
        self.recent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .history
            .note(path, false)
    }
    pub fn remove_recent_item(&self, path: &Path) {
        let Some(path) = path.to_str() else {
            return;
        };
        let k = RecentFolders::key(path);
        self.update_recent(|r| {
            r.history.hide(path);
            let n = r.entries.len();
            r.entries.retain(|p| RecentFolders::key(p) != k);
            n != r.entries.len()
        });
    }
    pub fn clear_recent_items(&self) {
        self.update_recent(|r| {
            r.history.clear();
            !std::mem::take(&mut r.entries).is_empty()
        });
    }
}

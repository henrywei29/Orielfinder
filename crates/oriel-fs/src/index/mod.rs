//! Persistent name index. Row numbers are stable for the lifetime of a published snapshot.
mod disk;
mod journal;
mod service;
#[cfg(test)]
mod tests;
use crate::search::{local_time, WalkEntry};
pub use disk::LoadStatus;
use oriel_search::PreparedName;
pub use service::{IndexConfig, IndexEvent, IndexService, IndexState};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use windows::Win32::Foundation::FILETIME;

const ROOT: u32 = u32::MAX;
const DIR: u8 = 1;
const HIDDEN: u8 = 2;
const DEAD: u8 = 4;
const REPARSE: u8 = 8;
const ARCHIVE: u8 = 16;
const UNREADABLE: u8 = 32;
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct FileId {
    volume: u64,
    id: [u8; 16],
}
#[derive(Clone, Copy)]
struct NameId(u32);
#[derive(Clone, Default)]
struct Root {
    path: PathBuf,
    entry: u32,
    volume: PathBuf,
    serial: u64,
    journal: u64,
    next: i64,
}
#[derive(Clone, Default)]
pub struct IndexSnapshot {
    roots: Vec<Root>,
    excluded: Vec<PathBuf>,
    strings: Vec<Arc<str>>,
    intern: HashMap<Arc<str>, NameId>,
    parent: Vec<u32>,
    name: Vec<u32>,
    flags: Vec<u8>,
    size: Vec<u64>,
    modified_ticks: Vec<u64>,
    ids: HashMap<FileId, u32>,
    // Archive fits in the flags byte. Less common Win32 attributes use sparse storage.
    extra_attrs: HashMap<u32, u32>,
    // Only directories have a path lookup. File paths are reconstructed on demand.
    directories: HashMap<PathBuf, u32>,
}
fn key(path: &Path) -> PathBuf {
    let normalized = path.to_string_lossy().replace('/', "\\").to_lowercase();
    if let Some(unc) = normalized.strip_prefix(r"\\?\unc\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else {
        PathBuf::from(normalized.strip_prefix(r"\\?\").unwrap_or(&normalized))
    }
}
fn skipped(path: &Path, excluded: &[PathBuf]) -> bool {
    let p = key(path);
    excluded.iter().any(|x| p.starts_with(x))
        || p.ancestors().any(|a| {
            let name = a.file_name().and_then(|s| s.to_str()).unwrap_or("");
            matches!(
                name,
                "appdata"
                    | "cache"
                    | "code cache"
                    | "gpucache"
                    | "temp"
                    | ".cache"
                    | "inetcache"
                    | "node_modules"
                    | ".git"
                    | "$recycle.bin"
                    | "system volume information"
            ) || (name == "winsxs"
                && a.parent()
                    .and_then(Path::file_name)
                    .is_some_and(|s| s == "windows"))
        })
}
impl IndexSnapshot {
    fn push(&mut self, parent: u32, name: &str, flags: u8, size: u64, ticks: u64) -> u32 {
        let id = self.parent.len() as u32;
        let name = self.intern.get(name).copied().unwrap_or_else(|| {
            let value: Arc<str> = name.into();
            let name = NameId(self.strings.len() as u32);
            self.strings.push(value.clone());
            self.intern.insert(value, name);
            name
        });
        self.parent.push(parent);
        self.name.push(name.0);
        self.flags.push(flags);
        self.size.push(size);
        self.modified_ticks.push(ticks);
        id
    }
    fn text(&self, i: usize) -> &str {
        &self.strings[self.name[i] as usize]
    }
    fn alive(&self) -> Vec<bool> {
        let mut alive = Vec::with_capacity(self.flags.len());
        for (&parent, &flags) in self.parent.iter().zip(&self.flags) {
            alive.push(flags & DEAD == 0 && (parent == ROOT || alive[parent as usize]));
        }
        alive
    }
    fn directory_paths(&self) -> HashMap<u32, PathBuf> {
        let mut paths: HashMap<_, _> = self
            .roots
            .iter()
            .filter(|r| self.flags[r.entry as usize] & UNREADABLE == 0)
            .map(|r| (r.entry, r.path.clone()))
            .collect();
        for (i, &flags) in self.flags.iter().enumerate() {
            if self.parent[i] != ROOT && flags & (DIR | DEAD | REPARSE | UNREADABLE) == DIR {
                if let Some(parent) = paths.get(&self.parent[i]) {
                    paths.insert(i as u32, parent.join(self.text(i)));
                }
            }
        }
        paths
    }
    fn reindex(&mut self) {
        self.directories = self
            .directory_paths()
            .into_iter()
            .map(|(id, p)| (key(&p), id))
            .collect();
    }
    fn compact(&mut self) {
        let alive = self.alive();
        if alive.iter().filter(|a| !**a).count() <= alive.len() / 4 {
            return;
        }
        let mut remap = vec![ROOT; alive.len()];
        let mut next = Self {
            roots: self.roots.clone(),
            excluded: self.excluded.clone(),
            ..Default::default()
        };
        for (i, live) in alive.into_iter().enumerate() {
            if live {
                let p = self.parent[i];
                remap[i] = next.push(
                    if p == ROOT { ROOT } else { remap[p as usize] },
                    self.text(i),
                    self.flags[i],
                    self.size[i],
                    self.modified_ticks[i],
                );
            }
        }
        for root in &mut next.roots {
            root.entry = remap[root.entry as usize];
        }
        next.extra_attrs = self
            .extra_attrs
            .iter()
            .filter_map(|(i, a)| (remap[*i as usize] != ROOT).then_some((remap[*i as usize], *a)))
            .collect();
        next.ids = self
            .ids
            .iter()
            .filter_map(|(k, v)| (remap[*v as usize] != ROOT).then_some((*k, remap[*v as usize])))
            .collect();
        next.reindex();
        *self = next;
    }
    pub fn is_root_covered(&self, root: &Path) -> bool {
        !skipped(root, &self.excluded) && self.directories.contains_key(&key(root))
    }
    /// Parent ids and stored names are relative to the search root.
    pub fn query_subtree(&self, root: &Path, show_hidden: bool, cap: usize) -> Vec<WalkEntry> {
        let mut cursor = self.subtree(root, show_hidden, cap);
        let mut rows = Vec::new();
        while let Some(batch) = cursor.next_batch(self) {
            rows.extend(batch);
        }
        rows
    }

    pub fn subtree(&self, root: &Path, show_hidden: bool, cap: usize) -> Subtree {
        let base = self.directories.get(&key(root)).copied();
        Subtree {
            next: base.map_or(self.flags.len(), |i| i as usize + 1),
            count: 0,
            cap,
            show_hidden,
            parents: base.into_iter().map(|i| (i, None)).collect(),
            dates: HashMap::new(),
        }
    }
}

/// Incremental parent-first extraction; only visible directories need a mapping.
pub struct Subtree {
    next: usize,
    count: usize,
    cap: usize,
    show_hidden: bool,
    parents: HashMap<u32, Option<usize>>,
    dates: HashMap<u64, Option<oriel_search::LocalDateTime>>,
}
impl Subtree {
    pub fn next_batch(&mut self, s: &IndexSnapshot) -> Option<Vec<WalkEntry>> {
        if self.next >= s.flags.len() || self.count >= self.cap {
            return None;
        }
        let mut rows = Vec::new();
        let end = (self.next + 1024).min(s.flags.len());
        while self.next < end && self.count < self.cap {
            let i = self.next;
            self.next += 1;
            let flags = s.flags[i];
            if flags & DEAD != 0 || (!self.show_hidden && flags & HIDDEN != 0) {
                continue;
            }
            if flags & DIR == 0
                && s.text(i).contains(crate::remote::PART_MARKER)
                && crate::remote::is_part(&s.text(i).encode_utf16().collect::<Vec<_>>())
            {
                continue;
            }
            let Some(&parent) = self.parents.get(&s.parent[i]) else {
                continue;
            };
            let id = self.count;
            self.count += 1;
            if flags & (DIR | REPARSE | UNREADABLE) == DIR {
                self.parents.insert(i as u32, Some(id));
            }
            let ticks = s.modified_ticks[i];
            if self.dates.len() >= 4096 {
                self.dates.clear();
            }
            let modified = *self.dates.entry(ticks).or_insert_with(|| {
                local_time(FILETIME {
                    dwLowDateTime: ticks as u32,
                    dwHighDateTime: (ticks >> 32) as u32,
                })
            });
            rows.push(WalkEntry {
                id,
                parent,
                name: PreparedName::new(s.text(i)),
                size: s.size[i],
                modified_ticks: ticks,
                modified,
                attributes: (if flags & DIR != 0 { 16 } else { 0 })
                    | (if flags & HIDDEN != 0 { 2 } else { 0 })
                    | (if flags & REPARSE != 0 { 0x400 } else { 0 })
                    | (if flags & ARCHIVE != 0 { 32 } else { 0 })
                    | s.extra_attrs.get(&(i as u32)).copied().unwrap_or(0),
            });
        }
        Some(rows)
    }
}

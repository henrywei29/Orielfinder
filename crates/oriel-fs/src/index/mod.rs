//! Persistent name index. Row numbers are stable for the lifetime of a published snapshot.
mod disk;
pub mod drives;
mod journal;
mod service;
mod synthetic;
#[cfg(test)]
mod tests;
use crate::search::{local_time, WalkEntry};
pub use disk::LoadStatus;
use oriel_search::PreparedName;
pub use service::{
    DriveRelease, IndexConfig, IndexEvent, IndexService, IndexState, IndexUpdates, ProtectRead,
    StopReading,
};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};
#[doc(hidden)]
pub use synthetic::SyntheticRow;
use windows::Win32::Foundation::FILETIME;

const ROOT: u32 = u32::MAX;
const DIR: u8 = 1;
const HIDDEN: u8 = 2;
const DEAD: u8 = 4;
/// A folder that the index does not look into, see `service::is_entered`. An older index file
/// has this mark for every reparse point, also for files and for the folders of cloud drives.
const NOT_ENTERED: u8 = 8;
const ARCHIVE: u8 = 16;
const UNREADABLE: u8 = 32;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
struct FileId {
    volume: u64,
    id: [u8; 16],
}

#[derive(Clone, Copy)]
struct NameId(u32);

#[derive(Clone, Default, Debug, PartialEq, Eq)]
struct StringPool {
    data: String,
    // offsets.len() == count + 1 when non-empty, with offsets[0] == 0.
    offsets: Vec<u32>,
}

impl StringPool {
    fn with_capacity(strings: usize, bytes: usize) -> Self {
        let mut offsets = Vec::with_capacity(if strings == 0 { 0 } else { strings + 1 });
        if strings > 0 {
            offsets.push(0);
        }
        Self {
            data: String::with_capacity(bytes),
            offsets,
        }
    }

    fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    fn get(&self, id: u32) -> &str {
        let i = id as usize;
        let start = self.offsets[i] as usize;
        let end = self.offsets[i + 1] as usize;
        &self.data[start..end]
    }

    fn try_push(&mut self, text: &str) -> Option<u32> {
        let end = u32::try_from(self.data.len().checked_add(text.len())?).ok()?;
        if self.offsets.is_empty() {
            self.offsets.push(0);
        }
        let id = u32::try_from(self.offsets.len() - 1).ok()?;
        self.data.push_str(text);
        self.offsets.push(end);
        Some(id)
    }

    fn push(&mut self, text: &str) -> u32 {
        self.try_push(text).expect("index string pool overflow")
    }

    fn iter(&self) -> impl Iterator<Item = &str> {
        let count = self.len();
        (0..count).map(move |i| self.get(i as u32))
    }

    fn shrink_to_fit(&mut self) {
        self.data.shrink_to_fit();
        self.offsets.shrink_to_fit();
    }
}

/// Temporary open-addressed string interner (4 bytes/slot, zero string heap allocations).
/// Built only during full scan, compaction, decode, or large incremental batches, then dropped.
struct StringInterner {
    slots: Vec<u32>,
    count: usize,
}

impl StringInterner {
    const EMPTY: u32 = u32::MAX;

    fn with_capacity(expected: usize) -> Self {
        let cap = expected
            .saturating_mul(2)
            .max(64)
            .checked_next_power_of_two()
            .unwrap_or(1 << 24);
        Self {
            slots: vec![Self::EMPTY; cap],
            count: 0,
        }
    }

    fn from_pool(pool: &StringPool) -> Self {
        let mut table = Self::with_capacity(pool.len());
        for id in 0..pool.len() as u32 {
            let ok = table.insert_existing(pool, id);
            debug_assert!(ok, "duplicate string in pool");
        }
        table
    }

    fn hash(text: &str) -> usize {
        let mut h = 0xcbf29ce484222325u64;
        for b in text.as_bytes() {
            h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
        }
        h as usize
    }

    fn grow(&mut self, pool: &StringPool) {
        let new_cap = (self.slots.len() * 2).max(64);
        let mask = new_cap - 1;
        let mut next = vec![Self::EMPTY; new_cap];
        for &id in &self.slots {
            if id == Self::EMPTY {
                continue;
            }
            let mut idx = Self::hash(pool.get(id)) & mask;
            while next[idx] != Self::EMPTY {
                idx = (idx + 1) & mask;
            }
            next[idx] = id;
        }
        self.slots = next;
    }

    fn insert_existing(&mut self, pool: &StringPool, id: u32) -> bool {
        if (self.count + 1) * 10 >= self.slots.len() * 7 {
            self.grow(pool);
        }
        let text = pool.get(id);
        let mask = self.slots.len() - 1;
        let mut idx = Self::hash(text) & mask;
        loop {
            let slot = self.slots[idx];
            if slot == Self::EMPTY {
                self.slots[idx] = id;
                self.count += 1;
                return true;
            }
            if pool.get(slot) == text {
                return false;
            }
            idx = (idx + 1) & mask;
        }
    }

    fn intern(&mut self, pool: &mut StringPool, text: &str) -> NameId {
        if (self.count + 1) * 10 >= self.slots.len() * 7 {
            self.grow(pool);
        }
        let mask = self.slots.len() - 1;
        let mut idx = Self::hash(text) & mask;
        loop {
            let slot = self.slots[idx];
            if slot == Self::EMPTY {
                let id = pool.push(text);
                self.slots[idx] = id;
                self.count += 1;
                return NameId(id);
            }
            if pool.get(slot) == text {
                return NameId(slot);
            }
            idx = (idx + 1) & mask;
        }
    }
}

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
    content_version: u64,
    /// A path with a drive letter does not show that it is on a server.
    network: bool,
    roots: Vec<Root>,
    excluded: Vec<PathBuf>,
    strings: StringPool,
    parent: Vec<u32>,
    name: Vec<u32>,
    flags: Vec<u8>,
    size: Vec<u64>,
    modified_ticks: Vec<u64>,
    // Sorted by FileId for compact O(log N) lookup without HashMap overhead.
    ids: Vec<(FileId, u32)>,
    // Archive fits in the flags byte. Less common Win32 attributes use sparse storage.
    extra_attrs: HashMap<u32, u32>,
    // Sorted by (parent_entry, hash_lower32(name), dir_entry) for the live readable folders that are entered.
    dir_children: Vec<(u32, u32, u32)>,
    dir_count: usize,
}

fn key(path: &Path) -> PathBuf {
    let normalized = path.to_string_lossy().replace('/', "\\").to_lowercase();
    if let Some(unc) = normalized.strip_prefix(r"\\?\unc\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else {
        PathBuf::from(normalized.strip_prefix(r"\\?\").unwrap_or(&normalized))
    }
}

fn hash_lower32(s: &str) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    if s.is_ascii() {
        for b in s.bytes() {
            h = (h ^ u32::from(b.to_ascii_lowercase())).wrapping_mul(0x01000193);
        }
    } else {
        for b in s.to_lowercase().bytes() {
            h = (h ^ u32::from(b)).wrapping_mul(0x01000193);
        }
    }
    h
}

fn hash_of(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn eq_lower(stored: &str, lowered_want: &str) -> bool {
    if stored.is_ascii() && lowered_want.is_ascii() {
        stored.eq_ignore_ascii_case(lowered_want)
    } else {
        stored.to_lowercase() == lowered_want
    }
}

// `service::roots` takes no other roots than folders on a drive or a share, without `..`.
// A share is one part, like a drive: nothing can be found between the server and the share.
fn split_root_path(path: &Path) -> Vec<String> {
    use std::path::{Component, Prefix};
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => match prefix.kind() {
                Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
                    parts.push(format!("{}:", char::from(drive)));
                }
                Prefix::UNC(host, share) | Prefix::VerbatimUNC(host, share) => {
                    parts.push(format!(
                        r"\\{}\{}",
                        host.to_string_lossy(),
                        share.to_string_lossy()
                    ));
                }
                _ => return Vec::new(),
            },
            Component::Normal(name) => parts.push(name.to_string_lossy().into_owned()),
            _ => {}
        }
    }
    parts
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
    fn push_with(
        &mut self,
        intern: &mut StringInterner,
        parent: u32,
        name: &str,
        flags: u8,
        size: u64,
        ticks: u64,
    ) -> u32 {
        let id = self.parent.len() as u32;
        let name = intern.intern(&mut self.strings, name);
        self.parent.push(parent);
        self.name.push(name.0);
        self.flags.push(flags);
        self.size.push(size);
        self.modified_ticks.push(ticks);
        id
    }

    fn push_name_id(&mut self, parent: u32, name: u32, flags: u8, size: u64, ticks: u64) -> u32 {
        let id = self.parent.len() as u32;
        self.parent.push(parent);
        self.name.push(name);
        self.flags.push(flags);
        self.size.push(size);
        self.modified_ticks.push(ticks);
        id
    }

    #[cfg(test)]
    fn push(&mut self, parent: u32, name: &str, flags: u8, size: u64, ticks: u64) -> u32 {
        let name_id = self.resolve_or_push_name(name);
        self.push_name_id(parent, name_id, flags, size, ticks)
    }

    #[cfg(test)]
    fn resolve_or_push_name(&mut self, name: &str) -> u32 {
        for i in 0..self.strings.len() as u32 {
            if self.strings.get(i) == name {
                return i;
            }
        }
        self.strings.push(name)
    }

    fn text(&self, i: usize) -> &str {
        self.strings.get(self.name[i])
    }

    fn get_id(&self, fid: &FileId) -> Option<u32> {
        self.ids
            .binary_search_by_key(fid, |&(k, _)| k)
            .ok()
            .map(|idx| self.ids[idx].1)
    }

    #[cfg(test)]
    fn set_id(&mut self, fid: FileId, entry: u32) {
        match self.ids.binary_search_by_key(&fid, |&(k, _)| k) {
            Ok(idx) => self.ids[idx].1 = entry,
            Err(idx) => self.ids.insert(idx, (fid, entry)),
        }
    }

    fn push_id_unsorted(&mut self, fid: FileId, entry: u32) {
        self.ids.push((fid, entry));
    }

    fn finalize_ids(&mut self) {
        // Keep the latest entry for any duplicate FileId.
        self.ids.sort_by_key(|&(k, _)| k);
        let mut write = 0;
        let len = self.ids.len();
        for read in 0..len {
            if read + 1 < len && self.ids[read].0 == self.ids[read + 1].0 {
                continue;
            }
            self.ids[write] = self.ids[read];
            write += 1;
        }
        self.ids.truncate(write);
    }

    fn alive(&self) -> Vec<bool> {
        let mut alive = Vec::with_capacity(self.flags.len());
        for (&parent, &flags) in self.parent.iter().zip(&self.flags) {
            alive.push(
                flags & DEAD == 0
                    && (parent == ROOT || alive.get(parent as usize).copied().unwrap_or(false)),
            );
        }
        alive
    }

    /// Whether both have the same files with the same properties. Two scans find them in a
    /// different order.
    fn has_same_files(&self, other: &Self) -> bool {
        self.fingerprint() == other.fingerprint()
    }

    /// The number of files, and a sum to which every file adds something.
    fn fingerprint(&self) -> (usize, u64) {
        let alive = self.alive();
        let mut paths = vec![0; alive.len()];
        for root in &self.roots {
            paths[root.entry as usize] = hash_of(&root.path);
        }
        let (mut count, mut sum) = (0, 0u64);
        for row in (0..alive.len()).filter(|&row| alive[row]) {
            if self.parent[row] != ROOT {
                let folder = paths[self.parent[row] as usize];
                paths[row] = hash_of((folder, self.text(row)));
            }
            let properties = (
                self.flags[row],
                self.size[row],
                self.modified_ticks[row],
                self.extra_attrs.get(&(row as u32)),
            );
            count += 1;
            sum = sum.wrapping_add(hash_of((paths[row], properties)));
        }
        (count, sum)
    }

    fn live_count(&self) -> usize {
        self.alive().into_iter().filter(|&live| live).count()
    }

    fn shrink_to_fit(&mut self) {
        self.roots.shrink_to_fit();
        self.excluded.shrink_to_fit();
        self.strings.shrink_to_fit();
        self.parent.shrink_to_fit();
        self.name.shrink_to_fit();
        self.flags.shrink_to_fit();
        self.size.shrink_to_fit();
        self.modified_ticks.shrink_to_fit();
        self.ids.shrink_to_fit();
        self.extra_attrs.shrink_to_fit();
        self.dir_children.shrink_to_fit();
    }

    fn reindex(&mut self) {
        let n = self.flags.len();
        let mut reachable = vec![false; n];
        let mut dir_count = 0usize;
        for r in &self.roots {
            let idx = r.entry as usize;
            if idx < n && self.flags[idx] & (DEAD | UNREADABLE) == 0 {
                reachable[idx] = true;
                dir_count += 1;
            }
        }
        let mut children = Vec::new();
        for i in 0..n {
            let p = self.parent[i];
            if p != ROOT
                && self.flags[i] & (DIR | DEAD | NOT_ENTERED | UNREADABLE) == DIR
                && reachable[p as usize]
            {
                reachable[i] = true;
                children.push((p, hash_lower32(self.text(i)), i as u32));
                dir_count += 1;
            }
        }
        children.sort_unstable();
        children.shrink_to_fit();
        self.dir_children = children;
        self.dir_count = dir_count;
    }

    fn lookup_dir(&self, path: &Path) -> Option<u32> {
        let target = key(path);
        let mut best: Option<(usize, &Root, PathBuf)> = None;
        for r in &self.roots {
            let idx = r.entry as usize;
            if idx >= self.flags.len() || self.flags[idx] & (DEAD | UNREADABLE) != 0 {
                continue;
            }
            let rk = key(&r.path);
            if target.starts_with(&rk) {
                let len = rk.as_os_str().len();
                if best.as_ref().is_none_or(|(b, _, _)| len > *b) {
                    best = Some((len, r, rk));
                }
            }
        }
        let (_, root, root_key) = best?;
        let rel = target.strip_prefix(&root_key).ok()?;
        let mut cur = root.entry;
        for comp in rel.components() {
            let want = comp.as_os_str().to_str()?;
            let h = hash_lower32(want);
            let start = self
                .dir_children
                .partition_point(|&(p, ch, _)| (p, ch) < (cur, h));
            let mut found = None;
            for &(p, ch, entry) in &self.dir_children[start..] {
                if p != cur || ch != h {
                    break;
                }
                if eq_lower(self.text(entry as usize), want) {
                    found = Some(entry);
                    break;
                }
            }
            cur = found?;
        }
        Some(cur)
    }

    /// Reconstruct the absolute path for a live readable folder that is entered.
    fn path_of(&self, entry: u32) -> Option<PathBuf> {
        let mut cur = entry;
        let mut parts = Vec::new();
        loop {
            let idx = cur as usize;
            let flags = *self.flags.get(idx)?;
            let p = self.parent[idx];
            if p == ROOT {
                if flags & (DEAD | UNREADABLE) != 0 {
                    return None;
                }
                let root = self.roots.iter().find(|r| r.entry == cur)?;
                let mut path = root.path.clone();
                for part in parts.into_iter().rev() {
                    path.push(part);
                }
                return Some(path);
            }
            if flags & (DIR | DEAD | NOT_ENTERED | UNREADABLE) != DIR {
                return None;
            }
            parts.push(self.text(idx));
            cur = p;
        }
    }

    fn select_roots(&self, keep: impl Fn(&Path) -> bool) -> Self {
        let mut alive = self.alive();
        for root in &self.roots {
            if !keep(&root.path) {
                alive[root.entry as usize] = false;
            }
        }
        // Parents precede their children, so one pass removes every excluded subtree.
        for (i, &parent) in self.parent.iter().enumerate() {
            if parent != ROOT && !alive[parent as usize] {
                alive[i] = false;
            }
        }
        self.compacted(alive)
    }

    fn compact(&mut self, alive: Vec<bool>) {
        *self = self.compacted(alive);
    }

    fn compacted(&self, alive: Vec<bool>) -> Self {
        let live_total = alive.iter().filter(|&&live| live).count();
        let mut remap = vec![ROOT; alive.len()];
        let mut next = Self {
            content_version: self.content_version,
            network: self.network,
            roots: self.roots.clone(),
            excluded: self.excluded.clone(),
            strings: StringPool::with_capacity(
                self.strings.len().min(live_total),
                self.strings.data.len().min(live_total.saturating_mul(24)),
            ),
            parent: Vec::with_capacity(live_total),
            name: Vec::with_capacity(live_total),
            flags: Vec::with_capacity(live_total),
            size: Vec::with_capacity(live_total),
            modified_ticks: Vec::with_capacity(live_total),
            ..Default::default()
        };
        let mut intern = StringInterner::with_capacity(self.strings.len().min(live_total));
        for (i, live) in alive.into_iter().enumerate() {
            if live {
                let p = self.parent[i];
                remap[i] = next.push_with(
                    &mut intern,
                    if p == ROOT { ROOT } else { remap[p as usize] },
                    self.text(i),
                    self.flags[i],
                    self.size[i],
                    self.modified_ticks[i],
                );
            }
        }
        drop(intern);
        next.roots.retain(|r| remap[r.entry as usize] != ROOT);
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
            .filter_map(|&(k, v)| (remap[v as usize] != ROOT).then_some((k, remap[v as usize])))
            .collect();
        next.reindex();
        next.shrink_to_fit();
        next
    }

    /// In-memory monotonic version assigned by `IndexService` whenever indexed content changes.
    /// Evicting an unchanged snapshot to disk and reloading it preserves this version.
    pub fn content_version(&self) -> u64 {
        self.content_version
    }

    pub fn is_root_covered(&self, root: &Path) -> bool {
        !skipped(root, &self.excluded) && self.lookup_dir(root).is_some()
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
        let base = self.lookup_dir(root);
        Subtree {
            prefix: Vec::new(),
            path_only: Vec::new(),
            next: base.map_or(self.flags.len(), |i| i as usize + 1),
            count: 0,
            cap,
            show_hidden,
            parents: base.into_iter().map(|i| (i, None)).collect(),
            dates: HashMap::new(),
        }
    }

    /// Whether its files are on a server.
    pub fn is_network(&self) -> bool {
        self.network
    }

    /// The drives (`C:\`) of this computer on which something is indexed, each one once.
    pub fn indexed_drives(&self) -> Vec<PathBuf> {
        let mut drives = Vec::new();
        if self.network {
            return drives;
        }
        for root in self.outermost_roots() {
            let Some(letter) = split_root_path(&root.path).into_iter().next() else {
                continue;
            };
            let drive = PathBuf::from(format!("{}\\", letter.to_ascii_uppercase()));
            if !drives.contains(&drive) {
                drives.push(drive);
            }
        }
        drives
    }

    fn outermost_roots(&self) -> Vec<&Root> {
        let mut candidates: Vec<RootCandidate<'_>> = self
            .roots
            .iter()
            .enumerate()
            .filter(|(_, root)| {
                let idx = root.entry as usize;
                idx < self.flags.len()
                    && self.flags[idx] & (DEAD | UNREADABLE) == 0
                    && oriel_core::settings::valid_index_path(&root.path)
            })
            .map(|(order, root)| RootCandidate {
                order,
                root,
                key: key(&root.path),
            })
            .collect();
        // Check shallower roots first so nested or duplicate roots are skipped even when
        // listed before their enclosing root in `self.roots`.
        candidates.sort_by_key(|candidate| candidate.key.components().count());

        let mut chosen: Vec<RootCandidate<'_>> = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            if !chosen
                .iter()
                .any(|outer| candidate.key.starts_with(&outer.key))
            {
                chosen.push(candidate);
            }
        }
        chosen.sort_by_key(|candidate| candidate.order);
        chosen.into_iter().map(|candidate| candidate.root).collect()
    }

    /// Walk all indexed roots as a single forest with synthetic ancestor directory rows
    /// prepended so joining any entry's ancestor chain with `\` yields its absolute path.
    pub fn everything(&self, show_hidden: bool) -> Subtree {
        let active_roots = self.outermost_roots();
        let mut prefix = PrefixTree::default();
        let mut parents = HashMap::with_capacity(active_roots.len());
        for root in &active_roots {
            parents.insert(root.entry, prefix.insert_root_path(&root.path));
        }

        let next = active_roots
            .iter()
            .map(|root| root.entry as usize + 1)
            .min()
            .unwrap_or(self.flags.len());
        let count = prefix.rows.len();
        Subtree {
            prefix: prefix.rows,
            path_only: prefix.path_only,
            next,
            count,
            cap: usize::MAX,
            show_hidden,
            parents,
            dates: HashMap::new(),
        }
    }
}

struct RootCandidate<'a> {
    order: usize,
    root: &'a Root,
    key: PathBuf,
}

struct PrefixFolder {
    parent: Option<usize>,
    lowered_name: String,
    id: usize,
}

#[derive(Default)]
struct PrefixTree {
    rows: Vec<WalkEntry>,
    folders: Vec<PrefixFolder>,
    /// For each row, see [`Subtree::is_path_only`].
    path_only: Vec<bool>,
}

impl PrefixTree {
    fn find_or_insert(&mut self, parent: Option<usize>, name: &str) -> usize {
        if let Some(existing) = self
            .folders
            .iter()
            .find(|folder| folder.parent == parent && eq_lower(name, &folder.lowered_name))
        {
            return existing.id;
        }
        let id = self.rows.len();
        self.rows.push(WalkEntry {
            id,
            parent,
            name: PreparedName::new(name),
            size: 0,
            modified_ticks: 0,
            modified: None,
            attributes: 16,
        });
        self.folders.push(PrefixFolder {
            parent,
            lowered_name: name.to_lowercase(),
            id,
        });
        self.path_only.push(true);
        id
    }

    fn insert_root_path(&mut self, path: &Path) -> Option<usize> {
        let segments = split_root_path(path);
        let mut parent = None;
        for segment in &segments {
            parent = Some(self.find_or_insert(parent, segment));
        }
        let is_drive = segments.len() == 1;
        if let Some(folder) = parent.filter(|_| !is_drive) {
            self.path_only[folder] = false;
        }
        parent
    }
}

/// Incremental parent-first extraction; only visible directories need a mapping.
pub struct Subtree {
    prefix: Vec<WalkEntry>,
    path_only: Vec<bool>,
    next: usize,
    count: usize,
    cap: usize,
    show_hidden: bool,
    parents: HashMap<u32, Option<usize>>,
    dates: HashMap<u64, Option<oriel_search::LocalDateTime>>,
}

impl Subtree {
    /// True for a row that only completes the paths of others: a drive, or `D:\work` if just
    /// `D:\work\a` is indexed.
    pub fn is_path_only(&self, row_id: usize) -> bool {
        self.path_only.get(row_id).copied().unwrap_or(false)
    }

    pub fn next_batch(&mut self, s: &IndexSnapshot) -> Option<Vec<WalkEntry>> {
        if self.prefix.is_empty() && (self.next >= s.flags.len() || self.count >= self.cap) {
            return None;
        }
        let mut rows = std::mem::take(&mut self.prefix);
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
            if flags & (DIR | NOT_ENTERED | UNREADABLE) == DIR {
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
                    | (if flags & NOT_ENTERED != 0 { 0x400 } else { 0 })
                    | (if flags & ARCHIVE != 0 { 32 } else { 0 })
                    | s.extra_attrs.get(&(i as u32)).copied().unwrap_or(0),
            });
        }
        Some(rows)
    }
}

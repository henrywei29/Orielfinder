//! Icon bookkeeping for the visible rows; pure (no Shell calls). The window sends
//! the planned batch to `IconService` and feeds results back with `accept`.
//!
//! Keys: extension icons use small indices, the folder icon `FOLDER_KEY`, per-file
//! icons `FILE_KEY | entry index`. Extension/folder icons depend only on the pixel
//! size, so they survive navigation; per-file icons belong to one listing.
use oriel_fs::Entry;
use oriel_shell::{IconBitmap, IconPriority, IconRequest, IconSize, IconSource};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::Path,
};

pub const FILE_KEY: u64 = 1 << 63;
pub const FOLDER_KEY: u64 = 1 << 62;
/// Rows above and below the viewport requested at prefetch priority.
pub const PREFETCH_ROWS: usize = 24;

enum Slot {
    Ready(IconBitmap),
    Failed,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Want {
    Extension(String),
    Folder,
    PerFile,
}
pub fn want(entry: &Entry) -> Want {
    let ext = String::from_utf16_lossy(entry.extension()).to_lowercase();
    if oriel_shell::requires_per_file(&ext, entry.attributes, false) {
        Want::PerFile
    } else if entry.is_dir() {
        Want::Folder
    } else {
        Want::Extension(ext)
    }
}

/// Whether the files in `folder` may be read for their icons and pictures. A search can find some
/// on a server that is gone, and waiting for it would hold up those of all other files. The
/// server of the folder that is open has just answered.
pub(crate) fn may_read_files_in(folder: &Path, open_folder: &Path) -> bool {
    folder.starts_with(open_folder) || !oriel_core::settings::is_network_folder(folder)
}

/// Whose icon to ask for when only the type of an item counts.
pub(crate) enum IconType<'a> {
    Folder,
    File(&'a Path),
}

pub struct IconStore {
    pub generation: u64,
    size: IconSize,
    /// First generation of the current pixel size; older ext/folder results are stale.
    size_since: u64,
    ext_keys: HashMap<String, u64>,
    ext: HashMap<u64, Slot>,
    folder: Option<Slot>,
    files: HashMap<u32, Slot>,
    generic: [Option<IconBitmap>; 2],
    last: Vec<u64>,
    /// One inactive size (two sizes total), without a nested inactive store.
    spare: Option<Box<IconStore>>,
}
impl Default for IconStore {
    fn default() -> Self {
        Self {
            generation: 1,
            size: IconSize::new(16),
            size_since: 1,
            ext_keys: HashMap::new(),
            ext: HashMap::new(),
            folder: None,
            files: HashMap::new(),
            generic: [None, None],
            last: Vec::new(),
            spare: None,
        }
    }
}
impl IconStore {
    pub fn invalidate_item(&mut self, id: u32) {
        if let Some(spare) = &mut self.spare {
            spare.invalidate_item(id);
        }
        self.files.remove(&id);
        self.generation += 1;
        self.last.clear();
    }
    pub fn remap(&mut self, map: &[Option<u32>]) {
        self.remap_by(&|id| map.get(id as usize).copied().flatten());
    }
    pub fn remap_by(&mut self, remap: &dyn Fn(u32) -> Option<u32>) {
        if let Some(spare) = &mut self.spare {
            spare.remap_by(remap);
        }
        self.generation += 1;
        self.files = std::mem::take(&mut self.files)
            .into_iter()
            .filter_map(|(old, slot)| remap(old).map(|new| (new, slot)))
            .collect();
        self.last.clear();
    }
    pub fn size(&self) -> IconSize {
        self.size
    }
    /// A new listing: per-file icons and the pending batch are dropped.
    pub fn new_listing(&mut self) {
        if let Some(spare) = &mut self.spare {
            spare.new_listing();
        }
        self.generation += 1;
        self.files.clear();
        self.last.clear();
    }
    /// Keep the two most recently used sizes. A cached size resumes without
    /// re-requesting ready/failed icons; late results from other sizes are stale.
    pub fn set_size(&mut self, size: IconSize) -> bool {
        if size == self.size {
            return false;
        }
        let generation = self.generation + 1;
        let cached = self.spare.take().filter(|s| s.size == size);
        let mut next = cached.map(|s| *s).unwrap_or_else(|| Self {
            size,
            ..Default::default()
        });
        next.generation = generation;
        next.size_since = generation;
        next.last.clear();
        let old = std::mem::replace(self, next);
        self.spare = Some(Box::new(old));
        true
    }
    pub fn generic_missing(&self) -> [bool; 2] {
        [self.generic[0].is_none(), self.generic[1].is_none()]
    }
    /// Index 0 = file, 1 = folder.
    pub fn set_generic(&mut self, folder: bool, bitmap: IconBitmap) {
        self.generic[usize::from(folder)] = Some(bitmap);
    }
    pub fn generic_icon(&self, folder: bool) -> Option<&IconBitmap> {
        self.generic[usize::from(folder)].as_ref()
    }
    fn ext_key(&mut self, ext: &str) -> u64 {
        if let Some(&key) = self.ext_keys.get(ext) {
            return key;
        }
        let key = self.ext_keys.len() as u64;
        self.ext_keys.insert(ext.to_owned(), key);
        key
    }
    /// The batch for `visible` (+ prefetch margin), or None when it equals the last
    /// one sent (batches replace pending work, so each must list every row still needed).
    pub fn plan(
        &mut self,
        entries: &[Entry],
        view: &[u32],
        visible: Range<usize>,
        folder: &Path,
    ) -> Option<Vec<IconRequest>> {
        self.plan_resolved(
            &|id| Some((entries.get(id as usize)?, folder)),
            &|_| true,
            view,
            visible,
        )
    }
    /// `plan` where `entry` resolves a row identity to its entry and parent
    /// folder (inline tree rows live in other folders than the listing). A row whose folder
    /// `may_read` refuses only gets the icon of its type.
    pub fn plan_resolved<'a>(
        &mut self,
        entry: &dyn Fn(u32) -> Option<(&'a Entry, &'a Path)>,
        may_read: &dyn Fn(&Path) -> bool,
        view: &[u32],
        visible: Range<usize>,
    ) -> Option<Vec<IconRequest>> {
        let end = visible.end.min(view.len());
        let start = visible.start.min(end);
        let before = start.saturating_sub(PREFETCH_ROWS)..start;
        let after = end..end.saturating_add(PREFETCH_ROWS).min(view.len());
        let positions = (start..end)
            .map(|p| (p, IconPriority::Visible))
            .chain(before.rev().map(|p| (p, IconPriority::Prefetch)))
            .chain(after.map(|p| (p, IconPriority::Prefetch)));
        let mut keys = Vec::new();
        let mut seen = HashSet::new();
        let mut batch = Vec::new();
        let mut push = |key: u64, source: IconSource, priority: IconPriority| {
            if seen.insert(key) {
                keys.push(key);
                batch.push(IconRequest {
                    key,
                    source,
                    priority,
                });
            }
        };
        for (position, priority) in positions {
            let Some((entry, folder)) = view.get(position).and_then(|&id| entry(id)) else {
                continue;
            };
            let id = view[position];
            // Type icon: the row's icon, or the placeholder of a per-file row.
            if entry.is_dir() {
                if self.folder.is_none() {
                    push(FOLDER_KEY, IconSource::Folder, priority);
                }
            } else {
                let ext = String::from_utf16_lossy(entry.extension()).to_lowercase();
                let key = self.ext_key(&ext);
                if !self.ext.contains_key(&key) {
                    push(key, IconSource::Extension(ext), priority);
                }
            }
            if oriel_core::location::VirtualLocation::from_path(folder).is_none()
                && want(entry) == Want::PerFile
                && !self.files.contains_key(&id)
                && may_read(folder)
            {
                push(
                    FILE_KEY | u64::from(id),
                    IconSource::Path {
                        path: folder.join(String::from_utf16_lossy(entry.name())),
                        attributes: entry.attributes,
                    },
                    priority,
                );
            }
        }
        if keys == self.last {
            return None;
        }
        self.last = keys;
        Some(batch)
    }
    pub(super) fn plan_recent(
        &mut self,
        items: &[oriel_core::settings::RecentItem],
    ) -> Option<Vec<IconRequest>> {
        let files = items.iter().filter(|item| !item.is_dir);
        self.plan_types(files.map(|item| IconType::File(&item.path)))
    }
    /// The batch for items whose icon may only come from their type: reading the items
    /// themselves could wait for a server that is gone.
    pub(crate) fn plan_types<'a>(
        &mut self,
        types: impl Iterator<Item = IconType<'a>>,
    ) -> Option<Vec<IconRequest>> {
        let mut keys = Vec::new();
        let mut batch = Vec::new();
        for icon_type in types {
            let (key, is_known, source) = match icon_type {
                IconType::Folder => (FOLDER_KEY, self.folder.is_some(), IconSource::Folder),
                IconType::File(file) => {
                    let ext = file
                        .extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase();
                    let key = self.ext_key(&ext);
                    (key, self.ext.contains_key(&key), IconSource::Extension(ext))
                }
            };
            if !is_known && !keys.contains(&key) {
                keys.push(key);
                batch.push(IconRequest {
                    key,
                    source,
                    priority: IconPriority::Visible,
                });
            }
        }
        if self.last == keys {
            return None;
        }
        self.last = keys;
        Some(batch)
    }
    pub(crate) fn replan(&mut self) {
        self.last.clear();
    }

    /// Stores a result; returns true when something drawable changed.
    pub fn accept(
        &mut self,
        generation: u64,
        key: u64,
        bitmap: windows::core::Result<IconBitmap>,
    ) -> bool {
        let slot = match bitmap {
            Ok(bitmap) => Slot::Ready(bitmap),
            Err(_) => Slot::Failed,
        };
        if key & FILE_KEY != 0 {
            if generation != self.generation {
                return false;
            }
            self.files.insert((key & !FILE_KEY) as u32, slot);
        } else if generation < self.size_since {
            return false;
        } else if key == FOLDER_KEY {
            self.folder = Some(slot);
        } else {
            self.ext.insert(key, slot);
        }
        true
    }
    fn ready(slot: Option<&Slot>) -> Option<&IconBitmap> {
        match slot {
            Some(Slot::Ready(bitmap)) => Some(bitmap),
            _ => None,
        }
    }
    pub(crate) fn shelf_icon(&self, path: &std::path::Path, is_dir: bool) -> Option<&IconBitmap> {
        if is_dir {
            return self.folder_icon();
        }
        path.extension()
            .and_then(|e| self.ext_keys.get(&e.to_string_lossy().to_lowercase()))
            .and_then(|k| Self::ready(self.ext.get(k)))
            .or(self.generic[0].as_ref())
    }
    /// The folder placeholder (List's `..` item).
    pub fn folder_icon(&self) -> Option<&IconBitmap> {
        Self::ready(self.folder.as_ref()).or(self.generic[1].as_ref())
    }
    pub fn per_file_icon(&self, id: u32) -> Option<&IconBitmap> {
        Self::ready(self.files.get(&id))
    }
    /// Best icon for a row: its own, else its type placeholder, else the generic one.
    pub fn icon(&self, id: u32, entry: &Entry) -> Option<&IconBitmap> {
        let own = match want(entry) {
            Want::PerFile => Self::ready(self.files.get(&id)),
            _ => None,
        };
        let placeholder = || {
            if entry.is_dir() {
                Self::ready(self.folder.as_ref())
            } else {
                let ext = String::from_utf16_lossy(entry.extension()).to_lowercase();
                self.ext_keys
                    .get(&ext)
                    .and_then(|key| Self::ready(self.ext.get(key)))
            }
        };
        own.or_else(placeholder)
            .or(self.generic[usize::from(entry.is_dir())].as_ref())
    }
}

#[cfg(test)]
mod remote_tests {
    use super::*;
    #[test]
    fn recent_icons_never_submit_real_paths() {
        let mut icons = IconStore::default();
        let items =
            ["lnk", "ico", "exe", "txt", "TXT"].map(|ext| oriel_core::settings::RecentItem {
                path: format!(r"\\server\share\item.{ext}").into(),
                time: 1,
                is_dir: false,
            });
        let batch = icons.plan_recent(&items).unwrap();
        assert_eq!(batch.len(), 4);
        assert!(batch
            .iter()
            .all(|r| matches!(&r.source,IconSource::Extension(ext) if !ext.contains(['\\','/']))));
        assert!(icons.plan_recent(&items).is_none());
    }
    #[test]
    fn programs_found_on_a_share_have_their_own_icon_only_while_it_is_open() {
        let program = Entry::new("program.exe".encode_utf16().collect(), 0x80, 10, 0).unwrap();
        let reads_program = |folder: &str, open_folder: &str| {
            let requests = IconStore::default().plan_resolved(
                &|_| Some((&program, Path::new(folder))),
                &|folder| may_read_files_in(folder, Path::new(open_folder)),
                &[0],
                0..1,
            );
            let mut sources = requests.unwrap().into_iter().map(|request| request.source);
            sources.any(|source| matches!(source, IconSource::Path { .. }))
        };
        let on_share = r"\\localhost\D$\apps\tools";
        assert!(!reads_program(on_share, "computer://"));
        assert!(!reads_program(on_share, r"D:\"));
        assert!(reads_program(on_share, r"\\localhost\D$\apps"));
        let drive = oriel_core::test_root::runs("imp019-indexes");
        assert!(reads_program(&drive.to_string_lossy(), "computer://"));
    }
    #[test]
    fn remote_executables_request_extension_icons_without_shell_paths() {
        let entries =
            vec![Entry::new("program.exe".encode_utf16().collect(), 0x80, 10, 0).unwrap()];
        let mut icons = IconStore::default();
        let requests = icons
            .plan(
                &entries,
                &[0],
                0..1,
                Path::new("sftp://test@host:22/folder"),
            )
            .unwrap();
        assert!(!requests.is_empty());
        assert!(requests
            .iter()
            .all(|r| matches!(r.source, IconSource::Extension(_) | IconSource::Folder)));
    }
}

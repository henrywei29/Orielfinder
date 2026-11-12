use crate::{path::path_key, FolderListing};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

struct CachedFolder {
    listing: Arc<FolderListing>,
    captured_at: u64,
    hidden: bool,
    access: u64,
}
/// FILETIME ticks (100 ns). Clock ticks/lazy directory mtime updates can hide
/// changes near enumeration: reject those "racy git" captures for two seconds.
/// On UNC a server clock ahead of ours only costs a conservative re-enumeration.
pub const RACY_MARGIN: u64 = 2 * 10_000_000;
pub(crate) fn capture_is_fresh(captured_at: u64, directory_mtime: u64) -> bool {
    directory_mtime
        .checked_add(RACY_MARGIN)
        .is_some_and(|safe_after| captured_at >= safe_after)
}
/// Worker-owned 500-folder cache. `get` accepts a freshly read mtime so the cache
/// itself does no I/O and can be tested independently of the loader.
#[derive(Default)]
pub struct FolderCache {
    folders: HashMap<Vec<u16>, CachedFolder>,
    tick: u64,
}
impl FolderCache {
    pub fn len(&self) -> usize {
        self.folders.len()
    }
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }
    pub fn invalidate(&mut self, path: &Path) {
        self.folders.remove(&path_key(path));
    }
    pub fn clear(&mut self) {
        self.folders.clear();
    }
    pub fn get(
        &mut self,
        path: &Path,
        hidden: bool,
        directory_mtime: u64,
    ) -> Option<Arc<FolderListing>> {
        let key = path_key(path);
        let valid = self.folders.get(&key).is_some_and(|f| {
            f.hidden == hidden
                && f.listing.directory_mtime == directory_mtime
                && capture_is_fresh(f.captured_at, directory_mtime)
        });
        if !valid {
            self.folders.remove(&key);
            return None;
        }
        self.tick = self.tick.saturating_add(1);
        self.folders.get_mut(&key).map(|folder| {
            folder.access = self.tick;
            Arc::clone(&folder.listing)
        })
    }
    pub fn insert(
        &mut self,
        path: &Path,
        hidden: bool,
        listing: Arc<FolderListing>,
        captured_at: u64,
    ) {
        let key = path_key(path);
        if self.folders.len() >= 500 && !self.folders.contains_key(&key) {
            let mut lru: Vec<_> = self
                .folders
                .iter()
                .map(|(key, folder)| (folder.access, key.clone()))
                .collect();
            lru.sort_unstable();
            for (_, key) in lru.into_iter().take(50) {
                self.folders.remove(&key);
            }
        }
        self.tick = self.tick.saturating_add(1);
        self.folders.insert(
            key,
            CachedFolder {
                listing,
                captured_at,
                hidden,
                access: self.tick,
            },
        );
    }
}

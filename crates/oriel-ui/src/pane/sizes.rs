//! Folder sizes for the visible Details rows (03 §5.6, spec 13): requested when a
//! folder row is on screen, one request per folder, queued requests dropped when
//! their rows scroll away, everything cancelled on navigation. Arrivals fill the
//! Size cell only (no re-sort, no re-layout).
use super::{record, Pane, PaneContext};
use oriel_fs::FolderSizes;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

pub(crate) const WM_FOLDER_SIZES: u32 = WM_APP + 18;

pub(crate) struct Sizes {
    service: Option<FolderSizes>,
    window: crate::workspace::Wake,
    posted: Arc<AtomicBool>,
    /// Requests of the current listing: path key → row id.
    pending: HashMap<Vec<u16>, u32>,
    /// (listing generation, visible positions) of the last request pass.
    last: Option<(u64, std::ops::Range<usize>, u64)>,
}
impl Sizes {
    pub(crate) fn new(window: crate::workspace::Wake) -> Self {
        Self {
            service: None,
            window,
            posted: Arc::new(AtomicBool::new(false)),
            pending: HashMap::new(),
            last: None,
        }
    }
    fn service(&mut self) -> &FolderSizes {
        let (window, posted) = (self.window.clone(), self.posted.clone());
        self.service.get_or_insert_with(|| {
            FolderSizes::new(move || {
                if !posted.swap(true, Ordering::AcqRel) {
                    // Payload-free wake naming this pane.
                    if !window.post(WM_FOLDER_SIZES) {
                        posted.store(false, Ordering::Release);
                    }
                }
            })
        })
    }
    /// Navigation: drop every queued / running calculation of the old folder.
    pub(crate) fn cancel(&mut self) {
        if let Some(service) = &self.service {
            service.cancel_all();
        }
        self.pending.clear();
        self.last = None;
    }
    /// Explicit refresh: the next visible pass recalculates these folders.
    pub(crate) fn invalidate(&mut self, paths: impl Iterator<Item = PathBuf>) {
        if let Some(service) = &self.service {
            for path in paths {
                service.invalidate(&path);
            }
        }
        self.pending.clear();
        self.last = None;
    }
    pub(crate) fn shutdown(&mut self) {
        if let Some(service) = self.service.take() {
            service.shutdown();
        }
    }
}
fn key(path: &Path) -> Vec<u16> {
    super::navigation::key(path)
}

impl Pane<'_> {
    /// Requests sizes for the folder rows on screen (Details only); cached sizes
    /// fill in immediately, before the view shapes its cells.
    pub(crate) fn request_folder_sizes(&mut self) {
        if oriel_core::location::VirtualLocation::from_path(&self.s.model.root).is_some()
            || self.s.views.mode != crate::views::ViewMode::Details
            || self.s.model.listing.is_none()
        {
            self.s.model.set_folder_sizes_pending(HashSet::new());
            return;
        }
        let range = crate::views::View::visible_range(&self.s.views.details, &self.s.model);
        let pass = (
            self.s.model.listing_generation,
            range.clone(),
            self.s.model.text_generation,
        );
        if self.s.sizes.last.as_ref() == Some(&pass) {
            return;
        }
        self.s.sizes.last = Some(pass);
        if oriel_fs::skips_size(&self.s.navigation.current.join("x")) {
            self.s.model.set_folder_sizes_pending(HashSet::new());
            return;
        }
        let mut visible = HashSet::new();
        let mut arrived = Vec::new();
        let service = self.s.sizes.service().clone();
        for &id in &self.s.model.indices[range] {
            // Top-level and inline-tree folder rows alike.
            if !self.s.model.entry(id).is_some_and(|e| {
                e.is_dir() && !oriel_preview::cloud_only(e.attributes) && e.attributes & 0x400 == 0
            }) || self.s.model.folder_sizes.contains_key(&id)
            {
                continue;
            }
            let Some(path) = self.s.model.path_of(id) else {
                continue;
            };
            let k = key(&path);
            match service.cached(&path) {
                Some(bytes) if bytes >= 0 => arrived.push((id, bytes as u64)),
                Some(_) => {}
                None => {
                    service.request(&path);
                    self.s.sizes.pending.insert(k.clone(), id);
                }
            }
            visible.insert(k);
        }
        // Rows that scrolled away: their queued requests go (03 §5.6 unload).
        service.retain_queued(|p| visible.contains(&key(p)));
        self.s.sizes.pending.retain(|k, _| visible.contains(k));
        for (id, bytes) in arrived {
            let text = super::format::folder_size(bytes, &self.w.decimal);
            self.s.model.set_folder_size(id, bytes, text);
        }
        let pending_ids = self.s.sizes.pending.values().copied().collect();
        self.s.model.set_folder_sizes_pending(pending_ids);
    }
    /// WM_FOLDER_SIZES: apply finished calculations of the current listing.
    pub(crate) fn poll_folder_sizes(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.sizes.posted.store(false, Ordering::Release);
        let Some(service) = &self.s.sizes.service else {
            return;
        };
        let mut filled = 0usize;
        let mut cleared = false;
        for (path, bytes) in service.take_results() {
            let Some(id) = self.s.sizes.pending.remove(&key(&path)) else {
                continue;
            };
            if bytes >= 0 {
                let text = super::format::folder_size(bytes as u64, &self.w.decimal);
                self.s.model.set_folder_size(id, bytes as u64, text);
                filled += 1;
            } else {
                cleared |= self.s.model.finish_folder_size_pending(id);
            }
        }
        if filled > 0 {
            record(ctx.diag, "folder_sizes", &[("filled", &filled.to_string())]);
        }
        if filled > 0 || cleared {
            ctx.changed(true);
        }
    }
    /// F5 invalidates the same paths that request_folder_sizes used.
    pub(crate) fn invalidate_folder_sizes(&mut self) {
        if oriel_core::location::VirtualLocation::from_path(&self.s.model.root).is_some() {
            return;
        }
        let model = &self.s.model;
        let Some(listing) = &model.listing else {
            return;
        };
        let folders = listing
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.is_dir())
            .filter_map(|(id, _)| model.path_of(id as u32));

        if let Some(rows) = model.paged_search() {
            self.s
                .sizes
                .invalidate(folders.chain(rows.loaded_tail_folders().cloned()));
        } else if !model.tree.is_empty() {
            let nested = model
                .indices
                .iter()
                .copied()
                .filter(|&id| {
                    id >= super::tree::BASE && model.entry(id).is_some_and(|e| e.is_dir())
                })
                .filter_map(|id| model.path_of(id));
            self.s.sizes.invalidate(folders.chain(nested));
        } else {
            self.s.sizes.invalidate(folders);
        }
        self.s.model.folder_sizes.clear();
        self.s.model.folder_sizes_pending.clear();
    }
}

#[cfg(test)]
mod tests {
    use crate::pane::{current_folder_tests::pane, format::folder_size, model::SearchRows};
    use crate::views::ViewMode;
    use oriel_fs::{Entry, FolderListing, FolderSizes};
    use std::{
        path::Path,
        sync::{mpsc, Arc},
        time::Duration,
    };

    fn directory(name: &str) -> Entry {
        Entry::new(name.encode_utf16().collect(), 0x10, 0, 0).unwrap()
    }

    fn cached_sizes(paths: &[&Path]) -> FolderSizes {
        let (tx, rx) = mpsc::channel();
        let service = FolderSizes::new(move || {
            let _ = tx.send(());
        });
        for path in paths {
            std::fs::create_dir_all(path).unwrap();
            assert!(service.request(path));
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(service.cached(path).is_some_and(|bytes| bytes >= 0));
        }
        service.take_results();
        service
    }

    #[test]
    fn refresh_sizes_uses_search_paths_without_building_unvisited_pages() {
        let temp = oriel_core::test_root::TestDir::new("sizes", "search");
        let root = temp.path();
        let first = root.join("a").join("same");
        let later = root.join("b").join("same");
        let unrelated = root.join("same");
        let mut p = pane(ViewMode::Details, false);
        p.s.model.root = root.into();
        p.s.navigation.current = root.into();
        let a = first.clone();
        let b = later.clone();
        let rows = SearchRows::paged(1, (0..256).collect(), false, move |i| {
            assert!(i < 128, "refresh materialized an unvisited page");
            let path = match i {
                0 => a.clone(),
                96 => b.clone(),
                _ => {
                    return (
                        Entry::new(vec![b'x' as u16], 0, 0, 0).unwrap(),
                        "x".into(),
                        String::new(),
                    )
                }
            };
            (directory("same"), path, String::new())
        });
        p.s.model
            .set_search_rows(rows.clone(), rows.order.clone(), true);
        assert_eq!(p.s.model.path_of(96).as_ref(), Some(&later));
        let service = cached_sizes(&[&first, &later, &unrelated]);
        p.s.sizes.service = Some(service.clone());
        p.as_pane().invalidate_folder_sizes();
        assert_eq!(service.cached(&first), None);
        assert_eq!(service.cached(&later), None);
        assert_eq!(service.cached(&unrelated), Some(0));
        p.s.sizes.shutdown();
    }

    #[test]
    fn refresh_sizes_covers_expanded_children_and_their_parent() {
        let temp = oriel_core::test_root::TestDir::new("sizes", "tree");
        let root = temp.path();
        let parent = root.join("parent");
        let child = parent.join("child");
        let listing = |name| {
            Arc::new(FolderListing {
                entries: vec![directory(name)],
                directory_mtime: 0,
                timings: Default::default(),
            })
        };
        let mut p = pane(ViewMode::Details, false);
        p.s.navigation.current = root.into();
        let model = &mut p.s.model;
        model.root = root.into();
        model.set_listing(listing("parent"));
        model.set_tree_enabled(true);
        assert_eq!(model.toggle_expanded(0).as_ref(), Some(&parent));
        assert!(model.tree_loaded(&parent, Ok(listing("child"))));
        assert_eq!(model.path_of(model.indices[1]).as_ref(), Some(&child));
        let child_id = model.indices[1];
        model.set_folder_size(child_id, 1024, "1 KB".into());
        model.set_folder_sizes_pending([0].into());
        let service = cached_sizes(&[&parent, &child]);
        p.s.sizes.service = Some(service.clone());
        p.as_pane().invalidate_folder_sizes();
        assert_eq!(service.cached(&parent), None);
        assert_eq!(service.cached(&child), None);
        assert!(p.s.model.folder_sizes.is_empty());
        assert!(p.s.model.folder_sizes_pending.is_empty());
        p.s.sizes.shutdown();
    }

    #[test]
    fn folder_size_text_uses_two_decimals_at_most() {
        let _language =
            crate::test_language::ProcessLanguage::set(oriel_core::language::Lang::En, false);
        assert_eq!(folder_size(0, "."), "0 B");
        assert_eq!(folder_size(1023, "."), "1023 B");
        assert_eq!(folder_size(1024, "."), "1 KB");
        assert_eq!(folder_size(1536, ","), "1,5 KB");
        assert_eq!(folder_size(1024 * 1024 + 10 * 1024, "."), "1.01 MB");
        assert_eq!(folder_size(5 << 30, "."), "5 GB");
        assert_eq!(folder_size(u64::MAX, "."), "16777216 TB");
    }
}

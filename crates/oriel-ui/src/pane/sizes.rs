//! Folder sizes for the visible Details rows (03 §5.6, spec 13): requested when a
//! folder row is on screen, one request per folder, queued requests dropped when
//! their rows scroll away, everything cancelled on navigation. Arrivals fill the
//! Size cell only (no re-sort, no re-layout).
use super::{record, Pane, PaneContext};
use oriel_fs::FolderSizes;
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    os::windows::ffi::OsStringExt,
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
    /// F5: recalculate the sizes of this folder's subfolders.
    pub(crate) fn invalidate_folder_sizes(&mut self) {
        if oriel_core::location::VirtualLocation::from_path(&self.s.model.root).is_some() {
            return;
        }
        let Some(listing) = self.s.model.listing.clone() else {
            return;
        };
        let current = self.s.navigation.current.clone();
        self.s.sizes.invalidate(
            listing
                .entries
                .iter()
                .filter(|e| e.is_dir())
                .map(|e| current.join(OsString::from_wide(e.name()))),
        );
        self.s.model.folder_sizes.clear();
        self.s.model.folder_sizes_pending.clear();
        self.s.model.size_generation += 1;
    }
}

#[cfg(test)]
mod tests {
    use crate::pane::format::folder_size;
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

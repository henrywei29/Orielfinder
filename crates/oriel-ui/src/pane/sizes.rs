//! Folder sizes for the visible Details rows (03 §5.6, spec 13): requested when a
//! folder row is on screen, one request per folder, queued requests dropped when
//! their rows scroll away, everything cancelled on navigation. Arrivals fill the
//! Size cell only (no re-sort, no re-layout).
use super::{record, Pane, PaneContext};
use crate::window::platform;
use oriel_fs::FolderSizes;
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering},
        Arc,
    },
};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::WM_APP};

pub(crate) const WM_FOLDER_SIZES: u32 = WM_APP + 18;

pub(crate) struct Sizes {
    service: Option<FolderSizes>,
    window: Arc<AtomicIsize>,
    posted: Arc<AtomicBool>,
    /// Requests of the current listing: path key → row id.
    pending: HashMap<Vec<u16>, u32>,
    /// (listing generation, visible positions) of the last request pass.
    last: Option<(u64, std::ops::Range<usize>, u64)>,
}
impl Sizes {
    pub(crate) fn new(window: Arc<AtomicIsize>) -> Self {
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
                    let raw = window.load(Ordering::Acquire);
                    // SAFETY: payload-free wake to the published window.
                    if raw == 0 || platform::post(HWND(raw as *mut _), WM_FOLDER_SIZES).is_err() {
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

impl Pane {
    /// Requests sizes for the folder rows on screen (Details only); cached sizes
    /// fill in immediately, before the view shapes its cells.
    pub(crate) fn request_folder_sizes(&mut self) {
        if self.views.mode != crate::views::ViewMode::Details {
            return;
        }
        if self.model.listing.is_none() {
            return;
        }
        let range = crate::views::View::visible_range(&self.views.details, &self.model);
        let pass = (
            self.model.listing_generation,
            range.clone(),
            self.model.text_generation,
        );
        if self.sizes.last.as_ref() == Some(&pass) {
            return;
        }
        self.sizes.last = Some(pass);
        if oriel_fs::skips_size(&self.navigation.current.join("x")) {
            return;
        }
        let mut visible = HashSet::new();
        let mut arrived = Vec::new();
        let service = self.sizes.service().clone();
        for &id in &self.model.indices[range] {
            // Top-level and inline-tree folder rows alike.
            if !self.model.entry(id).is_some_and(oriel_fs::Entry::is_dir)
                || self.model.folder_sizes.contains_key(&id)
            {
                continue;
            }
            let Some(path) = self.model.path_of(id) else {
                continue;
            };
            let k = key(&path);
            match service.cached(&path) {
                Some(bytes) if bytes >= 0 => arrived.push((id, bytes as u64)),
                Some(_) => {}
                None => {
                    service.request(&path);
                    self.sizes.pending.insert(k.clone(), id);
                }
            }
            visible.insert(k);
        }
        // Rows that scrolled away: their queued requests go (03 §5.6 unload).
        service.retain_queued(|p| visible.contains(&key(p)));
        self.sizes.pending.retain(|k, _| visible.contains(k));
        for (id, bytes) in arrived {
            let text = super::format::folder_size(bytes, &self.decimal);
            self.model.set_folder_size(id, bytes, text);
        }
    }
    /// WM_FOLDER_SIZES: apply finished calculations of the current listing.
    pub(crate) fn poll_folder_sizes(&mut self, ctx: &mut PaneContext<'_>) {
        self.sizes.posted.store(false, Ordering::Release);
        let Some(service) = &self.sizes.service else {
            return;
        };
        let mut filled = 0usize;
        for (path, bytes) in service.take_results() {
            let Some(id) = self.sizes.pending.remove(&key(&path)) else {
                continue;
            };
            if bytes >= 0 {
                let text = super::format::folder_size(bytes as u64, &self.decimal);
                self.model.set_folder_size(id, bytes as u64, text);
                filled += 1;
            }
        }
        if filled > 0 {
            record(ctx.diag, "folder_sizes", &[("filled", &filled.to_string())]);
            ctx.changed(true);
        }
    }
    /// F5: recalculate the sizes of this folder's subfolders.
    pub(crate) fn invalidate_folder_sizes(&mut self) {
        let Some(listing) = self.model.listing.clone() else {
            return;
        };
        let current = self.navigation.current.clone();
        self.sizes.invalidate(
            listing
                .entries
                .iter()
                .filter(|e| e.is_dir())
                .map(|e| current.join(OsString::from_wide(e.name()))),
        );
        self.model.folder_sizes.clear();
        self.model.size_generation += 1;
    }
}

#[cfg(test)]
mod tests {
    use crate::pane::format::folder_size;
    #[test]
    fn folder_size_text_uses_two_decimals_at_most() {
        assert_eq!(folder_size(0, "."), "0 B");
        assert_eq!(folder_size(1023, "."), "1023 B");
        assert_eq!(folder_size(1024, "."), "1 KB");
        assert_eq!(folder_size(1536, ","), "1,5 KB");
        assert_eq!(folder_size(1024 * 1024 + 10 * 1024, "."), "1.01 MB");
        assert_eq!(folder_size(5 << 30, "."), "5 GB");
        assert_eq!(folder_size(u64::MAX, "."), "16777216 TB");
    }
}

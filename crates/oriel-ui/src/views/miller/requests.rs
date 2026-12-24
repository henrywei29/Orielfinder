use super::*;
use oriel_fs::{FolderListing, FsError};
use std::{os::windows::ffi::OsStringExt, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    Listing(u64),
    Count(u64, u64, u32, bool),
}

pub(crate) type VisibleColumns = Vec<(u64, u64, Range<usize>)>;

impl Miller {
    pub(crate) fn changed_watch_paths(&mut self) -> Option<Vec<PathBuf>> {
        let paths: Vec<_> = self
            .columns
            .iter()
            .filter(|c| {
                self.shown(c) && c.model.is_some() && oriel_fs::is_local_drive_path(&c.path)
            })
            .map(|c| c.path.clone())
            .collect();
        if paths == self.watch_paths {
            return None;
        }
        self.watch_paths = paths.clone();
        Some(paths)
    }

    pub(crate) fn reset_watch_paths(&mut self) {
        self.watch_paths.clear();
    }

    pub(crate) fn refresh_column(&mut self, path: &Path) {
        if let Some(index) = self
            .columns
            .iter()
            .position(|c| c.model.is_some() && c.path == path)
        {
            if self.columns[index].loaded {
                self.retry(index);
            } else {
                // Accept the slow listing first, then catch up once.
                self.columns[index].refresh_pending = true;
            }
        }
    }

    pub(crate) fn visible_columns(&self, model: &FolderModel) -> VisibleColumns {
        self.columns
            .iter()
            .filter(|c| self.shown(c))
            .map(|c| {
                let m = c.model.as_ref().unwrap_or(model);
                (
                    c.generation,
                    m.text_generation,
                    c.visible(m.indices.len(), self.row()),
                )
            })
            .collect()
    }

    pub(crate) fn listing_jobs(&self) -> impl Iterator<Item = (Target, PathBuf)> + '_ {
        self.columns
            .iter()
            .rev()
            .filter(|c| !c.loaded && c.model.is_some())
            .map(|c| (Target::Listing(c.generation), c.path.clone()))
    }

    pub(crate) fn count_jobs(&self, model: &FolderModel) -> Vec<(Target, PathBuf)> {
        let mut jobs = Vec::new();
        for c in self
            .columns
            .iter()
            .rev()
            .filter(|c| self.shown(c) && c.loaded)
        {
            let m = c.model.as_ref().unwrap_or(model);
            for &id in &m.indices[c.visible(m.indices.len(), self.row())] {
                let Some(entry) = m.entry(id).filter(|e| e.is_dir()) else {
                    continue;
                };
                let path = c.path.join(std::ffi::OsString::from_wide(entry.name()));
                if !oriel_fs::is_local_drive_path(&path) {
                    continue;
                }
                jobs.push((
                    Target::Count(c.generation, m.text_generation, id, m.show_hidden),
                    path,
                ));
            }
        }
        jobs
    }

    pub(crate) fn set_column_listing(
        &mut self,
        generation: u64,
        result: Result<Arc<FolderListing>, FsError>,
    ) -> bool {
        let Some(c) = self.columns.iter_mut().find(|c| c.generation == generation) else {
            return false;
        };
        let Some(model) = &mut c.model else {
            return false;
        };
        match result {
            Ok(listing) if model.listing.is_some() => {
                model.sync_listing(listing, &c.path, &c.path);
            }
            Ok(listing) => model.set_listing(listing),
            Err(error) => model.set_folder_error(error.kind),
        }
        c.loaded = !std::mem::take(&mut c.refresh_pending);
        if !c.loaded {
            self.generation += 1;
            c.generation = self.generation;
        }
        c.counts.clear();
        c.rows.clear();
        true
    }

    pub(crate) fn set_child_count(
        &mut self,
        current: &FolderModel,
        generation: u64,
        text: u64,
        id: u32,
        hidden: bool,
        count: Option<usize>,
    ) -> bool {
        let Some(c) = self.columns.iter_mut().find(|c| c.generation == generation) else {
            return false;
        };
        let m = c.model.as_ref().unwrap_or(current);
        if m.text_generation != text || m.show_hidden != hidden {
            return false;
        }
        if let Some(count) = count {
            c.counts.insert(id, count) != Some(count)
        } else {
            c.counts.remove(&id).is_some()
        }
    }

    pub(crate) fn mark_current_loaded(&mut self) {
        if let Some(c) = self.columns.get_mut(self.current) {
            c.loaded = true;
        }
    }

    /// A child folder of the loaded column showing `path` changed (a file operation
    /// wrote into it): its item counts are recounted (new column generation → new
    /// count targets), the listing itself is kept. False when no such column.
    pub(crate) fn recount_column(&mut self, path: &Path) -> bool {
        let key = navigation::key(path);
        let Some(c) = self
            .columns
            .iter_mut()
            .find(|c| c.loaded && navigation::key(&c.path) == key)
        else {
            return false;
        };
        c.counts.clear();
        self.generation += 1;
        c.generation = self.generation;
        true
    }

    pub(crate) fn clear_current_counts(&mut self) {
        if let Some(column) = self.columns.get_mut(self.current) {
            column.counts.clear();
        }
    }

    pub(crate) fn invalidate_columns(&mut self) {
        for c in &mut self.columns {
            c.counts.clear();
            if c.model.is_some() {
                self.generation += 1;
                c.generation = self.generation;
                c.loaded = false;
                c.refresh_pending = false;
            }
        }
    }

    pub(crate) fn retry_at(&self, point: [f32; 2]) -> Option<usize> {
        let i = self.column_at(point)?;
        let c = self.columns.get(i)?;
        let body = c.body(self.scale());
        let hit = c.panel.hit_retry(
            (point[0] - body[0]) / self.scale(),
            (point[1] - body[1]) / self.scale(),
        );
        hit.then_some(i)
    }

    pub(crate) fn retry(&mut self, index: usize) {
        if let Some(c) = self.columns.get_mut(index) {
            c.counts.clear();
            self.generation += 1;
            c.generation = self.generation;
            c.loaded = false;
            c.refresh_pending = false;
        }
    }
}

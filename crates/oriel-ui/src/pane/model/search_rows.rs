//! Immutable owner-prepared search rows; UI work visits only selection/caches.
use super::*;
use std::path::PathBuf;

pub(crate) struct SearchRows {
    pub run: u64,
    pub ids: Vec<u32>,
    pub listing: Arc<FolderListing>,
    pub paths: Arc<Vec<PathBuf>>,
    pub locations: Arc<Vec<String>>,
    pub order: Vec<u32>,
    contains_hidden: bool,
    by_id: HashMap<u32, u32>,
}
impl SearchRows {
    pub fn new(
        run: u64,
        ids: Vec<u32>,
        listing: Arc<FolderListing>,
        paths: Vec<PathBuf>,
        locations: Vec<String>,
    ) -> Arc<Self> {
        let by_id = ids
            .iter()
            .enumerate()
            .map(|(i, &id)| (id, i as u32))
            .collect();
        let order = (0..ids.len() as u32).collect();
        let contains_hidden = listing
            .entries
            .iter()
            .any(|e| oriel_fs::should_hide(e.attributes, false));
        Arc::new(Self {
            run,
            ids,
            listing,
            paths: Arc::new(paths),
            locations: Arc::new(locations),
            order,
            by_id,
            contains_hidden,
        })
    }
    pub fn key(&self, row: u32) -> Option<(u64, u32)> {
        Some((self.run, *self.ids.get(row as usize)?))
    }
    pub fn row(&self, key: (u64, u32)) -> Option<u32> {
        (key.0 == self.run)
            .then(|| self.by_id.get(&key.1).copied())
            .flatten()
    }
}
pub(crate) struct SearchRemap {
    pub old: Option<Arc<SearchRows>>,
    next: Arc<SearchRows>,
    by_path: Option<HashMap<Vec<u16>, u32>>,
}
impl SearchRemap {
    pub fn same_corpus(&self) -> bool {
        self.old
            .as_ref()
            .is_some_and(|old| old.run == self.next.run)
    }
    pub fn row(&self, row: u32) -> Option<u32> {
        let old = self.old.as_ref()?;
        if self.same_corpus() {
            self.next.row(old.key(row)?)
        } else {
            self.by_path
                .as_ref()?
                .get(&super::super::navigation::key(old.paths.get(row as usize)?))
                .copied()
        }
    }
}
impl FolderModel {
    pub(crate) fn search_key(&self, row: u32) -> Option<(u64, u32)> {
        self.search_rows.as_ref()?.key(row)
    }
    pub(crate) fn search_position(&self, key: (u64, u32)) -> Option<usize> {
        let row = self.search_rows.as_ref()?.row(key)?;
        self.position(row)
    }
    pub(crate) fn set_search_rows(
        &mut self,
        rows: Arc<SearchRows>,
        order: Vec<u32>,
        new_query: bool,
    ) -> Option<SearchRemap> {
        if !new_query
            && self
                .search_rows
                .as_ref()
                .is_some_and(|old| Arc::ptr_eq(old, &rows))
        {
            return None;
        }
        let old = self.search_rows.take();
        let by_path = old.as_ref().filter(|old| old.run != rows.run).map(|_| {
            rows.paths
                .iter()
                .enumerate()
                .map(|(i, p)| (super::super::navigation::key(p), i as u32))
                .collect()
        });
        let remap = SearchRemap {
            old,
            next: rows.clone(),
            by_path,
        };
        self.selection.selected = self
            .selection
            .selected
            .iter()
            .filter_map(|&id| remap.row(id))
            .collect();
        self.selection.focus = self.selection.focus.and_then(|id| remap.row(id));
        self.selection.anchor = self.selection.anchor.and_then(|id| remap.row(id));
        self.icons.remap_by(&|id| remap.row(id));
        self.thumbs.remap_by(&|id| remap.row(id));
        self.folder_sizes = std::mem::take(&mut self.folder_sizes)
            .into_iter()
            .filter_map(|(id, size)| Some((remap.row(id)?, size)))
            .collect();
        self.size_generation += 1;
        self.search_paths = Some(rows.paths.clone());
        self.search_locations = rows.locations.clone();
        if new_query {
            self.search_relevance = true;
            self.search_location_desc = None;
        }
        if self.search_relevance
            && self.filter.is_none()
            && self.group_by == super::super::group::GroupBy::None
            && (!self.tree_enabled || self.tree.is_empty())
            && (self.show_hidden || !rows.contains_hidden)
        {
            self.indices = order;
            self.unfiltered = self.indices.len();
            self.groups.clear();
            self.depths.clear();
            self.panel.filter_empty = false;
            self.message = if self.indices.is_empty() {
                self.panel.empty_message(self.strings).into()
            } else {
                String::new()
            };
        } else {
            self.rebuild(&rows.listing);
        }
        self.listing = Some(rows.listing.clone());
        self.search_rows = Some(rows);
        if self.selection.focus.is_none() {
            self.selection.focus = self.indices.first().copied();
        }
        self.panel.loading = false;
        self.panel.error = None;
        self.load_error = false;
        self.text_generation += 1;
        if crate::window::uia::active() {
            self.uia_generation += 1;
        }
        Some(remap)
    }
    #[cfg(test)]
    pub fn set_search_snapshot(
        &mut self,
        listing: Arc<FolderListing>,
        paths: Vec<PathBuf>,
        locations: Vec<String>,
        new_query: bool,
        identity: Option<(u64, Vec<u32>)>,
    ) {
        let (run, ids) =
            identity.unwrap_or_else(|| (0, (0..listing.entries.len() as u32).collect()));
        let rows = SearchRows::new(run, ids, listing, paths, locations);
        let order = rows.order.clone();
        self.set_search_rows(rows, order, new_query);
    }
}

//! Immutable ranked IDs and first page. Scrolling fills further pages on demand.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{path::PathBuf, sync::OnceLock};

const PAGE: usize = 64;
type DisplayRow = (Entry, PathBuf, String);
struct Pages {
    build: Box<dyn Fn(usize) -> DisplayRow + Send + Sync>,
    tail: Vec<OnceLock<Vec<DisplayRow>>>,
    loaded: AtomicUsize,
}

pub(crate) struct SearchRows {
    pub run: u64,
    pub ids: Arc<[u32]>,
    pages: Option<Pages>,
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
            ids: ids.into(),
            pages: None,
            listing,
            paths: Arc::new(paths),
            locations: Arc::new(locations),
            order,
            by_id,
            contains_hidden,
        })
    }
    pub fn paged(
        run: u64,
        ids: Vec<u32>,
        contains_hidden: bool,
        build: impl Fn(usize) -> DisplayRow + Send + Sync + 'static,
    ) -> Arc<Self> {
        let len = ids.len();
        let mut entries = Vec::new();
        let mut paths = Vec::new();
        let mut locations = Vec::new();
        for i in 0..len.min(PAGE) {
            let (entry, path, location) = build(i);
            entries.push(entry);
            paths.push(path);
            locations.push(location);
        }
        let listing = Arc::new(FolderListing {
            entries,
            directory_mtime: 0,
            timings: Default::default(),
        });
        let mut rows = Self::new(run, ids, listing, paths, locations);
        if len > PAGE {
            let rows = Arc::get_mut(&mut rows).expect("new snapshot has a single owner");
            rows.contains_hidden = contains_hidden;
            rows.pages = Some(Pages {
                build: Box::new(build),
                tail: (1..len.div_ceil(PAGE)).map(|_| OnceLock::new()).collect(),
                loaded: AtomicUsize::new(0),
            });
        }
        rows
    }
    fn tail(&self, i: usize) -> Option<&DisplayRow> {
        let pages = self.pages.as_ref()?;
        let page = i / PAGE;
        let slot = pages.tail.get(page.checked_sub(1)?)?;
        let mut built = false;
        let rows = slot.get_or_init(|| {
            built = true;
            (page * PAGE..((page + 1) * PAGE).min(self.ids.len()))
                .map(&pages.build)
                .collect()
        });
        // Publish the change only once the page is visible to loaded_search_path.
        if built {
            pages.loaded.fetch_add(1, Ordering::Release);
        }
        rows.get(i % PAGE)
    }
    /// F5 must not build pages the user has never visited.
    pub(crate) fn loaded_tail_folders(&self) -> impl Iterator<Item = &PathBuf> {
        self.pages
            .iter()
            .flat_map(|pages| &pages.tail)
            .filter_map(OnceLock::get)
            .flatten()
            .filter(|(entry, _, _)| entry.is_dir())
            .map(|(_, path, _)| path)
    }
    pub fn entry(&self, i: usize) -> Option<&Entry> {
        self.listing
            .entries
            .get(i)
            .or_else(|| Some(&self.tail(i)?.0))
    }
    pub fn path(&self, i: usize) -> Option<&PathBuf> {
        self.paths.get(i).or_else(|| Some(&self.tail(i)?.1))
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
                .get(&super::super::navigation::key(old.path(row as usize)?))
                .copied()
        }
    }
}
impl FolderModel {
    pub(crate) fn paged_search(&self) -> Option<&Arc<SearchRows>> {
        let rows = self.search_rows.as_ref()?;
        (self.listing.as_ref()?.entries.len() < rows.ids.len()).then_some(rows)
    }
    pub(crate) fn search_location(&self, i: usize) -> Option<&String> {
        self.search_locations
            .get(i)
            .or_else(|| Some(&self.paged_search()?.tail(i)?.2))
    }
    pub(in crate::pane) fn loaded_search_pages(&self) -> usize {
        self.paged_search()
            .and_then(|rows| rows.pages.as_ref())
            .map_or(0, |pages| pages.loaded.load(Ordering::Acquire))
    }
    /// Toolbar updates must not materialize unseen pages after Select All.
    pub(crate) fn loaded_search_path(&self, i: usize) -> Option<&std::path::Path> {
        if let Some(path) = self.search_paths.as_ref()?.get(i) {
            return Some(path);
        }
        let pages = self.paged_search()?.pages.as_ref()?;
        let page = pages.tail.get((i / PAGE).checked_sub(1)?)?.get()?;
        Some(&page.get(i % PAGE)?.1)
    }
    pub(crate) fn contains_search_path(&self, path: &PathBuf) -> bool {
        self.search_paths
            .as_ref()
            .is_some_and(|paths| paths.contains(path))
            || self.paged_search().is_some_and(|rows| {
                (rows.paths.len()..rows.ids.len()).any(|i| rows.path(i) == Some(path))
            })
    }
    // Explicit sorting, grouping, filters and rename need a contiguous listing.
    pub(super) fn expand_search(&mut self) {
        let Some(rows) = self.paged_search() else {
            return;
        };
        let mut entries = rows.listing.entries.clone();
        let mut paths = (*rows.paths).clone();
        let mut locations = (*rows.locations).clone();
        for i in entries.len()..rows.ids.len() {
            if let Some((entry, path, location)) = rows.tail(i) {
                entries.push(entry.clone());
                paths.push(path.clone());
                locations.push(location.clone());
            }
        }
        self.listing = Some(Arc::new(FolderListing {
            entries,
            directory_mtime: 0,
            timings: Default::default(),
        }));
        self.search_paths = Some(Arc::new(paths));
        self.search_locations = Arc::new(locations);
    }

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
        // Replacing search results preserves listing_generation for scroll position.
        self.rename_check.set(None);
        let old = self.search_rows.take();
        let by_path = old.as_ref().filter(|old| old.run != rows.run).map(|_| {
            (0..rows.ids.len())
                .filter_map(|i| Some((super::super::navigation::key(rows.path(i)?), i as u32)))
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
        self.folder_sizes_pending = std::mem::take(&mut self.folder_sizes_pending)
            .into_iter()
            .filter_map(|id| remap.row(id))
            .collect();
        self.search_paths = Some(rows.paths.clone());
        self.search_locations = rows.locations.clone();
        self.listing = Some(rows.listing.clone());
        self.search_rows = Some(rows.clone());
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
            self.expand_search();
            if let Some(listing) = self.listing.clone() {
                self.rebuild(&listing);
            }
        }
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

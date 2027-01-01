//! The shared item model of one pane: listing snapshot, display order, filters,
//! selection / focus / anchor, type-ahead, double-click tracking, icons, type names
//! and the content-state panel. Views never own any of this; they watch the
//! generation counters to drop cached text (`text_generation`) or reset their
//! scroll position for a new folder (`listing_generation`).
mod search_rows;
use super::{
    double_click::DoubleClick,
    icons::IconStore,
    navigation::{focus_name, ViewState},
    selection::Selection,
    state::{Panel, SyncReport},
    typeahead::TypeAhead,
    types::TypeNames,
};
use crate::strings::Strings;
use oriel_fs::{
    compare_entries, compare_entries_by_type_keys, natural_sort_key, Entry, FolderListing,
    SortColumn, SortDirection, SortOrder,
};
pub(crate) use search_rows::SearchRows;
use std::{cell::RefCell, collections::HashMap, sync::Arc};

pub fn toggle_sort(order: &mut SortOrder, column: SortColumn) {
    order.direction = if order.column == column && order.direction == SortDirection::Ascending {
        SortDirection::Descending
    } else {
        SortDirection::Ascending
    };
    order.column = column;
}
/// `type_name` resolves a file's displayed type (Shell name or fallback); it is
/// called once per distinct extension, never per comparison.
pub fn permutation(
    listing: &FolderListing,
    order: SortOrder,
    show_hidden: bool,
    type_name: &dyn Fn(&Entry) -> String,
) -> Vec<u32> {
    arrange(listing, order, false, show_hidden, type_name)
}
fn visible_indices(listing: &FolderListing, show_hidden: bool) -> Vec<u32> {
    listing
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| !oriel_fs::should_hide(e.attributes, show_hidden))
        .filter_map(|(i, _)| u32::try_from(i).ok())
        .collect()
}
/// `permutation` with the Downloads rule: `mixed` drops "folders first" (03 §7.1).
/// The Downloads override is always Date modified, so Type keeps folders first.
pub fn arrange(
    listing: &FolderListing,
    order: SortOrder,
    mixed: bool,
    show_hidden: bool,
    type_name: &dyn Fn(&Entry) -> String,
) -> Vec<u32> {
    let mut indices = visible_indices(listing, show_hidden);
    if order.column == SortColumn::Type {
        // One key per distinct extension; no Entry clones, no per-comparison API calls.
        let mut types = HashMap::new();
        for &i in &indices {
            let entry = &listing.entries[i as usize];
            let extension = entry.extension();
            if !entry.is_dir() && !types.contains_key(extension) {
                let name: Vec<u16> = type_name(entry).encode_utf16().collect();
                types.insert(extension, natural_sort_key(&name).unwrap_or_default());
            }
        }
        let empty: Box<[u8]> = Box::default();
        let key = |e: &Entry| -> &[u8] {
            if e.is_dir() {
                &empty
            } else {
                types.get(e.extension()).map_or(&empty, |k| k)
            }
        };
        indices.sort_by(|&a, &b| {
            let a = &listing.entries[a as usize];
            let b = &listing.entries[b as usize];
            compare_entries_by_type_keys(a, b, order.direction, key(a), key(b))
        });
    } else {
        let compare = if mixed {
            oriel_fs::compare_entries_mixed
        } else {
            compare_entries
        };
        indices.sort_by(|&a, &b| {
            compare(
                &listing.entries[a as usize],
                &listing.entries[b as usize],
                order,
            )
        });
    }
    indices
}
fn os_name(name: &[u16]) -> std::ffi::OsString {
    use std::os::windows::ffi::OsStringExt;
    std::ffi::OsString::from_wide(name)
}
/// The Downloads override (03 §7.1 / §7.2): Date modified, newest first, mixed.
pub const DOWNLOADS_ORDER: SortOrder = SortOrder {
    column: SortColumn::Modified,
    direction: SortDirection::Descending,
};
/// Same folder by path (case-insensitive, `/` = `\`, trailing separators ignored).
pub fn same_folder(a: &std::path::Path, b: &std::path::Path) -> bool {
    super::navigation::key(a) == super::navigation::key(b)
}

/// One owner of sort state per pane (fix of 91 #4) holding the two slots of spec
/// 03 §7 (Details vs Miller / List). The active view's slot drives the model order;
/// sort UI reads and writes the active slot through this owner only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SortState {
    pub details: SortOrder,
    pub miller_list: SortOrder,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortSlot {
    Details,
    MillerList,
}
impl SortState {
    pub fn get(&self, slot: SortSlot) -> SortOrder {
        match slot {
            SortSlot::Details => self.details,
            SortSlot::MillerList => self.miller_list,
        }
    }
    pub fn set(&mut self, slot: SortSlot, order: SortOrder) {
        match slot {
            SortSlot::Details => self.details = order,
            SortSlot::MillerList => self.miller_list = order,
        }
    }
    /// Header-click rule (same column → reverse, other column → ascending).
    pub fn toggle(&mut self, slot: SortSlot, column: SortColumn) -> SortOrder {
        let mut order = self.get(slot);
        toggle_sort(&mut order, column);
        self.set(slot, order);
        order
    }
}

/// Result of a type-ahead character for the shared model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharResult {
    /// Not a type-ahead character (and not Space): the caller may handle it.
    Ignored,
    /// Consumed; selection / focus unchanged.
    Consumed,
    /// Consumed and focus / selection moved (scroll the focus into view).
    Moved,
}

pub struct FolderModel {
    pub(crate) cloud_folder: bool,
    #[cfg(test)]
    pub(crate) git_lookups: std::cell::Cell<usize>,
    git_states: RefCell<HashMap<u32, oriel_fs::git::State>>,
    git_snapshot: Option<Arc<oriel_fs::git::Status>>,
    git_has_changes: bool,
    git_root: std::path::PathBuf,
    #[cfg(not(feature = "release"))]
    git_list_ready: Option<std::time::Instant>,
    #[cfg(not(feature = "release"))]
    git_applied: Option<std::time::Instant>,
    pub tags_enabled: bool,
    /// Search snapshots carry absolute targets; leaf names are never identities.
    pub search_paths: Option<Arc<Vec<std::path::PathBuf>>>,
    search_rows: Option<Arc<SearchRows>>,
    pub search_locations: Arc<Vec<String>>,
    pub search_relevance: bool,
    pub search_location_desc: Option<bool>,
    pub panel: Panel,
    pub selection: Selection,
    pub(super) rename_check: std::cell::Cell<Option<(super::batch_ops::RenameInputs, bool)>>,
    #[cfg(test)]
    pub(crate) rename_scans: std::cell::Cell<usize>,
    pub double_click: DoubleClick,
    pub typeahead: TypeAhead,
    pub listing: Option<Arc<FolderListing>>,
    pub icons: IconStore,
    pub thumbs: super::thumbs::ThumbStore,
    pub types: TypeNames,
    /// Identity = entry index in listing, independent of its current view position.
    pub indices: Vec<u32>,
    /// The user's preferred order for this view slot; never overwritten by the
    /// Downloads override (see `effective_order`).
    pub order: SortOrder,
    /// In the Downloads known folder: the temporary order in force there (starts
    /// as `DOWNLOADS_ORDER`, header clicks change only this), folders mixed.
    downloads: Option<SortOrder>,
    /// Grouping of the display order (03 §8); `groups` spans `indices`.
    group_by: super::group::GroupBy,
    pub groups: Vec<super::group::Group>,
    collapsible: bool,
    collapse_root: std::path::PathBuf,
    collapsed: std::collections::HashSet<(super::group::GroupBy, String)>,
    /// Filter bar text (03 §3.4) and the item count before filtering.
    filter: Option<super::filter::Matcher>,
    pub unfiltered: usize,
    /// Folder of the listing (tree paths; set by the pane before a listing).
    pub root: std::path::PathBuf,
    /// Inline tree (03 §9); projected into `indices` in Details and List.
    pub tree: super::tree::Tree,
    tree_enabled: bool,
    /// Tree level per display position (empty when nothing is expanded).
    pub depths: Vec<u8>,
    /// Computed folder sizes of this listing (03 §5.6): bytes + display text.
    pub folder_sizes: HashMap<u32, (u64, String)>,
    /// Visible folder rows currently waiting for background size calculation.
    pub folder_sizes_pending: std::collections::HashSet<u32>,
    /// Spinner phase (radians) shared by pending folder-size cells while animating.
    pub folder_size_phase: f32,
    show_file_extensions: bool,
    pub show_hidden: bool,
    pub strings: &'static Strings,
    pub message: String,
    pub load_error: bool,
    /// Broad revision for views and position-dependent service plans.
    pub text_generation: u64,
    /// Subset of text_generation increments that only permuted stable row IDs.
    order_generation: u64,
    /// Only Shell type-name text is stale.
    pub types_generation: u64,
    /// A different folder (or an error page) replaced the listing: reset scrolling.
    pub listing_generation: u64,
    /// UIA structural identity, independent of text-cache invalidation. A
    /// rename keeps its entry key alive so Name subscribers retain the element.
    pub(crate) uia_generation: u64,
    pub(crate) uia_name_generation: u64,
}
impl FolderModel {
    pub(crate) fn refresh_git(&mut self) {
        if self.update_git_snapshot() {
            if self.effective_order().column == SortColumn::Git {
                self.resort();
            } else {
                self.invalidate_text();
            }
        }
    }
    /// Bind the worker snapshot without visiting any rows. A periodic refresh
    /// can replace the Arc and timestamp without changing any badge or sort key.
    fn update_git_snapshot(&mut self) -> bool {
        let next = self
            .listing
            .as_ref()
            .filter(|_| self.search_paths.is_none())
            .and_then(|_| crate::window::git::snapshot(&self.root))
            .filter(|s| s.badges);
        let same_root = self.git_root == self.root;
        if same_root
            && match (&self.git_snapshot, &next) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        {
            return false;
        }
        let has_changes = next
            .as_ref()
            .is_some_and(|s| s.has_changes_under(&self.root));
        let changed = match (&self.git_snapshot, &next) {
            (Some(a), Some(b)) if same_root && self.git_has_changes && has_changes => {
                a.repo != b.repo
                    || a.changes.len() != b.changes.len()
                    || a.changes
                        .iter()
                        .zip(&b.changes)
                        .any(|(x, y)| x.state != y.state || x.path != y.path)
            }
            _ => self.git_has_changes || has_changes,
        };
        self.git_snapshot = next;
        self.git_root.clone_from(&self.root);
        self.git_has_changes = has_changes;
        if changed {
            self.git_states.get_mut().clear();
        }
        #[cfg(not(feature = "release"))]
        {
            self.git_applied = self
                .git_snapshot
                .as_ref()
                .map(|_| std::time::Instant::now());
        }
        changed
    }
    #[cfg(not(feature = "release"))]
    fn git_list_ready(&mut self) {
        let now = std::time::Instant::now();
        self.git_list_ready = Some(now);
        // Cached status is already applied by rebuild, before this list is ready.
        self.git_applied = self.git_snapshot.as_ref().map(|_| now);
    }
    #[cfg(not(feature = "release"))]
    pub(crate) fn take_git_badges_applied(&mut self) -> Option<(std::path::PathBuf, usize, f64)> {
        let applied = self.git_applied.take()?;
        let ready = self.git_list_ready?;
        let status = self.git_snapshot.as_ref()?;
        if self.git_root != self.root || self.search_paths.is_some() || self.listing.is_none() {
            return None;
        }
        Some((
            status.repo.clone(),
            self.indices.len(),
            applied.saturating_duration_since(ready).as_secs_f64() * 1000.,
        ))
    }
    pub(crate) fn git_state(&self, id: u32) -> Option<oriel_fs::git::State> {
        if !self.git_has_changes || self.search_paths.is_some() {
            return None;
        }
        // Cache clean rows too: the same cell can be read for text, color and
        // accessibility, and Git sorting compares each row multiple times.
        let mut states = self.git_states.borrow_mut();
        let state = match states.entry(id) {
            std::collections::hash_map::Entry::Occupied(hit) => *hit.get(),
            std::collections::hash_map::Entry::Vacant(slot) => {
                let (entry, parent) = if id >= super::tree::BASE {
                    self.tree.entry(id)?
                } else {
                    (self.entry(id)?, self.root.as_path())
                };
                let status = self.git_snapshot.as_ref()?;
                #[cfg(test)]
                self.git_lookups.set(self.git_lookups.get() + 1);
                *slot.insert(status.state_at(&parent.join(os_name(entry.name())), entry.is_dir()))
            }
        };
        (state != oriel_fs::git::State::Clean).then_some(state)
    }
    pub(crate) fn refresh_cloud(&mut self) {
        self.cloud_folder =
            self.search_paths.is_none() && crate::window::cloud::contains(&self.root);
        self.tree.refresh_cloud();
    }
    /// No I/O, path construction or allocation on the per-row drawing path.
    pub(crate) fn cloud_state(&self, id: u32) -> Option<oriel_fs::cloud::CloudState> {
        let cloud_folder = if id >= super::tree::BASE {
            self.tree.cloud_folder(id)
        } else {
            self.cloud_folder
        };
        if cloud_folder && self.search_paths.is_none() {
            self.entry(id)
                .and_then(|e| oriel_fs::cloud::state(e.attributes))
        } else {
            None
        }
    }
    /// Changes one entry without changing its identity, directory metadata or
    /// computed folder size. A selection made after commit takes precedence.
    pub fn rename_item(
        &mut self,
        id: u32,
        name: &str,
        committed: Option<&Selection>,
    ) -> Option<()> {
        self.expand_search();
        let old_path = self.path_of(id)?;
        let old_extension = self.entry(id)?.extension().to_vec();
        let name: Vec<u16> = name.encode_utf16().collect();
        let new_path = old_path.parent()?.join(os_name(&name));
        let select = committed.is_some_and(|s| s == &self.selection);
        if id >= super::tree::BASE {
            self.tree.rename_item(id, &name)?;
        } else {
            self.listing = Some(super::rename::renamed_listing(
                self.listing.as_ref()?,
                id as usize,
                &name,
            )?);
        }
        self.tree.relocate(&old_path, &new_path);
        if let Some(paths) = self.search_paths.as_mut() {
            if let Some(path) = Arc::make_mut(paths).get_mut(id as usize) {
                *path = new_path;
            }
        }
        if self.entry(id)?.extension() != old_extension {
            self.icons.invalidate_item(id);
            self.thumbs.invalidate_item(id);
            self.types_generation += 1;
        }
        self.resort_items();
        if crate::window::uia::active() {
            self.uia_name_generation += 1;
        }
        if select && self.position(id).is_some() {
            self.selection.click(&self.indices, id, false, false);
        }
        Some(())
    }
    pub fn new(strings: &'static Strings) -> Self {
        Self {
            cloud_folder: false,
            #[cfg(test)]
            git_lookups: Default::default(),
            git_states: RefCell::default(),
            git_snapshot: None,
            git_has_changes: false,
            git_root: Default::default(),
            #[cfg(not(feature = "release"))]
            git_list_ready: None,
            #[cfg(not(feature = "release"))]
            git_applied: None,
            tags_enabled: false,
            search_paths: None,
            search_rows: None,
            search_locations: Arc::new(Vec::new()),
            search_relevance: true,
            search_location_desc: None,
            panel: Default::default(),
            selection: Selection::default(),
            rename_check: Default::default(),
            #[cfg(test)]
            rename_scans: Default::default(),
            double_click: DoubleClick::default(),
            typeahead: TypeAhead::default(),
            listing: None,
            icons: IconStore::default(),
            thumbs: Default::default(),
            types: TypeNames::default(),
            indices: Vec::new(),
            order: SortOrder::default(),
            downloads: None,
            group_by: Default::default(),
            groups: Vec::new(),
            collapsible: false,
            collapse_root: Default::default(),
            collapsed: Default::default(),
            filter: None,
            unfiltered: 0,
            folder_sizes: HashMap::new(),
            folder_sizes_pending: std::collections::HashSet::new(),
            folder_size_phase: 0.0,
            root: Default::default(),
            tree: Default::default(),
            tree_enabled: false,
            depths: Vec::new(),
            show_file_extensions: true,
            show_hidden: false,
            strings,
            message: strings.loading.into(),
            load_error: false,
            text_generation: 0,
            order_generation: 0,
            types_generation: 0,
            listing_generation: 0,
            uia_generation: 0,
            uia_name_generation: 0,
        }
    }
    fn rebuild(&mut self, listing: &FolderListing) {
        // Rebuild also covers renames and inline tree changes under a stable snapshot.
        self.git_states.get_mut().clear();
        self.update_git_snapshot();
        let (types, strings) = (&self.types, self.strings);
        let order = self.effective_order();
        // The Git comparator below already includes folders and the full name
        // tie-breaker. Preserve input order for identical names in search results.
        let mut indices = if order.column == SortColumn::Git
            || (self.search_paths.is_some()
                && (self.search_relevance || self.search_location_desc.is_some()))
        {
            visible_indices(listing, self.show_hidden)
        } else {
            arrange(
                listing,
                order,
                self.downloads.is_some(),
                self.show_hidden,
                &|e| types.name(e, strings),
            )
        };
        if let Some(descending) = self.search_location_desc {
            let keys: Vec<_> = self
                .search_locations
                .iter()
                .map(|s| s.to_uppercase())
                .collect();
            indices.sort_by(|&a, &b| {
                let order = keys.get(a as usize).cmp(&keys.get(b as usize));
                if descending {
                    order.reverse()
                } else {
                    order
                }
            });
        }
        if order.column == SortColumn::Size
            && !self.folder_sizes.is_empty()
            && !(self.search_paths.is_some()
                && (self.search_relevance || self.search_location_desc.is_some()))
        {
            // Computed folder sizes sort folders among themselves (not yet
            // computed = 0); arrivals never re-sort (03 §5.6).
            let sizes = &self.folder_sizes;
            let size = |id: u32| {
                let e = &listing.entries[id as usize];
                sizes.get(&id).map_or(e.size, |s| s.0)
            };
            let mixed = self.downloads.is_some();
            let name = SortOrder::default();
            indices.sort_by(|&a, &b| {
                let (ea, eb) = (&listing.entries[a as usize], &listing.entries[b as usize]);
                let folders = if mixed {
                    std::cmp::Ordering::Equal
                } else {
                    eb.is_dir().cmp(&ea.is_dir())
                };
                let primary = size(a).cmp(&size(b));
                let primary = if order.direction == SortDirection::Descending {
                    primary.reverse()
                } else {
                    primary
                };
                folders
                    .then(primary)
                    .then_with(|| oriel_fs::compare_entries_mixed(ea, eb, name))
            });
        }
        if order.column == SortColumn::Git {
            indices.sort_by(|&a, &b| {
                let (ea, eb) = (&listing.entries[a as usize], &listing.entries[b as usize]);
                let primary = self
                    .git_state(a)
                    .unwrap_or_default()
                    .cmp(&self.git_state(b).unwrap_or_default());
                let primary = if order.direction == SortDirection::Descending {
                    primary.reverse()
                } else {
                    primary
                };
                eb.is_dir()
                    .cmp(&ea.is_dir())
                    .then(primary)
                    .then_with(|| oriel_fs::compare_entries_mixed(ea, eb, SortOrder::default()))
            });
        }
        self.unfiltered = indices.len();
        if let Some(filter) = &self.filter {
            indices.retain(|&id| filter.matches(listing.entries[id as usize].name()));
        }
        (self.indices, self.groups) = if self.group_by == super::group::GroupBy::None {
            (indices, Vec::new())
        } else {
            super::group::split(
                &indices,
                &listing.entries,
                self.group_by,
                &super::group::Clock::now(),
                strings,
            )
        };
        self.depths.clear();
        if self.tree_enabled && !self.tree.is_empty() {
            self.project_tree(listing);
        }
        if self.collapse_root != self.root {
            self.collapse_root.clone_from(&self.root);
            self.collapsed.clear();
        }
        if self.collapsible {
            let mut end = 0;
            for g in &mut self.groups {
                let old = g.start;
                g.start = end;
                if self.collapsed.contains(&(self.group_by, g.label.clone())) {
                    g.len = 0;
                } else {
                    self.indices.copy_within(old..old + g.len, end);
                    if !self.depths.is_empty() {
                        self.depths.copy_within(old..old + g.len, end);
                    }
                    end += g.len;
                }
            }
            if !self.groups.is_empty() {
                self.indices.truncate(end);
                self.depths.truncate(end);
            }
        }
        let empty = self.display_count() == 0;
        self.panel.filter_empty = empty && self.filtered() && self.unfiltered > 0;
        self.message = if empty {
            self.panel.empty_message(self.strings).into()
        } else {
            String::new()
        };
    }
    /// Depth-first tree projection (03 §9): each expanded folder's loaded children
    /// follow it, sorted / filtered like the root, one level deeper; ancestors
    /// guard against link cycles. Group spans grow with their nested rows.
    fn project_tree(&mut self, listing: &FolderListing) {
        let roots = std::mem::take(&mut self.indices);
        let mut out = Vec::with_capacity(roots.len());
        let mut depths = Vec::with_capacity(roots.len());
        // Group spans in top-level positions, before nested rows are inserted.
        let spans: Vec<usize> = self.groups.iter().map(|g| g.start).collect();
        for (position, &id) in roots.iter().enumerate() {
            let group = spans.partition_point(|&s| s <= position).checked_sub(1);
            if let Some(g) = group.filter(|&g| spans[g] == position) {
                self.groups[g].start = out.len();
            }
            out.push(id);
            depths.push(0);
            let entry = &listing.entries[id as usize];
            if entry.is_dir() {
                let path = self
                    .search_paths
                    .as_ref()
                    .and_then(|paths| paths.get(id as usize))
                    .cloned()
                    .unwrap_or_else(|| self.root.join(os_name(entry.name())));
                if self.tree.is_expanded(&path) {
                    let mut ancestors = vec![super::tree::key(&path)];
                    self.project_children(&path, 1, &mut ancestors, &mut out, &mut depths);
                }
            }
            if let Some(g) = group.and_then(|g| self.groups.get_mut(g)) {
                g.len = out.len() - g.start;
            }
        }
        self.indices = out;
        self.depths = depths;
    }
    fn project_children(
        &self,
        folder: &std::path::Path,
        depth: u8,
        ancestors: &mut Vec<super::tree::Key>,
        out: &mut Vec<u32>,
        depths: &mut Vec<u8>,
    ) {
        let Some((listing, base)) = self.tree.children(folder) else {
            return;
        };
        let (types, strings) = (&self.types, self.strings);
        let sort = self.effective_order();
        let mut order = if sort.column == SortColumn::Git {
            visible_indices(listing, self.show_hidden)
        } else {
            arrange(
                listing,
                sort,
                self.downloads.is_some(),
                self.show_hidden,
                &|e| types.name(e, strings),
            )
        };
        if sort.column == SortColumn::Git {
            order.sort_by(|&a, &b| {
                let primary = self
                    .git_state(base + a)
                    .unwrap_or_default()
                    .cmp(&self.git_state(base + b).unwrap_or_default());
                let primary = if sort.direction == SortDirection::Descending {
                    primary.reverse()
                } else {
                    primary
                };
                let (ea, eb) = (&listing.entries[a as usize], &listing.entries[b as usize]);
                eb.is_dir()
                    .cmp(&ea.is_dir())
                    .then(primary)
                    .then_with(|| oriel_fs::compare_entries_mixed(ea, eb, SortOrder::default()))
            });
        }
        if let Some(filter) = &self.filter {
            order.retain(|&i| filter.matches(listing.entries[i as usize].name()));
        }
        for i in order {
            out.push(base + i);
            depths.push(depth);
            let entry = &listing.entries[i as usize];
            if !entry.is_dir() || depth == u8::MAX {
                continue;
            }
            let path = folder.join(os_name(entry.name()));
            let k = super::tree::key(&path);
            if self.tree.is_expanded(&path) && !ancestors.contains(&k) {
                ancestors.push(k);
                self.project_children(&path, depth + 1, ancestors, out, depths);
                ancestors.pop();
            }
        }
    }
    /// Tree level of a display position (0 = top level).
    pub fn depth(&self, position: usize) -> u8 {
        self.depths.get(position).copied().unwrap_or(0)
    }
    /// Details and List show the tree; other views keep the flat order (03 §9).
    pub fn set_tree_enabled(&mut self, enabled: bool) -> bool {
        if std::mem::replace(&mut self.tree_enabled, enabled) == enabled {
            return false;
        }
        self.resort();
        true
    }
    pub fn tree_enabled(&self) -> bool {
        self.tree_enabled && oriel_core::location::VirtualLocation::from_path(&self.root).is_none()
    }
    /// Full path of a row (top level or nested).
    /// Drawing opacity: hidden 0.5 × cut 0.5 (06 §剪贴板 内部状态).
    pub fn opacity_of(&self, id: u32, entry: &Entry) -> f32 {
        entry.opacity() * crate::pane::edit_ops::cut_factor(|| self.path_of(id))
    }
    pub fn path_of(&self, id: u32) -> Option<std::path::PathBuf> {
        if let Some(paths) = &self.search_paths {
            if id < super::tree::BASE {
                return paths
                    .get(id as usize)
                    .or_else(|| self.paged_search()?.path(id as usize))
                    .cloned();
            }
        }
        if id >= super::tree::BASE {
            let (entry, parent) = self.tree.entry(id)?;
            return Some(parent.join(os_name(entry.name())));
        }
        let entry = self.listing.as_ref()?.entries.get(id as usize)?;
        if let Some(l) = oriel_core::location::VirtualLocation::from_path(&self.root) {
            return l.child_path(&entry.name_string());
        }
        Some(self.root.join(os_name(entry.name())))
    }
    pub fn is_expanded(&self, id: u32) -> bool {
        self.tree_enabled
            && self.entry(id).is_some_and(Entry::is_dir)
            && self.path_of(id).is_some_and(|p| self.tree.is_expanded(&p))
    }
    /// Expand button (03 §9): returns the folder whose children must be loaded.
    /// Collapsing (or expanding, which shows the expanded state at once) re-projects.
    pub fn toggle_expanded(&mut self, id: u32) -> Option<std::path::PathBuf> {
        if !self.tree_enabled() || !self.entry(id).is_some_and(Entry::is_dir) {
            return None;
        }
        let path = self.path_of(id)?;
        let load = if self.tree.is_expanded(&path) {
            self.tree.collapse(&path);
            None
        } else {
            self.tree.expand(&path).then(|| path.clone())
        };
        self.resort();
        load
    }
    /// A child listing arrived; returns false when it failed (the folder collapsed).
    pub fn tree_loaded(
        &mut self,
        path: &std::path::Path,
        listing: Result<Arc<FolderListing>, ()>,
    ) -> bool {
        match self.tree.loaded(path, listing) {
            super::tree::Loaded::Ignored => true,
            super::tree::Loaded::Failed => {
                self.resort();
                false
            }
            super::tree::Loaded::Shown(map) => {
                if !map.is_empty() {
                    let remap = |id: u32| map.get(&id).copied().unwrap_or(id);
                    self.selection.selected =
                        self.selection.selected.iter().map(|&i| remap(i)).collect();
                    self.selection.focus = self.selection.focus.map(remap);
                    self.selection.anchor = self.selection.anchor.map(remap);
                    self.folder_sizes = std::mem::take(&mut self.folder_sizes)
                        .into_iter()
                        .map(|(id, size)| (remap(id), size))
                        .collect();
                    self.folder_sizes_pending = std::mem::take(&mut self.folder_sizes_pending)
                        .into_iter()
                        .map(remap)
                        .collect();
                }
                self.resort();
                true
            }
        }
    }
    pub fn group_by(&self) -> super::group::GroupBy {
        self.group_by
    }
    /// Regroups the display order; selection and focus are identities and stay.
    pub fn set_group_by(&mut self, group_by: super::group::GroupBy) -> bool {
        self.configure_groups(group_by, self.collapsible)
    }
    pub(crate) fn configure_groups(
        &mut self,
        group_by: super::group::GroupBy,
        collapsible: bool,
    ) -> bool {
        if self.group_by == group_by && self.collapsible == collapsible {
            return false;
        }
        self.group_by = group_by;
        self.collapsible = collapsible;
        self.resort();
        true
    }
    pub(crate) fn group_collapsed(&self, index: usize) -> bool {
        self.collapsible && self.groups.get(index).is_some_and(|g| g.len == 0)
    }
    pub(crate) fn group_heading(&self, index: usize) -> String {
        let arrow = if self.group_collapsed(index) {
            "›"
        } else {
            "⌄"
        };
        format!("{arrow} {}", self.groups[index].header())
    }
    pub(crate) fn toggle_group(&mut self, index: usize) -> bool {
        if !self.collapsible {
            return false;
        }
        let Some(g) = self.groups.get(index) else {
            return false;
        };
        let key = (self.group_by, g.label.clone());
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        }
        self.resort();
        true
    }
    /// Headers remain interactive even when all their items are collapsed.
    pub(crate) fn display_count(&self) -> usize {
        self.indices.len().max(usize::from(!self.groups.is_empty()))
    }
    pub fn filter_text(&self) -> &str {
        self.filter.as_ref().map_or("", |f| f.text())
    }
    pub fn filtered(&self) -> bool {
        self.filter.is_some()
    }
    /// Filter bar text changed: re-filters the loaded snapshot (no re-enumeration).
    pub fn set_filter(&mut self, text: &str) -> bool {
        if self.filter_text() == text {
            return false;
        }
        self.filter = super::filter::Matcher::new(text);
        self.resort();
        true
    }
    /// The order in force: the Downloads override, otherwise the user's order.
    pub fn effective_order(&self) -> SortOrder {
        self.downloads.unwrap_or(self.order)
    }
    pub fn in_downloads(&self) -> bool {
        self.downloads.is_some()
    }
    /// Header click inside Downloads: re-sorts there without touching the user's
    /// preferred order (legacy: the original sort is restored on leaving).
    pub fn set_downloads_order(&mut self, order: SortOrder) -> bool {
        if self.downloads.is_none() || self.downloads == Some(order) {
            return false;
        }
        self.downloads = Some(order);
        self.resort_order();
        true
    }
    /// Applies the Downloads rule for the folder about to be (or being) shown;
    /// `downloads` is the resolved known-folder path (not matched by name).
    /// Re-sorts a loaded listing when the rule changed; returns whether it did.
    pub fn set_downloads(
        &mut self,
        current: &std::path::Path,
        downloads: Option<&std::path::Path>,
    ) -> bool {
        let changed = self.mark_downloads(current, downloads);
        if changed && self.listing.is_some() {
            self.resort();
        }
        changed
    }
    /// `set_downloads` without re-sorting: the caller installs a new listing next.
    pub fn mark_downloads(
        &mut self,
        current: &std::path::Path,
        downloads: Option<&std::path::Path>,
    ) -> bool {
        let inside = downloads.is_some_and(|d| same_folder(current, d));
        if self.downloads.is_some() == inside {
            return false;
        }
        self.downloads = inside.then_some(DOWNLOADS_ORDER);
        true
    }
    /// A folder size arrived for row `id` (display only: no re-sort, no re-layout).
    pub fn set_folder_size(&mut self, id: u32, bytes: u64, text: String) {
        self.folder_sizes_pending.remove(&id);
        self.folder_sizes.insert(id, (bytes, text));
    }
    /// Synchronizes the visible pending folder-size row set.
    pub fn set_folder_sizes_pending(&mut self, next: std::collections::HashSet<u32>) -> bool {
        if self.folder_sizes_pending == next {
            return false;
        }
        self.folder_sizes_pending = next;
        true
    }
    /// Marks a pending folder-size calculation finished without a displayable value (e.g. access denied).
    pub fn finish_folder_size_pending(&mut self, id: u32) -> bool {
        self.folder_sizes_pending.remove(&id)
    }
    pub fn set_listing(&mut self, listing: Arc<FolderListing>) {
        self.search_rows = None;
        self.search_location_desc = None;
        self.search_paths = None;
        self.refresh_cloud();
        self.search_locations = Arc::new(Vec::new());
        self.panel.error = None;
        self.panel.password = Default::default();
        // A new root (navigation): the inline tree is cleared (03 §9 SetRoot).
        self.tree.clear();
        self.folder_sizes.clear();
        self.folder_sizes_pending.clear();
        // Git sorting resolves row IDs against the incoming listing.
        self.listing = Some(listing.clone());
        self.rebuild(&listing);
        self.icons.new_listing();
        self.thumbs.reset();
        self.selection = Selection::default();
        self.selection.focus = self.indices.first().copied();
        self.double_click = DoubleClick::default();
        self.typeahead.clear();
        self.load_error = false;
        self.listing_generation += 1;
        self.text_generation += 1;
        #[cfg(not(feature = "release"))]
        self.git_list_ready();
    }
    /// Focused item name; `scroll` (DIP, the active view's scroll axis) comes from the view.
    pub fn view_state(&self, scroll: f32) -> ViewState {
        ViewState {
            scroll_y: scroll,
            focus: self
                .selection
                .focus
                .and_then(|id| self.entry(id))
                .map(|e| e.name().to_vec()),
        }
    }
    /// Restores the saved focus (selected, like parent-return). Returns true when
    /// the saved item still exists, so the caller restores the saved scroll too.
    pub fn restore_focus(&mut self, state: &ViewState) -> bool {
        let focus = state
            .focus
            .as_ref()
            .and_then(|name| focus_name(self.listing.as_ref()?, &self.indices, name));
        self.selection = Selection::default();
        if let Some(id) = focus {
            self.selection.click(&self.indices, id, false, false);
            true
        } else {
            self.selection.focus = self.indices.first().copied();
            false
        }
    }
    /// Live refresh: diff-sync keeps selection / focus / anchor and icon identities.
    pub fn sync_listing(
        &mut self,
        listing: Arc<FolderListing>,
        old_parent: &std::path::Path,
        parent: &std::path::Path,
    ) -> SyncReport {
        let Some(old) = self.listing.clone() else {
            self.set_listing(listing);
            return SyncReport {
                entries: self.indices.len(),
                ..Default::default()
            };
        };
        let plan = oriel_fs::diff_listings(old_parent, &old.entries, parent, &listing.entries);
        let mut map = vec![None; old.entries.len()];
        let names: HashMap<_, _> = old
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (oriel_fs::fold_name(e.name()), i))
            .collect();
        let mut icons = map.clone();
        let mut thumbnails = map.clone();
        let mut added = 0;
        for (new, row) in plan.rows.iter().enumerate() {
            let old_id = if plan.replace {
                names
                    .get(&oriel_fs::fold_name(listing.entries[new].name()))
                    .copied()
            } else {
                row.old_index
            };
            if let Some(id) = old_id {
                map[id] = Some(new as u32);
                if old_parent == parent
                    && old.entries[id].size == listing.entries[new].size
                    && old.entries[id].modified == listing.entries[new].modified
                {
                    thumbnails[id] = Some(new as u32);
                }
                if old_parent == parent && old.entries[id] == listing.entries[new] {
                    icons[id] = Some(new as u32);
                }
            } else {
                added += 1;
            }
        }
        let tree = &self.tree;
        let remap = |id: u32| {
            if id >= super::tree::BASE {
                return tree.entry(id).map(|_| id);
            }
            map.get(id as usize).copied().flatten()
        };
        self.selection.selected = self
            .selection
            .selected
            .iter()
            .copied()
            .filter_map(remap)
            .collect();
        self.selection.focus = self.selection.focus.and_then(remap);
        self.selection.anchor = self.selection.anchor.and_then(remap);
        self.icons.remap(&icons);
        self.thumbs.remap(&thumbnails);
        self.folder_sizes = std::mem::take(&mut self.folder_sizes)
            .into_iter()
            .filter_map(|(id, size)| Some((remap(id)?, size)))
            .collect();
        self.folder_sizes_pending = std::mem::take(&mut self.folder_sizes_pending)
            .into_iter()
            .filter_map(remap)
            .collect();
        let report = SyncReport {
            entries: 0,
            added,
            removed: map.iter().filter(|id| id.is_none()).count(),
            renamed: usize::from(plan.rename.is_some()),
        };
        self.listing = Some(listing.clone());
        self.rebuild(&listing);
        self.selection.retain(&self.indices);
        if self.selection.focus.is_none() {
            self.selection.focus = self.indices.first().copied();
        }
        self.double_click = DoubleClick::default();
        self.load_error = false;
        self.panel.error = None;
        self.panel.password = Default::default();
        self.text_generation += 1;
        if crate::window::uia::active() {
            self.uia_generation += 1;
        }
        #[cfg(not(feature = "release"))]
        self.git_list_ready();
        SyncReport {
            entries: self.indices.len(),
            ..report
        }
    }
    pub fn set_error(&mut self, message: String) {
        self.refresh_cloud();
        self.git_states.get_mut().clear();
        self.git_has_changes = false;
        self.git_snapshot = None;
        self.thumbs.reset();
        self.panel.error = Some(oriel_fs::ErrorKind::LoadFailed);
        self.panel.password = Default::default();
        self.listing = None;
        self.indices.clear();
        self.selection = Selection::default();
        self.double_click = DoubleClick::default();
        self.typeahead.clear();
        self.panel
            .set_detail(Some(&message), oriel_ops::remote::is_remote(&self.root));
        self.message = message;
        self.load_error = true;
        self.listing_generation += 1;
        self.text_generation += 1;
    }
    pub fn set_folder_error(&mut self, kind: oriel_fs::ErrorKind) {
        self.set_error(self.strings.folder_error(kind).into());
        self.panel.error = Some(kind);
    }
    /// Data, sort, extension or display-format changes: every view re-lays text.
    pub fn invalidate_text(&mut self) {
        self.text_generation += 1;
    }
    pub fn set_strings(&mut self, strings: &'static Strings) {
        let old = self.strings;
        self.panel.relocalize(old, strings);
        self.strings = strings;
        if let Some(listing) = &self.listing {
            let clock = super::group::Clock::now();
            for group in &mut self.groups {
                if let Some(entry) = self
                    .indices
                    .get(group.start)
                    .and_then(|id| listing.entries.get(*id as usize))
                {
                    group.label = super::group::key(entry, self.group_by, &clock, strings).1;
                }
            }
        }
        self.message = if self.panel.loading {
            strings.loading.into()
        } else if let Some(kind) = self.panel.error {
            strings.folder_error(kind).into()
        } else if self.display_count() == 0 {
            self.panel.empty_message(strings).into()
        } else {
            String::new()
        };
        self.invalidate_text();
    }
    pub fn set_show_file_extensions(&mut self, show: bool) {
        if self.show_file_extensions != show {
            if crate::window::uia::active() {
                self.uia_name_generation += 1;
            }
            self.show_file_extensions = show;
            self.text_generation += 1;
        }
    }
    pub fn show_file_extensions(&self) -> bool {
        self.show_file_extensions
    }
    /// Rebuilds the view order (sort or hidden filter changed); selection, anchor
    /// and focus are identities and survive unless their row left the view.
    pub fn resort(&mut self) {
        if crate::window::uia::active() {
            self.uia_generation += 1;
        }
        self.resort_items();
    }
    fn resort_items(&mut self) {
        self.expand_search();
        self.thumbs.invalidate_plan();
        if let Some(listing) = self.listing.clone() {
            self.rebuild(&listing);
        }
        self.selection.retain(&self.indices);
        if self.selection.focus.is_none() {
            // The focused row was filtered out: focus the first visible row.
            self.selection.focus = self.indices.first().copied();
        }
        self.double_click = DoubleClick::default();
        self.typeahead.clear();
        self.text_generation += 1;
    }
    /// Keep the broad revision for all existing consumers. Only Details rows
    /// can ignore pure permutations, including several between two paints.
    pub(crate) fn row_text_generation(&self) -> u64 {
        self.text_generation - self.order_generation
    }
    pub(crate) fn resort_order(&mut self) {
        // Rebuilding can pick up new Git glyphs or materialize a paged search.
        let snapshot = self.git_snapshot.clone();
        let paged = self.paged_search().is_some();
        self.resort();
        let same_git = match (&snapshot, &self.git_snapshot) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !paged && same_git {
            self.order_generation += 1;
        }
    }
    /// Returns true when the order changed (and the model was re-sorted).
    pub fn set_order(&mut self, order: SortOrder) -> bool {
        if self.search_paths.is_some() {
            self.search_relevance = false;
            self.search_location_desc = None;
        }
        if self.order == order {
            return false;
        }
        self.order = order;
        self.resort_order();
        true
    }
    /// Re-filters the loaded snapshot (hidden entries are always enumerated), so
    /// toggling never re-enumerates the folder. Returns true when it changed.
    pub fn set_show_hidden(&mut self, show: bool) -> bool {
        if self.show_hidden == show {
            return false;
        }
        self.show_hidden = show;
        self.resort();
        true
    }
    /// Shell type names arrived: Type text is stale; a Type-sorted model re-sorts
    /// once every requested name is in (rows do not jump on each arrival).
    /// Returns true when it re-sorted.
    pub fn type_names_changed(&mut self) -> bool {
        self.types_generation += 1;
        if self.effective_order().column == SortColumn::Type && self.types.pending() == 0 {
            let typeahead = std::mem::take(&mut self.typeahead);
            self.resort();
            self.typeahead = typeahead;
            return true;
        }
        false
    }
    /// Position of an identity in the current display order.
    pub fn position(&self, id: u32) -> Option<usize> {
        // Relevance order is already in listing order. Avoid a top-K scan when
        // restoring visible caches / anchors for a streaming search snapshot.
        if self.indices.get(id as usize) == Some(&id) {
            Some(id as usize)
        } else {
            self.indices.iter().position(|&row| row == id)
        }
    }
    pub fn focus_position(&self) -> Option<usize> {
        self.selection.focus.and_then(|id| self.position(id))
    }
    /// Entry of a row identity (top level or nested tree row).
    pub fn entry(&self, id: u32) -> Option<&Entry> {
        if id >= super::tree::BASE {
            return self.tree.entry(id).map(|(e, _)| e);
        }
        self.listing
            .as_ref()?
            .entries
            .get(id as usize)
            .or_else(|| self.paged_search()?.entry(id as usize))
    }
    /// Real items the selection holds (never a view's pseudo items such as `..`).
    pub fn selected_items(&self) -> impl Iterator<Item = u32> + '_ {
        self.selection.selected.iter().copied()
    }
    /// Type-ahead (03 §12) over the root items; Space selects the focus like Explorer.
    pub fn character(
        &mut self,
        c: char,
        now: u64,
        equal: impl Fn(&[u16], &[u16]) -> bool,
    ) -> CharResult {
        if !self.typeahead.input(c, now, &equal) {
            if c == ' ' {
                self.selection.space(false);
                return CharResult::Moved;
            }
            return CharResult::Ignored;
        }
        let show = self.show_file_extensions;
        if self.listing.is_some() {
            let empty: &[u16] = &[];
            if let Some(id) = self.typeahead.find(
                &self.indices,
                self.selection.focus,
                |id| self.entry(id).map_or(empty, |e| e.display_name(show)),
                equal,
            ) {
                self.selection.click(&self.indices, id, false, false);
                return CharResult::Moved;
            }
        }
        CharResult::Consumed
    }
}

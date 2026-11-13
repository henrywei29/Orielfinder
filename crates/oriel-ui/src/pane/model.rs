//! The shared item model of one pane: listing snapshot, display order, filters,
//! selection / focus / anchor, type-ahead, double-click tracking, icons, type names
//! and the content-state panel. Views never own any of this; they watch the
//! generation counters to drop cached text (`text_generation`) or reset their
//! scroll position for a new folder (`listing_generation`).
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
use std::{collections::HashMap, sync::Arc};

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
    let mut indices: Vec<u32> = listing
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| !oriel_fs::should_hide(e.attributes, show_hidden))
        .filter_map(|(i, _)| u32::try_from(i).ok())
        .collect();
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
        indices.sort_by(|&a, &b| {
            compare_entries(
                &listing.entries[a as usize],
                &listing.entries[b as usize],
                order,
            )
        });
    }
    indices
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
    pub panel: Panel,
    pub selection: Selection,
    pub double_click: DoubleClick,
    pub typeahead: TypeAhead,
    pub listing: Option<Arc<FolderListing>>,
    pub icons: IconStore,
    pub thumbs: super::thumbs::ThumbStore,
    pub types: TypeNames,
    /// Identity = entry index in listing, independent of its current view position.
    pub indices: Vec<u32>,
    pub order: SortOrder,
    show_file_extensions: bool,
    pub show_hidden: bool,
    pub strings: &'static Strings,
    pub message: String,
    pub load_error: bool,
    /// Every view's cached item text is stale (data, order, filters, extensions).
    pub text_generation: u64,
    /// Only Shell type-name text is stale.
    pub types_generation: u64,
    /// A different folder (or an error page) replaced the listing: reset scrolling.
    pub listing_generation: u64,
}
impl FolderModel {
    pub fn new(strings: &'static Strings) -> Self {
        Self {
            panel: Default::default(),
            selection: Selection::default(),
            double_click: DoubleClick::default(),
            typeahead: TypeAhead::default(),
            listing: None,
            icons: IconStore::default(),
            thumbs: Default::default(),
            types: TypeNames::default(),
            indices: Vec::new(),
            order: SortOrder::default(),
            show_file_extensions: true,
            show_hidden: false,
            strings,
            message: strings.loading.into(),
            load_error: false,
            text_generation: 0,
            types_generation: 0,
            listing_generation: 0,
        }
    }
    fn rebuild(&mut self, listing: &FolderListing) {
        let (types, strings) = (&self.types, self.strings);
        self.indices = permutation(listing, self.order, self.show_hidden, &|e| {
            types.name(e, strings)
        });
    }
    pub fn set_listing(&mut self, listing: Arc<FolderListing>) {
        self.panel.error = None;
        self.rebuild(&listing);
        self.listing = Some(listing);
        self.icons.new_listing();
        self.thumbs.reset();
        self.selection = Selection::default();
        self.selection.focus = self.indices.first().copied();
        self.double_click = DoubleClick::default();
        self.typeahead.clear();
        self.message = if self.indices.is_empty() {
            self.strings.empty.into()
        } else {
            String::new()
        };
        self.load_error = false;
        self.listing_generation += 1;
        self.text_generation += 1;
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
        let remap = |id: u32| map.get(id as usize).copied().flatten();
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
        let report = SyncReport {
            entries: 0,
            added,
            removed: map.iter().filter(|id| id.is_none()).count(),
            renamed: usize::from(plan.rename.is_some()),
        };
        self.rebuild(&listing);
        self.listing = Some(listing);
        self.selection.retain(&self.indices);
        if self.selection.focus.is_none() {
            self.selection.focus = self.indices.first().copied();
        }
        self.double_click = DoubleClick::default();
        self.message.clear();
        self.load_error = false;
        self.panel.error = None;
        self.text_generation += 1;
        SyncReport {
            entries: self.indices.len(),
            ..report
        }
    }
    pub fn set_error(&mut self, message: String) {
        self.thumbs.reset();
        self.panel.error = Some(oriel_fs::ErrorKind::LoadFailed);
        self.listing = None;
        self.indices.clear();
        self.selection = Selection::default();
        self.double_click = DoubleClick::default();
        self.typeahead.clear();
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
    pub fn set_show_file_extensions(&mut self, show: bool) {
        if self.show_file_extensions != show {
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
        self.thumbs.invalidate_plan();
        if let Some(listing) = self.listing.clone() {
            self.rebuild(&listing);
        }
        self.selection.retain(&self.indices);
        self.double_click = DoubleClick::default();
        self.typeahead.clear();
        if self.listing.is_some() {
            self.message = if self.indices.is_empty() {
                self.strings.empty.into()
            } else {
                String::new()
            };
        }
        self.text_generation += 1;
    }
    /// Returns true when the order changed (and the model was re-sorted).
    pub fn set_order(&mut self, order: SortOrder) -> bool {
        if self.order == order {
            return false;
        }
        self.order = order;
        self.resort();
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
        if self.order.column == SortColumn::Type && self.types.pending() == 0 {
            let typeahead = std::mem::take(&mut self.typeahead);
            self.resort();
            self.typeahead = typeahead;
            return true;
        }
        false
    }
    /// Position of an identity in the current display order.
    pub fn position(&self, id: u32) -> Option<usize> {
        self.indices.iter().position(|&row| row == id)
    }
    pub fn focus_position(&self) -> Option<usize> {
        self.selection.focus.and_then(|id| self.position(id))
    }
    pub fn entry(&self, id: u32) -> Option<&Entry> {
        self.listing.as_ref()?.entries.get(id as usize)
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
        if let Some(listing) = &self.listing {
            if let Some(id) = self.typeahead.find(
                &self.indices,
                self.selection.focus,
                |id| listing.entries[id as usize].display_name(show),
                equal,
            ) {
                self.selection.click(&self.indices, id, false, false);
                return CharResult::Moved;
            }
        }
        CharResult::Consumed
    }
}

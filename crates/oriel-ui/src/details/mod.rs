//! Details owns a listing snapshot and a permutation of stable entry identities.
pub mod address;
pub mod bench;
pub mod breadcrumb;
pub mod columns;
pub mod double_click;
pub mod format;
pub mod icons;
pub mod navigation;
mod rows;
pub mod scroll;
pub mod selection;
pub mod state;
pub mod status;
pub mod typeahead;
pub mod types;
use oriel_fs::{
    compare_entries, compare_entries_by_type_keys, natural_sort_key, Entry, FolderListing,
    SortColumn, SortDirection, SortOrder,
};
pub use rows::Details;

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
        let mut types = std::collections::HashMap::new();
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

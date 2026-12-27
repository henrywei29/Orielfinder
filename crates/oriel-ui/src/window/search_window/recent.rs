//! Empty-query recent files and folders (local history immediately, Windows Recent merged async).

use super::{
    rows::{row_from_recent, Row},
    RECENT_RESULT_LIMIT,
};
use oriel_core::settings::{RecentItem, SettingsStore};
use std::{cmp::Reverse, collections::HashSet};

pub(super) fn is_blank_query(text: &str) -> bool {
    text.trim().is_empty()
}

/// Immediate local recent rows from `SettingsStore` with zero disk I/O.
pub(super) fn local_recent_rows(store: &SettingsStore) -> Vec<Row> {
    rows_from_recent_items(store.recent_items().local().to_vec())
}

/// Sort recent items newest-first, deduplicate case-insensitively, cap at 30, and map to `Row`.
pub(super) fn rows_from_recent_items(mut items: Vec<RecentItem>) -> Vec<Row> {
    items.sort_by_key(|item| Reverse(item.time));
    let mut seen = HashSet::with_capacity(items.len());
    items
        .into_iter()
        .filter(|item| seen.insert(RecentItem::key(&item.path)))
        .take(RECENT_RESULT_LIMIT)
        .map(|item| row_from_recent(&item))
        .collect()
}

use crate::{
    path::{fold_name, path_key},
    Entry,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// One row in NEW order. Some(old_index) means retain that exact existing UI
/// identity, move it here and update its metadata if `updated`. None means insert.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffRow {
    pub old_index: Option<usize>,
    pub updated: bool,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffPlan {
    pub replace: bool,
    pub rows: Vec<DiffRow>,
    /// Indices into the old listing; remove in descending order.
    pub removed: Vec<usize>,
    /// (old_index, new_index), preserving the old identity across a single rename.
    pub rename: Option<(usize, usize)>,
}

/// Pure path-keyed plan. Listings must contain unique names in their respective
/// directory. Like legacy SyncChildren, one removal + one insertion in the same
/// parent is treated as a rename (not a filesystem file-ID assertion).
pub fn diff_listings(
    old_parent: &Path,
    old: &[Entry],
    new_parent: &Path,
    new: &[Entry],
) -> DiffPlan {
    let same_parent = path_key(old_parent) == path_key(new_parent);
    let by_name: HashMap<_, _> = old
        .iter()
        .enumerate()
        .map(|(i, e)| (fold_name(e.name()), i))
        .collect();
    let new_names: HashSet<_> = new.iter().map(|e| fold_name(e.name())).collect();
    let mut removed: Vec<_> = old
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            (!same_parent || !new_names.contains(&fold_name(e.name()))).then_some(i)
        })
        .collect();
    let inserted: Vec<_> = new
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            (!same_parent || !by_name.contains_key(&fold_name(e.name()))).then_some(i)
        })
        .collect();
    let rename =
        (same_parent && old.len() == new.len() && removed.len() == 1 && inserted.len() == 1)
            .then(|| (removed[0], inserted[0]));
    let replace = !same_parent
        || old.is_empty()
        || new.is_empty()
        || (rename.is_none() && removed.len() + inserted.len() > old.len().max(new.len()) / 2);
    let rows = new
        .iter()
        .enumerate()
        .map(|(i, entry)| {
            let old_index = if replace {
                None
            } else if let Some((old_i, _)) = rename.filter(|&(_, new_i)| new_i == i) {
                Some(old_i)
            } else {
                by_name.get(&fold_name(entry.name())).copied()
            };
            DiffRow {
                old_index,
                updated: old_index.is_some_and(|i| old[i] != *entry),
            }
        })
        .collect();
    if rename.is_some() {
        removed.clear();
    }
    removed.sort_unstable_by(|a, b| b.cmp(a));
    DiffPlan {
        replace,
        rows,
        removed,
        rename,
    }
}

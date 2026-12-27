//! Made-up indexes for the tests and speed measurements of other crates.

use super::{disk, IndexSnapshot, Root, StringInterner, StringPool, DIR, HIDDEN, ROOT};
use std::path::Path;

#[doc(hidden)]
#[derive(Clone)]
pub struct SyntheticRow {
    pub parent: Option<usize>,
    pub name: String,
    pub is_dir: bool,
    pub hidden: bool,
    pub size: u64,
    pub modified_ticks: u64,
}

impl IndexSnapshot {
    #[doc(hidden)]
    pub fn synthetic_for_test(roots: &[(&Path, &[SyntheticRow])], content_version: u64) -> Self {
        let total_rows: usize = roots.iter().map(|(_, rows)| 1 + rows.len()).sum();
        let mut snapshot = Self {
            content_version,
            network: roots.iter().any(|(root, _)| crate::path::is_network(root)),
            strings: StringPool::with_capacity(
                total_rows.min(65_536),
                total_rows.min(65_536).saturating_mul(20),
            ),
            parent: Vec::with_capacity(total_rows),
            name: Vec::with_capacity(total_rows),
            flags: Vec::with_capacity(total_rows),
            size: Vec::with_capacity(total_rows),
            modified_ticks: Vec::with_capacity(total_rows),
            ..Default::default()
        };
        let mut intern = StringInterner::with_capacity(total_rows.clamp(64, 65_536));
        for &(root_path, rows) in roots {
            let root_entry = snapshot.push_with(&mut intern, ROOT, "", DIR, 0, 0);
            let volume = root_path
                .ancestors()
                .last()
                .unwrap_or(root_path)
                .to_path_buf();
            snapshot.roots.push(Root {
                path: root_path.to_path_buf(),
                entry: root_entry,
                volume,
                ..Default::default()
            });
            let mut entry_ids = Vec::with_capacity(rows.len());
            for row in rows {
                let parent = row.parent.map_or(root_entry, |idx| entry_ids[idx]);
                let flags =
                    (if row.is_dir { DIR } else { 0 }) | (if row.hidden { HIDDEN } else { 0 });
                let entry = snapshot.push_with(
                    &mut intern,
                    parent,
                    &row.name,
                    flags,
                    row.size,
                    row.modified_ticks,
                );
                entry_ids.push(entry);
            }
        }
        drop(intern);
        snapshot.reindex();
        snapshot.shrink_to_fit();
        snapshot
    }

    #[doc(hidden)]
    pub fn save_for_test(&self, path: &Path) -> std::io::Result<usize> {
        disk::save(path, self, &crate::CancellationToken::default())
    }
}

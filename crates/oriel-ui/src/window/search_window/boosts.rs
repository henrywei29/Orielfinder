//! Per-entry recency boosts propagated in one parent-before-child linear pass.

use oriel_core::settings::SettingsStore;
use oriel_search::{Corpus, EntryId};
use std::path::Path;

const OFF_TRIE: u16 = u16::MAX;

#[derive(Clone, Default)]
struct TrieNode {
    children: Vec<(String, u16)>,
    direct_boost: f32,
}

/// Prefix tree of recent folder and item paths (~20–40 entries) so million-row corpora
/// never format full paths per row; rows outside every recent prefix skip lookup in O(1).
#[derive(Clone)]
pub(super) struct BoostTrie {
    nodes: Vec<TrieNode>,
}

impl Default for BoostTrie {
    fn default() -> Self {
        Self {
            nodes: vec![TrieNode::default()],
        }
    }
}

impl BoostTrie {
    pub(super) fn from_store(store: &SettingsStore) -> Self {
        Self::from_pairs(&collect_recent_boost_pairs(store))
    }

    pub(super) fn from_pairs(pairs: &[(String, f32)]) -> Self {
        let mut trie = Self::default();
        for (normalized_path, boost) in pairs {
            trie.insert(normalized_path, *boost);
        }
        trie
    }

    fn insert(&mut self, normalized_path: &str, boost: f32) {
        if boost <= 0.0 || normalized_path.is_empty() {
            return;
        }
        let segments: Vec<&str> = normalized_path.split('\\').collect();
        if segments.iter().any(|segment| segment.is_empty()) {
            return;
        }
        let mut current = 0usize;
        for segment in segments {
            if let Some(&(_, next)) = self.nodes[current]
                .children
                .iter()
                .find(|(existing, _)| existing == segment)
            {
                current = usize::from(next);
            } else {
                let Ok(next_id) = u16::try_from(self.nodes.len()) else {
                    return;
                };
                if next_id == OFF_TRIE {
                    return;
                }
                self.nodes.push(TrieNode::default());
                self.nodes[current]
                    .children
                    .push((segment.to_owned(), next_id));
                current = usize::from(next_id);
            }
        }
        self.nodes[current].direct_boost = self.nodes[current].direct_boost.max(boost);
    }

    fn find_child(&self, parent_node: u16, entry_name: &str) -> Option<u16> {
        self.nodes
            .get(usize::from(parent_node))?
            .children
            .iter()
            .find(|(upper_segment, _)| eq_upper(entry_name, upper_segment))
            .map(|&(_, child_id)| child_id)
    }

    fn direct_boost(&self, node: u16) -> f32 {
        self.nodes
            .get(usize::from(node))
            .map_or(0.0, |n| n.direct_boost)
    }
}

/// Dense `EntryId -> f32` boost array maintained incrementally as batches append to `Corpus`.
#[derive(Default)]
pub(super) struct BoostTable {
    trie: BoostTrie,
    values: Vec<f32>,
    trie_nodes: Vec<u16>,
}

impl BoostTable {
    pub(super) fn new(trie: BoostTrie) -> Self {
        Self {
            trie,
            values: Vec::new(),
            trie_nodes: Vec::new(),
        }
    }

    pub(super) fn get(&self, id: EntryId) -> f32 {
        self.values.get(id.0 as usize).copied().unwrap_or(0.0)
    }

    /// Compute boosts only for rows appended since the last call.
    pub(super) fn extend_to(&mut self, corpus: &Corpus) {
        let start = self.values.len();
        let target = corpus.len();
        if start >= target {
            return;
        }
        self.values.reserve(target - start);
        self.trie_nodes.reserve(target - start);
        let trie_has_paths = self.trie.nodes.len() > 1;

        for index in start..target {
            let Some(entry) = corpus.entry(EntryId(index as u32)) else {
                self.values.push(0.0);
                self.trie_nodes.push(OFF_TRIE);
                continue;
            };
            let (inherited, parent_node) = match entry.parent {
                Some(parent) => {
                    let p = parent.0 as usize;
                    (self.values[p], self.trie_nodes[p])
                }
                None => (0.0, if trie_has_paths { 0 } else { OFF_TRIE }),
            };
            if parent_node == OFF_TRIE {
                self.values.push(inherited);
                self.trie_nodes.push(OFF_TRIE);
                continue;
            }
            let matched = corpus
                .name_text(entry.name)
                .and_then(|name| self.trie.find_child(parent_node, name));
            match matched {
                Some(node) => {
                    let boost = inherited.max(self.trie.direct_boost(node));
                    let stored_node = if entry.flags.is_dir() { node } else { OFF_TRIE };
                    self.values.push(boost);
                    self.trie_nodes.push(stored_node);
                }
                None => {
                    self.values.push(inherited);
                    self.trie_nodes.push(OFF_TRIE);
                }
            }
        }
    }

    /// Re-evaluate the entire existing corpus when recent folders/items refresh on `opened`.
    pub(super) fn recompute(&mut self, trie: BoostTrie, corpus: &Corpus) {
        self.trie = trie;
        self.values.clear();
        self.trie_nodes.clear();
        self.extend_to(corpus);
    }
}

pub(super) fn normalize_boost_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_uppercase()
}

pub(super) fn collect_recent_boost_pairs(store: &SettingsStore) -> Vec<(String, f32)> {
    let folders = store.recent_folders();
    let recent_items = store.recent_items();
    let local_items = recent_items.local();
    let mut pairs = Vec::with_capacity(folders.len() + local_items.len());
    for (index, folder) in folders.iter().enumerate() {
        pairs.push((normalize_boost_path(folder), 1.0 / (index + 1) as f32));
    }
    for (index, item) in local_items.iter().enumerate() {
        pairs.push((normalize_boost_path(&item.path), 1.0 / (index + 1) as f32));
    }
    pairs
}

fn eq_upper(entry_name: &str, upper_segment: &str) -> bool {
    if entry_name.is_ascii() && upper_segment.is_ascii() {
        entry_name.eq_ignore_ascii_case(upper_segment)
    } else {
        entry_name
            .chars()
            .flat_map(char::to_uppercase)
            .eq(upper_segment.chars())
    }
}

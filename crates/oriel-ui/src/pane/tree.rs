//! Inline tree (03 §9): expanded folders of the current root, keyed by path
//! (case-insensitive). Children of an expanded folder get identities from a
//! separate range (`BASE..`), so the shared selection / focus / keyboard code
//! works on them unchanged. Valid only inside one root: navigation clears it.
use oriel_fs::{fold_name, Entry, FolderListing};
use std::{
    collections::{BTreeMap, HashMap},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::Arc,
};

/// First identity of nested rows; root rows are listing indices below it.
pub const BASE: u32 = 1 << 30;
/// Indent per tree level (DIP).
pub const INDENT: f32 = 16.0;

pub type Key = Vec<u16>;
pub fn key(path: &Path) -> Key {
    let units: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .map(|c| if c == 47 { 92 } else { c })
        .collect();
    let end = units
        .iter()
        .rposition(|&c| c != 92)
        .map_or(0, |i| i + 1)
        .max(units.len().min(3));
    fold_name(&units[..end])
}

#[derive(Clone, Debug)]
pub enum NodeState {
    Loading,
    Loaded {
        listing: Arc<FolderListing>,
        base: u32,
    },
}
#[derive(Clone, Debug)]
pub struct Node {
    pub path: PathBuf,
    pub state: NodeState,
    cloud_folder: bool,
}

/// What a finished child load did.
#[derive(Debug, PartialEq)]
pub enum Loaded {
    /// Stale (collapsed meanwhile, or another root): ignored.
    Ignored,
    /// Children shown; identities of a reloaded node map old → new.
    Shown(HashMap<u32, u32>),
    /// Failed: the folder collapses and the message is shown at its button.
    Failed,
}

#[derive(Default, Debug)]
pub struct Tree {
    nodes: HashMap<Key, Node>,
    bases: BTreeMap<u32, Key>,
    next: u32,
    /// Bumped whenever a child listing is shown (type names, icons replan).
    generation: u64,
}
impl Tree {
    pub(crate) fn refresh_cloud(&mut self) {
        for node in self.nodes.values_mut() {
            node.cloud_folder = crate::window::cloud::contains(&node.path);
        }
    }
    pub(crate) fn cloud_folder(&self, id: u32) -> bool {
        self.bases
            .range(..=id)
            .next_back()
            .and_then(|(_, key)| self.nodes.get(key))
            .is_some_and(|node| node.cloud_folder)
    }
    pub(crate) fn pending_paths(&self) -> Vec<PathBuf> {
        self.nodes
            .values()
            .filter(|n| matches!(n.state, NodeState::Loading))
            .map(|n| n.path.clone())
            .collect()
    }
    pub(super) fn rename_item(&mut self, id: u32, name: &[u16]) -> Option<()> {
        let (&base, k) = self.bases.range(..=id).next_back()?;
        let node = self.nodes.get_mut(k)?;
        let NodeState::Loaded { listing, .. } = &mut node.state else {
            return None;
        };
        *listing = super::rename::renamed_listing(listing, (id - base) as usize, name)?;
        self.generation += 1;
        Some(())
    }
    /// Keeps loaded descendants and their identity ranges while changing keys.
    pub fn relocate(&mut self, old: &Path, new: &Path) {
        self.nodes = std::mem::take(&mut self.nodes)
            .into_values()
            .map(|mut n| {
                if let Some(p) = super::rename::relocate(&n.path, old, new) {
                    n.path = p;
                }
                (key(&n.path), n)
            })
            .collect();
        self.bases = self
            .nodes
            .iter()
            .filter_map(|(k, n)| match n.state {
                NodeState::Loaded { base, .. } => Some((base, k.clone())),
                _ => None,
            })
            .collect();
        self.generation += 1;
    }
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    /// Loaded child listings.
    pub fn listings(&self) -> impl Iterator<Item = &Arc<FolderListing>> {
        self.nodes.values().filter_map(|n| match &n.state {
            NodeState::Loaded { listing, .. } => Some(listing),
            NodeState::Loading => None,
        })
    }
    /// Some expanded folder is still loading its children.
    pub fn loading(&self) -> bool {
        self.nodes
            .values()
            .any(|n| matches!(n.state, NodeState::Loading))
    }
    pub fn is_expanded(&self, path: &Path) -> bool {
        self.nodes.contains_key(&key(path))
    }
    pub fn node(&self, path: &Path) -> Option<&Node> {
        self.nodes.get(&key(path))
    }
    /// Navigation (`SetRoot`): every expansion and pending load is dropped.
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.bases.clear();
    }
    /// Expands `path`; returns true when its children must be loaded.
    pub fn expand(&mut self, path: &Path) -> bool {
        let k = key(path);
        if self.nodes.contains_key(&k) {
            return false;
        }
        self.nodes.insert(
            k,
            Node {
                path: path.to_path_buf(),
                state: NodeState::Loading,
                cloud_folder: crate::window::cloud::contains(path),
            },
        );
        true
    }
    /// Collapses `path` (its expanded descendants are forgotten too).
    pub fn collapse(&mut self, path: &Path) -> bool {
        let k = key(path);
        if !self.nodes.contains_key(&k) {
            return false;
        }
        let mut prefix = k.clone();
        prefix.push(92);
        let gone: Vec<Key> = self
            .nodes
            .keys()
            .filter(|n| **n == k || n.starts_with(&prefix))
            .cloned()
            .collect();
        for g in gone {
            if let Some(Node {
                state: NodeState::Loaded { base, .. },
                ..
            }) = self.nodes.remove(&g)
            {
                self.bases.remove(&base);
            }
        }
        true
    }
    /// Folders whose children are shown (watcher / refresh reload them).
    pub fn loaded_paths(&self) -> Vec<PathBuf> {
        self.nodes
            .values()
            .filter(|n| matches!(n.state, NodeState::Loaded { .. }))
            .map(|n| n.path.clone())
            .collect()
    }
    /// A child listing arrived (first load or reload).
    pub fn loaded(&mut self, path: &Path, listing: Result<Arc<FolderListing>, ()>) -> Loaded {
        let k = key(path);
        let Some(node) = self.nodes.get_mut(&k) else {
            return Loaded::Ignored;
        };
        let Ok(listing) = listing else {
            if let NodeState::Loaded { base, .. } = node.state {
                self.bases.remove(&base);
            }
            self.nodes.remove(&k);
            return Loaded::Failed;
        };
        let base = self.next.max(BASE);
        self.next = base
            .saturating_add(listing.entries.len() as u32)
            .saturating_add(1);
        let mut map = HashMap::new();
        if let NodeState::Loaded {
            listing: old,
            base: old_base,
        } = &node.state
        {
            let names: HashMap<Vec<u16>, usize> = listing
                .entries
                .iter()
                .enumerate()
                .map(|(i, e)| (fold_name(e.name()), i))
                .collect();
            for (i, e) in old.entries.iter().enumerate() {
                if let Some(&n) = names.get(&fold_name(e.name())) {
                    map.insert(old_base + i as u32, base + n as u32);
                }
            }
            self.bases.remove(old_base);
        }
        node.state = NodeState::Loaded { listing, base };
        self.bases.insert(base, k);
        self.generation += 1;
        Loaded::Shown(map)
    }
    /// Entry and parent folder of a nested identity.
    pub fn entry(&self, id: u32) -> Option<(&Entry, &Path)> {
        let (&base, k) = self.bases.range(..=id).next_back()?;
        let node = self.nodes.get(k)?;
        match &node.state {
            NodeState::Loaded { listing, .. } => Some((
                listing.entries.get((id - base) as usize)?,
                node.path.as_path(),
            )),
            NodeState::Loading => None,
        }
    }
    /// Loaded children of an expanded folder: (listing, first identity).
    pub fn children(&self, path: &Path) -> Option<(&Arc<FolderListing>, u32)> {
        match &self.nodes.get(&key(path))?.state {
            NodeState::Loaded { listing, base } => Some((listing, *base)),
            NodeState::Loading => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn listing(names: &[&str]) -> Arc<FolderListing> {
        Arc::new(FolderListing {
            entries: names
                .iter()
                .map(|n| Entry::new(n.encode_utf16().collect(), 0, 1, 0).unwrap())
                .collect(),
            directory_mtime: 0,
            timings: Default::default(),
        })
    }
    #[test]
    fn keys_ignore_case_separators_and_trailing_slashes() {
        assert_eq!(key(Path::new(r"C:\A\b\")), key(Path::new("c:/a/B")));
        assert_eq!(key(Path::new(r"C:\")), key(Path::new("c:/")));
        assert_ne!(key(Path::new(r"C:\a")), key(Path::new(r"C:\ab")));
    }
    #[test]
    fn expand_load_collapse_and_identities() {
        let mut t = Tree::default();
        let a = Path::new(r"C:\root\a");
        assert!(t.expand(a));
        assert!(!t.expand(Path::new(r"c:\ROOT\A\")), "already expanded");
        assert!(t.children(a).is_none(), "loading");
        assert_eq!(
            t.loaded(a, Ok(listing(&["x", "y"]))),
            Loaded::Shown(HashMap::new())
        );
        let (_, base) = t.children(a).unwrap();
        assert!(base >= BASE);
        assert_eq!(t.entry(base + 1).unwrap().0.name_string(), "y");
        assert_eq!(t.entry(base + 1).unwrap().1, a);
        assert!(t.entry(base + 2).is_none());
        // Reload keeps identities by name.
        let Loaded::Shown(map) = t.loaded(a, Ok(listing(&["new", "y"]))) else {
            panic!()
        };
        let (_, rebased) = t.children(a).unwrap();
        assert_eq!(map, HashMap::from([(base + 1, rebased + 1)]));
        assert!(t.entry(base).is_none(), "old identities are gone");
        // Nested expansion; collapsing the parent forgets it.
        let ay = a.join("y");
        t.expand(&ay);
        t.loaded(&ay, Ok(listing(&["deep"])));
        assert!(t.collapse(a));
        assert!(!t.is_expanded(&ay) && t.is_empty());
        assert_eq!(t.loaded(a, Ok(listing(&["late"]))), Loaded::Ignored);
        // Failure collapses.
        t.expand(a);
        assert_eq!(t.loaded(a, Err(())), Loaded::Failed);
        assert!(!t.is_expanded(a));
        t.expand(a);
        t.clear();
        assert!(t.is_empty());
    }
}

use super::{
    decode_name,
    directory::{valid_trailer, Directory, Record},
    ArchiveError, CodePageDecoder,
};
use std::{
    collections::{BTreeMap, HashMap},
    io::{Read, Seek, SeekFrom},
};
use unicode_normalization::UnicodeNormalization;
#[derive(Debug, PartialEq, Eq)]
pub struct ArchiveRow {
    pub name: String,
    pub depth: usize,
    pub children: Option<usize>,
    pub size: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Archive {
    pub files: usize,
    pub folders: usize,
    pub compressed: u64,
    pub original: u64,
    pub rows: Vec<ArchiveRow>,
}

#[derive(Default)]
pub struct Node {
    pub name: String,
    pub attributes: u32,
    pub modified: u64,
    pub size: u64,
    parent: usize,
}
impl Node {
    pub fn is_dir(&self) -> bool {
        self.attributes & 0x10 != 0
    }
}
pub struct ArchiveIndex {
    nodes: Vec<Node>,
    children: HashMap<usize, Vec<usize>>,
    folders: HashMap<usize, BTreeMap<String, usize>>,
    pub entry_count: usize,
    pub directory_bytes: u64,
    pub(crate) summary: Archive,
}
impl ArchiveIndex {
    pub fn node(&self, id: usize) -> &Node {
        &self.nodes[id]
    }
    pub fn children(&self, id: usize) -> &[usize] {
        self.children
            .get(&id)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    pub fn folder(&self, path: &str) -> Option<usize> {
        let mut id = 0;
        for part in path.split(['/', '\\']).filter(|p| !p.is_empty()) {
            id = *self.folders.get(&id)?.get(part)?;
        }
        Some(id)
    }
    pub fn node_count(&self) -> usize {
        self.nodes.len() - 1
    }
}
pub fn summarize(index: ArchiveIndex) -> Archive {
    index.summary
}

/// DOS timestamps are local civil times. The host supplies historical timezone conversion to UTC FILETIME.
pub fn read_index(
    reader: &mut (impl Read + Seek),
    page: u32,
    limit: usize,
    decoder: &impl CodePageDecoder,
    cancelled: impl Fn() -> bool,
    mut filetime: impl FnMut(u16, u16) -> u64,
) -> Result<ArchiveIndex, ArchiveError> {
    let dir = Directory::locate(reader, limit)?;
    reader.seek(SeekFrom::Start(dir.start))?;
    let mut buffer = vec![0; dir.size as usize];
    reader.read_exact(&mut buffer)?;
    let mut bytes = buffer.as_slice();
    let mut tree = ArchiveIndex {
        nodes: vec![Node::default()],
        children: HashMap::new(),
        folders: HashMap::new(),
        entry_count: dir.count,
        directory_bytes: dir.size,
        summary: Archive {
            files: 0,
            folders: 0,
            compressed: 0,
            original: 0,
            rows: vec![],
        },
    };
    let mut last_time = None;
    for _ in 0..dir.count {
        if cancelled() {
            return Err(ArchiveError::Cancelled);
        }
        let r = Record::take(&mut bytes)?;
        let directory =
            r.name.ends_with(b"/") || r.name.ends_with(b"\\") || r.attributes & 0x10 != 0;
        let name = decode_name(r.name, r.flags, page, decoder);
        let mut parts = name.split(['/', '\\']).filter(|p| !p.is_empty()).peekable();
        if parts.peek().is_none() {
            return Err(ArchiveError::Corrupt);
        }
        let modified = match last_time {
            Some((d, t, m)) if (d, t) == (r.date, r.time) => m,
            _ => {
                let m = filetime(r.date, r.time);
                last_time = Some((r.date, r.time, m));
                m
            }
        };
        let mut parent = 0;
        while let Some(part) = parts.next() {
            let last = parts.peek().is_none();
            let folder = !last || directory;
            let part = if part.is_ascii() {
                part.into()
            } else {
                part.nfc().collect::<String>()
            };
            let existing = folder
                .then(|| tree.folders.get(&parent)?.get(&part).copied())
                .flatten();
            let id = if let Some(id) = existing {
                id
            } else {
                if tree.nodes.len() > limit.saturating_mul(4).clamp(4096, 1_000_000) {
                    return Err(ArchiveError::EntryLimit);
                }
                let id = tree.nodes.len();
                if folder {
                    tree.folders
                        .entry(parent)
                        .or_default()
                        .insert(part.clone(), id);
                    tree.summary.folders += 1;
                }
                tree.nodes.push(Node {
                    name: part,
                    parent,
                    attributes: if folder { 0x10 } else { 0 },
                    ..Default::default()
                });
                tree.children.entry(parent).or_default().push(id);
                id
            };
            if last {
                let node = &mut tree.nodes[id];
                node.attributes |= r.attributes & 0xff;
                node.modified = node.modified.max(modified);
                if !folder {
                    node.size = r.original;
                    tree.summary.files += 1;
                    tree.summary.original = tree
                        .summary
                        .original
                        .checked_add(r.original)
                        .ok_or(ArchiveError::Corrupt)?;
                    tree.summary.compressed = tree
                        .summary
                        .compressed
                        .checked_add(r.compressed)
                        .ok_or(ArchiveError::Corrupt)?;
                }
            }
            parent = id;
        }
    }
    if !valid_trailer(bytes) {
        return Err(ArchiveError::Corrupt);
    }
    for i in (1..tree.nodes.len()).rev() {
        let (parent, m) = (tree.nodes[i].parent, tree.nodes[i].modified);
        tree.nodes[parent].modified = tree.nodes[parent].modified.max(m);
    }
    // Panel order is the original M6 order: folders by name, files in directory order.
    let mut rows = Vec::new();
    summary_rows(&tree, 0, 0, &mut rows);
    tree.summary.rows = rows;
    for ids in tree.children.values_mut() {
        ids.sort_by_cached_key(|&i| (!tree.nodes[i].is_dir(), tree.nodes[i].name.to_lowercase()));
    }
    Ok(tree)
}
fn summary_rows(index: &ArchiveIndex, parent: usize, depth: usize, rows: &mut Vec<ArchiveRow>) {
    if let Some(folders) = index.folders.get(&parent) {
        for (name, &id) in folders {
            if rows.len() == 50 {
                return;
            }
            rows.push(ArchiveRow {
                name: name.clone(),
                depth,
                size: 0,
                children: Some(index.children(id).len()),
            });
            if depth == 0 {
                summary_rows(index, id, 1, rows);
            }
        }
    }
    for &id in index.children(parent) {
        if rows.len() == 50 {
            return;
        }
        let n = index.node(id);
        if !n.is_dir() {
            rows.push(ArchiveRow {
                name: n.name.clone(),
                depth,
                size: n.size,
                children: None,
            });
        }
    }
}

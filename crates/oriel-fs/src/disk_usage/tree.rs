use super::{treemap, DirView, Metric, NodeId, Row, Summary, ViewRequest};
use std::{
    cmp::Reverse,
    collections::HashMap,
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

const NONE: NodeId = NodeId(u32::MAX);

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Flags {
    pub directory: bool,
    pub link: bool,
    pub cloud: bool,
}
impl Flags {
    pub fn descend(self) -> bool {
        self.directory && !self.link && !self.cloud
    }
}

#[derive(Default, Clone, Copy)]
struct Counts {
    files: u32,
    folders: u32,
    errors: u32,
    pending: u32,
}

enum Kind {
    Directory(Counts),
    File([u8; 16]),
}

struct Node {
    size: u64,
    allocated: u64,
    parent: NodeId,
    next: NodeId,
    // First child for directories; next name in ordinal path order for hard links.
    first: NodeId,
    start: u32,
    len: u16,
    flags: Flags,
    inaccessible: bool,
    removed: bool,
    kind: Kind,
}
impl Node {
    fn counts(&self) -> Counts {
        match self.kind {
            Kind::Directory(c) => c,
            Kind::File(_) => Counts {
                files: 1,
                ..Counts::default()
            },
        }
    }
    fn summary(&self) -> Summary {
        let c = self.counts();
        Summary {
            size: self.size,
            allocated: self.allocated,
            files: c.files,
            folders: c.folders,
            errors: c.errors,
            complete: c.pending == 0,
        }
    }
}

pub(super) struct Tree {
    root: PathBuf,
    nodes: Vec<Node>,
    names: Vec<u16>,
    // Single volume: mount points and all other redirections are leaves.
    owners: HashMap<[u8; 16], NodeId>,
    // Separate transient table so cancelling a large scan can release all
    // unique IDs without visiting every file again.
    singles: HashMap<[u8; 16], NodeId>,
}

impl Tree {
    pub fn new(root: PathBuf) -> Self {
        let mut tree = Self {
            root,
            nodes: Vec::new(),
            names: Vec::new(),
            owners: HashMap::new(),
            singles: HashMap::new(),
        };
        tree.add(
            NONE,
            &[],
            Flags {
                directory: true,
                ..Flags::default()
            },
            0,
            0,
            [0; 16],
        );
        tree
    }
    fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }
    fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id.0 as usize]
    }
    pub fn live(&self, id: NodeId) -> bool {
        self.nodes.get(id.0 as usize).is_some_and(|n| !n.removed)
    }
    pub fn summary(&self) -> Summary {
        self.node(NodeId::ROOT).summary()
    }
    pub fn bytes(&self) -> usize {
        self.nodes.capacity() * size_of::<Node>()
            + self.names.capacity() * 2
            + (self.owners.capacity() + self.singles.capacity())
                * (size_of::<([u8; 16], NodeId)>() + 1)
    }
    fn name(&self, id: NodeId) -> &[u16] {
        let n = self.node(id);
        &self.names[n.start as usize..n.start as usize + n.len as usize]
    }
    fn ancestors(&self, id: NodeId) -> Vec<NodeId> {
        let mut chain = Vec::new();
        let mut p = id;
        while p != NodeId::ROOT {
            chain.push(p);
            p = self.node(p).parent;
        }
        chain.reverse();
        chain
    }
    pub fn path(&self, id: NodeId) -> PathBuf {
        let mut path = self.root.clone();
        for part in self.ancestors(id) {
            path.push(OsString::from_wide(self.name(part)));
        }
        path
    }
    pub fn find(&self, path: &Path) -> Option<NodeId> {
        let relative = path.strip_prefix(&self.root).ok()?;
        let mut p = NodeId::ROOT;
        for part in relative.components() {
            let std::path::Component::Normal(name) = part else {
                return None;
            };
            let name: Vec<_> = name.encode_wide().collect();
            p = self.children(p).find(|&child| self.name(child) == name)?;
        }
        Some(p)
    }
    pub fn can_scan(&self, id: NodeId) -> bool {
        self.live(id) && self.node(id).flags.descend() && !self.node(id).inaccessible
    }
    fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let mut next = if self.node(id).flags.directory {
            self.node(id).first
        } else {
            NONE
        };
        std::iter::from_fn(move || {
            if next == NONE {
                return None;
            }
            let child = next;
            next = self.node(child).next;
            Some(child)
        })
    }

    fn update(&mut self, mut p: NodeId, size: u64, allocated: u64, counts: Counts, add: bool) {
        while p != NONE {
            let node = self.node_mut(p);
            let Kind::Directory(c) = &mut node.kind else {
                break;
            };
            if add {
                node.size = node.size.saturating_add(size);
                node.allocated = node.allocated.saturating_add(allocated);
                c.files += counts.files;
                c.folders += counts.folders;
                c.errors += counts.errors;
                c.pending += counts.pending;
            } else {
                node.size = node.size.saturating_sub(size);
                node.allocated = node.allocated.saturating_sub(allocated);
                c.files -= counts.files;
                c.folders -= counts.folders;
                c.errors -= counts.errors;
                c.pending -= counts.pending;
            }
            p = node.parent;
        }
    }
    pub fn finish(&mut self, id: NodeId, error: bool) {
        self.node_mut(id).inaccessible = error;
        if error {
            self.update(
                id,
                0,
                0,
                Counts {
                    errors: 1,
                    ..Counts::default()
                },
                true,
            );
        }
        self.update(
            id,
            0,
            0,
            Counts {
                pending: 1,
                ..Counts::default()
            },
            false,
        );
    }
    pub fn add(
        &mut self,
        parent: NodeId,
        name: &[u16],
        flags: Flags,
        size: u64,
        allocated: u64,
        key: [u8; 16],
    ) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        let next = if parent == NONE {
            NONE
        } else {
            self.node(parent).first
        };
        let kind = if flags.directory {
            Kind::Directory(Counts {
                pending: u32::from(flags.descend()),
                ..Counts::default()
            })
        } else {
            Kind::File(key)
        };
        self.nodes.push(Node {
            size,
            allocated,
            parent,
            next,
            first: NONE,
            start: self.names.len() as u32,
            len: name.len() as u16,
            flags,
            inaccessible: false,
            removed: false,
            kind,
        });
        self.names.extend_from_slice(name);
        if parent != NONE {
            self.node_mut(parent).first = id;
        }
        if !flags.directory && key != [0; 16] {
            self.link(id, key);
        }
        let node = self.node(id);
        let mut counts = node.counts();
        counts.folders += u32::from(flags.directory);
        self.update(parent, size, node.allocated, counts, true);
        id
    }

    fn link(&mut self, id: NodeId, key: [u8; 16]) {
        let mut head = if let Some(&owner) = self.owners.get(&key) {
            owner
        } else if let Some(owner) = self.singles.insert(key, id) {
            self.singles.remove(&key);
            self.owners.insert(key, owner);
            owner
        } else {
            return;
        };
        let path: Vec<_> = self.path(id).as_os_str().encode_wide().collect();
        let mut prev = NONE;
        while head != NONE
            && self
                .path(head)
                .as_os_str()
                .encode_wide()
                .lt(path.iter().copied())
        {
            prev = head;
            head = self.node(head).first;
        }
        self.node_mut(id).first = head;
        if prev == NONE {
            self.owners.insert(key, id);
            let old = self.node(head);
            self.update(old.parent, 0, old.allocated, Counts::default(), false);
            self.node_mut(head).allocated = 0;
        } else {
            self.node_mut(prev).first = id;
            self.node_mut(id).allocated = 0;
        }
    }
    // Retain only actual groups between scans. Refresh reconstructs the transient
    // lookup from arena IDs, without reopening files or rescanning other folders.
    pub fn compact(&mut self) {
        self.singles = HashMap::new();
        self.owners
            .retain(|_, id| self.nodes[id.0 as usize].first != NONE);
        self.owners.shrink_to_fit();
    }
    pub fn prepare_refresh(&mut self) {
        for (i, n) in self.nodes.iter().enumerate() {
            if let Kind::File(key) = n.kind {
                if !n.removed && key != [0; 16] && !self.owners.contains_key(&key) {
                    self.singles.insert(key, NodeId(i as u32));
                }
            }
        }
    }
    fn unlink(&mut self, id: NodeId, key: [u8; 16]) {
        let Some(mut head) = self.owners.get(&key).copied() else {
            self.singles.remove(&key);
            return;
        };
        let next = self.node(id).first;
        if head == id {
            if next == NONE {
                self.owners.remove(&key);
                return;
            }
            self.owners.insert(key, next);
            let bytes = self.node(id).allocated;
            self.node_mut(next).allocated = bytes;
            self.update(self.node(next).parent, 0, bytes, Counts::default(), true);
            self.node_mut(id).allocated = 0;
            self.update(self.node(id).parent, 0, bytes, Counts::default(), false);
        } else {
            while self.node(head).first != id {
                head = self.node(head).first;
            }
            self.node_mut(head).first = next;
        }
    }
    pub fn remove(&mut self, id: NodeId) {
        if id == NodeId::ROOT || !self.live(id) {
            return;
        }
        let mut stack = vec![id];
        while let Some(child) = stack.pop() {
            match self.node(child).kind {
                Kind::File(key) => self.unlink(child, key),
                Kind::Directory(_) => stack.extend(self.children(child)),
            }
            self.node_mut(child).removed = true;
        }
        let n = self.node(id);
        let (parent, next) = (n.parent, n.next);
        let mut counts = n.counts();
        counts.folders += u32::from(n.flags.directory);
        self.update(parent, n.size, n.allocated, counts, false);
        let mut prev = self.node(parent).first;
        if prev == id {
            self.node_mut(parent).first = next;
        } else {
            while self.node(prev).next != id {
                prev = self.node(prev).next;
            }
            self.node_mut(prev).next = next;
        }
    }

    fn row(&self, id: NodeId, total: u64, metric: Metric) -> Row {
        let node = self.node(id);
        let summary = node.summary();
        Row {
            id,
            name: OsString::from_wide(self.name(id)),
            is_dir: node.flags.directory,
            is_link: node.flags.link,
            cloud_only: node.flags.cloud,
            inaccessible: node.inaccessible,
            summary,
            fraction: summary.bytes(metric) as f64 / total.max(1) as f64,
        }
    }
    fn rows(&self, id: NodeId, metric: Metric) -> Vec<Row> {
        let total = self.node(id).summary().bytes(metric);
        let mut ids: Vec<_> = self
            .children(id)
            .map(|i| {
                (
                    Reverse(self.node(i).summary().bytes(metric)),
                    self.name(i),
                    i,
                )
            })
            .collect();
        ids.sort_unstable_by_key(|&(bytes, name, _)| (bytes, name));
        ids.into_iter()
            .map(|(_, _, i)| self.row(i, total, metric))
            .collect()
    }
    pub fn view(&self, mut request: ViewRequest) -> DirView {
        let mut id = request.directory;
        if id.0 as usize >= self.nodes.len() {
            id = NodeId::ROOT;
        }
        while !self.live(id) || !self.node(id).flags.directory {
            id = self.node(id).parent;
        }
        request.directory = id;
        let rows = self.rows(id, request.metric);
        let tiles = treemap::layout(request, &rows, |child| self.rows(child, request.metric));
        let mut breadcrumbs = vec![(NodeId::ROOT, self.root.as_os_str().to_owned())];
        for i in self.ancestors(id) {
            breadcrumbs.push((i, OsString::from_wide(self.name(i))));
        }
        DirView {
            request,
            path: self.path(id),
            parent: (id != NodeId::ROOT).then_some(self.node(id).parent),
            breadcrumbs,
            summary: self.node(id).summary(),
            rows,
            tiles,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_long_path_and_metric_order() {
        let mut t = Tree::new(r"D:\root".into());
        let root = NodeId::ROOT;
        let d = Flags {
            directory: true,
            ..Flags::default()
        };
        let p = t.add(root, &[97; 170], d, 0, 0, [0; 16]);
        let q = t.add(p, &[98; 160], d, 0, 0, [0; 16]);
        for id in [q, p, root] {
            t.finish(id, false);
        }
        let req = ViewRequest {
            directory: q,
            metric: Metric::Allocated,
            width: 720.,
            height: 480.,
            ..Default::default()
        };
        let empty = t.view(req);
        assert!(empty.rows.is_empty() && empty.tiles.is_empty() && empty.summary.complete);
        for (name, size, allocated) in [(99, 99, 0), (98, 1, 4096), (97, 2, 4096)] {
            t.add(q, &[name], Flags::default(), size, allocated, [0; 16]);
        }
        let v = t.view(req);
        assert_eq!(
            v.rows.iter().map(|r| &r.name).collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert_eq!(v.rows[0].fraction, 0.5);
        assert_eq!(v.tiles.len(), 2);
        let path = t.path(v.rows[0].id);
        assert!(crate::path::wide_path(&path).unwrap().len() > 260);
        assert_eq!(path, v.row_path(&v.rows[0]));
    }

    #[test]
    fn compact_nodes_and_cross_subtree_ownership() {
        assert_eq!(size_of::<Node>(), 64);
        let mut t = Tree::new(r"D:\root".into());
        let dir = Flags {
            directory: true,
            ..Flags::default()
        };
        let root = NodeId::ROOT;
        let z = t.add(root, &[122], dir, 0, 0, [0; 16]);
        let a = t.add(root, &[97], dir, 0, 0, [0; 16]);
        let name = [0xd800, 65];
        for parent in [z, a] {
            t.add(parent, &name, Flags::default(), 9, 4096, [1; 16]);
            t.finish(parent, false);
        }
        t.finish(root, false);
        t.compact();
        assert_eq!(
            t.summary(),
            Summary {
                size: 18,
                allocated: 4096,
                files: 2,
                folders: 2,
                errors: 0,
                complete: true
            }
        );
        assert_eq!(t.node(a).allocated, 4096);
        assert_eq!(t.node(z).allocated, 0);
        t.remove(a);
        assert_eq!(t.node(z).allocated, 4096);
        assert_eq!(t.summary().size, 9);
        t.compact();
        t.prepare_refresh();
        let b = t.add(root, &[98], dir, 0, 0, [0; 16]);
        let f = t.add(b, &name, Flags::default(), 9, 4096, [1; 16]);
        assert_eq!(t.find(&t.path(f)), Some(f));
        assert_eq!(t.node(b).allocated, 4096);
        t.add(b, &[99], Flags::default(), 9, 4096, [0; 16]);
        t.finish(b, true);
        assert_eq!(t.summary().errors, 1);
        assert_eq!(t.summary().allocated, 8192);
        t.remove(b);
        assert_eq!(t.summary().errors, 0);
        assert_eq!(t.summary().allocated, 4096);
    }
}

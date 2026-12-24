//! Dev-only test source. ops=vfs:fake:2500,d=a/b,f=a/b/item.txt,ro=a/b
//! Always includes slow/, fail/, ro/ and ro/item.txt. Delay is milliseconds.
//! Paths are relative to devfake://, parents are implicit, ro applies to descendants.
use super::*;
use oriel_core::location::{LocationKind, VirtualLocation};
use oriel_fs::route::{Capabilities, Provider, Registry};
use oriel_fs::{CancellationToken, Entry, FolderListing, FsError, LoadOptions};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

struct Fake {
    nodes: BTreeMap<String, bool>,
    read_only: BTreeSet<String>,
    delay: u64,
}
impl Fake {
    fn parse(spec: &str) -> Option<Self> {
        let mut fake = Self {
            nodes: BTreeMap::new(),
            read_only: BTreeSet::new(),
            delay: 2000,
        };
        for token in ["d=slow", "d=fail", "ro=ro", "f=ro/item.txt"]
            .into_iter()
            .chain(spec.split(',').filter(|t| !t.is_empty()))
        {
            let Some((kind, path)) = token.split_once('=') else {
                fake.delay = token.parse().ok()?;
                continue;
            };
            if !matches!(kind, "d" | "f" | "ro") {
                return None;
            }
            if kind == "ro" {
                fake.read_only.insert(path.into());
            }
            if path.is_empty() && kind == "ro" {
                continue;
            }
            let mut current = String::new();
            for part in path.split('/') {
                if part.is_empty() || matches!(part, "." | "..") || part.contains(['\\', ':']) {
                    return None;
                }
                if !current.is_empty() {
                    current.push('/')
                }
                current.push_str(part);
                let dir = current != path || kind != "f";
                if fake
                    .nodes
                    .insert(current.clone(), dir)
                    .is_some_and(|old| old != dir)
                {
                    return None;
                }
            }
        }
        Some(fake)
    }
}
impl Provider for Fake {
    fn capabilities(&self, l: &VirtualLocation) -> Capabilities {
        Capabilities {
            read_only: self.read_only.iter().any(|p| {
                p.is_empty()
                    || p == l.inner()
                    || l.inner()
                        .strip_prefix(p)
                        .is_some_and(|tail| tail.starts_with('/'))
            }),
            ..Default::default()
        }
    }
    fn list(
        &self,
        l: &VirtualLocation,
        _: LoadOptions,
        cancel: &CancellationToken,
        _: u64,
    ) -> Result<Option<FolderListing>, FsError> {
        let path = l.inner();
        if path == "slow" {
            let mut left = self.delay;
            while left > 0 && !cancel.is_cancelled() {
                let slice = left.min(20);
                std::thread::sleep(Duration::from_millis(slice));
                left -= slice;
            }
        }
        if cancel.is_cancelled() {
            return Ok(None);
        }
        if path == "fail" {
            return Err(FsError::from_win32(5, false));
        }
        if !path.is_empty() && self.nodes.get(path) != Some(&true) {
            return Err(FsError::from_win32(3, false));
        }
        let mut entries = Vec::new();
        for (child, dir) in &self.nodes {
            let (parent, name) = child.rsplit_once('/').unwrap_or(("", child));
            if parent == path {
                entries.push(Entry::new(
                    name.encode_utf16().collect(),
                    if *dir { 16 } else { 0 },
                    if *dir { 0 } else { 12 },
                    0,
                )?);
            }
        }
        Ok(Some(FolderListing {
            entries,
            directory_mtime: 0,
            timings: Default::default(),
        }))
    }
}
impl Pane<'_> {
    pub(super) fn test_vfs(&mut self, ctx: &mut PaneContext<'_>, spec: &str) {
        if let Some(tree) = spec.strip_prefix("fake:") {
            if let Some(fake) = Fake::parse(tree) {
                Registry::shared().register(LocationKind::DevFake, Arc::new(fake));
                record(ctx.diag, "vfs_registered", &[])
            } else {
                record(ctx.diag, "vfs_invalid_tree", &[])
            }
        } else if let Some(path) = spec.strip_prefix("nav:") {
            self.submit_path(ctx, path);
        } else if spec == "state" {
            let path = self
                .s
                .location
                .address()
                .map(std::path::Path::new)
                .unwrap_or(&self.s.navigation.current);
            let location = VirtualLocation::from_path(path);
            let caps = location
                .as_ref()
                .map(|l| Registry::shared().capabilities(l));
            let builtin = match self.s.location {
                special::Location::Home => "home",
                special::Location::RecycleBin => "recycle_bin",
                special::Location::DiskUsage => "disk",
                special::Location::Folder => "local",
            };
            let provider = location.as_ref().map_or(builtin, |l| match l.kind() {
                LocationKind::Archive => "archive",
                LocationKind::Ftp => "ftp",
                LocationKind::Ftps => "ftps",
                LocationKind::Sftp => "sftp",
                LocationKind::Server => "server",
                LocationKind::Wsl => "wsl",
                LocationKind::DevFake => "devfake",
            });
            let options = caps
                .map(|c| {
                    oriel_core::perf::json!({
                        "read_only": c.read_only,
                        "watcher": c.watcher,
                        "folder_size": c.folder_size,
                        "child_counts": c.child_counts,
                        "shell_icons_thumbnails": c.shell_icons_thumbnails,
                        "shell_menu": c.shell_menu,
                        "preview": c.preview,
                        "rename": c.rename,
                        "delete": c.delete,
                        "new": c.new
                    })
                })
                .unwrap_or_default();
            let error = self
                .s
                .model
                .panel
                .error
                .map(|e| format!("{e:?}"))
                .unwrap_or_default();
            record(
                ctx.diag,
                "vfs_state",
                &[
                    ("location", &path.to_string_lossy()),
                    ("provider", provider),
                    ("generation", &self.s.load.generation.to_string()),
                    ("error", &error),
                    ("capabilities", &options.to_string()),
                    ("toast", self.w.ops.toast.text().map_or("", |t| t.0)),
                    ("entries", &self.s.model.indices.len().to_string()),
                ],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fake_tree_has_implicit_parents_read_only_descendants_and_typed_errors() {
        let tree = Fake::parse("0,d=a/b,f=a/b/leaf,ro=a").unwrap();
        let loc = VirtualLocation::parse("devfake://a/b").unwrap();
        assert!(tree.capabilities(&loc).read_only);
        let cancel = CancellationToken::default();
        let listing = tree
            .list(&loc, Default::default(), &cancel, 3)
            .unwrap()
            .unwrap();
        assert_eq!(listing.entries[0].name_string(), "leaf");
        let failure = VirtualLocation::parse("devfake://fail").unwrap();
        assert_eq!(
            tree.list(&failure, Default::default(), &cancel, 4)
                .unwrap_err()
                .kind,
            oriel_fs::ErrorKind::AccessDenied
        );
        assert!(Fake::parse("f=a,d=a/b").is_none());
    }
}

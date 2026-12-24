//! Lexical navigation state; requests keep the last successful listing current.
pub(crate) use oriel_core::location::path_label;
use oriel_fs::FolderListing;
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
fn fold(units: &[u16]) -> Vec<u16> {
    let mut out = Vec::new();
    for c in char::decode_utf16(units.iter().copied()) {
        match c {
            Ok(c) => {
                for c in c.to_lowercase() {
                    let mut buf = [0; 2];
                    out.extend_from_slice(c.encode_utf16(&mut buf));
                }
            }
            Err(e) => out.push(e.unpaired_surrogate()),
        }
    }
    out
}
pub(crate) fn display(path: &Path) -> String {
    oriel_core::location::VirtualLocation::from_path(path)
        .map_or_else(|| path.to_string_lossy().into_owned(), |l| l.display_text())
}
pub(crate) fn key(path: &Path) -> Vec<u16> {
    if let Some(l) = oriel_core::location::VirtualLocation::from_path(path) {
        return l.identity().encode_utf16().collect();
    }
    let mut units: Vec<_> = path
        .as_os_str()
        .encode_wide()
        .map(|c| if c == 47 { 92 } else { c })
        .collect();
    while units.last() == Some(&92) {
        units.pop();
    }
    fold(&units)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationKind {
    New,
    Up,
    Back,
    Forward,
    Refresh,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewState {
    pub scroll_y: f32,
    pub focus: Option<Vec<u16>>,
}
pub struct HistoryEntry {
    pub path: PathBuf,
    pub view: ViewState,
}
pub struct Commit {
    pub kind: NavigationKind,
    pub view: ViewState,
    pub child: Option<Vec<u16>>,
}
struct Pending {
    kind: NavigationKind,
    index: usize,
    child: Option<Vec<u16>>,
}
/// Where Back or Forward leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryStep {
    /// Drop the folder that is still loading; the shown one is the target.
    Stay,
    Jump(usize),
}
pub struct Navigation {
    pub current: PathBuf,
    pub loading: Option<PathBuf>,
    entries: Vec<HistoryEntry>,
    index: usize,
    pending: Option<Pending>,
}
impl Navigation {
    pub fn relocate(&mut self, old: &Path, new: &Path) {
        if let Some(p) = super::rename::relocate(&self.current, old, new) {
            self.current = p;
        }
        if let Some(p) = self
            .loading
            .as_ref()
            .and_then(|p| super::rename::relocate(p, old, new))
        {
            self.loading = Some(p);
        }
        for entry in &mut self.entries {
            if let Some(p) = super::rename::relocate(&entry.path, old, new) {
                entry.path = p;
            }
        }
    }
    pub fn new(current: PathBuf) -> Self {
        Self {
            // Even startup enters history only after its first result arrives.
            entries: Vec::new(),
            index: 0,
            current,
            loading: None,
            pending: None,
        }
    }
    pub fn begin(&mut self, path: PathBuf, child: Option<Vec<u16>>) -> bool {
        let kind = if child.is_some() {
            NavigationKind::Up
        } else {
            NavigationKind::New
        };
        self.request(path, kind, child)
    }
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }
    pub fn pending_kind(&self) -> Option<NavigationKind> {
        self.pending.as_ref().map(|p| p.kind)
    }
    pub fn index(&self) -> usize {
        self.index
    }
    pub fn can_back(&self) -> bool {
        self.index > 0
    }
    pub fn can_forward(&self) -> bool {
        self.index + 1 < self.entries.len()
    }
    pub fn can_up(&self) -> bool {
        self.parent_target().is_some()
    }
    pub fn save_view(&mut self, view: ViewState) {
        if let Some(entry) = self.entries.get_mut(self.index) {
            entry.view = view;
        }
    }
    pub fn step(&mut self, kind: NavigationKind) -> bool {
        let target = match kind {
            NavigationKind::Back => self.index.checked_sub(1),
            NavigationKind::Forward => self
                .index
                .checked_add(1)
                .filter(|i| *i < self.entries.len()),
            _ => None,
        };
        target.is_some_and(|index| self.jump(index))
    }
    /// Counts from the folder the user is on the way to, not from the one still shown.
    pub fn history_target(&self, kind: NavigationKind) -> Option<HistoryStep> {
        let pending = self.pending.as_ref().filter(|_| !self.entries.is_empty());
        let target = match (kind, pending.map(|p| (p.kind, p.index))) {
            // A new folder will become the entry after the shown one.
            (NavigationKind::Back, Some((NavigationKind::New | NavigationKind::Up, _))) => {
                self.index
            }
            (
                NavigationKind::Back,
                Some((NavigationKind::Back | NavigationKind::Forward, index)),
            ) => index.checked_sub(1)?,
            (
                NavigationKind::Forward,
                Some((NavigationKind::Back | NavigationKind::Forward, index)),
            ) => index + 1,
            (NavigationKind::Back, _) => self.index.checked_sub(1)?,
            (NavigationKind::Forward, _) => self.index + 1,
            _ => return None,
        };
        if target >= self.entries.len() {
            None
        } else if target == self.index {
            Some(HistoryStep::Stay)
        } else {
            Some(HistoryStep::Jump(target))
        }
    }
    /// Select an existing entry without truncating either history direction.
    /// The visible index changes only when its listing successfully commits.
    pub fn jump(&mut self, target: usize) -> bool {
        if target == self.index
            || target >= self.entries.len()
            || self.pending.as_ref().is_some_and(|p| {
                p.index == target
                    && matches!(p.kind, NavigationKind::Back | NavigationKind::Forward)
            })
        {
            return false;
        }
        let kind = if target < self.index {
            NavigationKind::Back
        } else {
            NavigationKind::Forward
        };
        self.loading = Some(self.entries[target].path.clone());
        self.pending = Some(Pending {
            kind,
            index: target,
            child: None,
        });
        true
    }
    pub fn request(
        &mut self,
        path: PathBuf,
        kind: NavigationKind,
        child: Option<Vec<u16>>,
    ) -> bool {
        if kind != NavigationKind::Refresh
            && ((self.loading.is_none() && key(&path) == key(&self.current))
                || self
                    .loading
                    .as_ref()
                    .is_some_and(|old| key(&path) == key(old)))
        {
            return false;
        }
        let index = match kind {
            NavigationKind::Back => self.index.checked_sub(1),
            NavigationKind::Forward => self
                .index
                .checked_add(1)
                .filter(|i| *i < self.entries.len()),
            _ => Some(self.index),
        };
        let Some(index) = index else {
            return false;
        };
        if matches!(kind, NavigationKind::Back | NavigationKind::Forward)
            && !self
                .entries
                .get(index)
                .is_some_and(|e| key(&e.path) == key(&path))
        {
            return false;
        }
        self.loading = Some(path);
        self.pending = Some(Pending { kind, index, child });
        true
    }
    pub(crate) fn resolve_address(&mut self, path: &Path) {
        if let Some(source) = self.loading.as_deref().filter(|s| {
            s.as_os_str().as_encoded_bytes().starts_with(br"\\") && s.parent() == Some(path)
        }) {
            if let Some(pending) = &mut self.pending {
                pending.child = source.file_name().map(|n| n.encode_wide().collect());
            }
        }
        self.loading = Some(path.to_owned());
    }
    pub fn finish(&mut self, path: PathBuf) -> Option<Vec<u16>> {
        self.commit(path).and_then(|c| c.child)
    }
    /// Commit only the requested target; the loader additionally guards generations.
    /// With no pending request, only the initial current-folder result is accepted.
    pub fn commit(&mut self, path: PathBuf) -> Option<Commit> {
        if key(&path) != key(self.loading.as_deref().unwrap_or(&self.current)) {
            return None;
        }
        let pending = self.pending.take().unwrap_or(Pending {
            kind: NavigationKind::Refresh,
            index: self.index,
            child: None,
        });
        match pending.kind {
            NavigationKind::New | NavigationKind::Up if key(&path) != key(&self.current) => {
                self.entries.truncate(self.index + 1);
                self.entries.push(HistoryEntry {
                    path: path.clone(),
                    view: ViewState::default(),
                });
                if self.entries.len() > 100 {
                    self.entries.remove(0);
                }
                self.index = self.entries.len() - 1;
            }
            NavigationKind::Back | NavigationKind::Forward => self.index = pending.index,
            _ if self.entries.is_empty() => {
                self.entries.push(HistoryEntry {
                    path: path.clone(),
                    view: ViewState::default(),
                });
                self.index = 0;
            }
            _ => {}
        }
        let mut child = pending.child;
        if pending.kind == NavigationKind::Back {
            if let Some(loc) = oriel_core::location::archive_location(&self.current) {
                if oriel_core::location::is_browsable_archive_name(loc.inner(), false)
                    && loc.parent().as_deref().map(Path::new) == Some(path.as_path())
                {
                    child = loc
                        .inner()
                        .rsplit('/')
                        .next()
                        .map(|name| name.encode_utf16().collect());
                }
            }
        }
        self.current = path;
        self.loading = None;
        Some(Commit {
            kind: pending.kind,
            view: self
                .entries
                .get(self.index)
                .map(|e| e.view.clone())
                .unwrap_or_default(),
            child,
        })
    }
    pub fn fail(&mut self) {
        self.loading = None;
        self.pending = None;
    }
    pub fn parent_target(&self) -> Option<(PathBuf, Vec<u16>)> {
        if self
            .current
            .to_str()
            .and_then(oriel_core::tags::parse_label_uri)
            .is_some()
        {
            return None;
        }
        if let Some(l) = oriel_core::location::VirtualLocation::from_path(&self.current) {
            return Some((
                l.parent()?.into(),
                l.breadcrumbs().last()?.label.encode_utf16().collect(),
            ));
        }
        let parent = oriel_fs::parent(&self.current)?;
        Some((parent, self.current.file_name()?.encode_wide().collect()))
    }
}
/// M2 handles filesystem folders, including UNC shares, but not server listings.
pub fn address_input(input: &str, current: &Path) -> Result<PathBuf, oriel_fs::PathError> {
    let path = oriel_fs::resolve_path(input, current)?;
    if !path.is_absolute() {
        return Err(oriel_fs::PathError::UnsupportedPrefix);
    }
    Ok(path)
}
pub fn focus_name(listing: &FolderListing, view: &[u32], name: &[u16]) -> Option<u32> {
    let folded = fold(name);
    view.iter().copied().find(|&id| {
        listing
            .entries
            .get(id as usize)
            .is_some_and(|e| e.name() == name || fold(e.name()) == folded)
    })
}
pub fn parent_focus_child(listing: &FolderListing, view: &[u32], child: &[u16]) -> Option<u32> {
    if oriel_core::location::is_browsable_archive_name(&String::from_utf16_lossy(child), false) {
        return focus_name(listing, view, child);
    }
    let folded = fold(child);
    view.iter().copied().find(|&id| {
        listing
            .entries
            .get(id as usize)
            .is_some_and(|e| e.is_dir() && (e.name() == child || fold(e.name()) == folded))
    })
}

#[cfg(test)]
mod jump_tests {
    use super::*;
    #[test]
    fn jump_restores_saved_view_even_for_duplicate_paths_and_replaces_pending_new() {
        let mut n = Navigation::new(r"C:\a".into());
        n.finish(r"C:\a".into());
        let view = ViewState {
            scroll_y: 42.,
            focus: Some(vec![65]),
        };
        n.save_view(view.clone());
        for path in [r"C:\b", r"C:\a"] {
            n.begin(path.into(), None);
            n.finish(path.into());
        }
        n.begin(r"C:\pending".into(), None);
        assert!(n.jump(0));
        let committed = n.commit(r"C:\a".into()).unwrap();
        assert_eq!(committed.view, view);
        assert_eq!(n.index(), 0);
        assert_eq!(n.entries().len(), 3);
    }
    #[test]
    fn back_and_forward_count_from_the_folder_still_loading() {
        use HistoryStep::*;
        use NavigationKind::{Back, Forward};
        let mut n = Navigation::new("C:\\a".into());
        // Nothing to go back to while the very first folder loads.
        assert!(n.begin("C:\\first".into(), None));
        assert_eq!(n.history_target(Back), None);
        n.fail();
        n.finish("C:\\a".into());
        assert_eq!(n.history_target(Back), None);
        // BUG-061: Back while the first opened folder loads.
        assert!(n.begin("C:\\b".into(), None));
        assert_eq!(n.history_target(Back), Some(Stay));
        assert_eq!(n.history_target(Forward), None);
        n.finish("C:\\b".into());
        assert_eq!(n.history_target(Back), Some(Jump(0)));
        for p in ["C:\\c", "C:\\d"] {
            assert!(n.begin(p.into(), None));
            assert_eq!(n.history_target(Back), Some(Stay));
            n.finish(p.into());
        }
        // Two presses in a row go back twice, and Forward undoes one of them.
        assert!(n.jump(2));
        assert_eq!(n.history_target(Back), Some(Jump(1)));
        assert_eq!(n.history_target(Forward), Some(Stay));
        assert!(n.jump(1));
        assert_eq!(n.history_target(Forward), Some(Jump(2)));
        assert!(n.jump(0));
        assert_eq!(n.history_target(Back), None);
        n.finish("C:\\a".into());
        assert!(n.jump(1));
        assert_eq!(n.history_target(Back), Some(Stay));
        assert_eq!(n.history_target(Forward), Some(Jump(2)));
        // A refresh changes nothing.
        n.fail();
        assert!(n.request("C:\\a".into(), NavigationKind::Refresh, None));
        assert_eq!(n.history_target(Back), None);
        assert_eq!(n.history_target(Forward), Some(Jump(1)));
        // Up counts as a new folder.
        n.finish("C:\\a".into());
        assert!(n.begin("C:\\".into(), Some(vec![97])));
        assert_eq!(n.history_target(Back), Some(Stay));
    }
    #[test]
    fn jump_preserves_forward_entries_and_commits_only_on_success() {
        let mut n = Navigation::new("C:\\a".into());
        n.finish("C:\\a".into());
        for p in ["C:\\b", "C:\\c", "C:\\d"] {
            assert!(n.begin(p.into(), None));
            n.finish(p.into());
        }
        assert!(n.jump(1));
        assert_eq!(n.index(), 3);
        n.fail();
        assert_eq!(n.index(), 3);
        assert!(!n.jump(4));
        assert!(!n.jump(3));
        assert!(n.jump(0));
        n.finish("C:\\a".into());
        assert_eq!(n.index(), 0);
        assert_eq!(n.entries().len(), 4);
        assert!(n.jump(2));
        assert!(!n.jump(2));
        n.finish("C:\\c".into());
        assert_eq!(n.index(), 2);
        assert!(n.can_back() && n.can_forward());
    }
}

use super::*;
use crate::window::favorites;
use oriel_core::favorites::QuickFolder;
use std::{
    collections::{HashMap, HashSet},
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};
use windows::Win32::{
    Globalization::{CompareStringOrdinal, CSTR_GREATER_THAN, CSTR_LESS_THAN},
    Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN,
};

pub(super) struct Row {
    pub folder: QuickFolder,
    pub depth: usize,
}
#[derive(Default)]
pub(super) struct Favorites {
    pub view: favorites::View,
    pub tree: bool,
    pub hidden: bool,
    pub custom: bool,
    pub rows: Vec<Row>,
    pub expanded: HashSet<PathBuf>,
    pub children: HashMap<PathBuf, Vec<QuickFolder>>,
    pending: HashSet<PathBuf>,
    generation: u64,
    pub focus: Option<usize>,
    pub insertion: Option<usize>,
}
impl Favorites {
    pub fn rebuild(&mut self) {
        let mut rows = Vec::new();
        let mut stack: Vec<_> = self.view.items.iter().rev().map(|f| (f, 0)).collect();
        while let Some((folder, depth)) = stack.pop() {
            rows.push(Row {
                folder: folder.clone(),
                depth,
            });
            if self.tree && self.expanded.contains(&folder.path) {
                if let Some(children) = self.children.get(&folder.path) {
                    stack.extend(children.iter().rev().map(|f| (f, depth + 1)));
                }
            }
        }
        self.rows = rows;
    }
    pub fn chevron(&self, path: &Path) -> bool {
        self.tree && self.children.get(path).is_none_or(|c| !c.is_empty())
    }
}
fn subfolders(root: &Path, hidden: bool) -> Vec<QuickFolder> {
    let mut folders: Vec<_> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            if !meta.is_dir() || (!hidden && meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN.0 != 0)
            {
                return None;
            }
            let name = entry.file_name();
            Some((
                name.encode_wide().collect::<Vec<_>>(),
                QuickFolder {
                    path: entry.path(),
                    name: name.to_string_lossy().into(),
                },
            ))
        })
        .collect();
    // SAFETY: CompareStringOrdinal borrows both length-delimited UTF-16 names for this call only.
    folders.sort_by(
        |a, b| match unsafe { CompareStringOrdinal(&a.0, &b.0, true) } {
            CSTR_LESS_THAN => std::cmp::Ordering::Less,
            CSTR_GREATER_THAN => std::cmp::Ordering::Greater,
            _ => std::cmp::Ordering::Equal,
        },
    );
    folders.into_iter().map(|(_, f)| f).collect()
}
pub(super) type Children = (u64, PathBuf, Vec<QuickFolder>);

impl App {
    pub(in crate::window) fn poll_favorites(&mut self) {
        if !self.first_frame || self.closing || self.sidebar.wake.is_none() {
            return;
        }
        let s = self.store.snapshot();
        let view = favorites::view();
        let f = &mut self.sidebar.favorites;
        let msg = view
            .error
            .as_ref()
            .filter(|e| f.view.error.as_ref().map(|v| v.0) != Some(e.0))
            .map(|e| e.1.clone());
        let hidden = s.bool_value("showHiddenFiles").unwrap_or(false);
        if f.hidden != hidden {
            f.generation += 1;
            f.children.clear();
            f.pending.clear();
            f.expanded.clear();
        }
        let changed_rows = !Arc::ptr_eq(&view.items, &f.view.items)
            || f.tree != s.show_favorites_tree()
            || f.hidden != hidden;
        f.hidden = hidden;
        f.tree = s.show_favorites_tree();
        f.custom = s.folder_custom_icons_enabled();
        if self.settings.folder_custom_icons_enabled() != f.custom {
            self.settings.set_bool("FolderCustomIconsEnabled", f.custom);
        }
        f.view = view;
        if changed_rows {
            f.focus = None;
            f.insertion = None;
            if self
                .sidebar
                .press
                .as_ref()
                .is_some_and(|p| matches!(p.hit, Some(SideHit::Favorite(_))))
            {
                self.sidebar.press = None;
            }
            f.rebuild();
        }
        self.sidebar.show.favorites = s.sidebar_show_favorites().then_some(f.rows.len());
        if changed_rows {
            self.clear_sidebar_hover();
        }
        self.refresh_favorite_rows();
        if let Some(msg) = msg {
            self.with_pane(|p, ctx| p.toast(ctx, msg, crate::pane::toast::ToastKind::Error, None));
        }
    }
    fn refresh_favorite_rows(&mut self) {
        let f = &self.sidebar.favorites;
        if self.sidebar.show.favorites.is_some() {
            self.sidebar.show.favorites = Some(f.rows.len());
        }
        if !f.custom || self.sidebar.show.favorites.is_some() {
            favorites::icons(f.custom, f.rows.iter().map(|r| r.folder.path.clone()));
        }
        if let Some(side) = self.ui.tree.get_mut(self.ui.sidebar) {
            side.focusable = self.sidebar.show.favorites.is_some_and(|n| n > 0);
        }
        self.sidebar.text = None;
        self.sidebar.scroll = keep_scroll(self.sidebar.scroll, &self.sidebar_layout());
        changed(self, true);
    }
    pub(super) fn expand_favorite(&mut self, index: usize) {
        let Some(wake) = self.sidebar.wake.clone() else {
            return;
        };
        let slot = self.window_slot.clone();
        let f = &mut self.sidebar.favorites;
        let Some(path) = f.rows.get(index).map(|r| r.folder.path.clone()) else {
            return;
        };
        if !f.chevron(&path) {
            return;
        }
        if !f.expanded.remove(&path) {
            f.expanded.insert(path.clone());
            if !f.children.contains_key(&path) && f.pending.insert(path.clone()) {
                let (hidden, generation) = (f.hidden, f.generation);
                let root = path.clone();
                if std::thread::Builder::new()
                    .name("oriel-favorite-children".into())
                    .spawn(move || {
                        let children = subfolders(&root, hidden);
                        if let Ok(mut results) = wake.children.lock() {
                            results.push((generation, root, children));
                        }
                        wake.post(&slot, None);
                    })
                    .is_err()
                {
                    f.pending.remove(&path);
                    f.expanded.remove(&path);
                }
            }
        }
        f.rebuild();
        self.refresh_favorite_rows();
    }
    pub(super) fn poll_children(&mut self) {
        let Some(wake) = &self.sidebar.wake else {
            return;
        };
        let results = wake
            .children
            .lock()
            .map(|mut v| std::mem::take(&mut *v))
            .unwrap_or_default();
        if results.is_empty() {
            return;
        }
        let f = &mut self.sidebar.favorites;
        for (gen_id, path, children) in results {
            if f.generation == gen_id {
                f.pending.remove(&path);
                f.children.insert(path, children);
            }
        }
        f.rebuild();
        self.refresh_favorite_rows();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> QuickFolder {
        QuickFolder {
            name: name.into(),
            path: name.into(),
        }
    }

    #[test]
    fn rebuild_preserves_root_order_and_expands_only_open_branches() {
        let mut f = Favorites::default();
        f.view.items = Arc::new(vec![folder("B"), folder("A")]);
        let b = PathBuf::from("B");
        let child = PathBuf::from(r"B\child");
        f.children.insert(b.clone(), vec![folder(r"B\child")]);
        f.children.insert(child.clone(), vec![]);
        f.expanded.insert(b.clone());
        f.rebuild();
        assert_eq!(f.rows.len(), 2);
        assert!(!f.chevron(&b));
        f.tree = true;
        f.rebuild();
        assert_eq!(
            f.rows
                .iter()
                .map(|r| (r.folder.name.as_str(), r.depth))
                .collect::<Vec<_>>(),
            [("B", 0), (r"B\child", 1), ("A", 0)]
        );
        assert!(f.chevron(&b));
        assert!(f.chevron(Path::new("A")));
        assert!(!f.chevron(&child));
        f.expanded.clear();
        f.rebuild();
        assert_eq!(f.rows.len(), 2);
    }

    #[test]
    fn subfolders_sort_ordinal_ignore_case_and_respect_hidden_attribute() {
        use windows::{
            core::PCWSTR,
            Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN},
        };
        static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../build/m75-tmp")
            .join(format!(
                "subfolders-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        std::fs::create_dir_all(root.parent().unwrap()).unwrap();
        std::fs::create_dir(&root).unwrap();
        for name in ["Zulu", "alpha", "Bravo"] {
            std::fs::create_dir(root.join(name)).unwrap();
        }
        std::fs::write(root.join("file"), []).unwrap();
        let path: Vec<_> = root
            .join("Bravo")
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        // SAFETY: the terminated path names only the newly created fixture.
        unsafe { SetFileAttributesW(PCWSTR(path.as_ptr()), FILE_ATTRIBUTE_HIDDEN) }.unwrap();
        let names = |show| {
            subfolders(&root, show)
                .into_iter()
                .map(|f| f.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(false), ["alpha", "Zulu"]);
        assert_eq!(names(true), ["alpha", "Bravo", "Zulu"]);
    }
}

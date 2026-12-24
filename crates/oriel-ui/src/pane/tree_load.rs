//! Inline tree loading (03 §9): an expand button loads that folder's children on
//! a worker (`oriel_fs::read_folder`), results come back with a payload-free
//! WM_TREE wake. A revision guards against results from an older root;
//! expanded folders are watched (the pane's extra watchers, outside Miller) and
//! reloaded on refresh / watcher events.
use super::{error, record, Pane, PaneContext};
use oriel_fs::{CancellationToken, FolderListing, FsError};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
};
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

pub(crate) const WM_TREE: u32 = WM_APP + 21;

type Result = (
    u64,
    PathBuf,
    std::result::Result<Arc<FolderListing>, FsError>,
);

pub(crate) struct TreeLoads {
    tx: mpsc::Sender<Result>,
    rx: mpsc::Receiver<Result>,
    window: crate::workspace::Wake,
    posted: Arc<AtomicBool>,
    revision: u64,
    // One worker per path. The flag records changes since it started.
    in_flight: HashMap<PathBuf, bool>,
    cancel: CancellationToken,
}
impl TreeLoads {
    pub(crate) fn new(window: crate::workspace::Wake) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            window,
            posted: Arc::new(AtomicBool::new(false)),
            revision: 0,
            in_flight: HashMap::new(),
            cancel: CancellationToken::default(),
        }
    }
    fn request(&mut self, path: PathBuf, show_hidden: bool) -> std::io::Result<()> {
        if let Some(pending) = self.in_flight.get_mut(&path) {
            *pending = true;
            return Ok(());
        }
        let key = path.clone();
        let (tx, window, posted) = (self.tx.clone(), self.window.clone(), self.posted.clone());
        let (revision, cancel) = (self.revision, self.cancel.clone());
        std::thread::Builder::new()
            .name("tree-load".into())
            .spawn(move || {
                let listing = match oriel_fs::read_folder(&path, show_hidden, &cancel) {
                    Ok(Some(listing)) => Ok(Arc::new(listing)),
                    Ok(None) => return,
                    Err(e) => Err(e),
                };
                if tx.send((revision, path, listing)).is_ok()
                    && !posted.swap(true, Ordering::AcqRel)
                {
                    // Payload-free wake naming this pane.
                    if !window.post(WM_TREE) {
                        posted.store(false, Ordering::Release);
                    }
                }
            })
            .map(|_| {
                self.in_flight.insert(key, false);
            })
    }
    /// A new root: pending loads are cancelled and their results ignored.
    pub(crate) fn reset(&mut self) {
        self.in_flight.clear();
        self.cancel.cancel();
        self.cancel = CancellationToken::default();
        self.revision += 1;
    }
}

#[test]
fn watch_tree_coalesces_requests_until_the_result_is_applied() {
    let mut loads = TreeLoads::new(crate::workspace::test_wake());
    let path = std::env::current_dir().unwrap().join("tests");
    loads.request(path.clone(), true).unwrap();
    loads.request(path.clone(), true).unwrap();
    let timeout = std::time::Duration::from_secs(10);
    assert_eq!(loads.rx.recv_timeout(timeout).unwrap().1, path);
    assert_eq!(loads.in_flight.remove(&path), Some(true));
    loads.request(path.clone(), true).unwrap();
    assert_eq!(loads.rx.recv_timeout(timeout).unwrap().1, path);
    assert_eq!(loads.in_flight.get(&path), Some(&false));
    loads.reset();
    assert!(loads.in_flight.is_empty());
}

impl Pane<'_> {
    pub(crate) fn resume_rename_tree_loads(&mut self, ctx: &mut PaneContext<'_>) {
        for path in self.s.model.tree.pending_paths() {
            self.load_tree(ctx, path);
        }
    }
    /// Expand button pressed (03 §9): toggles, then loads the children if needed.
    pub(crate) fn toggle_tree(&mut self, ctx: &mut PaneContext<'_>, id: u32) {
        self.s.views.details.clear_tree_error();
        self.s.views.list.clear_tree_error();
        if let Some(path) = self.s.model.toggle_expanded(id) {
            self.load_tree(ctx, path);
        }
        self.sync_tree_watchers(ctx);
        ctx.changed(true);
    }
    fn load_tree(&mut self, ctx: &mut PaneContext<'_>, path: PathBuf) {
        // Hidden files follow the listing rule; `should_hide` filters at projection.
        if let Err(e) = self.s.tree_loads.request(path.clone(), true) {
            error(ctx.diag, &format!("tree load: {e}"));
            let id = self
                .s
                .model
                .indices
                .iter()
                .copied()
                .find(|&id| self.s.model.path_of(id).is_some_and(|p| p == path));
            self.s.model.tree_loaded(&path, Err(()));
            if let Some(id) = id {
                self.show_tree_error(
                    id,
                    self.s
                        .model
                        .strings
                        .folder_error(oriel_fs::ErrorKind::LoadFailed)
                        .into(),
                );
            }
        }
    }
    fn show_tree_error(&mut self, id: u32, message: String) {
        self.s.views.details.show_tree_error(id, message.clone());
        self.s.views.list.show_tree_error(id, message);
    }
    pub(crate) fn reload_tree_folder(&mut self, ctx: &mut PaneContext<'_>, path: PathBuf) {
        self.load_tree(ctx, path);
    }
    /// Refresh / watcher: reload every expanded folder (expansion is kept).
    pub(crate) fn reload_tree(&mut self, ctx: &mut PaneContext<'_>) {
        for path in self.s.model.tree.loaded_paths() {
            self.load_tree(ctx, path);
        }
    }
    /// A new root: the model already cleared its tree; drop pending loads.
    pub(crate) fn reset_tree(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.views.details.clear_tree_error();
        self.s.views.list.clear_tree_error();
        self.s.tree_loads.reset();
        self.sync_tree_watchers(ctx);
    }
    /// Expanded folders are watched while the tree is shown (not in Miller, which
    /// uses the same extra watchers for its columns).
    pub(crate) fn sync_tree_watchers(&mut self, ctx: &PaneContext<'_>) {
        if !self.s.visible {
            return;
        }
        if self.in_miller() || !self.w.first_list_frame {
            return;
        }
        #[cfg(not(feature = "release"))]
        if self.w.test_hook.as_ref().is_some_and(|h| h.no_watch) {
            return;
        }
        let paths = if self.s.model.tree_enabled() {
            self.s.model.tree.loaded_paths()
        } else {
            Vec::new()
        };
        self.s.watch.sync_extra(paths, ctx.diag);
    }
    /// WM_TREE: apply finished child loads of the current root.
    pub(crate) fn poll_tree(&mut self, ctx: &mut PaneContext<'_>) {
        if !self.s.model.tree.is_empty() && self.s.rename.editor.is_some() {
            return;
        }
        self.s.tree_loads.posted.store(false, Ordering::Release);
        let results: Vec<_> = self.s.tree_loads.rx.try_iter().collect();
        let mut changed = false;
        for (revision, path, listing) in results {
            if revision != self.s.tree_loads.revision {
                continue;
            }
            let pending = self.s.tree_loads.in_flight.remove(&path) == Some(true);
            let failure = listing.as_ref().err().map(|e| e.kind);
            let id = failure.and_then(|_| {
                let k = crate::pane::tree::key(&path);
                self.s.model.indices.iter().copied().find(|&id| {
                    self.s
                        .model
                        .path_of(id)
                        .is_some_and(|p| crate::pane::tree::key(&p) == k)
                })
            });
            let shown = self.s.model.tree_loaded(&path, listing.map_err(|_| ()));
            if let (false, Some(kind)) = (shown, failure) {
                record(ctx.diag, "tree_expand_failed", &[]);
                if let Some(id) = id {
                    let message = self.s.model.strings.folder_error(kind).to_string();
                    self.show_tree_error(id, message);
                }
            }
            if pending && self.s.model.tree.is_expanded(&path) {
                self.load_tree(ctx, path);
            }
            changed = true;
        }
        if changed {
            self.sync_tree_watchers(ctx);
            ctx.changed(true);
        }
    }
}

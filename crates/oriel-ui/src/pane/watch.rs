//! WM_APP+13 = coalesced watcher events; +14 = deferred watcher start.
use super::*;
use oriel_fs::{WatchEvent, Watcher};
use std::sync::atomic::AtomicBool;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
pub(crate) const WM_WATCH: u32 = WM_APP + 13;
pub(crate) const WM_START_WATCH: u32 = WM_APP + 14;
#[cfg(all(test, not(feature = "release")))]
thread_local! {
    pub(crate) static WATCH_UPDATES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
struct Reap {
    watcher: Watcher,
    ack: Option<mpsc::Sender<()>>,
}
pub(crate) struct Watch {
    current: Option<Watcher>,
    path: Option<PathBuf>,
    serial: u64,
    next_serial: u64,
    pub(crate) extra: HashMap<PathBuf, (u64, Watcher)>,
    failed_extra: HashSet<PathBuf>,
    tx: mpsc::Sender<(u64, WatchEvent)>,
    rx: mpsc::Receiver<(u64, WatchEvent)>,
    posted: Arc<AtomicBool>,
    reaper: Option<mpsc::Sender<Reap>>,
    window: crate::workspace::Wake,
    pub pending: bool,
    pub(crate) abandoned: Option<PathBuf>,
}
impl Watch {
    pub(crate) fn new(window: crate::workspace::Wake) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            current: None,
            path: None,
            serial: 0,
            next_serial: 0,
            extra: HashMap::new(),
            failed_extra: HashSet::new(),
            tx,
            rx,
            posted: Arc::new(AtomicBool::new(false)),
            reaper: None,
            window,
            pending: false,
            abandoned: None,
        }
    }
    fn retire(&mut self, wait: bool) -> bool {
        #[cfg(all(test, not(feature = "release")))]
        WATCH_UPDATES.set(WATCH_UPDATES.get() + 1);
        self.serial = 0;
        self.path = None;
        self.pending = false;
        let Some(watcher) = self.current.take() else {
            return false;
        };
        self.reap(watcher, wait);
        true
    }
    fn reap(&self, watcher: Watcher, wait: bool) {
        let (tx, rx) = mpsc::channel();
        let job = Reap {
            watcher,
            ack: wait.then_some(tx),
        };
        if let Some(reaper) = &self.reaper {
            if let Err(job) = reaper.send(job) {
                std::mem::forget(job.0.watcher);
            }
            // Broken reaper: process teardown, never join on UI.
            else if wait {
                let _ = rx.recv_timeout(Duration::from_millis(50));
            }
        } else {
            std::mem::forget(job.watcher);
        }
    }
    fn start(&mut self, path: PathBuf) -> io::Result<bool> {
        if self.abandoned.as_ref() == Some(&path) {
            return Ok(false);
        }
        if self.path.as_ref() == Some(&path) {
            return Ok(false);
        }
        let (serial, watcher) = self.spawn(path.clone())?;
        self.serial = serial;
        self.current = Some(watcher);
        self.path = Some(path);
        Ok(true)
    }
    fn spawn(&mut self, path: PathBuf) -> io::Result<(u64, Watcher)> {
        if self.reaper.is_none() {
            let (tx, rx) = mpsc::channel::<Reap>();
            std::thread::Builder::new()
                .name("watch-reaper".into())
                .spawn(move || {
                    while let Ok(job) = rx.recv() {
                        drop(job.watcher);
                        if let Some(ack) = job.ack {
                            let _ = ack.send(());
                        }
                    }
                })?;
            self.reaper = Some(tx);
        }
        self.next_serial += 1;
        let serial = self.next_serial;
        let tx = self.tx.clone();
        let posted = self.posted.clone();
        let window = self.window.clone();
        let watcher = Watcher::start(path, move |event| {
            if tx.send((serial, event)).is_ok() && !posted.swap(true, Ordering::AcqRel) {
                // Payload-free wake naming this pane; no HWND owner on the worker.
                if !window.post(WM_WATCH) {
                    posted.store(false, Ordering::Release);
                }
            }
        })?;
        Ok((serial, watcher))
    }
    pub(super) fn sync_extra(&mut self, paths: Vec<PathBuf>, diag: &SharedDiagnostics) {
        #[cfg(all(test, not(feature = "release")))]
        WATCH_UPDATES.set(WATCH_UPDATES.get() + 1);
        self.failed_extra.retain(|p| paths.contains(p));
        let obsolete: Vec<_> = self
            .extra
            .keys()
            .filter(|p| !paths.contains(p))
            .cloned()
            .collect();
        for path in obsolete {
            self.retire_extra(&path);
        }
        for path in paths {
            if self.extra.contains_key(&path) || self.failed_extra.contains(&path) {
                continue;
            }
            match self.spawn(path.clone()) {
                Ok(pair) => {
                    self.extra.insert(path, pair);
                }
                Err(e) => {
                    error(diag, &format!("Miller watcher start: {e}"));
                    self.failed_extra.insert(path);
                }
            }
        }
    }
    fn retire_extra(&mut self, path: &std::path::Path) {
        if let Some((_, watcher)) = self.extra.remove(path) {
            self.reap(watcher, false);
        }
    }
    fn clear_extra(&mut self) {
        #[cfg(all(test, not(feature = "release")))]
        WATCH_UPDATES.set(WATCH_UPDATES.get() + 1);
        let watchers = std::mem::take(&mut self.extra);
        for (_, (_, watcher)) in watchers {
            self.reap(watcher, false);
        }
        self.failed_extra.clear();
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.retire(false);
        self.clear_extra();
    }
}
impl Pane<'_> {
    pub(crate) fn watch_current(&self) -> Option<&Watcher> {
        self.s.watch.current.as_ref()
    }
    pub(crate) fn schedule_watch(&self, ctx: &mut PaneContext<'_>) {
        #[cfg(all(test, not(feature = "release")))]
        WATCH_UPDATES.set(WATCH_UPDATES.get() + 1);
        // SAFETY: defer construction until after first list presentation and APP borrow.
        let _ = platform::post_with(ctx.hwnd, WM_START_WATCH, self.s.id.wparam());
    }
    pub(crate) fn start_watch(&mut self, ctx: &mut PaneContext<'_>) {
        #[cfg(all(test, not(feature = "release")))]
        WATCH_UPDATES.set(WATCH_UPDATES.get() + 1);
        if self.s.search.active() {
            return;
        }
        if !self.s.visible
            || self.s.location != super::special::Location::Folder
            || !self.w.first_list_frame
            || self.s.navigation.loading.is_some()
            || self.s.model.listing.is_none()
            || !oriel_fs::is_local_drive_path(&self.s.navigation.current)
        {
            return;
        }
        #[cfg(not(feature = "release"))]
        if self.w.test_hook.as_ref().is_some_and(|h| h.no_watch) {
            return;
        }
        match self.s.watch.start(self.s.navigation.current.clone()) {
            Ok(true) => record(
                ctx.diag,
                "watcher_started",
                &[("path", &self.s.navigation.current.to_string_lossy())],
            ),
            Err(e) => error(ctx.diag, &format!("watcher start: {e}")),
            _ => {}
        }
    }
    pub(super) fn sync_miller_watchers(&mut self, ctx: &PaneContext<'_>) {
        if self.s.search.active() {
            return;
        }
        if !self.s.visible || !self.w.first_list_frame || !self.in_miller() {
            return;
        }
        #[cfg(not(feature = "release"))]
        if self.w.test_hook.as_ref().is_some_and(|h| h.no_watch) {
            return;
        }
        if let Some(paths) = self.s.views.miller.changed_watch_paths() {
            self.s.watch.sync_extra(paths, ctx.diag);
        }
    }

    pub(crate) fn clear_miller_watchers(&mut self) {
        self.s.watch.clear_extra();
        self.s.views.miller.reset_watch_paths();
    }

    pub(crate) fn stop_watch(&mut self, ctx: &mut PaneContext<'_>, wait: bool) {
        if self.s.watch.retire(wait) {
            record(ctx.diag, "watcher_stopped", &[]);
        }
    }
    pub(crate) fn poll_watch(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.search.active() {
            self.s.watch.posted.store(false, Ordering::Release);
            for _ in self.s.watch.rx.try_iter() {}
            return;
        }
        self.s.watch.posted.store(false, Ordering::Release);
        let events: Vec<_> = self.s.watch.rx.try_iter().collect();
        for (serial, mut event) in events {
            if let WatchEvent::Changes(changes) = &mut event {
                changes.retain(|change| oriel_fs::git::affects_status(&change.name));
                if changes.is_empty() {
                    continue;
                }
                if changes.iter().any(|c| {
                    c.kind != oriel_fs::ChangeKind::Modified
                        && c.name
                            .file_name()
                            .is_some_and(|name| name.eq_ignore_ascii_case(".git"))
                }) {
                    let root = if serial == self.s.watch.serial {
                        Some(&self.s.navigation.current)
                    } else {
                        self.s
                            .watch
                            .extra
                            .iter()
                            .find(|(_, (id, _))| *id == serial)
                            .map(|(p, _)| p)
                    };
                    if let Some(root) = root {
                        crate::window::git::invalidate(std::slice::from_ref(root));
                    }
                }
            }
            if matches!(event, WatchEvent::Changes(_) | WatchEvent::Reload)
                && self.defer_rename_watch(ctx)
            {
                continue;
            }
            if serial != self.s.watch.serial {
                if let Some(path) = self
                    .s
                    .watch
                    .extra
                    .iter()
                    .find(|(_, (id, _))| *id == serial)
                    .map(|(p, _)| p.clone())
                {
                    match event {
                        WatchEvent::Changes(_) | WatchEvent::Reload if !self.in_miller() => {
                            // An expanded inline-tree folder changed (03 §9).
                            if self.s.model.tree.is_expanded(&path) {
                                self.reload_tree_folder(ctx, path);
                            }
                        }
                        WatchEvent::Changes(_) | WatchEvent::Reload => {
                            self.s.views.miller.refresh_column(&path);
                            self.s.miller.work.invalidate_counts();
                            // A child folder open as a later column may be gone
                            // (deleted / moved by another program).
                            self.prune_vanished_miller_columns(ctx, &[path]);
                            ctx.changed(true);
                        }
                        WatchEvent::Failed {
                            error: e,
                            abandoned,
                        } => {
                            error(ctx.diag, &format!("Miller watcher: {e}"));
                            if abandoned {
                                self.s.watch.retire_extra(&path);
                                self.s.watch.failed_extra.insert(path);
                            }
                        }
                        WatchEvent::Ready => {}
                    }
                }
                continue;
            }
            match event {
                WatchEvent::Ready => record(ctx.diag, "watcher_ready", &[]),
                WatchEvent::Changes(_) | WatchEvent::Reload => {
                    if self
                        .s
                        .navigation
                        .pending_kind()
                        .is_some_and(|k| k != crate::pane::navigation::NavigationKind::Refresh)
                    {
                        continue;
                    }
                    if self.s.navigation.loading.is_some() {
                        self.s.watch.pending = true;
                    } else {
                        self.request_refresh(ctx, false);
                    }
                }
                WatchEvent::Failed {
                    error: e,
                    abandoned,
                } => {
                    error(ctx.diag, &format!("watcher: {e}"));
                    if abandoned {
                        self.stop_watch(ctx, false);
                        self.s.watch.abandoned = Some(self.s.navigation.current.clone());
                    }
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn abandoned_folder_is_not_restarted_by_a_late_refresh() {
        let mut watch = Watch::new(crate::workspace::test_wake());
        let path = PathBuf::from("C:\\abandoned");
        watch.abandoned = Some(path.clone());
        assert!(!watch.start(path).unwrap());
        assert!(watch.current.is_none());
        assert!(watch.reaper.is_none());
    }
}

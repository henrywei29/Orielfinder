//! WM_APP+13 = coalesced watcher events; +14 = deferred watcher start.
use super::*;
use oriel_fs::{WatchEvent, Watcher};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
pub(crate) const WM_WATCH: u32 = WM_APP + 13;
pub(crate) const WM_START_WATCH: u32 = WM_APP + 14;
struct Reap {
    watcher: Watcher,
    ack: Option<mpsc::Sender<()>>,
}
pub(crate) struct Watch {
    current: Option<Watcher>,
    path: Option<PathBuf>,
    serial: u64,
    tx: mpsc::Sender<(u64, WatchEvent)>,
    rx: mpsc::Receiver<(u64, WatchEvent)>,
    posted: Arc<AtomicBool>,
    reaper: Option<mpsc::Sender<Reap>>,
    window: Arc<AtomicIsize>,
    pub pending: bool,
    pub(crate) abandoned: Option<PathBuf>,
}
impl Watch {
    pub fn new(window: Arc<AtomicIsize>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            current: None,
            path: None,
            serial: 0,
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
        self.serial += 1;
        self.path = None;
        self.pending = false;
        let Some(watcher) = self.current.take() else {
            return false;
        };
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
        true
    }
    fn start(&mut self, path: PathBuf) -> io::Result<bool> {
        if self.abandoned.as_ref() == Some(&path) {
            return Ok(false);
        }
        if self.path.as_ref() == Some(&path) {
            return Ok(false);
        }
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
        let serial = self.serial;
        let tx = self.tx.clone();
        let posted = self.posted.clone();
        let window = self.window.clone();
        self.current = Some(Watcher::start(path.clone(), move |event| {
            if tx.send((serial, event)).is_ok() && !posted.swap(true, Ordering::AcqRel) {
                let raw = window.load(Ordering::Acquire);
                // SAFETY: payload-free wake to published window; no HWND owner on worker.
                if raw == 0 || platform::post(HWND(raw as *mut _), WM_WATCH).is_err() {
                    posted.store(false, Ordering::Release);
                }
            }
        })?);
        self.path = Some(path);
        Ok(true)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.retire(false);
    }
}
impl Pane {
    pub(crate) fn watch_current(&self) -> Option<&Watcher> {
        self.watch.current.as_ref()
    }
    pub(crate) fn schedule_watch(&self, ctx: &mut PaneContext<'_>) {
        // SAFETY: defer construction until after first list presentation and APP borrow.
        let _ = platform::post(ctx.hwnd, WM_START_WATCH);
    }
    pub(crate) fn start_watch(&mut self, ctx: &mut PaneContext<'_>) {
        if !self.first_list_frame
            || self.navigation.loading.is_some()
            || self.model.listing.is_none()
            || !oriel_fs::is_local_drive_path(&self.navigation.current)
        {
            return;
        }
        #[cfg(not(feature = "release"))]
        if self.test_hook.as_ref().is_some_and(|h| h.no_watch) {
            return;
        }
        match self.watch.start(self.navigation.current.clone()) {
            Ok(true) => record(
                ctx.diag,
                "watcher_started",
                &[("path", &self.navigation.current.to_string_lossy())],
            ),
            Err(e) => error(ctx.diag, &format!("watcher start: {e}")),
            _ => {}
        }
    }
    pub(crate) fn stop_watch(&mut self, ctx: &mut PaneContext<'_>, wait: bool) {
        if self.watch.retire(wait) {
            record(ctx.diag, "watcher_stopped", &[]);
        }
    }
    pub(crate) fn poll_watch(&mut self, ctx: &mut PaneContext<'_>) {
        self.watch.posted.store(false, Ordering::Release);
        let events: Vec<_> = self.watch.rx.try_iter().collect();
        for (serial, event) in events {
            if serial != self.watch.serial {
                continue;
            }
            match event {
                WatchEvent::Ready => record(ctx.diag, "watcher_ready", &[]),
                WatchEvent::Changes(_) | WatchEvent::Reload => {
                    if self
                        .navigation
                        .pending_kind()
                        .is_some_and(|k| k != crate::pane::navigation::NavigationKind::Refresh)
                    {
                        continue;
                    }
                    if self.navigation.loading.is_some() {
                        self.watch.pending = true;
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
                        self.watch.abandoned = Some(self.navigation.current.clone());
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
        let mut watch = Watch::new(Arc::new(AtomicIsize::new(0)));
        let path = PathBuf::from("C:\\abandoned");
        watch.abandoned = Some(path.clone());
        assert!(!watch.start(path).unwrap());
        assert!(watch.current.is_none());
        assert!(watch.reaper.is_none());
    }
}

//! Window-level state (M5.1): the window's services, its pane arena and tabs, and
//! the routing of pane calls — active pane, a named pane (worker wake / captured
//! command target), every pane (broadcasts) — plus delivery of the services'
//! outbox after each call. One window, one tab, one pane for now.
use super::*;
use crate::pane::{PaneState, Services};
use crate::workspace::{route, PaneId, Workspaces};

pub(super) struct WindowState {
    pub(super) services: Services,
    pub(super) panes: Workspaces<PaneState>,
}
impl WindowState {
    pub(super) fn new(services: Services, first: PaneState) -> Self {
        Self {
            services,
            panes: Workspaces::single(first),
        }
    }
    /// The active pane's state (the one accessor for "the current pane").
    pub(super) fn active(&self) -> &PaneState {
        self.panes.active()
    }
    pub(super) fn active_mut(&mut self) -> &mut PaneState {
        self.panes.active_mut()
    }
    /// The active pane as pane code sees it (window services + its state).
    pub(super) fn active_pane(&mut self) -> Pane<'_> {
        Pane {
            s: self.panes.active_mut(),
            w: &mut self.services,
        }
    }
}

/// `PaneContext` from the App's window resources (every field but `win`).
macro_rules! pane_ctx {
    ($a:expr) => {
        PaneContext {
            hwnd: $a.hwnd,
            g: &$a.g,
            diag: &$a.diag,
            ui: &mut $a.ui,
            text: &mut $a.text,
            settings: &mut $a.settings,
            dirty: &mut $a.dirty,
            first_frame: $a.first_frame,
            gpu_finished: $a.gpu_finished,
            closing: $a.closing,
        }
    };
}

/// Work queued by window services may queue more (e.g. a refresh that selects);
/// a bounded number of rounds keeps a buggy loop from hanging the UI thread.
const OUTBOX_ROUNDS: usize = 8;

impl App {
    pub(super) fn on_pane<R>(
        &mut self,
        id: PaneId,
        f: impl FnOnce(&mut Pane<'_>, &mut PaneContext<'_>) -> R,
    ) -> Option<R> {
        let mut ctx = pane_ctx!(self);
        let state = self.win.panes.get_mut(id)?;
        let mut pane = Pane {
            w: &mut self.win.services,
            s: state,
        };
        let visible = pane.s.visible;
        Some(platform::pane_timers(visible, || f(&mut pane, &mut ctx)))
    }
    /// Delivers what window services queued for panes: follow-ups to the pane
    /// named at trigger time, refreshes to every pane; closed panes drop theirs.
    fn deliver_outbox(&mut self) {
        for _ in 0..OUTBOX_ROUNDS {
            let tasks = std::mem::take(&mut self.win.services.outbox);
            if tasks.is_empty() {
                return;
            }
            let mut ctx = pane_ctx!(self);
            let services = &mut self.win.services;
            let dropped = route::deliver(&mut self.win.panes, tasks, |state, task| {
                let visible = state.visible;
                let mut pane = Pane {
                    w: &mut *services,
                    s: state,
                };
                platform::pane_timers(visible, || pane.run_task(&mut ctx, task));
            });
            if dropped > 0 {
                record(
                    &self.diag,
                    "pane_task_dropped",
                    &[("count", &dropped.to_string())],
                );
            }
        }
        error(&self.diag, "pane outbox: too many rounds");
    }
    /// Runs `f` on the active pane.
    pub(super) fn with_pane<R>(
        &mut self,
        f: impl FnOnce(&mut Pane<'_>, &mut PaneContext<'_>) -> R,
    ) -> R {
        let id = self.win.panes.active_id();
        let result = self.on_pane(id, f).expect("active pane is in the arena");
        self.deliver_outbox();
        self.deliver_tab_requests();
        self.deliver_bin_changed();
        self.sync_toolbar_state();
        result
    }
    /// Runs `f` on pane `id`; `None` (nothing runs) when that pane is gone.
    pub(super) fn with_pane_id<R>(
        &mut self,
        id: PaneId,
        f: impl FnOnce(&mut Pane<'_>, &mut PaneContext<'_>) -> R,
    ) -> Option<R> {
        let result = self.on_pane(id, f);
        self.deliver_outbox();
        self.deliver_tab_requests();
        self.deliver_bin_changed();
        self.sync_toolbar_state();
        result
    }
    /// A pane-owned worker's wake: `WPARAM` names the pane; dropped when gone.
    pub(super) fn with_wake<R>(
        &mut self,
        wp: WPARAM,
        f: impl FnOnce(&mut Pane<'_>, &mut PaneContext<'_>) -> R,
    ) -> Option<R> {
        let id = route::wake_target(&self.win.panes, wp.0)?;
        self.with_pane_id(id, f)
    }
    /// Runs `f` on every pane of the window (window-wide notifications).
    pub(super) fn each_pane(&mut self, mut f: impl FnMut(&mut Pane<'_>, &mut PaneContext<'_>)) {
        for id in self.win.panes.ids() {
            self.on_pane(id, &mut f);
        }
        self.deliver_outbox();
        self.deliver_tab_requests();
        self.deliver_bin_changed();
        self.sync_toolbar_state();
    }
    fn deliver_bin_changed(&mut self) {
        if std::mem::take(&mut self.win.services.bin_changed) {
            self.request_sidebar_totals();
        }
    }
    /// A window-level service whose results are sorted by pane: the active pane
    /// drains first (it also takes the window-wide results), then every other
    /// pane with results waiting; results of a closed pane are discarded.
    pub(super) fn poll_shared(
        &mut self,
        poll: fn(&mut Pane<'_>, &mut PaneContext<'_>),
        waiting: fn(&Services) -> Vec<PaneId>,
        discard: fn(&mut Services, PaneId),
    ) {
        self.with_pane(poll);
        for id in waiting(&self.win.services) {
            if self.with_pane_id(id, poll).is_none() {
                discard(&mut self.win.services, id);
            }
        }
    }
    pub(super) fn store_browse_settings(&mut self) {
        self.with_pane(|p, ctx| p.store_browse_settings(ctx.settings));
    }
}

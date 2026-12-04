//! Window-level state (M5.1): the window's services, its pane arena and tabs, and
//! the routing of pane calls — active pane, a named pane (worker wake / captured
//! command target), every pane (broadcasts) — plus delivery of the services'
//! outbox after each call. M5.7: two visible panes (classic split) - each pane
//! call selects that pane's element bank (`Demo::select`), and a message aimed
//! at a pane (pointer over it, its timer) is routed with `routed`.
use super::*;
use crate::demo::Slot;
use crate::pane::{PaneState, Services};
use crate::workspace::{route, PaneId, Workspace, Workspaces};

thread_local! {
    /// The pane the current message is for (pointer under it / its timer);
    /// `None` = the active pane. Read by `App::with_pane`.
    static ROUTE: Cell<Option<PaneId>> = const { Cell::new(None) };
}
/// Runs `f` with `with_pane` aimed at `pane` (when it is a visible pane).
pub(super) fn routed<R>(pane: Option<PaneId>, f: impl FnOnce() -> R) -> R {
    let old = ROUTE.with(|r| r.replace(pane));
    let result = f();
    ROUTE.with(|r| r.set(old));
    result
}

pub(super) struct WindowState {
    pub(super) services: Services,
    pub(super) panes: Workspaces<PaneState>,
    pub(super) preview_slots: [Option<PaneId>; 2],
    pub(super) quick_look: Option<Box<preview::quicklook::Window>>,
    pub(super) media_worker: preview::media_engine::Worker,
    pub(super) preview_timer: Option<u64>,
    pub(super) preview_theme: Option<bool>,
    pub(super) preview_theme_override: bool,
    pub(super) preview_selection_drag: Option<PaneId>,
    pub(super) preview_content_drag: Option<preview::ContentDrag>,
    pub(super) preview_pdf_edit: Option<preview::pdf_edit::PageEdit>,
    pub(super) preview_drag: Option<preview::Drag>,
    pub(super) preview_scroll_drag: Option<preview::ScrollDrag>,
    pub(super) preview_header_press: Option<PaneId>,
    #[cfg(not(feature = "release"))]
    pub(super) preview_wait: bool,
}
impl WindowState {
    pub(super) fn new(services: Services, first: PaneState) -> Self {
        Self {
            services,
            panes: Workspaces::single(first),
            preview_slots: [None; 2],
            quick_look: None,
            media_worker: Default::default(),
            preview_timer: None,
            preview_theme: None,
            preview_theme_override: false,
            preview_selection_drag: None,
            preview_content_drag: None,
            preview_pdf_edit: None,
            preview_drag: None,
            preview_scroll_drag: None,
            preview_header_press: None,
            #[cfg(not(feature = "release"))]
            preview_wait: false,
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
            store: Some(&$a.store),
            dirty: &mut $a.dirty,
            first_frame: $a.first_frame,
            gpu_finished: $a.gpu_finished,
            closing: $a.closing,
            active: false,
        }
    };
}

/// Where pane `id` is shown in a tab's workspace (`None` = not shown).
pub(super) fn slot_in(workspace: &Workspace, id: PaneId) -> Option<Slot> {
    match workspace {
        Workspace::Pending(_) => None,
        Workspace::Single(p) => (*p == id).then_some(Slot::Single),
        Workspace::Classic { left, right, .. } => {
            if *left == id {
                Some(Slot::Left)
            } else if *right == id {
                Some(Slot::Right)
            } else {
                None
            }
        }
        Workspace::Multi { panes, .. } => {
            panes.iter().position(|pane| pane.id == id).map(Slot::Multi)
        }
    }
}

/// Work queued by window services may queue more (e.g. a refresh that selects);
/// a bounded number of rounds keeps a buggy loop from hanging the UI thread.
const OUTBOX_ROUNDS: usize = 8;

impl App {
    /// The element bank of pane `id` (single bank when it is not shown).
    pub(super) fn slot_of(&self, id: PaneId) -> Slot {
        slot_in(&self.win.panes.active_tab().workspace, id)
            .filter(|slot| self.ui.has_bank(*slot))
            .unwrap_or(Slot::Single)
    }
    /// The pane `with_pane` runs on: the routed pane when it is visible, else
    /// the active pane.
    pub(super) fn routed_id(&self) -> PaneId {
        ROUTE
            .with(Cell::get)
            .filter(|id| slot_in(&self.win.panes.active_tab().workspace, *id).is_some())
            .unwrap_or_else(|| self.win.panes.active_id())
    }
    pub(super) fn on_pane<R>(
        &mut self,
        id: PaneId,
        f: impl FnOnce(&mut Pane<'_>, &mut PaneContext<'_>) -> R,
    ) -> Option<R> {
        let active = self.win.panes.active_id();
        self.ui.select(self.slot_of(id));
        let result = {
            let mut ctx = pane_ctx!(self);
            ctx.active = id == active;
            match self.win.panes.get_mut(id) {
                Some(state) => {
                    let mut pane = Pane {
                        w: &mut self.win.services,
                        s: state,
                    };
                    let visible = pane.s.visible;
                    Some(platform::pane_timers(visible, id, || {
                        f(&mut pane, &mut ctx)
                    }))
                }
                None => None,
            }
        };
        // Window code between pane calls sees the active pane's bank.
        let now = self.win.panes.active_id();
        self.ui.select(self.slot_of(now));
        result
    }
    /// Delivers what window services queued for panes: follow-ups to the pane
    /// named at trigger time, refreshes to every pane; closed panes drop theirs.
    fn deliver_outbox(&mut self) {
        for _ in 0..OUTBOX_ROUNDS {
            let tasks = std::mem::take(&mut self.win.services.outbox);
            if tasks.is_empty() {
                return;
            }
            let active = self.win.panes.active_id();
            let slots: Vec<(PaneId, Slot)> = self
                .win
                .panes
                .visible()
                .into_iter()
                .map(|id| (id, self.slot_of(id)))
                .collect();
            let back = self.slot_of(active);
            let mut ctx = pane_ctx!(self);
            let services = &mut self.win.services;
            let dropped = route::deliver(&mut self.win.panes, tasks, |state, task| {
                let visible = state.visible;
                let id = state.id;
                let slot = slots
                    .iter()
                    .find(|(p, _)| *p == id)
                    .map_or(Slot::Single, |s| s.1);
                ctx.ui.select(slot);
                ctx.active = id == active;
                let mut pane = Pane {
                    w: &mut *services,
                    s: state,
                };
                platform::pane_timers(visible, id, || pane.run_task(&mut ctx, task));
            });
            ctx.ui.select(back);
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
    /// Runs `f` on the active pane (or the pane the message is routed to).
    pub(super) fn with_pane<R>(
        &mut self,
        f: impl FnOnce(&mut Pane<'_>, &mut PaneContext<'_>) -> R,
    ) -> R {
        let id = self.routed_id();
        let result = self.on_pane(id, f).expect("active pane is in the arena");
        self.after_pane_call();
        result
    }
    pub(super) fn after_pane_call(&mut self) {
        for (pane, reason) in std::mem::take(&mut self.win.services.session_fallbacks) {
            if let Some(index) = self
                .win
                .panes
                .tabs
                .iter()
                .position(|tab| tab.all_panes().contains(&pane))
            {
                record(
                    &self.diag,
                    "session_tab_fallback",
                    &[("index", &index.to_string()), ("reason", reason)],
                );
            }
        }
        self.deliver_outbox();
        self.deliver_tab_requests();
        self.deliver_bin_changed();
        self.follow_focus();
        self.sync_toolbar_state();
        self.schedule_search_sync();
        self.sync_git_inputs();
    }
    /// Runs `f` on pane `id`; `None` (nothing runs) when that pane is gone.
    pub(super) fn with_pane_id<R>(
        &mut self,
        id: PaneId,
        f: impl FnOnce(&mut Pane<'_>, &mut PaneContext<'_>) -> R,
    ) -> Option<R> {
        let result = self.on_pane(id, f);
        self.after_pane_call();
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
        self.after_pane_call();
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
    /// Browse prefs come from the active tab's left / only pane (legacy: the tab
    /// pane; the right pane's view comes from `Tab2StartupViewMode`). The session
    /// owner also stores `RightPanePath` (05 §跨会话持久化).
    pub(super) fn store_browse_settings(&mut self, session_owner: bool) {
        let left = self.win.panes.active_tab().workspace.panes()[0];
        self.on_pane(left, |p, ctx| p.store_browse_settings(ctx.settings));
        if session_owner {
            if let Some(path) = self.right_pane_path() {
                self.settings.set_string("RightPanePath", &path);
            }
        }
    }
}

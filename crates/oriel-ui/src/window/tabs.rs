//! Window tab controller. Pane requests are delivered only after pane calls.
use super::*;
use crate::{
    pane::{special::Location, PaneState},
    workspace::{
        tabs::*,
        transfer::{icon_mode, plan, PaneSnapshot, Shape},
        PaneId, TabId, Workspace,
    },
};
use oriel_core::view_mode::ViewMode;
use std::{path::PathBuf, time::Instant};

pub(super) const WM_TAB_SYNC: u32 = WM_APP + 41;
pub(super) const WM_TAB_VALIDATE: u32 = WM_APP + 42;
pub(super) const TIMER_TAB_HOVER: usize = 24;

pub(crate) enum TabRequest {
    NewHome,
    DiskUsage(PathBuf),
    OpenFolder {
        path: PathBuf,
        view: ViewMode,
    },
    OpenSpecial(Location),
    /// A folder from a second process (M5.3): `view` = the active folder view,
    /// `None` = the settings' default.
    OpenForwarded {
        path: PathBuf,
        view: Option<ViewMode>,
    },
    /// Ctrl+N: a new window at Home.
    NewWindow,
    /// "Move to new window" (M5.4): the tab (whole workspace) moves to a new window.
    MoveToNewWindow(usize),
    Close(Option<TabId>),
    CloseOthers(usize),
    CloseRight(usize),
    Duplicate(usize),
    Activate(usize),
    Cycle(bool),
    Move {
        from: usize,
        to: usize,
    },
    #[cfg(not(feature = "release"))]
    Test(String),
}

#[derive(Default)]
pub(super) struct Controller {
    pub layout: StripLayout,
    pub scroll: f32,
    pub hover: Option<StripHit>,
    /// A15: hover fade of the close / new-tab `UnifiedButton`s.
    pub fade: crate::anim::HoverFade<StripHit>,
    pub press: Option<StripHit>,
    pub press_at: [f32; 2],
    pub dragging: bool,
    pub middle: Option<StripHit>,
    pub item_middle: Option<crate::pane::tabs::MiddleTarget>,
    pub hover_switch: HoverSwitch,
    pub hover_clock: Option<Instant>,
    pub ole_strip: bool,
    pub delivering: bool,
    pub focus_after_sync: bool,
    pub paint_events: Vec<(&'static str, Instant)>,
    pub(super) takeover: Option<super::explorer::Pending>,
    pub text: Vec<super::tab_strip::TabText>,
    pub glyphs: Option<super::tab_strip::Glyphs>,
    pub tooltip: Option<oriel_render::TextLayout>,
    /// M5.4: tab drag across windows (drag, torn tab, dock ghost).
    pub drag: super::tear::DragState,
    #[cfg(not(feature = "release"))]
    pub bench: Option<Bench>,
    #[cfg(not(feature = "release"))]
    pub workspace_test: Option<String>,
    #[cfg(not(feature = "release"))]
    pub shortcut_test: Option<String>,
}

impl PaneState {
    pub(crate) fn tab_kind(&self) -> TabKind {
        match self.location {
            Location::Folder => TabKind::Folder,
            Location::Home => TabKind::Home,
            Location::RecycleBin => TabKind::Bin,
            Location::DiskUsage => TabKind::Disk,
        }
    }
    pub(crate) fn tab_snapshot(&self) -> TabSnapshot {
        if let Some(record) = &self.session_start {
            return TabSnapshot::from_record(record);
        }
        // Results of the whole computer have no folder to come back to, so the tab opens as Home.
        let is_whole_computer = self.search.is_whole_computer();
        let kind = if is_whole_computer {
            TabKind::Home
        } else {
            self.tab_kind()
        };
        let path = if let Some(disk) = &self.disk {
            Some(disk.root.to_string_lossy().into_owned())
        } else {
            (kind == TabKind::Folder)
                .then(|| self.navigation.current.to_string_lossy().into_owned())
        };
        let header = match kind {
            _ if is_whole_computer => self.search.scope.label(self.model.strings).into_owned(),
            TabKind::Folder => self
                .navigation
                .current
                .file_name()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| crate::pane::navigation::path_label(&self.navigation.current)),
            TabKind::Home => self.model.strings.view_name(ViewMode::Home).into(),
            TabKind::Disk => self
                .disk
                .as_ref()
                .map(|d| d.title(self.model.strings))
                .unwrap_or_default(),
            TabKind::Bin => self.model.strings.view_name(ViewMode::RecycleBin).into(),
        };
        let view = self.views.mode;
        let icon_size = self.prefs.icon_size.icon_pixel_size();
        TabSnapshot {
            header,
            panes: vec![PaneSnapshot {
                kind,
                path: path.clone(),
                view,
                icon_size,
            }],
            path,
            view,
            icon_size,
            kind,
            shape: Shape::Single,
            session_id: None,
            restore_folder: self.session_load.is_some(),
        }
    }

    /// After a restart a tab shows its saved name until it is opened, so it is named after the
    /// page that will open.
    pub(crate) fn tab_snapshot_for_session(&self) -> TabSnapshot {
        let mut snapshot = self.tab_snapshot();
        if self.search.is_whole_computer() {
            snapshot.header = self.model.strings.view_name(ViewMode::Home).into();
        }
        snapshot
    }
}

impl Pane<'_> {
    pub(crate) fn deactivate_tab(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.home.cancel_recent();
        // Blur semantics: commit changed rename text using the existing worker.
        self.finish_rename(ctx, false, false);
        self.clear_rename_error(ctx);
        self.close_filter_bar(ctx);
        self.blur_password(ctx);
        self.finish_marquee(ctx);
        self.cancel_miller_open(ctx);
        self.pause_drag_target(ctx);
        self.capture_changed(ctx);
        self.mouse_leave(ctx);
        self.s.menu.close();
        self.stop_watch(ctx, false);
        self.clear_miller_watchers();
        self.drag_cancel_press();
        self.s.preview.stop_media(ctx.g);
        self.s.preview.clear();
        self.s.visible = false;
    }
    pub(crate) fn activate_tab_pane(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.visible = true;
        self.s.home.refresh_recent = true;
        self.s.filter_bar.focus = None;
        self.s.rename.restore_focus = None;
        self.w.shell.activate_pane();
        self.s.plan.icons = None;
        self.layout(ctx);
        self.sync_navigation_buttons(ctx);
        self.poll_disk(ctx);
        if self.s.navigation.loading.is_some() {
            platform::set_timer(ctx.hwnd, TIMER_LOADING, 150);
        }
        let now = self.now_ms(ctx);
        if self.s.rename.pending > 0 || self.s.rename.quiet.remaining(now) > 0 {
            platform::set_timer(ctx.hwnd, crate::pane::rename::TIMER_RENAME_QUIET, 500);
        }
        if self.s.location == Location::Folder && self.category().is_none() {
            self.request_disk(ctx, self.s.navigation.current.clone());
            self.schedule_watch(ctx);
        }
        self.post_path_display(ctx);
        *ctx.dirty = true;
        invalidate(ctx.hwnd);
    }
    pub(crate) fn revalidate_tab(&mut self, ctx: &mut PaneContext<'_>) {
        if !self.s.visible
            || self.s.location != Location::Folder
            || self.s.navigation.loading.is_some()
        {
            return;
        }
        if self.s.search.active() {
            // The rows are results, so the content of the folder must not replace them.
            if !self.s.search.done && !self.has_the_search_of_the_window() {
                self.restart_search(ctx);
            }
            return;
        }
        if self.category().is_some() {
            self.refresh_category(ctx);
            return;
        }
        if self.s.model.listing.is_some() {
            let path = self.s.navigation.current.clone();
            self.s.navigation.request(
                path.clone(),
                crate::pane::navigation::NavigationKind::Refresh,
                None,
            );
            // The loader checks freshness off-thread. A Refresh syncs the live
            // model in place and retains tree/selection/scroll/Miller state.
            self.load_requested(ctx, path, false);
            self.s.views.miller.invalidate_columns();
        }
    }
}

fn strip_bounds(g: &CaptionGeometry, scale: f32, fullscreen: bool) -> (f32, f32) {
    use crate::workspace::geometry::{MIN_TAB_WIDTH, NEW_TAB_RESERVE};

    let left = g.caption.left as f32 / scale + 8.0;
    let right = g.buttons[0].left as f32 / scale;
    // Give up the drag space before clipping the last visible tab or the +.
    let spare = right - left - (MIN_TAB_WIDTH + NEW_TAB_RESERVE) as f32;
    let gap = if fullscreen { 0. } else { spare.clamp(0., 60.) };
    (left, right - gap)
}

impl App {
    pub(super) fn layout_tabs(&mut self, reveal_active: bool) {
        uia::chrome::invalidate_surface(uia::chrome::Surface::Tabs);
        if self.tool.is_some() {
            TAB_CLIENT.with(|rects| {
                if let Ok(mut rects) = rects.try_borrow_mut() {
                    rects.clear();
                }
            });
            return;
        }
        let scale = self.g.dpi().max(96.0) / 96.0;
        let (left, right) = strip_bounds(&self.geometry, scale, FULLSCREEN.get());
        let compute = |scroll| {
            StripLayout::compute(
                left,
                right,
                self.win.panes.tabs.len(),
                self.win.panes.active_tab,
                scroll,
                self.g.dpi() as u32,
            )
        };
        let mut layout = compute(self.tabs.scroll);
        if reveal_active {
            let scroll = layout.scroll_into_view(self.win.panes.active_tab);
            if scroll != layout.scroll {
                layout = compute(scroll);
            }
        }
        self.tabs.scroll = layout.scroll;
        TAB_CLIENT.with(|c| {
            if let Ok(mut rects) = c.try_borrow_mut() {
                *rects = layout.physical_rects(self.tabs.dragging);
            }
        });
        self.tabs.layout = layout;
        self.tabs.tooltip = None;
        self.publish_strip();
        if self.tabs.hover.is_some() && !self.tabs.dragging {
            platform::set_timer(self.hwnd, TIMER_TOOLTIP, 600);
        }
    }
    pub(super) fn deactivate_tabs(&mut self) {
        self.tabs.takeover = None;
        self.divider_end(None);
        for id in self.win.panes.visible() {
            self.on_pane(id, |p, ctx| p.deactivate_tab(ctx));
            // All HWND pane timers of this pane are settled here (they carry the
            // pane id, M5.7). Hidden result handlers cannot arm/kill these timers
            // (platform::pane_timers), even after this switch.
            self.kill_pane_timers(id);
        }
        self.split.hover_pane = None;
        self.tabs.tooltip = None;
    }
    pub(super) fn finish_tab_activation(&mut self, focus: bool) {
        self.finish_tab_activation_with_shape(focus, false);
    }
    fn finish_tab_activation_with_shape(&mut self, focus: bool, transferred_multi: bool) {
        self.cancel_tab_hover();
        self.cancel_bar_press();
        self.ui.input.cancel_press();
        if !transferred_multi {
            let mode = self.stored_layout_mode();
            self.reconcile_layout_setting(mode);
        }
        self.ui
            .set_workspace(&mut self.win.panes.tabs[self.win.panes.active_tab].workspace);
        self.ui.select(self.slot_of(self.win.panes.active_id()));
        self.ui
            .input
            .focus(&self.ui.tree, Some(self.ui.content), false);
        self.sync_service_owners();
        self.start_materialized_tab();
        let ids = self.win.panes.visible();
        for id in ids {
            if let Some(pane) = self.win.panes.get_mut(id) {
                pane.visible = true;
            }
            self.on_pane(id, |p, ctx| p.activate_tab_pane(ctx));
        }
        // The active pane last: the window chrome (disk space, title) shows it.
        let active = self.win.panes.active_id();
        self.on_pane(active, |p, ctx| {
            p.pane_activated(ctx, crate::pane::split::PaneFocus::Keep)
        });
        self.relayout_command_bar();
        let _ = platform::post(self.hwnd, split::WM_PANE_SYNC);
        self.layout_tabs(true);
        self.sync_toolbar_state();
        self.tabs.focus_after_sync = focus;
        let _ = platform::post(self.hwnd, WM_TAB_SYNC);
        let _ = platform::post_with(
            self.hwnd,
            WM_TAB_VALIDATE,
            self.win.panes.active_id().wparam(),
        );
        changed(self, true);
    }
    pub(super) fn switch_tab(&mut self, index: usize, focus: bool) {
        if index >= self.win.panes.tabs.len() || index == self.win.panes.active_tab || self.closing
        {
            return;
        }
        let start = Instant::now();
        if !self.ensure_tab_pane(index) {
            return;
        }
        self.deactivate_tabs();
        self.win.panes.activate_tab(index);
        self.finish_tab_activation(focus);
        self.tabs.paint_events.push(("tab_switch", start));
    }
    /// A fresh pane with its own loader (no request yet; the caller navigates it
    /// once it sits in a tab).
    pub(super) fn create_pane(
        &mut self,
        path: Option<PathBuf>,
        view: Option<ViewMode>,
    ) -> Option<PaneState> {
        Self::build_pane(&self.window_slot, &self.settings, &self.diag, path, view)
    }

    fn build_pane(
        window: &Arc<AtomicIsize>,
        settings: &Settings,
        diag: &SharedDiagnostics,
        path: Option<PathBuf>,
        view: Option<ViewMode>,
    ) -> Option<PaneState> {
        let wake = browse::Wake::for_window(window.clone());
        let (tx, results) = mpsc::channel();
        let posted = wake.clone();
        let loader = match oriel_fs::FolderLoader::new(move |result| {
            if tx.send(result).is_ok() {
                posted.post();
            }
        }) {
            Ok(loader) => loader,
            Err(e) => {
                error(diag, &format!("tab loader: {e}"));
                return None;
            }
        };
        let load = browse::StartupLoad {
            loader,
            results,
            wake,
            generation: 0,
            path: path.unwrap_or_default(),
            initial_error: None,
            fallback: None,
        };
        Some(startup::make_pane(view, settings, load, window.clone()))
    }

    pub(super) fn ensure_tab_pane(&mut self, index: usize) -> bool {
        match self.win.panes.tabs.get(index).map(|tab| &tab.workspace) {
            None => return false,
            Some(Workspace::Pending(_)) => {}
            Some(_) => return true,
        }
        self.win.panes.materialize_tab(index, |record| {
            Self::build_record_pane(&self.window_slot, &self.settings, &self.diag, record)
        })
    }

    fn build_record_pane(
        window: &Arc<AtomicIsize>,
        settings: &Settings,
        diag: &SharedDiagnostics,
        record: &oriel_core::session::TabRecord,
    ) -> Option<PaneState> {
        let mut pane = Self::build_pane(
            window,
            settings,
            diag,
            record.path.as_deref().map(PathBuf::from),
            record.view.is_folder_view().then_some(record.view),
        )?;
        pane.prefs.icon_size = icon_mode(record.icon_size);
        pane.visible = false;
        pane.session_start = Some(record.clone());
        Some(pane)
    }

    pub(super) fn restore_session(
        &mut self,
        session: oriel_core::session::Session,
    ) -> Option<usize> {
        let active = session.active.min(session.tabs.len().saturating_sub(1));
        let pane = Self::build_record_pane(
            &self.window_slot,
            &self.settings,
            &self.diag,
            session.tabs.get(active)?,
        )?;
        self.deactivate_tabs();
        let retired = self.win.panes.replace_session(session, |_| Some(pane))?;
        let released = retired.iter().map(|tab| self.release_tab_panes(tab)).sum();
        self.finish_tab_activation(true);
        Some(released)
    }

    fn release_tab_panes(&mut self, tab: &crate::workspace::Tab) -> usize {
        tab.release_panes(|id| {
            self.on_pane(id, |pane, ctx| pane.shutdown_pane(ctx));
            self.win.panes.remove(id).is_some()
        })
    }

    pub(super) fn ensure_tab_after_removal(&mut self, index: usize) -> bool {
        index != self.win.panes.active_tab
            || self.ensure_tab_pane(if index + 1 < self.win.panes.tabs.len() {
                index + 1
            } else {
                index - 1
            })
    }

    fn start_materialized_tab(&mut self) {
        let pane = self.win.active_mut();
        let Some(record) = pane.session_start.take() else {
            return;
        };
        pane.visible = true;
        pane.lazy_started = Some(Instant::now());
        if record.kind == TabKind::Folder {
            pane.session_load = Some(0);
        }
        let id = pane.id;
        self.start_pane(id, location_of(record.kind), record.path.map(PathBuf::from));
    }

    pub(super) fn finish_lazy_frame(&mut self, id: PaneId, drawable: bool) {
        if drawable {
            let index = self.win.panes.active_tab;
            if let Some(start) = self
                .win
                .panes
                .get_mut(id)
                .and_then(|pane| pane.lazy_started.take())
            {
                let ms = start.elapsed().as_secs_f64() * 1000.0;
                record(
                    &self.diag,
                    "tab_lazy_loaded",
                    &[("index", &index.to_string()), ("ms", &format!("{ms:.3}"))],
                );
            }
        }
    }
    /// First navigation of a pane that was just placed in the active tab.
    pub(super) fn start_pane(&mut self, id: PaneId, location: Location, path: Option<PathBuf>) {
        self.on_pane(id, |p, ctx| {
            if location == Location::DiskUsage {
                if let Some(root) = path {
                    p.enter_disk(ctx, root, false);
                }
            } else if let Some(path) = path {
                // StartupLoad already names this folder; begin() deliberately
                // ignores same-folder navigation. Request its initial listing.
                p.s.navigation.request(
                    path.clone(),
                    crate::pane::navigation::NavigationKind::Refresh,
                    None,
                );
                p.load_requested(ctx, path, false);
            } else {
                p.enter_special(ctx, location);
            }
        });
    }
    fn new_tab(
        &mut self,
        location: Location,
        path: Option<PathBuf>,
        view: Option<ViewMode>,
        insert: usize,
    ) {
        let started = Instant::now();
        let Some(state) = self.create_pane(path.clone(), view) else {
            return;
        };
        // The loader has had no requests yet: make_pane assigned its id before
        // the first request below. Its HWND lifetime slot belongs to the window.
        self.deactivate_tabs();
        let id = self.win.panes.insert(state);
        let tab = self.win.panes.insert_tab(insert, Workspace::Single(id));
        if let Some(index) = self.win.panes.tab_index(tab) {
            self.win.panes.activate_tab(index);
        }
        if location == Location::DiskUsage {
            if let Some(root) = path {
                self.on_pane(id, |p, ctx| p.enter_disk(ctx, root, true));
            }
        } else {
            self.start_pane(id, location, path);
        }
        self.finish_tab_activation(true);
        self.tabs.paint_events.push((
            if location == Location::Folder {
                "tab_open"
            } else {
                "tab_new"
            },
            started,
        ));
    }
    /// The whole tab at `index` as a transfer snapshot (M5.4): the active pane's
    /// legacy fields plus every pane (layout order) and the workspace shape.
    pub(super) fn tab_transfer(&self, index: usize) -> Option<TabSnapshot> {
        let tab = self.win.panes.tabs.get(index)?;
        TabSnapshot::capture(tab, |id| {
            self.win.panes.get(id).map(PaneState::tab_snapshot)
        })
    }

    pub(super) fn tab_snapshot_at(&self, index: usize) -> Option<TabSnapshot> {
        let tab = self.win.panes.tabs.get(index)?;
        if let Workspace::Pending(record) = &tab.workspace {
            return Some(TabSnapshot::from_record(record));
        }
        self.win
            .panes
            .get(tab.workspace.active())
            .map(PaneState::tab_snapshot)
    }
    /// Builds a transferred tab at `index` and activates it (dock target / a
    /// tear-off window). Home stays Home, bin -> bin.
    pub(super) fn insert_snapshot_tab(&mut self, snapshot: &TabSnapshot, index: usize) -> bool {
        let started = Instant::now();
        let active = snapshot.active_pane();
        let (panes, shape) = plan(&snapshot.panes, &snapshot.shape, &active);
        let mut states = Vec::with_capacity(panes.len());
        for p in &panes {
            let path = (p.kind == TabKind::Folder)
                .then(|| p.path.as_deref().map(PathBuf::from))
                .flatten();
            let view = p.view.is_folder_view().then_some(p.view);
            match self.create_pane(path, view) {
                Some(mut state) => {
                    state.prefs.icon_size = icon_mode(p.icon_size);
                    states.push(state);
                }
                // Loader threads exhausted: nothing is inserted (no half tab).
                None => return false,
            }
        }
        self.deactivate_tabs();
        let ids: Vec<PaneId> = states
            .into_iter()
            .map(|s| self.win.panes.insert(s))
            .collect();
        let workspace = shape.build(&ids).unwrap_or(Workspace::Single(
            ids[shape.active_index().min(ids.len() - 1)],
        ));
        let tab = self.win.panes.insert_tab(index, workspace);
        if let Some(i) = self.win.panes.tab_index(tab) {
            self.win.panes.activate_tab(i);
            self.win.panes.tabs[i]
                .session_id
                .clone_from(&snapshot.session_id);
        }
        for (index, (id, p)) in ids.iter().zip(&panes).enumerate() {
            let (location, path) = match p.kind {
                TabKind::Folder => match &p.path {
                    Some(path) => (Location::Folder, Some(PathBuf::from(path))),
                    None => (Location::Home, None),
                },
                TabKind::Disk => (Location::DiskUsage, p.path.as_deref().map(PathBuf::from)),
                TabKind::Bin => (Location::RecycleBin, None),
                TabKind::Home => (Location::Home, None),
            };
            if index == shape.active_index() && snapshot.restore_folder {
                if let Some(pane) = self.win.panes.get_mut(*id) {
                    pane.session_load = Some(0);
                }
            }
            self.start_pane(*id, location, path);
        }
        let multi = matches!(shape, Shape::Multi { .. });
        self.finish_tab_activation_with_shape(true, multi);
        if multi {
            self.log_adopted_shape(ids.len());
        }
        self.tabs.paint_events.push(("tab_insert", started));
        true
    }
    /// A new window built from a multi-pane snapshot (M5.7, tear-off / "move to
    /// new window" / Ctrl+N): its first pane already shows the snapshot's active
    /// pane; the other panes are created and the tab takes the snapshot's shape
    /// directly (no provisional second tab).
    pub(super) fn adopt_snapshot_shape(&mut self, snapshot: &TabSnapshot) -> bool {
        let active = snapshot.active_pane();
        let (panes, shape) = plan(&snapshot.panes, &snapshot.shape, &active);
        if matches!(shape, Shape::Single) {
            return false;
        }
        let first = self.win.panes.active_id();
        let active_index = shape.active_index();
        let mut ids = Vec::with_capacity(panes.len());
        let mut fresh = Vec::new();
        for (i, p) in panes.iter().enumerate() {
            if i == active_index {
                ids.push(first);
                continue;
            }
            let path = (p.kind == TabKind::Folder)
                .then(|| p.path.as_deref().map(PathBuf::from))
                .flatten();
            let view = p.view.is_folder_view().then_some(p.view);
            let Some(mut state) = self.create_pane(path, view) else {
                // Loader threads exhausted: keep the one-pane tab.
                for (id, _) in fresh {
                    self.on_pane(id, |p, ctx| p.shutdown_pane(ctx));
                    self.win.panes.remove(id);
                }
                return false;
            };
            state.prefs.icon_size = icon_mode(p.icon_size);
            let id = self.win.panes.insert(state);
            ids.push(id);
            fresh.push((id, p.clone()));
        }
        let Some(workspace) = shape.build(&ids) else {
            for (id, _) in fresh {
                self.on_pane(id, |p, ctx| p.shutdown_pane(ctx));
                self.win.panes.remove(id);
            }
            return false;
        };
        self.deactivate_tabs();
        let tab = self.win.panes.active_tab;
        self.win.panes.tabs[tab].workspace = workspace;
        for (id, p) in fresh {
            let (location, path) = match p.kind {
                TabKind::Folder => match &p.path {
                    Some(path) => (Location::Folder, Some(PathBuf::from(path))),
                    None => (Location::Home, None),
                },
                TabKind::Disk => (Location::DiskUsage, p.path.as_deref().map(PathBuf::from)),
                TabKind::Bin => (Location::RecycleBin, None),
                TabKind::Home => (Location::Home, None),
            };
            self.start_pane(id, location, path);
        }
        self.finish_tab_activation_with_shape(true, matches!(shape, Shape::Multi { .. }));
        self.log_adopted_shape(ids.len());
        true
    }

    fn log_adopted_shape(&self, count: usize) {
        record(
            &self.diag,
            "tab_shape_adopted",
            &[("panes", &count.to_string())],
        );
        #[cfg(not(feature = "release"))]
        if matches!(
            self.win.panes.active_tab().workspace,
            Workspace::Multi { .. }
        ) {
            self.log_multi_state();
        }
    }
    /// "Move to new window" (02 §3.7): a tear-off without the drag; the new window
    /// is placed like Ctrl+N (30 DIP offset) and carries the whole workspace.
    pub(super) fn move_to_new_window(&mut self, index: usize) {
        if self.win.panes.tabs.len() < 2 {
            return;
        }
        let Some(tab) = self.tab_transfer(index) else {
            return;
        };
        let rect = placement::new_window_bounds(self.hwnd);
        match hub::spawn_window(startup::WindowSpec {
            tab,
            rect,
            started: Instant::now(),
            follow: None,
            transfer: true,
            extract: None,
        }) {
            Ok(no) => {
                record(
                    &self.diag,
                    "tab_moved_to_window",
                    &[
                        ("index", &index.to_string()),
                        ("new_window", &no.to_string()),
                    ],
                );
                self.close_tab(index);
            }
            Err(e) => error(&self.diag, &format!("move to new window: {e}")),
        }
    }
    pub(super) fn close_tab(&mut self, index: usize) {
        let start = Instant::now();
        let n = self.win.panes.tabs.len();
        if index >= n {
            return;
        }
        if n == 1 {
            let _ = platform::post_with(self.hwnd, WM_CLOSE, CLOSE_LAST_TAB);
            record(
                &self.diag,
                "tab_close",
                &[
                    (
                        "ms",
                        &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("last", "true"),
                ],
            );
            return;
        }
        let was_active = index == self.win.panes.active_tab;
        if !self.ensure_tab_after_removal(index) {
            return;
        }
        if was_active {
            self.deactivate_tabs();
        }
        if let Some(tab) = self.win.panes.remove_tab(index) {
            self.release_tab_panes(&tab);
        }
        self.cancel_tab_hover();
        if was_active {
            self.finish_tab_activation(true);
        } else {
            self.layout_tabs(true);
            changed(self, true);
        }
        self.tabs.paint_events.push(("tab_close", start));
    }
    pub(super) fn prepare_tray_home(&mut self, keep: bool) -> bool {
        if keep {
            let home = self
                .win
                .panes
                .tabs
                .iter()
                .position(|tab| match &tab.workspace {
                    Workspace::Single(id) => self
                        .win
                        .panes
                        .get(*id)
                        .is_some_and(|p| p.location == Location::Home),
                    Workspace::Pending(record) => record.kind == TabKind::Home,
                    _ => false,
                });
            if let Some(index) = home {
                self.switch_tab(index, false);
                return self.win.panes.active_tab == index;
            }
        }
        let count = self.win.panes.tabs.len();
        self.new_tab(Location::Home, None, None, 0);
        if self.win.panes.tabs.len() != count + 1 {
            return false;
        }
        if !keep {
            for index in (1..=count).rev() {
                self.close_tab(index);
            }
        }
        true
    }

    pub(super) fn tab_request(&mut self, request: TabRequest) {
        if self.closing || self.tool.is_some() {
            return;
        }
        match request {
            TabRequest::DiskUsage(path) => self.new_tab(
                Location::DiskUsage,
                Some(path),
                None,
                self.win.panes.tabs.len(),
            ),
            TabRequest::NewHome => {
                self.new_tab(Location::Home, None, None, self.win.panes.tabs.len())
            }
            TabRequest::OpenFolder { path, view } => self.new_tab(
                Location::Folder,
                Some(path),
                Some(view),
                self.win.panes.tabs.len(),
            ),
            TabRequest::OpenSpecial(location) => {
                self.new_tab(location, None, None, self.win.panes.tabs.len())
            }
            TabRequest::OpenForwarded { path, view } => self.new_tab(
                Location::Folder,
                Some(path),
                view,
                self.win.panes.tabs.len(),
            ),
            TabRequest::NewWindow => self.new_window(Instant::now()),
            TabRequest::MoveToNewWindow(index) => self.move_to_new_window(index),
            TabRequest::Close(id) => {
                let index = id
                    .and_then(|id| self.win.panes.tab_index(id))
                    .or_else(|| id.is_none().then_some(self.win.panes.active_tab));
                if let Some(i) = index {
                    self.close_tab(i);
                }
            }
            TabRequest::CloseOthers(index) => {
                if let Some(id) = self.win.panes.tabs.get(index).map(|t| t.id) {
                    self.switch_tab(index, true);
                    if self.win.panes.active_tab != index {
                        return;
                    }
                    for i in close_others(index, self.win.panes.tabs.len()).indices {
                        self.close_tab(i);
                    }
                    if let Some(i) = self.win.panes.tab_index(id) {
                        self.switch_tab(i, true);
                    }
                }
            }
            TabRequest::CloseRight(index) => {
                if self.win.panes.active_tab > index {
                    self.switch_tab(index, true);
                    if self.win.panes.active_tab != index {
                        return;
                    }
                }
                for i in
                    close_right(index, self.win.panes.active_tab, self.win.panes.tabs.len()).indices
                {
                    self.close_tab(i);
                }
            }
            TabRequest::Duplicate(index) => {
                if let Some(mut snapshot) = self.tab_snapshot_at(index) {
                    if snapshot.session_id.is_some() || snapshot.restore_folder {
                        snapshot.session_id = None;
                        self.insert_snapshot_tab(&snapshot, index + 1);
                        return;
                    }
                    self.new_tab(
                        location_of(snapshot.kind),
                        snapshot.path.map(PathBuf::from),
                        Some(snapshot.view),
                        index + 1,
                    );
                    self.win.active_mut().prefs.icon_size = icon_mode(snapshot.icon_size);
                }
            }
            TabRequest::Activate(i) => self.switch_tab(i, true),
            TabRequest::Cycle(back) => {
                if let Some(i) = cycle(self.win.panes.active_tab, self.win.panes.tabs.len(), back) {
                    self.switch_tab(i, true);
                }
            }
            TabRequest::Move { from, to } => {
                if self.win.panes.move_tab(from, to) {
                    self.cancel_tab_hover();
                    self.layout_tabs(true);
                    changed(self, true);
                }
            }
            #[cfg(not(feature = "release"))]
            TabRequest::Test(step) => {
                if self.test_session_step(&step) {
                    return;
                }
                if shortcuts::test_op(&step) {
                    self.tabs.shortcut_test = Some(step);
                } else if let Some(step) = step.strip_prefix("ws:") {
                    self.tabs.workspace_test = Some(step.to_owned());
                } else if let Some(requested) = step
                    .strip_prefix("zip:codepage:")
                    .and_then(|s| s.parse::<i64>().ok())
                {
                    if let Err(e) = std::thread::Builder::new()
                        .name("zip-settings".into())
                        .spawn(move || {
                            if let Err(e) = hub::save_zip_codepage(requested) {
                                hub::hub_event("zip_settings_error", &[("error", &e.to_string())]);
                            }
                        })
                    {
                        error(&self.diag, &e.to_string());
                    }
                } else if nav_popup::test_hook(self, &step)
                    || config_backup::test_hook(self, &step)
                    || onboarding::test_hook(self, &step)
                    || stall_watch::test_hook(self, &step)
                    || crash_notice::test_hook(self, &step)
                    || self.test_appearance_asset(&step)
                {
                } else if let Some(step) = step.strip_prefix("group:") {
                    self.with_pane(|p, ctx| p.test_group(ctx, step));
                } else if let Some(step) = step.strip_prefix("settings:") {
                    self.test_settings(step);
                } else if step.starts_with("keys:") {
                    super::settings_window::test_hook(self.hwnd, &step, &self.diag);
                } else if let Some(step) = step.strip_prefix("checkbox:") {
                    if step == "state" {
                        self.with_pane(|p, ctx| p.checkbox_state(ctx));
                    } else if step == "all" {
                        self.each_pane(|p, ctx| p.checkbox_state(ctx));
                    } else if step == "header" || step.starts_with("click:") {
                        let index = step.strip_prefix("click:").and_then(|s| s.parse().ok());
                        if step == "header" || index.is_some() {
                            if let Some(point) = self.with_pane(|p, _| p.checkbox_point(index)) {
                                let packed = ((point[1].round() as i32 as u16 as isize) << 16)
                                    | (point[0].round() as i32 as u16 as isize);
                                let _ = platform::post_params(self.hwnd, WM_LBUTTONDOWN, 1, packed);
                                let _ = platform::post_params(self.hwnd, WM_LBUTTONUP, 0, packed);
                            }
                        }
                    }
                } else if let Some(step) = step.strip_prefix("sys:") {
                    self.test_system_theme(step);
                    if step.starts_with("anim:") {
                        self.anim_refresh_switch("hook");
                    }
                } else if let Some(step) = step.strip_prefix("anim:") {
                    self.test_anim(step);
                } else if let Some(step) = step.strip_prefix("uia:") {
                    self.test_uia(step);
                } else if let Some(step) = step.strip_prefix("focus:region:") {
                    self.test_uia(&format!("focus:{step}"));
                } else if let Some(text) = step.strip_prefix("toast:test:") {
                    self.test_uia(&format!("toast:{text}"));
                } else if let Some(step) = step.strip_prefix("lang:") {
                    self.test_language(step);
                } else if let Some(step) = step.strip_prefix("shelf:") {
                    self.test_shelf_step(step);
                } else if let Some(step) = step.strip_prefix("progress:") {
                    if step == "demo" {
                        let strings = self.win.active().model.strings;
                        let shown = self.win.services.ops.show_progress_demo(strings);
                        record(
                            &self.diag,
                            "progress_demo",
                            &[("visible", &shown.to_string())],
                        );
                    } else if step == "clear" && self.win.services.ops.panel.demo {
                        self.win
                            .services
                            .ops
                            .panel
                            .demo_action(crate::pane::progress::Hit::CancelAll);
                    }
                    changed(self, true);
                } else if let Some(step) = step.strip_prefix("tags:") {
                    self.test_tag_step(step);
                } else if let Some(step) = step.strip_prefix("icon:") {
                    folder_icons::test_hook::run(self.hwnd, step);
                } else if let Some(step) = step.strip_prefix("picker:") {
                    icon_picker::test_hook::schedule(self.hwnd, step);
                } else if let Some(step) = step.strip_prefix("fav:") {
                    self.test_favorite_step(step);
                } else if let Some(step) = step.strip_prefix("side:") {
                    self.test_sidebar_step(step);
                } else if let Some(step) = step.strip_prefix("cloud:") {
                    self.test_cloud_step(step);
                } else if let Some(step) = step.strip_prefix("git:") {
                    self.test_git(step);
                } else if let Some(step) = step.strip_prefix("remote:") {
                    self.test_remote_step(step);
                } else if let Some(step) = step.strip_prefix("network:") {
                    self.test_network_step(step);
                } else if let Some(step) = step.strip_prefix("split:") {
                    if step.starts_with("click-path:") {
                        self.split.pending_multi_test = Some(step.to_owned());
                    } else {
                        self.test_split_step(step);
                    }
                } else if let Some(step) = step.strip_prefix("multi:") {
                    self.split.pending_multi_test = Some(step.to_owned());
                } else if let Some(step) = step.strip_prefix("tray:") {
                    tray::test_step(step, &self.diag);
                } else if let Some(step) = step.strip_prefix("autostart:") {
                    hub::test_autostart(step);
                } else if let Some(step) = step.strip_prefix("jump:") {
                    jump_list::test_step(step, &self.diag);
                } else if step == "dfm:state" {
                    use oriel_shell::default_fm;
                    let allowed = default_fm::can_change_default_associations();
                    let status = if allowed { "enabled" } else { "disabled" };
                    record(
                        &self.diag,
                        "dfm_state",
                        &[
                            ("allowed", &allowed.to_string()),
                            ("status", status),
                            ("exe_name", CURRENT.exe_name),
                            ("is_default", &default_fm::is_default().to_string()),
                            (
                                "leftovers",
                                &default_fm::find_leftover_open_keys().len().to_string(),
                            ),
                            (
                                "has_leftovers",
                                &default_fm::has_leftover_open_keys().to_string(),
                            ),
                        ],
                    );
                } else if let Some(step) = step.strip_prefix("logwin:") {
                    hub::test_log_window(step, &self.diag);
                } else if let Some(step) = step.strip_prefix("index:") {
                    index::test(step);
                } else if let Some(step) = step.strip_prefix("search:") {
                    self.search.pending_test = Some(step.to_owned());
                } else if let Some(step) = step.strip_prefix("palette:") {
                    self.palette.pending_test = Some(step.to_owned());
                    // WM_COPYDATA/settings:run does not pass through the pane
                    // hook timer; execute the pending native work after APP is released.
                    let _ =
                        platform::post_with(self.hwnd, WM_TIMER, crate::pane::ops::TIMER_TEST_OPS);
                } else if let Some(step) = step.strip_prefix("bar:") {
                    self.command_bar.pending_test = Some(step.to_owned());
                } else if let Some(step) = step.strip_prefix("preview:") {
                    self.test_preview_step(step);
                } else if let Some(step) = step.strip_prefix("pdf:") {
                    self.test_pdf_step(step);
                } else if let Some(step) = step.strip_prefix("pdfhost:") {
                    self.test_pdf_host_step(step);
                } else if let Some(step) = step.strip_prefix("office:") {
                    self.test_office_step(step);
                } else if step == "officehost:state" {
                    self.test_office_host_state();
                } else if let Some(step) = step.strip_prefix("ql:") {
                    self.test_quick_look_step(step);
                } else if let Some(raw) = step.strip_prefix("accent:") {
                    self.test_accent(raw);
                } else if let Some(theme) = step.strip_prefix("theme:") {
                    self.test_theme(theme);
                } else {
                    // The CLI strips "tab:" before dispatch, but settings:run keeps it.
                    self.test_tab_step(step.strip_prefix("tab:").unwrap_or(&step));
                }
            }
        }
    }
    pub(super) fn deliver_tab_requests(&mut self) {
        if self.tabs.delivering {
            return;
        }
        if !self.win.services.tab_requests.is_empty() {
            self.tabs.delivering = true;
            for _ in 0..8 {
                let requests = std::mem::take(&mut self.win.services.tab_requests);
                if requests.is_empty() {
                    break;
                }
                for request in requests {
                    self.tab_request(request);
                }
            }
            self.tabs.delivering = false;
        }
    }
    pub(super) fn shutdown_panes(&mut self) {
        self.cancel_tab_hover();
        let active = self.win.panes.active_id();
        let ids: Vec<_> = self
            .win
            .panes
            .tabs
            .iter()
            .flat_map(|tab| tab.all_panes())
            .chain(self.tabs.drag.detached_panes())
            .collect();
        for id in ids {
            if id == active {
                self.on_pane(id, |p, ctx| p.shutdown(ctx));
            } else {
                self.on_pane(id, |p, ctx| p.shutdown_pane(ctx));
            }
        }
    }
    pub(super) fn cancel_tab_hover(&mut self) {
        self.tabs.hover_switch.leave();
        platform::kill_timer(self.hwnd, TIMER_TAB_HOVER);
    }
    pub(super) fn drag_tab_hover(&mut self, tab: Option<usize>) {
        let now = self
            .tabs
            .hover_clock
            .get_or_insert_with(Instant::now)
            .elapsed();
        let old = self.tabs.hover_switch.pending();
        if let Some(index) = self
            .tabs
            .hover_switch
            .hover(tab, self.win.panes.active_tab, now)
        {
            self.switch_tab(index, false);
        } else if let Some(index) = self.tabs.hover_switch.pending() {
            if old != Some(index) {
                platform::set_timer(self.hwnd, TIMER_TAB_HOVER, 700);
            }
        } else {
            platform::kill_timer(self.hwnd, TIMER_TAB_HOVER);
        }
    }
    pub(super) fn tab_frame_finished(&mut self) {
        for (event, start) in std::mem::take(&mut self.tabs.paint_events) {
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            record(&self.diag, event, &[("ms", &format!("{ms:.3}"))]);
            #[cfg(not(feature = "release"))]
            if event == "tab_switch" {
                if let Some(bench) = &mut self.tabs.bench {
                    bench.samples.push(ms);
                }
            }
        }
        #[cfg(not(feature = "release"))]
        self.tab_bench_frame();
    }
}

fn location_of(kind: TabKind) -> Location {
    match kind {
        TabKind::Home => Location::Home,
        TabKind::Bin => Location::RecycleBin,
        TabKind::Disk => Location::DiskUsage,
        TabKind::Folder => Location::Folder,
    }
}

pub(super) fn sync() {
    let snapshot = with_app(|a| {
        let focus = std::mem::take(&mut a.tabs.focus_after_sync);
        (
            a.rename_edit.as_ref().map(|e| e.hwnd),
            a.filter_edit.as_ref().map(|e| e.hwnd),
            a.edit.as_ref().map(|e| e.hwnd),
            focus,
        )
    });
    if let Some((rename, filter, address, focus)) = snapshot {
        // SAFETY: UI-owned child HWNDs, outside APP; hiding may send focus messages.
        unsafe {
            for hwnd in [rename, filter, address].into_iter().flatten() {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        path_display::sync_path_display();
        if focus {
            sync_focus(false);
            // Old child HWNDs are hidden first; a deferred rename must create
            // its new editor afterwards. OLE hover never starts an EDIT.
            with_app(|a| {
                a.with_pane(|p, ctx| {
                    if p.s.rename.deferred {
                        p.begin_rename(ctx);
                    }
                })
            });
        }
    }
}

#[cfg(not(feature = "release"))]
pub(super) struct Bench {
    i: usize,
    j: usize,
    remaining: usize,
    samples: Vec<f64>,
}

#[cfg(not(feature = "release"))]
impl App {
    pub(super) fn tab_state_event(&self) {
        let headers = self
            .win
            .panes
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(index, _)| self.tab_snapshot_at(index).map(|tab| tab.header))
            .collect::<Vec<_>>()
            .join("|");
        record(
            &self.diag,
            "tab_state",
            &[
                ("count", &self.win.panes.tabs.len().to_string()),
                ("active", &self.win.panes.active_tab.to_string()),
                ("headers", &headers),
            ],
        );
    }
    fn test_tab_step(&mut self, step: &str) {
        let (verb, rest) = step.split_once(':').unwrap_or((step, ""));
        let i = rest.parse::<usize>().ok();
        let request = match verb {
            "button" | "press" => {
                let hit = if rest == "new" {
                    Some(crate::workspace::tabs::StripHit::New)
                } else {
                    rest.strip_prefix("close:")
                        .and_then(|i| i.parse::<usize>().ok())
                        .filter(|&i| i < self.win.panes.tabs.len())
                        .map(crate::workspace::tabs::StripHit::Close)
                };
                self.strip_hover(hit);
                self.tabs.press = if verb == "press" { hit } else { None };
                changed(self, true);
                None
            }
            "new" => Some(TabRequest::NewHome),
            "close" => Some(TabRequest::Close(None)),
            "closeat" => i
                .and_then(|i| self.win.panes.tabs.get(i))
                .map(|t| TabRequest::Close(Some(t.id))),
            "switch" | "activate" => i.map(TabRequest::Activate),
            "next" => Some(TabRequest::Cycle(false)),
            "prev" => Some(TabRequest::Cycle(true)),
            "dup" => i.map(TabRequest::Duplicate),
            "log" => {
                tool::request_action_log(self.hwnd);
                None
            }
            "window" => Some(TabRequest::NewWindow),
            "movewin" => i.map(TabRequest::MoveToNewWindow),
            "move" => rest.split_once('>').and_then(|(a, b)| {
                Some(TabRequest::Move {
                    from: a.parse().ok()?,
                    to: b.parse().ok()?,
                })
            }),
            "open" => PathBuf::from(rest)
                .is_absolute()
                .then(|| TabRequest::OpenFolder {
                    path: rest.into(),
                    view: self.win.active().views.mode,
                }),
            "mid" => {
                self.on_pane(self.win.panes.active_id(), |p, _| p.middle_named(rest));
                None
            }
            "ctrlenter" => {
                self.on_pane(self.win.panes.active_id(), |p, ctx| {
                    p.open_selected_tabs(ctx)
                });
                None
            }
            "hover" => {
                self.drag_tab_hover(i);
                None
            }
            "bench" => {
                let mut parts = rest.split(':').filter_map(|s| s.parse::<usize>().ok());
                if let (Some(i), Some(j), Some(n)) = (parts.next(), parts.next(), parts.next()) {
                    if i != j
                        && i < self.win.panes.tabs.len()
                        && j < self.win.panes.tabs.len()
                        && n > 0
                    {
                        self.tabs.bench = Some(Bench {
                            i,
                            j,
                            remaining: n,
                            samples: vec![],
                        });
                        changed(self, true);
                    }
                }
                None
            }
            _ => None,
        };
        if let Some(request) = request {
            self.tab_request(request);
        }
        // mid / ctrlenter use the pane's real request path. Observe the state
        // after their queued opens, rather than recording the old tab count.
        for request in std::mem::take(&mut self.win.services.tab_requests) {
            self.tab_request(request);
        }
        self.tab_state_event();
    }
    fn tab_bench_frame(&mut self) {
        let Some(mut bench) = self.tabs.bench.take() else {
            return;
        };
        if bench.remaining == 0 {
            bench.samples.sort_by(f64::total_cmp);
            if !bench.samples.is_empty() {
                let at = |p: f64| {
                    bench.samples[((bench.samples.len() as f64 * p).ceil() as usize)
                        .saturating_sub(1)
                        .min(bench.samples.len() - 1)]
                };
                record(
                    &self.diag,
                    "tab_switch_bench",
                    &[
                        ("p50", &format!("{:.3}", at(0.5))),
                        ("p95", &format!("{:.3}", at(0.95))),
                        ("max", &format!("{:.3}", at(1.0))),
                    ],
                );
            }
        } else {
            let next = if self.win.panes.active_tab == bench.i {
                bench.j
            } else {
                bench.i
            };
            bench.remaining -= 1;
            self.tabs.bench = Some(bench);
            self.switch_tab(next, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imp070_reserves_caption_space_without_hiding_the_last_tab_or_plus() {
        for dpi in [96, 120, 144, 192] {
            let scale = dpi as f32 / 96.;
            let g = caption_geometry(1400, 720, dpi, 210);
            let (left, right) = strip_bounds(&g, scale, false);
            assert_eq!(right, g.buttons[0].left as f32 / scale - 60.);
            let layout = StripLayout::compute(left, right, 50, 49, f32::MAX, dpi);
            assert!(layout.tabs[49][2] <= layout.tab_viewport()[2] + 0.001);
            assert_eq!(layout.hit(right - 19., 20.), Some(StripHit::New));
            for dragging in [false, true] {
                let rects = layout.physical_rects(dragging);
                let x = g.buttons[0].left - (59. * scale) as i32;
                assert_eq!(hit_test(&g, x, 20, false, &rects), Hit::Caption);
            }
            let full = caption_geometry_with(1400, 720, dpi, 210, true);
            assert_eq!(strip_bounds(&full, scale, true).1, 1400. / scale);
        }
    }

    #[test]
    fn imp070_narrow_strip_yields_to_one_tab_and_plus() {
        for (available, expected) in [(50, 50), (98, 98), (135, 98), (158, 98), (300, 240)] {
            let g = caption_geometry(8 + available + 138, 600, 96, 0);
            let (left, right) = strip_bounds(&g, 1., false);
            assert_eq!(right - left, expected as f32);
        }
    }

    fn pane(path: &str) -> PaneState {
        let (_, results) = mpsc::channel();
        let loader = oriel_fs::FolderLoader::new(|_| {}).unwrap();
        let load = browse::StartupLoad {
            loader,
            results,
            wake: browse::Wake::default(),
            generation: 0,
            path: path.into(),
            initial_error: None,
            fallback: None,
        };
        startup::make_pane(
            Some(ViewMode::List),
            &Settings::default(),
            load,
            Arc::new(AtomicIsize::new(0)),
        )
    }
    #[test]
    fn pane_snapshot_tracks_folder_drive_special_view_and_icon_size() {
        let mut p = pane("D:\\photos\\album");
        p.prefs.icon_size = ViewMode::IconLarge;
        let snapshot = p.tab_snapshot();
        assert_eq!(snapshot.header, "album");
        assert_eq!(snapshot.path.as_deref(), Some("D:\\photos\\album"));
        assert_eq!(snapshot.view, ViewMode::List);
        assert_eq!(snapshot.icon_size, 96);
        assert_eq!(snapshot.kind, TabKind::Folder);
        p.navigation.current = "D:\\".into();
        assert_eq!(p.tab_snapshot().header, "D:\\");
        p.location = Location::Home;
        assert_eq!(p.tab_snapshot().path, None);
        assert_eq!(
            p.tab_snapshot().header,
            p.model.strings.view_name(ViewMode::Home)
        );
        p.location = Location::RecycleBin;
        assert_eq!(p.tab_snapshot().kind, TabKind::Bin);
    }
    #[test]
    fn unc_display_in_tab_headers_preserves_navigation_paths() {
        let mut p = pane(r"C:\");
        for (path, header) in [
            (r"\\192.0.2.1\x\", r"\\192.0.2.1\x"),
            (r"\\server\share", r"\\server\share"),
            (r"\\server\share\目录\", "目录"),
            (r"C:\", r"C:\"),
        ] {
            p.navigation.current = path.into();
            let snapshot = p.tab_snapshot();
            assert_eq!(snapshot.header, header);
            assert_eq!(snapshot.path.as_deref(), Some(path));
            assert_eq!(snapshot.panes[0].path.as_deref(), Some(path));
        }
    }
    #[test]
    fn tab_pane_constructor_names_wake_and_keeps_fresh_live_state() {
        let a = pane("D:\\one");
        let b = pane("D:\\two");
        assert_ne!(a.id, b.id);
        assert!(a.model.listing.is_none());
        assert!(b.model.selection.selected.is_empty());
        assert_eq!(a.views.mode, ViewMode::List);
        assert_eq!(b.load.generation, 0);
    }

    #[test]
    fn only_the_initial_restored_folder_generation_falls_back_to_home() {
        let mut pane = pane(r"D:\missing\folder");
        pane.load.generation = 7;
        assert_eq!(pane.take_session_failure(), None);
        pane.session_load = Some(6);
        assert_eq!(pane.take_session_failure(), None);
        assert_eq!(pane.load.generation, 7);

        pane.session_load = Some(7);
        pane.navigation.request(
            pane.load.path.clone(),
            crate::pane::navigation::NavigationKind::Refresh,
            None,
        );
        assert_eq!(pane.take_session_failure(), Some(Location::Home));
        assert!(pane.navigation.loading.is_none());
        assert_eq!(pane.load.generation, 0);
        assert_eq!(pane.take_session_failure(), None);
    }
}

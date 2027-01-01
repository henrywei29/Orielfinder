//! Per-pane search presentation. The original model/views are moved aside once,
//! never overwritten by replacement queries. All actual paths stay in the model.
use super::*;
use crate::window::search::{
    worker::{self, Request, Snapshot},
    SearchScope,
};
use oriel_search::{SavedFilters, SearchQuery};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

pub(crate) struct Saved {
    model: FolderModel,
    views: Views,
    path: PathBuf,
    /// The page below the search: a folder, or Home for a search of the whole computer.
    location: special::Location,
}
#[derive(Default)]
pub(crate) struct State {
    saved: Option<Box<Saved>>,
    saved_dirty: bool,
    pub text: String,
    pub scope: SearchScope,
    archive_from_root: bool,
    filters: Arc<SavedFilters>,
    /// What the shown search looks for inside of files. Another word needs another search.
    content: Option<String>,
    /// The filters have changed since the search. The pane was not active then.
    is_outdated: bool,
    pub generation: u64,
    pub run: u64,
    pub token: oriel_fs::CancellationToken,
    pub status: String,
    pub source: &'static str,
    pub done: bool,
    pub entries: usize,
    pub distinct: usize,
    pub capped: bool,
    pub painted_generation: u64,
    pub first_painted: bool,
    pub walk_reported: bool,
    pub focus_first: bool,
    pub snapshots_received: u64,
    pub rows_applied: u64,
}
impl State {
    /// True if the text has to be searched again. All others keep their results: a new search
    /// reads the folders again.
    fn replace_filters(&mut self, filters: Arc<SavedFilters>) -> bool {
        let previous = std::mem::replace(&mut self.filters, filters);
        if previous == self.filters {
            return false;
        }
        // The change can also have added or removed the name that is in the text.
        let now = worker::now();
        let uses_filter =
            |table| SearchQuery::parse_with_filters(&self.text, now, table).used_filter();
        uses_filter(&previous) || uses_filter(&self.filters)
    }

    /// True if the pane has to search again now. A window has one search at a time, and a new
    /// one stops the one before: if all panes searched again, the active one could be left with
    /// half of its results. So the others wait until they are active.
    fn follow_filters(&mut self, filters: Arc<SavedFilters>, is_active: bool) -> bool {
        self.is_outdated |= self.replace_filters(filters);
        is_active && self.take_outdated()
    }

    fn take_outdated(&mut self) -> bool {
        std::mem::take(&mut self.is_outdated)
    }

    pub(crate) fn set_checkboxes(&mut self, enabled: bool) {
        if let Some(saved) = &mut self.saved {
            saved.views.set_checkboxes(enabled);
        }
    }
    pub(crate) fn relocate_saved(&mut self, old: &Path, new: &Path) {
        if let Some(saved) = self.saved.as_mut() {
            if let Some(path) = super::rename::relocate(&saved.path, old, new) {
                saved.path = path;
            }
            saved.views.miller.relocate(&mut saved.model, old, new);
            if let Some(path) = super::rename::relocate(&saved.model.root, old, new) {
                saved.model.root = path;
            }
            saved.model.tree.relocate(old, new);
            self.saved_dirty = true;
        }
    }
    pub fn active(&self) -> bool {
        self.saved.is_some()
    }
    pub(crate) fn is_whole_computer(&self) -> bool {
        self.active() && self.scope.is_computer()
    }
    fn accepts(&self, generation: u64) -> bool {
        self.active() && self.generation == generation
    }
    fn save_once(
        &mut self,
        model: &mut FolderModel,
        views: &mut Views,
        path: &Path,
        location: special::Location,
        next_model: FolderModel,
        next_views: Views,
    ) {
        if self.saved.is_none() {
            self.saved = Some(Box::new(Saved {
                model: std::mem::replace(model, next_model),
                views: std::mem::replace(views, next_views),
                path: path.to_path_buf(),
                location,
            }));
        }
    }
}

impl PaneState {
    /// Whether the search box works on this page.
    pub(crate) fn can_search(&self) -> bool {
        use special::Location;
        if self.log_page.open {
            return false;
        }
        match self.location {
            Location::Home | Location::RecycleBin => true,
            Location::Folder => {
                self.search.is_whole_computer() || searchable_root(&self.navigation.current)
            }
            Location::DiskUsage => false,
        }
    }
}

pub(crate) fn searchable_root(path: &Path) -> bool {
    oriel_core::location::archive_location(path).is_some()
        || oriel_fs::is_local_drive_path(path) && !path.to_string_lossy().contains("::")
}
pub(crate) fn root_for(
    current: &Path,
    first: Option<&Path>,
    from_root: bool,
    allowed: bool,
) -> Option<PathBuf> {
    if !allowed {
        return None;
    }
    if oriel_core::location::archive_location(current).is_some() {
        // Only the worker's index distinguishes a nested archive from a folder named x.zip.
        return Some(current.to_owned());
    }
    let root = if from_root {
        first.unwrap_or(current)
    } else {
        current
    };
    searchable_root(root).then(|| root.to_path_buf())
}
struct SearchAnchor {
    rows: Vec<((u64, u32), f32)>,
    scroll: f32,
    axis: usize,
}
impl SearchAnchor {
    fn capture(
        model: &FolderModel,
        view: &dyn crate::views::View,
        mode: crate::views::ViewMode,
    ) -> Self {
        let range = view.visible_range(model);
        let focus = model
            .selection
            .focus
            .and_then(|row| model.position(row))
            .filter(|p| range.contains(p));
        let axis = usize::from(mode != crate::views::ViewMode::List);
        let rows = [focus, Some(range.start)]
            .into_iter()
            .flatten()
            .filter_map(|position| {
                let row = *model.indices.get(position)?;
                Some((
                    model.search_key(row)?,
                    view.cell_rect(model, position)?[axis],
                ))
            })
            .collect();
        Self {
            rows,
            scroll: view.scroll(),
            axis,
        }
    }
    fn restore(&self, model: &FolderModel, view: &mut dyn crate::views::View, dpi: f32) {
        for &(key, coordinate) in &self.rows {
            if let Some(rect) = model
                .search_position(key)
                .and_then(|p| view.cell_rect(model, p))
            {
                let delta = (rect[self.axis] - coordinate) * 96.0 / dpi;
                view.shift_scroll(model, self.scroll + delta - view.scroll());
                break;
            }
        }
    }
}
impl Pane<'_> {
    pub(crate) fn record_search_pick(&self, path: &Path) {
        if self.s.search.active() {
            if let Some(pick) = self.s.search.scope.pick_for(&self.s.search.text, path) {
                self.w.search.pick(pick);
            }
        }
    }
    pub(crate) fn restart_search(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.search.saved_dirty |= self.s.search.active();
        let text = self.s.search.text.clone();
        self.w.search.cancel(self.s.id);
        self.search_text(ctx, &text, false, Instant::now());
    }

    pub(crate) fn search_filters_changed(&mut self, ctx: &mut PaneContext<'_>, is_active: bool) {
        if self.in_bin() || !self.s.search.active() {
            return;
        }
        let filters = Arc::new(worker::saved_filters(ctx.settings));
        if self.s.search.follow_filters(filters, is_active) {
            self.restart_search(ctx);
        }
    }

    /// The pane has just become active.
    pub(crate) fn search_again_if_outdated(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.search.take_outdated() {
            self.restart_search(ctx);
        }
    }

    /// Starting a search in another pane stops this pane's search.
    pub(crate) fn has_the_search_of_the_window(&self) -> bool {
        let running = self.w.search.active.as_ref();
        running.is_some_and(|(pane, run, _)| *pane == self.s.id && *run == self.s.search.run)
    }

    /// The text of the search box.
    pub(crate) fn search_text(
        &mut self,
        ctx: &mut PaneContext<'_>,
        text: &str,
        from_root: bool,
        started: Instant,
    ) {
        if !ctx.first_frame || !self.s.can_search() {
            return;
        }
        if !from_root
            && !self.s.search.token.is_cancelled()
            && self.s.search.text == text
            && (self.in_bin() || (self.s.search.active() && self.has_the_search_of_the_window()))
        {
            return;
        }
        if self.s.location == special::Location::Home && !text.trim().is_empty() {
            self.search_computer(ctx, text, started);
            return;
        }
        self.s.search.text = text.to_owned();
        if self.in_bin() {
            if self.s.recycle.set_search_filter(text) {
                ctx.changed(true);
            }
            return;
        }
        if text.trim().is_empty() {
            self.cancel_search(ctx, true);
            self.s.search.text = text.to_owned();
            return;
        }
        if let Some((scope, archive_from_root)) = self.scope_of_search_box(from_root) {
            self.search_in(ctx, scope, archive_from_root, started);
        }
    }

    /// Shows the results of the whole computer. The page on screen comes back after the search.
    pub(crate) fn search_computer(
        &mut self,
        ctx: &mut PaneContext<'_>,
        text: &str,
        started: Instant,
    ) {
        // Typing and Forward both supersede any pending Home card navigation.
        self.s.home.cancel_navigation();
        self.s.search.text = text.to_owned();
        self.search_in(ctx, SearchScope::Computer, false, started);
    }

    /// Where a new text is searched, and whether an archive is searched from its top.
    fn scope_of_search_box(&self, from_root: bool) -> Option<(SearchScope, bool)> {
        let search = &self.s.search;
        if search.is_whole_computer() {
            return Some((SearchScope::Computer, false));
        }
        let current_folder = self.s.navigation.current.as_path();
        let miller = &self.s.views.miller;
        let first_column = match &search.saved {
            Some(saved) => saved.views.miller.path(0),
            None => miller.path(0),
        };
        let folder = if let Some(folder) = search.scope.folder().filter(|_| search.active()) {
            folder
        } else if self.in_miller()
            && oriel_core::location::archive_location(current_folder).is_none()
        {
            miller.path(miller.active_index()).unwrap_or(current_folder)
        } else {
            current_folder
        };
        let root = root_for(folder, first_column, from_root, true)?;
        let archive_from_root = (from_root || search.archive_from_root)
            && oriel_core::location::archive_location(&root).is_some();
        Some((SearchScope::Folder(root), archive_from_root))
    }

    /// Searches for the text of the state. A search that is already there goes on if it can.
    fn search_in(
        &mut self,
        ctx: &mut PaneContext<'_>,
        scope: SearchScope,
        archive_from_root: bool,
        started: Instant,
    ) {
        let text = self.s.search.text.clone();
        if !self.s.search.active() {
            self.s.search.filters = Arc::new(worker::saved_filters(ctx.settings));
        }
        let content = worker::content_term(&text, &self.s.search.filters);
        let restart = self.s.search.content != content
            || archive_from_root != self.s.search.archive_from_root
            || !self.s.search.active()
            || self.s.search.token.is_cancelled()
            || scope != self.s.search.scope
            || !self.has_the_search_of_the_window();
        if restart {
            self.w.shell.message = None;
            if let Some((pane, _, _)) = self.w.search.active.as_ref() {
                self.w.search.cancel(*pane);
            }
            self.s.search.token.cancel();
            self.s.search.token = Default::default();
            self.s.search.run = self.w.search.next_generation();
            self.s.search.scope = scope.clone();
            self.s.search.archive_from_root = archive_from_root;
            self.s.search.source = "";
            self.s.search.first_painted = false;
            self.s.search.walk_reported = false;
            self.s.search.snapshots_received = 0;
            self.s.search.rows_applied = 0;
            let current_folder = scope.current_folder();
            if self.s.search.saved.is_none() {
                let location = self.s.location;
                self.leave_special(ctx);
                self.finish_rename(ctx, false, false);
                self.stop_watch(ctx, false);
                self.cancel_miller_open(ctx);
                self.s.miller.work.cancel();
                self.clear_miller_watchers();
                self.s.load.generation += 1; // invalidate pending folder results
                self.s.load.loader.cancel();
                self.s.navigation.fail();
                self.finish_loading(ctx);
                let mut model = FolderModel::new(self.s.model.strings);
                model.show_hidden = self.s.model.show_hidden;
                model.set_show_file_extensions(self.s.model.show_file_extensions());
                model.root = current_folder.clone();
                let mut views = Views::new(self.s.views.mode, self.s.model.strings);
                views.details = crate::views::details::Details::with_prefs(
                    self.s.views.details.prefs().clone(),
                );
                views.miller.configure(ctx.settings);
                views.set_checkboxes(ctx.settings.bool_value("ShowCheckboxes").unwrap_or(false));
                views.list.set_column_width(self.s.views.list.column_width);
                self.s.search.save_once(
                    &mut self.s.model,
                    &mut self.s.views,
                    &self.s.navigation.current,
                    location,
                    model,
                    views,
                );
            }
            self.s.navigation.current = current_folder.clone();
            self.s.model.root = current_folder;
            self.s.views.miller.show_search(&scope);
            self.s.search.status = self.s.model.strings.search_status(false, 0, 0, false);
            self.s.search.done = false;
            if scope.is_computer() {
                self.sync_navigation_buttons(ctx);
                // Takes the free space of the tab before out of the status bar.
                self.request_disk(ctx, self.s.navigation.current.clone());
            }
            record(
                ctx.diag,
                "search_start",
                &[("root", &scope.diagnostic_label())],
            );
        } else if scope.is_computer() {
            // Reusing the index walk still needs a snapshot for the new text.
            self.s.search.done = false;
        }
        self.s.search.content = content;
        self.s.search.generation = self.w.search.next_generation();
        let request = Request {
            pane: self.s.id,
            run: self.s.search.run,
            generation: self.s.search.generation,
            scope,
            archive_from_root,
            filters: self.s.search.filters.clone(),
            text,
            hidden: self.s.model.show_hidden,
            started,
            cancel: self.s.search.token.clone(),
        };
        if let Some(store) = ctx.store {
            if let Err(err) = self
                .w
                .search
                .submit(request, store.clone(), self.w.window.clone())
            {
                error(ctx.diag, &format!("search owner: {err}"));
            }
        }
        self.layout(ctx);
        ctx.changed(true);
    }
    pub(crate) fn cancel_search(&mut self, ctx: &mut PaneContext<'_>, restore: bool) {
        self.s.search.token.cancel();
        self.w.search.cancel(self.s.id);
        self.s.search.generation = self.w.search.next_generation();
        self.s.search.text.clear();
        self.s.search.content = None;
        self.s.search.is_outdated = false;
        self.s.search.archive_from_root = false;
        self.s.search.status.clear();
        self.s.search.source = "";
        self.s.search.focus_first = false;
        let saved_dirty = std::mem::take(&mut self.s.search.saved_dirty);
        if let Some(saved) = self.s.search.saved.take() {
            // Restore also when leaving, so pending navigation starts from the
            // actual folder state rather than treating search rows as a listing.
            self.s.model = saved.model;
            self.s.views = saved.views;
            self.s.model.refresh_cloud();
            self.s.views.miller.refresh_cloud();
            self.s.navigation.current = saved.path;
            if saved.location != special::Location::Folder {
                self.show_special(ctx, saved.location);
            } else if restore {
                self.schedule_watch(ctx);
                self.layout(ctx);
                if saved_dirty || self.s.model.listing.is_none() {
                    self.request_refresh(ctx, false);
                }
            }
            ctx.changed(true);
        }
        crate::window::search::post_sync(ctx.hwnd);
    }
    pub(crate) fn accept_search(&mut self, ctx: &mut PaneContext<'_>, snapshot: Snapshot) -> bool {
        if snapshot.pane != self.s.id || !self.s.search.accepts(snapshot.generation) {
            return false;
        }
        if let Some(root) = snapshot.archive_root {
            let next = SearchScope::Folder(root.clone());
            if next != self.s.search.scope {
                self.s.navigation.current = root.clone();
                self.s.model.root = root;
                self.s.views.miller.show_search(&next);
                self.s.search.scope = next;
            }
        }
        let new_query = snapshot.text != self.s.search.text
            || self.s.search.painted_generation != snapshot.generation;
        let anchor = SearchAnchor::capture(&self.s.model, self.s.views.active(), self.s.views.mode);
        let remap = self
            .s
            .model
            .set_search_rows(snapshot.rows, snapshot.order, new_query);
        self.s.search.snapshots_received += 1;
        self.s.search.rows_applied += u64::from(remap.is_some());
        if let Some(remap) = &remap {
            if remap.same_corpus() {
                self.s
                    .views
                    .active_mut()
                    .remap_search(&self.s.model, &|id| remap.row(id));
            } else {
                self.s.views.active_mut().refresh(&self.s.model);
            }
            if !new_query {
                anchor.restore(&self.s.model, self.s.views.active_mut(), ctx.g.dpi());
            }
        }
        self.s.search.source = snapshot.source;
        self.s.search.entries = snapshot.entries;
        self.s.search.distinct = snapshot.distinct;
        self.s.search.capped = snapshot.capped;
        self.s.search.done = snapshot.done;
        if let Some(notice) = snapshot.index_notice {
            self.s.search.status = notice.status_text(self.s.model.strings);
        } else {
            self.s.search.status = self.s.model.strings.search_status(
                snapshot.done,
                snapshot.total,
                snapshot.folders,
                snapshot.capped,
            );
            if snapshot.total > 10_000 && snapshot.done {
                self.s.search.status = self.s.model.strings.search_limited(snapshot.total);
            }
            if snapshot.capped {
                self.s
                    .search
                    .status
                    .push_str(self.s.model.strings.search_corpus_cap());
            }
            if snapshot.is_incomplete {
                self.s
                    .search
                    .status
                    .push_str(self.s.model.strings.search_incomplete());
            }
        }
        if let Some(message) = &snapshot.error {
            error(ctx.diag, message);
            let message = snapshot.archive_error.map_or(message.as_str(), |kind| {
                self.s.model.strings.folder_error(kind)
            });
            self.s.search.status.push_str(&format!(" ({message})"));
        }
        if self.s.search.focus_first {
            self.search_focus_list(ctx);
        }
        if let Some(old) = remap.and_then(|r| r.old) {
            self.w.search.recycle(old);
        }
        ctx.changed(true);
        true
    }
    pub(crate) fn search_focus_list(&mut self, ctx: &mut PaneContext<'_>) {
        if self.in_bin() {
            self.s.recycle.move_key(0x24, false, false);
            self.s.recycle.space(false);
            ctx.ui.input.focus(&ctx.ui.tree, Some(ctx.ui.content), true);
            ctx.changed(true);
            return;
        }
        self.s.search.focus_first = self.s.model.indices.is_empty() && !self.s.search.done;
        if let Some(&id) = self.s.model.indices.first() {
            self.s
                .model
                .selection
                .click(&self.s.model.indices, id, false, false);
        }
        ctx.ui.input.focus(&ctx.ui.tree, Some(ctx.ui.content), true);
        self.ensure_focus_visible();
        ctx.changed(true);
    }
    pub(crate) fn open_search_result(&mut self, ctx: &mut PaneContext<'_>, id: u32) -> bool {
        if !self.s.search.active() {
            return false;
        }
        crate::window::search::post_blur(ctx.hwnd);
        let target = self
            .s
            .model
            .entry(id)
            .map(|e| (e.is_dir(), e.name_string()))
            .zip(self.s.model.path_of(id));
        if let Some(((directory, name), path)) = target {
            if directory {
                self.record_search_pick(&path);
                self.cancel_search(ctx, true);
                self.request_folder(ctx, path, None);
            } else {
                self.open_file(ctx, name, path);
            }
        }
        true
    }
}
impl Drop for State {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

#[cfg(test)]
mod whole_computer_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn saved_filters_only_restart_searches_that_use_an_old_or_new_name() {
        let mut state = State::default();
        let filters = Arc::new(SavedFilters::new([("tz", "ext:pdf")]));
        state.text = "doc:tz:report".into();
        assert!(!state.replace_filters(filters.clone()));
        state.text = "tz:report".into();
        assert!(!state.replace_filters(filters.clone()));
        assert!(state.replace_filters(Arc::default()));
        assert!(state.replace_filters(filters));
        let changed = Arc::new(SavedFilters::new([("tz", "content:one")]));
        assert!(state.replace_filters(changed));
        state.text = "report".into();
        assert!(!state.replace_filters(Arc::default()));
    }

    #[test]
    fn after_a_change_of_filters_only_the_active_pane_searches_at_once() {
        let filters = |condition| Arc::new(SavedFilters::new([("tz", condition)]));
        let mut state = State::default();
        state.text = "tz:report".into();
        assert!(state.follow_filters(filters("ext:pdf"), true));
        assert!(!state.take_outdated());

        assert!(!state.follow_filters(filters("ext:dwg"), false));
        assert!(!state.follow_filters(filters("ext:dxf"), false));
        assert!(state.take_outdated());
        assert!(!state.take_outdated());
    }

    #[test]
    fn revalidate_tab_keeps_completed_search_results() {
        with_pane(|owned, ctx| {
            let mut pane = owned.as_pane();
            start_tab_search(&mut pane, ctx);
            pane.s.search.done = true;
            let run = pane.s.search.run;
            pane.w.search.cancel(pane.s.id);

            pane.revalidate_tab(ctx);
            assert!(pane.s.navigation.loading.is_none());
            assert_eq!(pane.s.search.run, run);
            assert_eq!(pane.s.model.indices.len(), 2);
        });
    }

    #[test]
    fn revalidate_tab_restarts_an_interrupted_search() {
        with_pane(|owned, ctx| {
            let mut pane = owned.as_pane();
            start_tab_search(&mut pane, ctx);
            let run = pane.s.search.run;
            pane.w.search.cancel(pane.s.id);

            pane.revalidate_tab(ctx);
            assert_ne!(pane.s.search.run, run);
            assert!(pane.s.navigation.loading.is_none());
        });
    }

    #[test]
    fn revalidate_tab_does_not_repeat_a_search_restarted_for_changed_filters() {
        with_pane(|owned, ctx| {
            let mut pane = owned.as_pane();
            start_tab_search(&mut pane, ctx);
            let old_run = pane.s.search.run;
            pane.s.search.is_outdated = true;
            pane.search_again_if_outdated(ctx);
            let run = pane.s.search.run;
            assert_ne!(run, old_run);
            // The test has no settings store, so submit cannot register the new run.
            pane.w.search.active = Some((pane.s.id, run, pane.s.search.token.clone()));

            pane.revalidate_tab(ctx);
            assert_eq!(pane.s.search.run, run);
            assert!(pane.s.navigation.loading.is_none());
        });
    }

    #[test]
    fn revalidate_tab_refreshes_a_folder_without_a_search() {
        with_pane(|owned, ctx| {
            let mut pane = owned.as_pane();
            pane.revalidate_tab(ctx);
            assert_eq!(
                pane.s.navigation.pending_kind(),
                Some(navigation::NavigationKind::Refresh)
            );
        });
    }

    fn start_tab_search(pane: &mut Pane<'_>, ctx: &mut PaneContext<'_>) {
        pane.s.navigation.current = r"D:\work".into();
        pane.search_text(ctx, "report", false, Instant::now());
        assert!(pane.s.search.active());
        let rows = prepared(vec![0, 1]);
        pane.s
            .model
            .set_search_rows(rows.clone(), rows.order.clone(), true);
        pane.w.search.active = Some((pane.s.id, pane.s.search.run, pane.s.search.token.clone()));
    }

    #[test]
    fn reported_folder_is_empty_while_search_results_are_active() {
        let mut p =
            super::super::current_folder_tests::pane(crate::views::ViewMode::Details, false);
        p.s.search.save_once(
            &mut p.s.model,
            &mut p.s.views,
            &p.s.navigation.current,
            p.s.location,
            super::FolderModel::new(&crate::strings::EN),
            crate::views::Views::new(crate::views::ViewMode::Details, &crate::strings::EN),
        );
        assert!(p.s.search.active());
        assert!(p.as_pane().reported_folder_path().as_os_str().is_empty());
        let current = p.s.navigation.current.clone();
        assert!(!current.as_os_str().is_empty());
        assert_eq!(p.as_pane().folder_for_commands(), current);
    }

    #[test]
    fn search_location_header_resets_scroll_and_reselecting_name_leaves_location_order() {
        use crate::views::details::columns::Column;
        use oriel_fs::SortColumn;

        with_pane(|p, ctx| {
            let listing = p.s.model.listing.as_ref().unwrap().clone();
            let count = listing.entries.len();
            let path = p.s.navigation.current.clone();
            p.s.search.save_once(
                &mut p.s.model,
                &mut p.s.views,
                &path,
                p.s.location,
                FolderModel::new(&crate::strings::EN),
                crate::views::Views::new(ViewMode::Details, &crate::strings::EN),
            );
            let locations: Vec<_> = (0..count)
                .map(|i| format!("D:/synthetic/{:03}", count - i))
                .collect();
            let paths = locations
                .iter()
                .map(|dir| PathBuf::from(dir).join("file"))
                .collect();
            p.s.model
                .set_search_snapshot(listing, paths, locations, true, None);
            let mut pane = p.as_pane();
            pane.layout(ctx);
            pane.s.views.details.set_scroll(&pane.s.model, 300.);
            assert!(pane.s.views.details.scroll() > 0.);

            let body = pane.s.views.details.body();
            let prefs = pane.s.views.details.prefs();
            let mut columns = prefs.borrow().prefs.clone();
            columns.search_results = true;
            let layout = columns.layout(body[2] - body[0], 96, pane.s.metrics.row);
            let point = POINT {
                x: (body[0] + layout.start(Column::Location) + 20.) as i32,
                y: (body[1] - pane.s.metrics.row / 2.) as i32,
            };
            pane.pointer_down(ctx, point, 0, false);
            pane.pointer_up(ctx, point);
            assert_eq!(pane.s.model.search_location_desc, Some(false));
            assert_eq!(pane.s.views.details.scroll(), 0.);
            assert_eq!(pane.s.model.selection.focus, Some((count - 1) as u32));

            pane.s.views.details.set_scroll(&pane.s.model, 300.);
            let order = pane.s.model.effective_order();
            assert_eq!(order.column, SortColumn::Name);
            pane.apply_user_sort(ctx, super::super::view_ops::UserSort::Order(order));
            assert!(pane.s.model.search_location_desc.is_none());
            assert_eq!(pane.s.views.details.scroll(), 0.);
            assert_eq!(pane.s.model.selection.focus, Some(0));
        });
    }
    use super::*;
    use crate::views::{View, ViewMode};
    use crate::window::marquee_tests::with_pane;
    fn listing(names: &[&str]) -> Arc<oriel_fs::FolderListing> {
        Arc::new(oriel_fs::FolderListing {
            entries: names
                .iter()
                .map(|name| oriel_fs::Entry::new(name.encode_utf16().collect(), 0, 0, 0).unwrap())
                .collect(),
            directory_mtime: 0,
            timings: Default::default(),
        })
    }
    fn prepared(ids: Vec<u32>) -> Arc<model::SearchRows> {
        let names: Vec<_> = ids
            .iter()
            .map(|id| format!("report_{id:05}_预算.log"))
            .collect();
        model::SearchRows::paged(1, ids, false, move |i| {
            let name = &names[i];
            let entry = oriel_fs::Entry::new(name.encode_utf16().collect(), 0, 0, 0).unwrap();
            (
                entry,
                PathBuf::from(r"D:\root\src\ui").join(name),
                r"src\ui".into(),
            )
        })
    }
    #[test]
    fn streaming_keeps_focus_screen_position_cached_cells_and_scroll_animation() {
        let engine = oriel_render::TextEngine::new().unwrap();
        for dpi in [96, 144, 192] {
            let mut model = FolderModel::new(&crate::strings::EN);
            let rows = prepared((0..10_000).collect());
            model.set_search_rows(rows.clone(), rows.order.clone(), true);
            model.selection.click(&model.indices, 0, false, false);
            let mut view = crate::views::details::Details::new();
            view.layout(&model, [0.0, 0.0, 1000.0, 600.0], dpi, Default::default());
            for _ in 0..150 {
                view.key_move(&mut model, selection::Move::Down, false, false);
            }
            view.wheel(&model, -120, false, 3, 0.0);
            view.tick(40.0);
            view.prepare(&model, &engine, &|_| "date".into(), ",")
                .unwrap();
            let scale = dpi as f32 / 96.0;
            let before = view
                .cell_rect(&model, model.focus_position().unwrap())
                .unwrap()[1]
                - view.scroll() * scale;
            let remaining = view.y.target - view.y.position;
            assert!(remaining > 0.0);
            let anchor = SearchAnchor::capture(&model, &view, ViewMode::Details);
            // 520 better-ranked identities arrive above the held-key focus.
            let rows = prepared((10_000..10_520).chain(0..9480).collect());
            let remap = model
                .set_search_rows(rows.clone(), rows.order.clone(), false)
                .unwrap();
            view.remap_search(&model, &|id| remap.row(id));
            anchor.restore(&model, &mut view, dpi as f32);
            assert_eq!(model.focus_position(), Some(670));
            assert!(model.paged_search().is_some());
            assert_eq!(model.search_key(670), Some((1, 150)));
            assert_eq!(model.search_location(670).unwrap(), r"src\ui");
            assert!(model
                .entry(670)
                .unwrap()
                .name_string()
                .starts_with("report_00150_"));
            let after = view.cell_rect(&model, 670).unwrap()[1] - view.scroll() * scale;
            assert!((after - before).abs() < 0.01, "focus jumped at {dpi} DPI");
            assert!(
                (view.y.target - view.y.position - remaining).abs() < 0.01,
                "scroll animation lost"
            );
            view.prepare(&model, &engine, &|_| "date".into(), ",")
                .unwrap();
            assert_eq!(
                view.layouts_created(),
                0,
                "unchanged visible text must be reused"
            );
            for _ in 0..150 {
                view.key_move(&mut model, selection::Move::Down, false, false);
            }
            assert_eq!(model.focus_position(), Some(820));
            assert_eq!(model.selection.selected.len(), 1);
        }
    }
    #[test]
    fn unchanged_top_k_is_progress_only_without_model_or_asset_invalidation() {
        let mut model = FolderModel::new(&crate::strings::EN);
        let rows = prepared((0..10_000).collect());
        model.set_search_rows(rows.clone(), rows.order.clone(), true);
        let seen = (
            model.text_generation,
            model.icons.generation,
            model.thumbs.generation,
        );
        for _ in 0..100 {
            assert!(model
                .set_search_rows(rows.clone(), rows.order.clone(), false)
                .is_none());
        }
        assert_eq!(
            (
                model.text_generation,
                model.icons.generation,
                model.thumbs.generation
            ),
            seen
        );
    }
    #[test]
    fn streaming_group_boundaries_refresh_when_row_and_group_counts_are_equal() {
        let mut model = FolderModel::new(&crate::strings::EN);
        let rows = model::SearchRows::new(
            1,
            vec![1, 2, 3],
            listing(&["a1", "b1", "b2"]),
            vec![
                PathBuf::from("a1"),
                PathBuf::from("b1"),
                PathBuf::from("b2"),
            ],
            vec![String::new(); 3],
        );
        model.set_search_rows(rows.clone(), rows.order.clone(), true);
        model.set_group_by(group::GroupBy::Name);
        let mut view = crate::views::details::Details::new();
        view.layout(&model, [0.0, 0.0, 1000.0, 600.0], 96, Default::default());
        assert!(matches!(
            view.row_kind(2),
            crate::views::details::RowKind::Header(1)
        ));
        let rows = model::SearchRows::new(
            1,
            vec![1, 4, 2],
            listing(&["a1", "a2", "b1"]),
            vec![
                PathBuf::from("a1"),
                PathBuf::from("a2"),
                PathBuf::from("b1"),
            ],
            vec![String::new(); 3],
        );
        let remap = model
            .set_search_rows(rows.clone(), rows.order.clone(), false)
            .unwrap();
        view.remap_search(&model, &|id| remap.row(id));
        assert!(matches!(
            view.row_kind(2),
            crate::views::details::RowKind::Item(1)
        ));
        assert!(matches!(
            view.row_kind(3),
            crate::views::details::RowKind::Header(1)
        ));
    }
    #[test]
    #[ignore = "release headless 10000-row streaming apply measurement"]
    fn streaming_apply_bench() {
        let mut model = FolderModel::new(&crate::strings::EN);
        let mut times = Vec::new();
        for frame in 0..121 {
            let ids: Vec<_> = (0..10_000).map(|i| (i + frame * 13) % 11_000).collect();
            let rows = prepared(ids);
            let order = rows.order.clone();
            let started = Instant::now();
            let remap = model.set_search_rows(rows, order, frame == 0);
            if frame != 0 {
                times.push(started.elapsed().as_secs_f64() * 1000.0);
            }
            // The real pane returns this owned payload to the search owner.
            drop(remap);
            if frame == 0 {
                model.selection.click(&model.indices, 500, false, false);
            }
        }
        times.sort_by(f64::total_cmp);
        println!(
            "APPLY rows=10000 samples={} p50_ms={:.4} p99_ms={:.4} max_ms={:.4}",
            times.len(),
            times[times.len() / 2],
            times[times.len() * 99 / 100],
            times[times.len() - 1]
        );
    }
    #[test]
    fn replacing_search_preserves_original_columns_selection_and_path_and_drops_stale() {
        let mut state = State::default();
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = PathBuf::from("D:\\before");
        model.set_listing(listing(&["selected.txt"]));
        model.selection.click(&model.indices, 0, false, false);
        let original_selection = model.selection.clone();
        let mut views = Views::new(ViewMode::MillerColumns, model.strings);
        views
            .miller
            .show_search(&SearchScope::Folder(model.root.clone()));
        let path = model.root.clone();
        state.save_once(
            &mut model,
            &mut views,
            &path,
            special::Location::Folder,
            FolderModel::new(&crate::strings::EN),
            Views::new(ViewMode::MillerColumns, &crate::strings::EN),
        );
        state.generation = 42;
        assert!(state.accepts(42));
        assert!(!state.accepts(41));
        state.relocate_saved(Path::new("D:\\before"), Path::new("D:\\after"));
        state.save_once(
            &mut model,
            &mut views,
            Path::new("D:\\replacement"),
            special::Location::Folder,
            FolderModel::new(&crate::strings::EN),
            Views::new(ViewMode::Details, &crate::strings::EN),
        );
        let saved = state.saved.take().unwrap();
        assert_eq!(saved.path, PathBuf::from("D:\\after"));
        assert_eq!(saved.model.selection, original_selection);
        assert_eq!(saved.views.miller.path(0), Some(Path::new("D:\\after")));
        assert!(!state.accepts(42));
    }
    #[test]
    fn same_leaf_names_keep_path_identity_location_sort_and_selection_while_streaming() {
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = PathBuf::from("D:\\root");
        let a = PathBuf::from("D:\\root\\a\\report.pdf");
        let b = PathBuf::from("D:\\root\\b\\report.pdf");
        model.set_search_snapshot(
            listing(&["report.pdf", "report.pdf"]),
            vec![a.clone(), b.clone()],
            vec!["a".into(), "b".into()],
            true,
            Some((1, vec![10, 20])),
        );
        model.selection.click(&model.indices, 1, false, false);
        let generation = model.listing_generation;
        model.set_search_snapshot(
            listing(&["report.pdf", "report.pdf"]),
            vec![b.clone(), a.clone()],
            vec!["b".into(), "a".into()],
            false,
            Some((1, vec![20, 10])),
        );
        assert_eq!(model.selection.focus, Some(0));
        assert_eq!(model.selection.anchor, Some(0));
        assert!(model.selection.selected.contains(&0));
        assert_eq!(model.path_of(0), Some(b));
        assert_eq!(model.listing_generation, generation);
        assert_eq!(model.search_locations[0], "b");
        model.search_location_desc = Some(false);
        model.search_relevance = false;
        model.resort();
        assert_eq!(model.indices, [1, 0]);
        model.set_search_snapshot(
            listing(&["report.pdf"]),
            vec![a],
            vec!["a".into()],
            true,
            None,
        );
        assert!(model.selection.selected.is_empty());
        assert_eq!(model.search_location_desc, None);
    }
    #[test]
    fn new_corpus_does_not_reuse_other_paths_with_the_same_entry_ids() {
        let mut model = FolderModel::new(&crate::strings::EN);
        let a = PathBuf::from("D:\\root\\a\\report.pdf");
        let b = PathBuf::from("D:\\root\\b\\report.pdf");
        model.set_search_snapshot(
            listing(&["report.pdf", "report.pdf"]),
            vec![a.clone(), b],
            vec!["a".into(), "b".into()],
            true,
            Some((1, vec![10, 20])),
        );
        model.selection.click(&model.indices, 1, false, false);
        model.set_search_snapshot(
            listing(&["report.pdf", "report.pdf"]),
            vec![a, PathBuf::from("d:\\ROOT\\B\\REPORT.pdf")],
            vec!["a".into(), "b".into()],
            true,
            Some((2, vec![20, 10])),
        );
        assert_eq!(model.selection.focus, Some(1));
        assert!(model.selection.selected.contains(&1));
    }
    #[test]
    fn nested_archive_root_search_keeps_the_path_for_the_worker() {
        let current = Path::new(r"archive://D:\outer.zip/sub/inner.7z/dir.zip/x");
        for from_root in [false, true] {
            assert_eq!(
                root_for(current, None, from_root, true).as_deref(),
                Some(current)
            );
        }
    }
    #[test]
    fn roots_are_current_or_first_local_column_only() {
        let current = Path::new("D:\\work\\src");
        let first = Path::new("D:\\");
        assert_eq!(
            root_for(current, Some(first), false, true).as_deref(),
            Some(current)
        );
        assert_eq!(
            root_for(current, Some(first), true, true).as_deref(),
            Some(first)
        );
        for path in [
            "",
            "PC",
            "home://",
            "log://",
            "archive.zip::folder",
            "ftp://host",
            "\\\\server\\share",
        ] {
            assert!(root_for(Path::new(path), None, false, true).is_none());
        }
        assert!(root_for(current, None, false, false).is_none());
    }
}

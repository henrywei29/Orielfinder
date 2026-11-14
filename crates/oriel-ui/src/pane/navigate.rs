//! Nonblocking folder commands and deferred native path display updates.
use super::*;
use crate::pane::navigation::{address_input, NavigationKind};
use oriel_fs::{FolderListing, LoadOptions};
use std::{os::windows::ffi::OsStringExt, path::PathBuf};
pub(crate) const WM_PATH_DISPLAY: u32 = WM_APP + 10;

#[derive(Debug, PartialEq, Eq)]
enum InputTarget {
    Special(special::Location),
    Folder(PathBuf),
}
fn input_target(
    input: &str,
    current: &std::path::Path,
) -> Result<InputTarget, oriel_fs::PathError> {
    if let Some(location) = oriel_core::location::parse_address(input) {
        Ok(InputTarget::Special(location.into()))
    } else {
        address_input(input, current).map(InputTarget::Folder)
    }
}

impl Pane {
    pub(crate) fn prepare_navigation(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(text) = &*ctx.text {
            if let Err(e) = self.address.prepare_location(
                text,
                &self.navigation.current,
                ctx.ui,
                ctx.first_frame,
                browse::strings(),
                self.location,
            ) {
                error(ctx.diag, &format!("navigation text: {e}"));
            }
        }
    }
    pub(crate) fn hide_tooltip(&mut self, ctx: &mut PaneContext<'_>) {
        self.address.tooltip_visible = false;
        // SAFETY: own one-shot timer, no retained callback or synchronous dispatch.
        platform::kill_timer(ctx.hwnd, TIMER_TOOLTIP);
    }
    pub(crate) fn navigation_hover(
        &mut self,
        ctx: &mut PaneContext<'_>,
        hit: Option<crate::tree::ElementId>,
        point: POINT,
    ) {
        if ctx.ui.input.hovered != hit {
            self.hide_tooltip(ctx);
            if hit.is_some_and(|id| {
                [ctx.ui.back, ctx.ui.forward, ctx.ui.up, ctx.ui.refresh].contains(&id)
            }) {
                // SAFETY: unique one-shot hover timer; killed by its handler.
                platform::set_timer(ctx.hwnd, TIMER_TOOLTIP, 500);
            }
        }
        let scale = ctx.g.dpi() / 96.0;
        let hovered = if hit == Some(ctx.ui.path) && ctx.ui.input.focused != Some(ctx.ui.path) {
            match self
                .address
                .hit(point.x as f32 / scale, point.y as f32 / scale)
            {
                crate::pane::address::Hit::Segment(i) => Some(i),
                _ => None,
            }
        } else {
            None
        };
        if self.address.hovered != hovered {
            self.address.hovered = hovered;
            *ctx.dirty = true;
        }
    }
    pub(crate) fn navigate_input(&mut self, ctx: &mut PaneContext<'_>, input: &str) -> bool {
        match input_target(input, &self.navigation.current) {
            Ok(InputTarget::Special(location)) => {
                self.enter_special(ctx, location);
                true
            }
            Ok(InputTarget::Folder(path)) => {
                self.request_folder(ctx, path, None);
                true
            }
            Err(e) => {
                self.shell.message = Some(browse::strings().folder_failed(input, &e.to_string()));
                *ctx.dirty = true;
                false
            }
        }
    }
    pub(crate) fn request_folder(
        &mut self,
        ctx: &mut PaneContext<'_>,
        path: PathBuf,
        child: Option<Vec<u16>>,
    ) {
        self.finish_rename(ctx, false, false);
        self.clear_rename_error(ctx);
        // Address bar / breadcrumb / typed-path navigation leaves the log page.
        self.close_action_log(ctx);
        self.leave_special(ctx);
        self.cancel_miller_open(ctx);
        if !self.navigation.begin(path.clone(), child) {
            return;
        }
        self.miller.open = None;
        self.load_requested(ctx, path, false);
    }
    pub(crate) fn history_step(&mut self, ctx: &mut PaneContext<'_>, kind: NavigationKind) {
        self.finish_rename(ctx, false, false);
        self.clear_rename_error(ctx);
        self.cancel_miller_open(ctx);
        if self.navigation.step(kind) {
            self.miller.open = None;
            if let Some(path) = self.navigation.loading.clone() {
                self.load_requested(ctx, path, false);
            }
        }
    }
    pub(crate) fn refresh(&mut self, ctx: &mut PaneContext<'_>) {
        self.finish_rename(ctx, false, false);
        self.clear_rename_error(ctx);
        if let Some(watcher) = &self.watch_current() {
            if let Err(e) = watcher.explicit_refresh() {
                error(ctx.diag, &format!("watcher refresh: {e}"));
            }
        }
        self.invalidate_folder_sizes();
        self.request_refresh(ctx, true);
    }
    pub(crate) fn request_refresh(&mut self, ctx: &mut PaneContext<'_>, explicit: bool) {
        if self.model.listing.is_none() && !self.model.load_error {
            return;
        }
        if explicit && self.in_miller() {
            self.views.miller.invalidate_columns();
            self.miller.work.invalidate_counts();
        }
        self.cancel_miller_open(ctx);
        self.miller.open = None;
        self.watch.pending = false;
        let path = self.navigation.current.clone();
        self.navigation
            .request(path.clone(), NavigationKind::Refresh, None);
        record(
            ctx.diag,
            "folder_refresh_requested",
            &[("explicit", if explicit { "true" } else { "false" })],
        );
        self.load_requested(ctx, path, true);
    }
    pub(super) fn load_requested(
        &mut self,
        ctx: &mut PaneContext<'_>,
        path: PathBuf,
        force_refresh: bool,
    ) {
        if self.navigation.pending_kind() != Some(NavigationKind::Refresh) {
            self.stop_watch(ctx, false);
            self.watch.abandoned = None;
            self.model.typeahead.clear();
            self.model.icons.new_listing();
        }
        self.start_loading(ctx);
        self.load.fallback = None;
        let options = LoadOptions {
            show_hidden: true,
            sort: self.model.order,
        };
        match self
            .load
            .loader
            .request(path.clone(), options, force_refresh)
        {
            Ok(ticket) => {
                self.load.generation = ticket.generation;
                record(
                    ctx.diag,
                    "folder_load_requested",
                    &[("generation", &ticket.generation.to_string())],
                );
                if let Some(listing) = ticket.immediate {
                    self.accept_listing(ctx, path, listing, true);
                }
            }
            Err(e) => {
                self.load.generation = 0;
                self.accept_error(ctx, path, oriel_fs::FsError::from_win32(1, false));
                error(ctx.diag, &format!("folder request: {e}"));
                *ctx.dirty = true;
                self.post_path_display(ctx);
            }
        }
    }
    /// Saves the outgoing history entry's focus and scroll (active view's axis).
    fn save_view_state(&mut self) {
        let scroll = self.views.active().scroll();
        self.navigation.save_view(self.model.view_state(scroll));
    }
    pub(crate) fn accept_listing(
        &mut self,
        ctx: &mut PaneContext<'_>,
        path: PathBuf,
        listing: Arc<FolderListing>,
        from_cache: bool,
    ) {
        if self.navigation.pending_kind() != Some(NavigationKind::Refresh) {
            self.save_view_state();
        }
        let old_parent = self.navigation.current.clone();
        let Some(commit) = self.navigation.commit(path.clone()) else {
            return;
        };
        self.shell.message = None;
        self.finish_loading(ctx);
        let miller = self.in_miller();
        if miller {
            self.finish_marquee(ctx);
        }
        let opening = self.miller.open.take();
        if miller && commit.kind != NavigationKind::Refresh {
            self.views
                .miller
                .take_current_model(&old_parent, &mut self.model);
        }
        let downloads = super::known::downloads();
        self.model.root = path.clone();
        if commit.kind == NavigationKind::Refresh && self.model.listing.is_some() {
            self.model.set_downloads(&path, downloads);
            let report = self.model.sync_listing(listing, &old_parent, &path);
            // Expanded folders stay expanded and reload (03 §9).
            self.reload_tree(ctx);
            record(
                ctx.diag,
                "list_synced",
                &[
                    ("entries", &report.entries.to_string()),
                    ("added", &report.added.to_string()),
                    ("removed", &report.removed.to_string()),
                    ("renamed", &report.renamed.to_string()),
                    ("selected", &self.model.selection.selected.len().to_string()),
                ],
            );
        } else {
            self.request_disk(ctx, path.clone());
            self.sizes.cancel();
            self.model.mark_downloads(&path, downloads);
            self.model.set_listing(listing);
            self.reset_tree(ctx);
            let up = self.navigation.can_up();
            self.views.list.set_up(&self.model, up);
            if miller {
                self.show_miller_path(
                    opening.as_ref().map(|o| o.parent.as_path()),
                    opening.as_ref().is_none_or(|o| o.focus_child),
                    opening.as_ref().is_some_and(|o| o.keep_suffix),
                );
                if self.views.miller.animating() {
                    platform::set_timer(ctx.hwnd, browse::TIMER_SCROLL, 10);
                }
            }
            if matches!(commit.kind, NavigationKind::Back | NavigationKind::Forward) {
                let scroll = if self.model.restore_focus(&commit.view) {
                    commit.view.scroll_y
                } else {
                    0.0
                };
                let model = &self.model;
                self.views.active_mut().set_scroll(model, scroll);
            }
        }
        if miller && commit.kind == NavigationKind::Refresh {
            self.views.miller.mark_current_loaded();
            if self
                .views
                .miller
                .path(self.views.miller.current_index())
                .is_none_or(|p| {
                    crate::pane::navigation::key(p) != crate::pane::navigation::key(&path)
                })
            {
                self.show_miller_path(None, true, false);
            }
            self.views.miller.clear_current_counts();
            self.views.miller.refresh_path(&self.model);
        }
        if commit.kind != NavigationKind::Refresh {
            self.list_utf16 = Default::default();
        }
        self.nav_accepted(ctx, from_cache);
        #[cfg(not(feature = "release"))]
        self.apply_test_hook(ctx);
        if let Some(child) = commit.child {
            if let Some(listing) = &self.model.listing {
                if let Some(id) = crate::pane::navigation::parent_focus_child(
                    listing,
                    &self.model.indices,
                    &child,
                ) {
                    self.model
                        .selection
                        .click(&self.model.indices, id, false, false);
                    self.views.active_mut().selection_changed();
                    self.ensure_focus_visible();
                }
            }
        }
        record(
            ctx.diag,
            "list_data_ready",
            &[
                ("entries", &self.model.indices.len().to_string()),
                ("generation", &self.load.generation.to_string()),
            ],
        );
        *ctx.dirty = true;
        self.sync_navigation_buttons(ctx);
        self.post_path_display(ctx);
        if self.first_list_frame {
            self.schedule_watch(ctx);
        }
        if std::mem::take(&mut self.watch.pending) {
            self.request_refresh(ctx, false);
        }
    }
    pub(crate) fn accept_error(
        &mut self,
        ctx: &mut PaneContext<'_>,
        path: PathBuf,
        e: oriel_fs::FsError,
    ) {
        if self.navigation.pending_kind() != Some(NavigationKind::Refresh) {
            self.save_view_state();
        }
        let old_path = self.navigation.current.clone();
        self.finish_marquee(ctx);
        if self.navigation.commit(path).is_none() {
            return;
        }
        self.finish_loading(ctx);
        self.stop_watch(ctx, false);
        self.shell.message = None;
        self.shell.disk = None;
        let opening = self.miller.open.take();
        if self.in_miller() {
            self.views
                .miller
                .take_current_model(&old_path, &mut self.model);
        }
        self.model.set_folder_error(e.kind);
        if self.in_miller() {
            self.show_miller_path(
                opening.as_ref().map(|o| o.parent.as_path()),
                opening.as_ref().is_none_or(|o| o.focus_child),
                false,
            );
            if self.views.miller.animating() {
                platform::set_timer(ctx.hwnd, browse::TIMER_SCROLL, 10);
            }
        }
        #[cfg(not(feature = "release"))]
        self.apply_test_hook(ctx);
        record(
            ctx.diag,
            "folder_error_shown",
            &[("kind", &format!("{:?}", e.kind))],
        );
        self.sync_navigation_buttons(ctx);
        self.post_path_display(ctx);
        *ctx.dirty = true;
        self.nav_failed(ctx);
    }
    fn start_loading(&mut self, ctx: &mut PaneContext<'_>) {
        self.loading.request(
            self.navigation
                .pending_kind()
                .unwrap_or(NavigationKind::New),
            self.model.listing.is_some(),
            self.now_ms(ctx),
        );
        if std::mem::take(&mut self.model.panel.loading) {
            ctx.changed(true);
        }
        // SAFETY: own deadline timer; refresh of a shown listing cancels it so
        // rows stay visible and interactive, including after supersession.
        if self.loading.waiting() {
            platform::set_timer(ctx.hwnd, TIMER_LOADING, 150);
        } else {
            platform::kill_timer(ctx.hwnd, TIMER_LOADING);
        }
    }
    pub(crate) fn finish_loading(&mut self, ctx: &mut PaneContext<'_>) {
        self.loading.finish();
        self.model.panel.loading = false;
        // SAFETY: own animation/deadline timer only; no synchronous callbacks.
        platform::kill_timer(ctx.hwnd, TIMER_LOADING);
    }
    pub(crate) fn now_ms(&self, ctx: &mut PaneContext<'_>) -> u64 {
        ctx.diag
            .try_borrow()
            .map_or(0, |d| d.clock.elapsed().as_millis() as u64)
    }
    pub(crate) fn loading_tick(&mut self, ctx: &mut PaneContext<'_>) {
        if !self.loading.waiting() {
            return;
        }
        self.model.panel.loading = self.loading.visible(self.now_ms(ctx));
        self.model.panel.phase = self.now_ms(ctx) as f32 * 0.006;
        if self.model.panel.loading {
            // SAFETY: animation runs only while loading is actually displayed.
            platform::set_timer(ctx.hwnd, TIMER_LOADING, 20);
            ctx.changed(true);
        }
    }
    /// The known folders resolved after the first listing: apply the Downloads
    /// rule to the folder on screen.
    pub(crate) fn known_folders_ready(&mut self, ctx: &mut PaneContext<'_>) {
        if self.model.listing.is_some()
            && self
                .model
                .set_downloads(&self.navigation.current, super::known::downloads())
        {
            self.ensure_focus_visible();
            ctx.changed(true);
        }
    }
    pub(crate) fn open_row(&mut self, ctx: &mut PaneContext<'_>, id: u32) {
        if id >= crate::pane::tree::BASE {
            // Inline tree row (03 §9): its own folder, not the current one.
            let target = self
                .model
                .entry(id)
                .map(|e| (e.is_dir(), e.name_string()))
                .zip(self.model.path_of(id));
            if let Some(((folder, name), path)) = target {
                if folder {
                    self.request_folder(ctx, path, None);
                } else {
                    self.open_file(ctx, name, path);
                    *ctx.dirty = true;
                }
            }
            return;
        }
        let target = self
            .model
            .listing
            .as_ref()
            .and_then(|listing| listing.entries.get(id as usize))
            .map(|entry| {
                (
                    entry.is_dir(),
                    entry.name_string(),
                    self.navigation
                        .current
                        .join(std::ffi::OsString::from_wide(entry.name())),
                )
            });
        if let Some((folder, name, path)) = target {
            if folder {
                self.request_folder(ctx, path, None);
            } else {
                // Default app on an icon-service STA; errors reach the status bar.
                self.open_file(ctx, name, path);
                *ctx.dirty = true;
            }
        }
    }
    pub(crate) fn navigate_parent(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some((parent, child)) = self.navigation.parent_target() {
            self.request_folder(ctx, parent, Some(child));
        }
    }
    pub(crate) fn sync_navigation_buttons(&mut self, ctx: &mut PaneContext<'_>) {
        if self.location != special::Location::Folder {
            ctx.ui.set_navigation(false, false, false, true);
            return;
        }
        ctx.ui.set_navigation(
            self.navigation.can_back(),
            self.navigation.can_forward(),
            self.navigation.can_up(),
            self.model.listing.is_some() || self.model.load_error,
        );
    }
    pub(crate) fn post_path_display(&self, ctx: &mut PaneContext<'_>) {
        // SAFETY: payload-free deferred update; SetWindowText may re-enter and
        // must execute after the APP borrow is released.
        let _ = platform::post(ctx.hwnd, WM_PATH_DISPLAY);
    }
}

#[cfg(test)]
mod entry_tests {
    use super::*;
    #[test]
    fn address_router_recognizes_special_aliases_before_filesystem_resolution() {
        let current = std::path::Path::new("D:\\underneath");
        for input in ["::home::", "home", "主页", "This PC"] {
            assert_eq!(
                input_target(input, current).unwrap(),
                InputTarget::Special(special::Location::Home)
            );
        }
        for input in [
            "shell:RecycleBinFolder",
            "::{645FF040-5081-101B-9F08-00AA002F954E}",
            "回收站",
            "recycle bin",
        ] {
            assert_eq!(
                input_target(input, current).unwrap(),
                InputTarget::Special(special::Location::RecycleBin)
            );
        }
        assert_eq!(
            input_target("D:\\target", current).unwrap(),
            InputTarget::Folder("D:\\target".into())
        );
        assert_eq!(
            input_target("home\\child", current).unwrap(),
            InputTarget::Folder("D:\\underneath\\home\\child".into())
        );
    }
}

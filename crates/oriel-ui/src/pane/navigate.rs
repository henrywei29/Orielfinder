//! Nonblocking folder commands and deferred native path display updates.
use super::*;
use crate::pane::navigation::{address_input, HistoryStep, NavigationKind};
use oriel_fs::{FolderListing, LoadOptions};
use std::path::PathBuf;
impl PaneState {
    pub(crate) fn category(&self) -> Option<oriel_core::tags::FolderTagColor> {
        if self.location != special::Location::Folder || self.log_page.open || self.search.active()
        {
            return None;
        }
        oriel_core::tags::parse_label_uri(self.navigation.current.to_str()?)
    }

    /// The page lists files from many folders and is not a folder itself. So nothing can be
    /// created in it, pasted or dropped into it, and it has no terminal and no properties.
    pub(crate) fn has_no_folder(&self) -> bool {
        self.category().is_some() || self.search.is_whole_computer()
    }
}

pub(crate) const WM_PATH_DISPLAY: u32 = WM_APP + 10;

fn note_recent_visit(
    store: &oriel_core::settings::SettingsStore,
    path: &std::path::Path,
    kind: NavigationKind,
    has_listing: bool,
) -> Option<usize> {
    // A new or restored tab also starts with Refresh, before it has a listing.
    if kind == NavigationKind::Refresh && has_listing {
        return None;
    }
    let before = store.recent_items_generation();
    let count = store.note_recent_folder(path);
    if store.recent_items_generation() != before {
        crate::window::hub::recent_changed();
    }
    count
}

#[derive(Debug, PartialEq, Eq)]
enum InputTarget {
    Special(special::Location),
    Folder(PathBuf),
    Uri(String),
}
fn input_target(
    input: &str,
    current: &std::path::Path,
) -> Result<InputTarget, oriel_fs::PathError> {
    let input = input.trim().trim_matches('"').trim();
    if oriel_core::location::VirtualLocation::parse(input).is_some() {
        return Ok(InputTarget::Folder(input.into()));
    }
    if let Some(color) = oriel_core::tags::parse_label_uri(input) {
        return Ok(InputTarget::Folder(
            oriel_core::tags::label_uri(color).into(),
        ));
    }
    if let Some(location) = oriel_core::location::parse_address(input) {
        Ok(InputTarget::Special(location.into()))
    } else {
        if let Some((scheme, _)) = input.split_once(':') {
            if ["archive", "ftp", "ftps", "sftp", "devfake", "labels"]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s))
            {
                return Err(oriel_fs::PathError::InvalidSyntax);
            }
            if scheme.len() > 1
                && scheme.as_bytes()[0].is_ascii_alphabetic()
                && scheme
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
            {
                return Ok(InputTarget::Uri(input.into()));
            }
        }
        address_input(input, current).map(InputTarget::Folder)
    }
}

impl Pane<'_> {
    fn try_address_command(&mut self, ctx: &mut PaneContext<'_>, input: &str) -> bool {
        let current = self
            .s
            .location
            .address()
            .map(std::path::Path::new)
            .unwrap_or(&self.s.navigation.current);
        let Some(command) = super::address_command::classify_address_command(input, current) else {
            return false;
        };
        let origin = self.s.navigation.current.clone();
        let terminal = ctx
            .settings
            .string_value("DefaultTerminal")
            .map(str::to_owned);
        let result = ctx.nav_popup.address_command(
            self.w.window.clone(),
            self.s.id,
            origin,
            input.to_owned(),
            command,
            terminal,
        );
        if let Err(e) = result {
            error(ctx.diag, &format!("address command worker: {e}"));
            self.toast(
                ctx,
                self.s
                    .model
                    .strings
                    .t(oriel_core::catalogue::Key::Op_PathNotFoundShort),
                super::toast::ToastKind::Error,
                None,
            );
        }
        true
    }
    pub(crate) fn category(&self) -> Option<oriel_core::tags::FolderTagColor> {
        self.s.category()
    }
    pub(crate) fn refresh_category(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(c) = self
            .category()
            .filter(|_| self.s.navigation.loading.is_none())
        {
            self.s.category_seq += 1;
            crate::window::tags::request_category(ctx.hwnd, self.s.id, self.s.category_seq, c);
        }
    }
    pub(crate) fn prepare_navigation(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(text) = &*ctx.text {
            let title = self
                .s
                .search
                .active()
                .then(|| self.s.search.scope.search_title(self.s.model.strings))
                .or_else(|| {
                    self.category()
                        .map(|c| crate::window::tags::category_name(self.s.model.strings, c))
                });
            if let Err(err) = self.s.address.prepare_search_title(text, title) {
                error(ctx.diag, &format!("search title: {err}"));
            }
            if let Err(e) = self.s.address.prepare_location(
                text,
                &self.s.navigation.current,
                ctx.ui,
                ctx.first_frame,
                browse::strings(),
                self.s.location,
            ) {
                error(ctx.diag, &format!("navigation text: {e}"));
            }
        }
    }
    pub(crate) fn hide_tooltip(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.home_page.hover.tip_pending = false;
        ctx.changed(self.s.home_page.hover.path_tip.take().is_some());
        ctx.changed(self.w.ops.panel.hide_tip());
        self.s.cloud_tip = None;
        self.s.address.tooltip_visible = false;
        // SAFETY: own one-shot timer, no retained callback or synchronous dispatch.
        platform::kill_timer(ctx.hwnd, TIMER_TOOLTIP);
        platform::kill_timer(ctx.hwnd, crate::window::nav_popup::TIMER_TOOLTIP);
    }
    pub(crate) fn navigation_hover(
        &mut self,
        ctx: &mut PaneContext<'_>,
        hit: Option<crate::tree::ElementId>,
        point: POINT,
    ) {
        let hit_changed = ctx.ui.input.hovered != hit;
        if hit_changed {
            self.hide_tooltip(ctx);
        }
        let scale = ctx.g.dpi() / 96.0;
        let hovered = if hit == Some(ctx.ui.path) && ctx.ui.input.focused != Some(ctx.ui.path) {
            self.s
                .address
                .hover_piece(point.x as f32 / scale, point.y as f32 / scale)
        } else {
            None
        };
        if self.s.address.hovered != hovered {
            self.hide_tooltip(ctx);
            self.s.address.hovered = hovered;
            if hovered.is_some() {
                platform::set_timer(
                    ctx.hwnd,
                    crate::window::nav_popup::TIMER_TOOLTIP,
                    crate::window::tooltip::DELAY_MS,
                );
            }
            *ctx.dirty = true;
        }
        if hit_changed && hovered.is_none() {
            let bank = ctx.ui.current();
            if hit.is_some_and(|id| {
                bank.nav().contains(&id)
                    || bank.copy == Some(id)
                    || bank.header.is_some_and(|h| h.copy == id)
                    || bank
                        .multi
                        .is_some_and(|h| [h.grip, h.view, h.close, bank.path].contains(&id))
            }) {
                platform::set_timer(ctx.hwnd, TIMER_TOOLTIP, crate::window::tooltip::DELAY_MS);
            }
        }
    }
    pub(crate) fn submit_path(&mut self, ctx: &mut PaneContext<'_>, input: &str) -> bool {
        let address = input.trim().trim_matches('"').trim();
        if address.contains("://")
            && crate::window::remote::request_address(ctx.hwnd, self.s, address.as_ref())
        {
            self.s.address.clear_error();
            return true;
        }
        if self.try_address_command(ctx, input) {
            return true;
        }
        let bank = ctx.ui.current();
        if bank.multi.is_none() && bank.header.is_none() {
            return self.navigate_input(ctx, input);
        }
        let input = input.trim().trim_matches('"').trim();
        if input.is_empty() {
            return false;
        }
        self.s.address.clear_error();
        let target = if bank.multi.is_some() && oriel_core::location::parse_address(input).is_some()
        {
            address_input(input, &self.s.navigation.current).map(InputTarget::Folder)
        } else {
            input_target(input, &self.s.navigation.current)
        };
        match target {
            Ok(InputTarget::Uri(uri)) => self.open_file(ctx, String::new(), uri.into()),
            Ok(InputTarget::Special(location)) => self.enter_special(ctx, location),
            Ok(InputTarget::Folder(path)) => {
                self.s.address.pending_path = Some(path.clone());
                self.request_folder(ctx, path, None);
                if self.s.address.pending_path != self.s.navigation.loading {
                    self.s.address.pending_path = None;
                }
            }
            Err(_) => self.show_path_error(ctx, input),
        }
        true
    }

    fn show_path_error(&mut self, ctx: &mut PaneContext<'_>, path: &str) {
        self.s
            .address
            .set_error(self.s.model.strings.pane_path_error(path));
        record(
            ctx.diag,
            "multi_path_error",
            &[
                ("pane", &self.s.id.0.to_string()),
                ("path", if path.contains("://") { "<URI>" } else { path }),
            ],
        );
        ctx.changed(true);
    }
    pub(crate) fn navigate_input(&mut self, ctx: &mut PaneContext<'_>, input: &str) -> bool {
        match input_target(input, &self.s.navigation.current) {
            Ok(InputTarget::Uri(uri)) => {
                self.open_file(ctx, String::new(), uri.into());
                true
            }
            Ok(InputTarget::Special(location)) => {
                self.enter_special(ctx, location);
                true
            }
            Ok(InputTarget::Folder(path)) => {
                self.navigate_address_folder(ctx, path);
                true
            }
            Err(e) => {
                self.w.shell.message = Some(browse::strings().folder_failed(input, &e.to_string()));
                *ctx.dirty = true;
                false
            }
        }
    }
    /// Shared typed-address handling, including worker-resolved command candidates.
    pub(crate) fn navigate_address_folder(&mut self, ctx: &mut PaneContext<'_>, path: PathBuf) {
        if path.to_str().is_some_and(|p| {
            p.starts_with(r"\\") || oriel_core::location::mentions_browsable_archive(p)
        }) {
            self.s.address.pending_path = Some(path.clone());
        }
        self.request_folder(ctx, path, None);
    }
    pub(crate) fn request_folder(
        &mut self,
        ctx: &mut PaneContext<'_>,
        path: PathBuf,
        child: Option<Vec<u16>>,
    ) {
        let closed = ctx.nav_popup.close();
        ctx.changed(closed);
        self.s.home.cancel_navigation();
        if path
            .to_str()
            .and_then(oriel_core::tags::parse_label_uri)
            .is_some()
        {
            self.s.log_page.open = false;
        }
        if self.s.search.active() {
            if self.s.model.contains_search_path(&path) {
                self.record_search_pick(&path);
            }
            self.cancel_search(ctx, false);
        }
        self.finish_rename(ctx, false, false);
        self.clear_rename_error(ctx);
        // Address bar / breadcrumb / typed-path navigation leaves the log page.

        self.leave_special(ctx);
        self.cancel_miller_open(ctx);
        if self.category().is_some() && self.s.navigation.current == path {
            self.refresh_category(ctx);
            return;
        }
        if !self.s.navigation.begin(path.clone(), child) {
            return;
        }
        self.s.miller.open = None;
        self.load_requested(ctx, path, false);
    }
    pub(crate) fn open_sidebar_drive(&mut self, ctx: &mut PaneContext<'_>, path: PathBuf) {
        if crate::window::remote::request_path(ctx.hwnd, path.clone()) {
            return;
        }
        self.request_folder(ctx, path, None);
        if self.in_miller() {
            self.s
                .views
                .miller
                .focus_column(0, &mut self.s.model, false);
        }
        let cues = ctx.ui.input.keyboard_cues;
        ctx.ui.input.focus(&ctx.ui.tree, Some(ctx.ui.content), cues);
        ctx.changed(true);
    }
    pub(crate) fn history_step(&mut self, ctx: &mut PaneContext<'_>, kind: NavigationKind) {
        if self.s.search.is_whole_computer() {
            if kind == NavigationKind::Back {
                self.s.home.forward_search = Some(std::mem::take(&mut self.s.search.text));
                self.cancel_search(ctx, true);
            }
            return;
        }
        if self.s.location == special::Location::Home {
            if kind == NavigationKind::Forward {
                if let Some(text) = self.s.home.forward_search.take() {
                    self.search_computer(ctx, &text, std::time::Instant::now());
                }
            } else if kind == NavigationKind::Back {
                self.s.home.cancel_navigation();
                if self.s.home.from_bin {
                    self.enter_special(ctx, special::Location::RecycleBin);
                } else if !self.s.navigation.entries().is_empty() {
                    self.leave_special(ctx);
                }
            }
            return;
        }
        match self.s.navigation.history_target(kind) {
            Some(HistoryStep::Stay) if self.s.model.listing.is_some() => self.stay_here(ctx),
            // Nothing usable is shown (an error or password page): leave it.
            Some(HistoryStep::Stay) => {
                let index = self.s.navigation.index();
                let target = match kind {
                    NavigationKind::Back => index.checked_sub(1),
                    _ => Some(index + 1),
                };
                if let Some(target) = target {
                    self.history_jump(ctx, target);
                }
            }
            Some(HistoryStep::Jump(target)) => self.history_jump(ctx, target),
            None => {}
        }
    }
    /// Back before the opened folder or archive has loaded: keep the shown one.
    fn stay_here(&mut self, ctx: &mut PaneContext<'_>) {
        let closed = ctx.nav_popup.close();
        ctx.changed(closed);
        self.finish_rename(ctx, false, false);
        self.clear_rename_error(ctx);
        self.cancel_miller_open(ctx);
        self.s.load.loader.cancel();
        self.s.load.generation = 0;
        self.s.load.fallback = None;
        self.s.navigation.fail();
        self.s.miller.open = None;
        self.s.address.pending_path = None;
        self.finish_loading(ctx);
        self.sync_navigation_buttons(ctx);
        self.post_path_display(ctx);
        self.schedule_watch(ctx);
        record(ctx.diag, "nav_load_cancelled", &[]);
        ctx.changed(true);
    }
    pub(crate) fn history_jump(&mut self, ctx: &mut PaneContext<'_>, target: usize) {
        let closed = ctx.nav_popup.close();
        ctx.changed(closed);
        if self.s.search.active() {
            self.cancel_search(ctx, false);
        }
        self.finish_rename(ctx, false, false);
        self.clear_rename_error(ctx);
        self.cancel_miller_open(ctx);
        if self.s.location == special::Location::Home {
            self.s.home.cancel_navigation();
            self.leave_special(ctx);
        }
        if self.s.navigation.jump(target) {
            self.s.miller.open = None;
            if let Some(path) = self.s.navigation.loading.clone() {
                self.load_requested(ctx, path, false);
            }
        }
    }
    pub(crate) fn refresh(&mut self, ctx: &mut PaneContext<'_>) {
        crate::window::git::invalidate(&[self.current_path().to_path_buf()]);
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
        if self.s.search.active() {
            self.restart_search(ctx);
            return;
        }
        if self.category().is_some() {
            self.refresh_category(ctx);
            return;
        }
        if self.s.model.listing.is_none() && !self.s.model.load_error {
            return;
        }
        if explicit && self.in_miller() {
            self.s.views.miller.invalidate_columns();
            self.s.miller.work.invalidate_counts();
        }
        self.cancel_miller_open(ctx);
        self.s.miller.open = None;
        self.s.watch.pending = false;
        let path = self.s.navigation.current.clone();
        self.s
            .navigation
            .request(path.clone(), NavigationKind::Refresh, None);
        record(
            ctx.diag,
            "folder_refresh_requested",
            &[("explicit", if explicit { "true" } else { "false" })],
        );
        self.load_requested(ctx, path, true);
    }
    pub(crate) fn load_requested(
        &mut self,
        ctx: &mut PaneContext<'_>,
        path: PathBuf,
        force_refresh: bool,
    ) {
        if self.s.navigation.pending_kind() != Some(NavigationKind::Refresh) {
            self.leave_password(ctx);
            self.s.archive_out = None;
        } else if self.s.model.panel.encrypted() {
            self.blur_password(ctx);
        }
        let closed = ctx.nav_popup.close();
        ctx.changed(closed);
        if let Some(color) = path.to_str().and_then(oriel_core::tags::parse_label_uri) {
            if self.category() == Some(color)
                && self.s.model.search_paths.is_some()
                && self.s.navigation.pending_kind() == Some(NavigationKind::Refresh)
            {
                self.s.navigation.commit(path);
                self.refresh_category(ctx);
                return;
            }
            self.save_view_state();
            self.stop_watch(ctx, false);
            self.s.load.loader.cancel();
            self.s.session_load = None;
            self.s.load.initial_error = None;
            self.s.load.fallback = None;
            self.s.load.generation = 0;
            self.s.log_page.open = false;
            self.leave_special(ctx);
            self.switch_view(ctx, oriel_core::view_mode::ViewMode::Details, "color_label");
            if self.s.navigation.commit(path.clone()).is_none() {
                return;
            }
            self.finish_loading(ctx);
            self.s.sizes.cancel();
            self.s.address.pending_path = None;
            self.s.model.mark_downloads(&path, None);
            self.s.model.root = path;
            self.s.model.set_listing(Arc::new(FolderListing {
                entries: vec![],
                timings: Default::default(),
                directory_mtime: 0,
            }));
            self.reset_tree(ctx);
            self.s.model.search_paths = Some(Arc::default());
            self.s.model.search_relevance = true;
            self.s.category_seq += 1;
            crate::window::tags::request_category(ctx.hwnd, self.s.id, self.s.category_seq, color);
            self.sync_navigation_buttons(ctx);
            self.post_path_display(ctx);
            ctx.changed(true);
            return;
        }
        if self.s.address.pending_path.as_ref() != Some(&path) {
            self.s.address.pending_path = None;
        }
        if self.s.navigation.pending_kind() != Some(NavigationKind::Refresh) {
            self.stop_watch(ctx, false);
            self.s.watch.abandoned = None;
            self.s.model.typeahead.clear();
            self.s.model.icons.new_listing();
        }
        self.start_loading(ctx);
        self.s.load.fallback = None;
        let restoring = self.s.session_load.take() == Some(0);
        let options = LoadOptions {
            show_hidden: true,
            sort: self.s.model.order,
        };
        let ticket = if !force_refresh && self.s.address.pending_path.as_ref() == Some(&path) {
            self.s.load.loader.request_address(path.clone(), options)
        } else {
            self.s
                .load
                .loader
                .request(path.clone(), options, force_refresh)
        };
        match ticket {
            Ok(ticket) => {
                self.s.load.generation = ticket.generation;
                self.s.session_load = restoring.then_some(ticket.generation);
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
                self.s.load.generation = 0;
                self.s.session_load = restoring.then_some(0);
                self.accept_error(ctx, path, oriel_fs::FsError::from_win32(1, false));
                error(ctx.diag, &format!("folder request: {e}"));
                *ctx.dirty = true;
                self.post_path_display(ctx);
            }
        }
    }
    /// Saves the outgoing history entry's focus and scroll (active view's axis).
    fn save_view_state(&mut self) {
        let scroll = self.s.views.active().scroll();
        self.s.navigation.save_view(self.s.model.view_state(scroll));
    }
    pub(super) fn focus_child(&mut self, child: &[u16]) {
        if let Some(listing) = &self.s.model.listing {
            if let Some(id) =
                crate::pane::navigation::parent_focus_child(listing, &self.s.model.indices, child)
            {
                self.s
                    .model
                    .selection
                    .click(&self.s.model.indices, id, false, false);
                self.s.views.active_mut().selection_changed();
                self.ensure_focus_visible();
            }
        }
    }
    pub(crate) fn accept_listing(
        &mut self,
        ctx: &mut PaneContext<'_>,
        path: PathBuf,
        listing: Arc<FolderListing>,
        from_cache: bool,
    ) {
        if self.s.navigation.pending_kind() != Some(NavigationKind::Refresh) {
            self.save_view_state();
        }
        let old_parent = self.s.navigation.current.clone();
        let Some(commit) = self.s.navigation.commit(path.clone()) else {
            return;
        };
        let unlocking = self.s.password.history.is_some();
        // Unlocked from another pane or window: this one keeps its active column.
        let typed_here = self.s.password.attempted;
        let commit = self.s.password.history.take().unwrap_or(commit);
        self.leave_password(ctx);
        #[cfg(not(feature = "release"))]
        record(
            ctx.diag,
            "nav_location",
            &[
                ("pane", &self.s.id.0.to_string()),
                ("path", &path.to_string_lossy()),
                ("index", &self.s.navigation.index().to_string()),
            ],
        );
        self.s.session_load = None;
        if self.s.location == special::Location::Folder
            && oriel_core::location::VirtualLocation::from_path(&path).is_none()
        {
            if let Some(count) = ctx.store.and_then(|store| {
                note_recent_visit(store, &path, commit.kind, self.s.model.listing.is_some())
            }) {
                #[cfg(not(feature = "release"))]
                record(ctx.diag, "recent_changed", &[("count", &count.to_string())]);
                #[cfg(feature = "release")]
                let _ = count;
            }
        }
        if self.s.address.pending_path.as_ref() == Some(&path) {
            self.s.address.pending_path = None;
        }
        if ctx.active {
            self.w.shell.message = None;
        }
        self.finish_loading(ctx);
        let miller = self.in_miller();
        if miller {
            self.finish_marquee(ctx);
        }
        let opening = self.s.miller.open.take();
        if miller && !unlocking && commit.kind != NavigationKind::Refresh {
            self.s
                .views
                .miller
                .take_current_model(&old_parent, &mut self.s.model);
        }
        let downloads = super::known::downloads();
        self.s.model.root = path.clone();
        if commit.kind == NavigationKind::Refresh && self.s.model.listing.is_some() {
            self.s.model.set_downloads(&path, downloads);
            let report = self.s.model.sync_listing(listing, &old_parent, &path);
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
                    (
                        "selected",
                        &self.s.model.selection.selected.len().to_string(),
                    ),
                ],
            );
        } else {
            self.request_disk(ctx, path.clone());
            self.s.sizes.cancel();
            self.s.model.mark_downloads(&path, downloads);
            self.s.model.set_listing(listing);
            self.reset_tree(ctx);
            let up = self.s.navigation.can_up();
            self.s.views.list.set_up(&self.s.model, up);
            if miller && unlocking {
                // The password page becomes the list in place, without realigning.
                let view = &self.s.views.miller;
                let active = view
                    .path(view.active_index())
                    .map(std::path::Path::to_owned);
                self.show_miller_path(active.as_deref(), typed_here, true);
            } else if miller {
                self.show_miller_path(
                    opening.as_ref().map(|o| o.parent.as_path()),
                    opening.as_ref().is_none_or(|o| o.focus_child),
                    opening.as_ref().is_some_and(|o| o.keep_suffix),
                );
                if self.s.views.miller.animating() {
                    platform::set_timer(ctx.hwnd, browse::TIMER_SCROLL, 10);
                }
            }
            if matches!(commit.kind, NavigationKind::Back | NavigationKind::Forward) {
                let scroll = if self.s.model.restore_focus(&commit.view) {
                    commit.view.scroll_y
                } else {
                    0.0
                };
                let model = &self.s.model;
                self.s.views.active_mut().set_scroll(model, scroll);
            }
        }
        if miller && commit.kind == NavigationKind::Refresh {
            self.s.views.miller.mark_current_loaded();
            if self
                .s
                .views
                .miller
                .path(self.s.views.miller.current_index())
                .is_none_or(|p| {
                    crate::pane::navigation::key(p) != crate::pane::navigation::key(&path)
                })
            {
                self.show_miller_path(None, true, false);
            }
            self.s.views.miller.clear_current_counts();
            self.s.views.miller.refresh_path(&self.s.model);
        }
        if commit.kind != NavigationKind::Refresh {
            self.w.list_utf16 = Default::default();
        }
        self.nav_accepted(ctx, from_cache);
        #[cfg(not(feature = "release"))]
        self.apply_test_hook(ctx);
        if let Some(child) = commit.child {
            self.focus_child(&child);
        }
        record(
            ctx.diag,
            "list_data_ready",
            &[
                ("entries", &self.s.model.indices.len().to_string()),
                ("generation", &self.s.load.generation.to_string()),
            ],
        );
        *ctx.dirty = true;
        self.sync_navigation_buttons(ctx);
        self.post_path_display(ctx);
        if self.w.first_list_frame {
            self.schedule_watch(ctx);
        }
        if std::mem::take(&mut self.s.watch.pending) {
            self.request_refresh(ctx, false);
        }
    }
    pub(crate) fn accept_error(
        &mut self,
        ctx: &mut PaneContext<'_>,
        path: PathBuf,
        e: oriel_fs::FsError,
    ) {
        let encrypted = e.kind == oriel_fs::ErrorKind::ArchiveEncrypted;
        let focus = super::password::auto_focus(
            ctx.active,
            self.s.session_load.is_some(),
            self.s.navigation.pending_kind() == Some(NavigationKind::Refresh)
                && self.s.address.pending_path.is_none(),
            self.s
                .miller
                .open
                .as_ref()
                .map(|o| o.focus_child || o.focus_password),
        );
        if encrypted {
            self.s.session_load = None;
        } else {
            self.leave_password(ctx);
        }
        if !encrypted
            && matches!(
                self.s.navigation.pending_kind(),
                Some(NavigationKind::Back | NavigationKind::Forward)
            )
        {
            self.s.navigation.fail();
            self.s.address.pending_path = None;
            self.finish_loading(ctx);
            if self.s.model.listing.is_some() {
                self.schedule_watch(ctx);
            }
            self.sync_navigation_buttons(ctx);
            self.toast(
                ctx,
                self.s
                    .model
                    .strings
                    .pane_path_error(&path.to_string_lossy()),
                super::toast::ToastKind::Error,
                None,
            );
            self.nav_failed(ctx);
            return;
        }
        let reason = match e.kind {
            oriel_fs::ErrorKind::FolderNotFound => "missing",
            oriel_fs::ErrorKind::AccessDenied => "access_denied",
            oriel_fs::ErrorKind::NetworkPathNotFound | oriel_fs::ErrorKind::NetworkDisconnected => {
                "unreachable"
            }
            _ => "load_failed",
        };
        if !encrypted && self.restore_home_if_needed(ctx, reason) {
            return;
        }
        let network = path.to_str().is_some_and(|s| s.starts_with(r"\\"));
        if !encrypted
            && self.s.address.pending_path.as_ref() == Some(&path)
            && !network
            && oriel_core::location::VirtualLocation::from_path(&path).is_none()
        {
            self.s.address.pending_path = None;
            self.s.navigation.fail();
            self.finish_loading(ctx);
            if self.s.model.listing.is_some() {
                self.schedule_watch(ctx);
            }
            self.sync_navigation_buttons(ctx);
            self.post_path_display(ctx);
            self.show_path_error(ctx, &path.to_string_lossy());
            self.nav_failed(ctx);
            return;
        }
        if self.s.navigation.pending_kind() != Some(NavigationKind::Refresh) {
            self.save_view_state();
        }
        let old_path = self.s.navigation.current.clone();
        self.finish_marquee(ctx);
        let network_error = (network
            && oriel_core::location::VirtualLocation::from_path(&path).is_none()
            && matches!(reason, "unreachable" | "missing"))
        .then(|| self.s.model.strings.network_path(&path));
        self.s.address.pending_path = None;
        let Some(commit) = self.s.navigation.commit(path.clone()) else {
            return;
        };
        if encrypted && commit.kind != NavigationKind::Refresh {
            self.s.password.history = Some(commit);
        }
        self.finish_loading(ctx);
        self.stop_watch(ctx, false);
        if ctx.active {
            self.w.shell.message = None;
            self.w.shell.disk = None;
        }
        let opening = self.s.miller.open.take();
        if self.in_miller() {
            self.s
                .views
                .miller
                .take_current_model(&old_path, &mut self.s.model);
        }
        self.s.model.root = path;
        if matches!(
            e.kind,
            oriel_fs::ErrorKind::NetworkPathNotFound | oriel_fs::ErrorKind::NetworkDisconnected
        ) {
            oriel_fs::network::forget(&self.s.model.root);
        }
        if let Some(text) = network_error {
            self.s.model.set_error(text);
            self.s.model.panel.error = Some(e.kind);
        } else {
            self.s.model.set_folder_error(e.kind);
        }
        if encrypted {
            if let Some(batch) = self.s.password.pending.as_ref() {
                self.s.model.panel.password.extract = true;
                self.s.password.attempted |= batch.retry;
            }
            self.encrypted_page(ctx, focus);
        }
        if self.in_miller() {
            self.show_miller_path(
                opening.as_ref().map(|o| o.parent.as_path()),
                opening
                    .as_ref()
                    .is_none_or(|o| o.focus_child || (encrypted && o.focus_password)),
                false,
            );
            if self.s.views.miller.animating() {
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
        self.s.loading.request(
            self.s
                .navigation
                .pending_kind()
                .unwrap_or(NavigationKind::New),
            self.s.model.listing.is_some(),
            self.now_ms(ctx),
        );
        if std::mem::take(&mut self.s.model.panel.loading) {
            ctx.changed(true);
        }
        // SAFETY: own deadline timer; refresh of a shown listing cancels it so
        // rows stay visible and interactive, including after supersession.
        if self.s.loading.waiting() {
            platform::set_timer(ctx.hwnd, TIMER_LOADING, 150);
        } else {
            platform::kill_timer(ctx.hwnd, TIMER_LOADING);
        }
    }
    pub(crate) fn finish_loading(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.loading.finish();
        self.s.model.panel.loading = false;
        // SAFETY: own animation/deadline timer only; no synchronous callbacks.
        platform::kill_timer(ctx.hwnd, TIMER_LOADING);
    }
    pub(crate) fn now_ms(&self, ctx: &mut PaneContext<'_>) -> u64 {
        ctx.diag
            .try_borrow()
            .map_or(0, |d| d.clock.elapsed().as_millis() as u64)
    }
    pub(crate) fn loading_tick(&mut self, ctx: &mut PaneContext<'_>) {
        if !self.s.loading.waiting() {
            return;
        }
        self.s.model.panel.loading = self.s.loading.visible(self.now_ms(ctx));
        self.s.model.panel.phase = self.now_ms(ctx) as f32 * state::LOADING_RADIANS_PER_MS;
        if self.s.model.panel.loading {
            let interval_ms = state::loading_interval_ms(ctx.g.is_gpu());
            // SAFETY: animation runs only while loading is actually displayed.
            platform::set_timer(ctx.hwnd, TIMER_LOADING, interval_ms);
            ctx.changed(true);
        }
    }
    /// The known folders resolved after the first listing: apply the Downloads
    /// rule to the folder on screen.
    pub(crate) fn known_folders_ready(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.model.listing.is_some()
            && self
                .s
                .model
                .set_downloads(&self.s.navigation.current, super::known::downloads())
        {
            self.ensure_focus_visible();
            ctx.changed(true);
        }
    }
    pub(crate) fn open_row(&mut self, ctx: &mut PaneContext<'_>, id: u32) {
        if self.open_search_result(ctx, id) {
            return;
        }
        if id >= crate::pane::tree::BASE || self.category().is_some() {
            // Inline tree row (03 §9): its own folder, not the current one.
            let target = self
                .s
                .model
                .entry(id)
                .map(|e| (e.is_dir(), e.name_string()))
                .zip(self.s.model.path_of(id));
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
            .s
            .model
            .listing
            .as_ref()
            .and_then(|listing| listing.entries.get(id as usize))
            .and_then(|entry| {
                Some((
                    entry.is_dir(),
                    entry.name_string(),
                    self.s.model.path_of(id)?,
                ))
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
        if let Some((parent, child)) = self.s.navigation.parent_target() {
            self.request_folder(ctx, parent, Some(child));
        }
    }
    pub(crate) fn sync_navigation_buttons(&mut self, ctx: &mut PaneContext<'_>) {
        if !self.s.visible {
            return;
        }
        self.sync_header_buttons(ctx);
        if self.s.search.is_whole_computer() {
            ctx.ui.set_navigation(true, false, false, true);
            return;
        }
        if self.s.location != special::Location::Folder {
            let back = self.s.location == special::Location::Home
                && (self.s.home.from_bin || !self.s.navigation.entries().is_empty());
            let up = self
                .s
                .disk
                .as_ref()
                .is_some_and(|d| d.view.as_ref().is_some_and(|v| v.parent.is_some()));
            let forward =
                self.s.location == special::Location::Home && self.s.home.forward_search.is_some();
            ctx.ui.set_navigation(back || up, forward, up, true);
            return;
        }
        ctx.ui.set_navigation(
            self.s.navigation.can_back(),
            self.s.navigation.can_forward(),
            self.s.navigation.can_up(),
            self.s.model.listing.is_some() || self.s.model.load_error,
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
    fn recent_folder_first_load_records_but_refresh_preserves_time_and_generation() {
        let store = oriel_core::settings::SettingsStore::new(&Settings::default(), PathBuf::new());
        let path = PathBuf::from(r"D:\recent-test\folder");
        let mut nav = crate::pane::navigation::Navigation::new(path.clone());
        let first = nav.commit(path.clone()).unwrap();
        assert_eq!(first.kind, NavigationKind::Refresh);
        assert_eq!(note_recent_visit(&store, &path, first.kind, false), Some(1));
        let time = store.recent_items().local()[0].time;
        assert!(time > 0);

        // A later file open makes an unwanted promotion observable even in the same millisecond.
        assert!(store.note_recent_file(std::path::Path::new(r"D:\recent-test\newer.txt")));
        let generation = store.recent_items_generation();
        assert!(nav.request(path.clone(), NavigationKind::Refresh, None));
        let refresh = nav.commit(path.clone()).unwrap();
        note_recent_visit(&store, &path, refresh.kind, true);
        assert_eq!(store.recent_items_generation(), generation);
        let history = store.recent_items();
        assert_eq!(history.local()[1].path, path);
        assert_eq!(history.local()[1].time, time);
    }

    #[test]
    fn nested_archive_back_to_parent_restores_child_even_without_saved_focus() {
        let parent = PathBuf::from(r"archive://D:\outer.zip/sub");
        let mut nav = crate::pane::navigation::Navigation::new(parent.clone());
        nav.finish(parent.clone());
        let child = PathBuf::from(r"archive://D:\outer.zip/sub/内.7z");
        assert!(nav.begin(child.clone(), None));
        nav.finish(child);
        assert!(nav.step(NavigationKind::Back));
        assert_eq!(nav.finish(parent), Some("内.7z".encode_utf16().collect()));
    }
    #[test]
    fn nested_archive_up_focuses_the_file_in_its_parent() {
        let path = r"archive://D:\outer.zip/sub/内.7z";
        let nav = crate::pane::navigation::Navigation::new(path.into());
        let (parent, child) = nav.parent_target().unwrap();
        assert_eq!(parent, PathBuf::from(r"archive://D:\outer.zip/sub"));
        let listing = oriel_fs::FolderListing {
            entries: vec![oriel_fs::Entry::new("内.7z".encode_utf16().collect(), 0, 1, 0).unwrap()],
            directory_mtime: 0,
            timings: Default::default(),
        };
        assert_eq!(
            crate::pane::navigation::parent_focus_child(&listing, &[0], &child),
            Some(0)
        );
    }
    #[test]
    fn address_dispatch_keeps_schemes_and_drive_letters_distinct() {
        let root = std::path::Path::new(r"D:\here");
        for text in [
            "ms-settings:display",
            "https://example.invalid/",
            "mailto:a@example.invalid",
        ] {
            assert_eq!(
                input_target(text, root).unwrap(),
                InputTarget::Uri(text.into())
            );
        }
        for text in [
            r"archive://D:\a.zip/x",
            "sftp://u@host/path",
            "devfake://slow",
            r"\\wsl$",
        ] {
            assert!(matches!(
                input_target(text, root),
                Ok(InputTarget::Folder(_))
            ));
        }
        assert!(input_target("ftp://u:p@host/x", root).is_err());
    }
    #[test]
    fn category_address_round_trips_through_history_without_a_filesystem_parent() {
        let root = PathBuf::from(r"C:\work");
        let mut nav = crate::pane::navigation::Navigation::new(root.clone());
        nav.commit(root.clone()).unwrap();
        let InputTarget::Folder(uri) = input_target("  \"LaBeLs://RED/\"  ", &root).unwrap() else {
            panic!("expected category");
        };
        assert_eq!(uri, PathBuf::from("labels://Red"));
        assert!(nav.begin(uri.clone(), None));
        nav.commit(uri.clone()).unwrap();
        assert!(nav.parent_target().is_none());
        assert!(!nav.begin(uri.clone(), None));
        assert!(nav.step(NavigationKind::Back));
        nav.commit(root).unwrap();
        assert!(nav.step(NavigationKind::Forward));
        nav.commit(uri).unwrap();
        assert_eq!(nav.entries().len(), 2);
        for invalid in ["labels://None", "labels://Unknown"] {
            assert!(input_target(invalid, &nav.current).is_err());
        }
    }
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

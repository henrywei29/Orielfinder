//! Nonblocking folder commands and deferred native path display updates.
use super::*;
use crate::details::navigation::{address_input, NavigationKind};
use oriel_fs::{FolderListing, LoadOptions};
use std::{os::windows::ffi::OsStringExt, path::PathBuf};
pub(super) const WM_PATH_DISPLAY: u32 = WM_APP + 10;

impl App {
    pub(super) fn prepare_navigation(&mut self) {
        if let Some(text) = &self.text {
            if let Err(e) = self.address.prepare(
                text,
                &self.navigation.current,
                &self.ui,
                self.first_frame,
                browse::strings(),
            ) {
                error(&self.diag, &format!("navigation text: {e}"));
            }
        }
    }
    pub(super) fn hide_tooltip(&mut self) {
        self.address.tooltip_visible = false;
        // SAFETY: own one-shot timer, no retained callback or synchronous dispatch.
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_TOOLTIP);
        }
    }
    pub(super) fn navigation_hover(&mut self, hit: Option<crate::tree::ElementId>, point: POINT) {
        if self.ui.input.hovered != hit {
            self.hide_tooltip();
            if hit.is_some_and(|id| {
                [self.ui.back, self.ui.forward, self.ui.up, self.ui.refresh].contains(&id)
            }) {
                // SAFETY: unique one-shot hover timer; killed by its handler.
                unsafe {
                    SetTimer(self.hwnd, TIMER_TOOLTIP, 500, None);
                }
            }
        }
        let scale = self.g.dpi() / 96.0;
        let hovered = if hit == Some(self.ui.path) && self.ui.input.focused != Some(self.ui.path) {
            match self
                .address
                .hit(point.x as f32 / scale, point.y as f32 / scale)
            {
                crate::details::address::Hit::Segment(i) => Some(i),
                _ => None,
            }
        } else {
            None
        };
        if self.address.hovered != hovered {
            self.address.hovered = hovered;
            self.dirty = true;
        }
    }
    pub(super) fn navigate_input(&mut self, input: &str) -> bool {
        match address_input(input, &self.navigation.current) {
            Ok(path) => {
                self.request_folder(path, None);
                true
            }
            Err(e) => {
                self.shell.message = Some(browse::strings().folder_failed(input, &e.to_string()));
                self.dirty = true;
                false
            }
        }
    }
    pub(super) fn request_folder(&mut self, path: PathBuf, child: Option<Vec<u16>>) {
        if !self.navigation.begin(path.clone(), child) {
            return;
        }
        self.load_requested(path, false);
    }
    pub(super) fn history_step(&mut self, kind: NavigationKind) {
        if self.navigation.step(kind) {
            if let Some(path) = self.navigation.loading.clone() {
                self.load_requested(path, false);
            }
        }
    }
    pub(super) fn refresh(&mut self) {
        if let Some(watcher) = &self.watch_current() {
            if let Err(e) = watcher.explicit_refresh() {
                error(&self.diag, &format!("watcher refresh: {e}"));
            }
        }
        self.request_refresh(true);
    }
    pub(super) fn request_refresh(&mut self, explicit: bool) {
        if self.details.listing.is_none() && !self.details.load_error {
            return;
        }
        self.watch.pending = false;
        let path = self.navigation.current.clone();
        self.navigation
            .request(path.clone(), NavigationKind::Refresh, None);
        record(
            &self.diag,
            "folder_refresh_requested",
            &[("explicit", if explicit { "true" } else { "false" })],
        );
        self.load_requested(path, true);
    }
    fn load_requested(&mut self, path: PathBuf, force_refresh: bool) {
        if self.navigation.pending_kind() != Some(NavigationKind::Refresh) {
            self.stop_watch(false);
            self.watch.abandoned = None;
            self.details.typeahead.clear();
            self.details.icons.new_listing();
        }
        self.start_loading();
        self.load.fallback = None;
        let options = LoadOptions {
            show_hidden: true,
            sort: self.details.order,
        };
        match self
            .load
            .loader
            .request(path.clone(), options, force_refresh)
        {
            Ok(ticket) => {
                self.load.generation = ticket.generation;
                record(
                    &self.diag,
                    "folder_load_requested",
                    &[("generation", &ticket.generation.to_string())],
                );
                if let Some(listing) = ticket.immediate {
                    self.accept_listing(path, listing, true);
                }
            }
            Err(e) => {
                self.load.generation = 0;
                self.accept_error(path, oriel_fs::FsError::from_win32(1, false));
                error(&self.diag, &format!("folder request: {e}"));
                self.dirty = true;
                self.post_path_display();
            }
        }
    }
    pub(super) fn accept_listing(
        &mut self,
        path: PathBuf,
        listing: Arc<FolderListing>,
        from_cache: bool,
    ) {
        if self.navigation.pending_kind() != Some(NavigationKind::Refresh) {
            self.navigation.save_view(self.details.view_state());
        }
        let old_parent = self.navigation.current.clone();
        let Some(commit) = self.navigation.commit(path.clone()) else {
            return;
        };
        self.shell.message = None;
        self.finish_loading();
        if commit.kind == NavigationKind::Refresh && self.details.listing.is_some() {
            let report = self.details.sync_listing(listing, &old_parent, &path);
            record(
                &self.diag,
                "list_synced",
                &[
                    ("entries", &report.entries.to_string()),
                    ("added", &report.added.to_string()),
                    ("removed", &report.removed.to_string()),
                    ("renamed", &report.renamed.to_string()),
                    (
                        "selected",
                        &self.details.selection.selected.len().to_string(),
                    ),
                ],
            );
        } else {
            self.request_disk(path.clone());
            self.details.set_listing(listing);
            if matches!(commit.kind, NavigationKind::Back | NavigationKind::Forward) {
                self.details.restore_view(&commit.view);
            }
        }
        if commit.kind != NavigationKind::Refresh {
            self.list_utf16 = Default::default();
        }
        self.nav_accepted(from_cache);
        #[cfg(not(feature = "release"))]
        self.apply_test_hook();
        if let Some(child) = commit.child {
            if let Some(listing) = &self.details.listing {
                if let Some(id) = crate::details::navigation::parent_focus_child(
                    listing,
                    &self.details.indices,
                    &child,
                ) {
                    self.details
                        .selection
                        .click(&self.details.indices, id, false, false);
                    self.details.ensure_focus_visible();
                }
            }
        }
        record(
            &self.diag,
            "list_data_ready",
            &[
                ("entries", &self.details.indices.len().to_string()),
                ("generation", &self.load.generation.to_string()),
            ],
        );
        self.dirty = true;
        self.sync_navigation_buttons();
        self.post_path_display();
        if self.first_list_frame {
            self.schedule_watch();
        }
        if std::mem::take(&mut self.watch.pending) {
            self.request_refresh(false);
        }
    }
    pub(super) fn accept_error(&mut self, path: PathBuf, e: oriel_fs::FsError) {
        if self.navigation.pending_kind() != Some(NavigationKind::Refresh) {
            self.navigation.save_view(self.details.view_state());
        }
        if self.navigation.commit(path).is_none() {
            return;
        }
        self.finish_loading();
        self.stop_watch(false);
        self.shell.message = None;
        self.shell.disk = None;
        self.details.set_folder_error(e.kind);
        #[cfg(not(feature = "release"))]
        self.apply_test_hook();
        record(
            &self.diag,
            "folder_error_shown",
            &[("kind", &format!("{:?}", e.kind))],
        );
        self.sync_navigation_buttons();
        self.post_path_display();
        self.dirty = true;
        self.nav_failed();
    }
    fn start_loading(&mut self) {
        self.loading.request(
            self.navigation
                .pending_kind()
                .unwrap_or(NavigationKind::New),
            self.details.listing.is_some(),
            self.now_ms(),
        );
        if std::mem::take(&mut self.details.panel.loading) {
            changed(self, true);
        }
        // SAFETY: own deadline timer; refresh of a shown listing cancels it so
        // rows stay visible and interactive, including after supersession.
        unsafe {
            if self.loading.waiting() {
                SetTimer(self.hwnd, TIMER_LOADING, 150, None);
            } else {
                let _ = KillTimer(self.hwnd, TIMER_LOADING);
            }
        }
    }
    pub(super) fn finish_loading(&mut self) {
        self.loading.finish();
        self.details.panel.loading = false;
        // SAFETY: own animation/deadline timer only; no synchronous callbacks.
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_LOADING);
        }
    }
    pub(super) fn now_ms(&self) -> u64 {
        self.diag
            .try_borrow()
            .map_or(0, |d| d.clock.elapsed().as_millis() as u64)
    }
    pub(super) fn loading_tick(&mut self) {
        if !self.loading.waiting() {
            return;
        }
        self.details.panel.loading = self.loading.visible(self.now_ms());
        self.details.panel.phase = self.now_ms() as f32 * 0.006;
        if self.details.panel.loading {
            // SAFETY: animation runs only while loading is actually displayed.
            unsafe {
                SetTimer(self.hwnd, TIMER_LOADING, 20, None);
            }
            changed(self, true);
        }
    }
    pub(super) fn open_row(&mut self, id: u32) {
        let target = self
            .details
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
                self.request_folder(path, None);
            } else {
                // Default app on an icon-service STA; errors reach the status bar.
                self.open_file(name, path);
                self.dirty = true;
            }
        }
    }
    pub(super) fn navigate_parent(&mut self) {
        if let Some((parent, child)) = self.navigation.parent_target() {
            self.request_folder(parent, Some(child));
        }
    }
    pub(super) fn sync_navigation_buttons(&mut self) {
        self.ui.set_navigation(
            self.navigation.can_back(),
            self.navigation.can_forward(),
            self.navigation.can_up(),
            self.details.listing.is_some() || self.details.load_error,
        );
    }
    pub(super) fn post_path_display(&self) {
        // SAFETY: payload-free deferred update; SetWindowText may re-enter and
        // must execute after the APP borrow is released.
        unsafe {
            let _ = PostMessageW(self.hwnd, WM_PATH_DISPLAY, WPARAM(0), LPARAM(0));
        }
    }
}
pub(super) fn sync_path_display() {
    let snapshot = with_app(|a| {
        let text: Vec<_> = a
            .navigation
            .current
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        a.initial_path = text.clone();
        (
            a.hwnd,
            a.listary_text,
            text,
            crate::details::breadcrumb::title(&a.navigation.current, CURRENT.display_name)
                .encode_utf16()
                .chain(Some(0))
                .collect::<Vec<_>>(),
            a.diag.clone(),
        )
    });
    if let Some((main, listary, text, title, diag)) = snapshot {
        for (hwnd, text) in [(main, &title), (listary, &text)] {
            if hwnd.is_invalid() {
                continue;
            }
            // SAFETY: own live child HWND, NUL-terminated buffer, no APP borrow.
            if let Err(e) = unsafe { SetWindowTextW(hwnd, PCWSTR(text.as_ptr())) } {
                error(&diag, &format!("path display: {e}"));
            }
        }
    }
}

//! Nonblocking folder commands and deferred native path display updates.
use super::*;
use oriel_fs::{FolderListing, LoadOptions};
use std::{os::windows::ffi::OsStringExt, path::PathBuf};
pub(super) const WM_PATH_DISPLAY: u32 = WM_APP + 10;

impl App {
    pub(super) fn navigate_input(&mut self, input: &str) {
        match oriel_fs::resolve_path(input, &self.navigation.current) {
            Ok(path) => self.request_folder(path, None),
            Err(e) => {
                if self.details.listing.is_some() {
                    // Unresolvable text: keep the list (and any load in flight).
                    self.shell.message =
                        Some(browse::strings().folder_failed(input, &e.to_string()));
                } else {
                    self.load.loader.cancel();
                    self.load.generation = 0;
                    self.navigation.fail();
                    self.details.set_error(format!("{input}: {e}"));
                }
                self.dirty = true;
                self.post_path_display();
            }
        }
    }
    pub(super) fn request_folder(&mut self, path: PathBuf, child: Option<Vec<u16>>) {
        if !self.navigation.begin(path.clone(), child) {
            return;
        }
        self.details.typeahead.clear();
        let options = LoadOptions {
            show_hidden: true,
            sort: self.details.order,
        };
        match self.load.loader.request(path.clone(), options, false) {
            Ok(ticket) => {
                self.load.generation = ticket.generation;
                record(
                    &self.diag,
                    "folder_load_requested",
                    &[("generation", &ticket.generation.to_string())],
                );
                if let Some(listing) = ticket.immediate {
                    self.accept_listing(path, listing);
                }
            }
            Err(e) => {
                self.load.generation = 0;
                self.navigation.fail();
                self.details.set_error(e.to_string());
                error(&self.diag, &format!("folder request: {e}"));
                self.dirty = true;
                self.post_path_display();
            }
        }
    }
    pub(super) fn accept_listing(&mut self, path: PathBuf, listing: Arc<FolderListing>) {
        self.shell.message = None;
        self.request_disk(path.clone());
        let child = self.navigation.finish(path);
        self.details.set_listing(listing);
        self.list_utf16 = Default::default();
        if let Some(child) = child {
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
        self.post_path_display();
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
    fn post_path_display(&self) {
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
            a.edit.as_ref().map(|edit| edit.hwnd),
            a.listary_text,
            text,
            a.diag.clone(),
        )
    });
    if let Some((edit, listary, text, diag)) = snapshot {
        for hwnd in edit
            .into_iter()
            .chain((!listary.is_invalid()).then_some(listary))
        {
            // SAFETY: own live child HWND, NUL-terminated buffer, no APP borrow.
            if let Err(e) = unsafe { SetWindowTextW(hwnd, PCWSTR(text.as_ptr())) } {
                error(&diag, &format!("path display: {e}"));
            }
        }
    }
}

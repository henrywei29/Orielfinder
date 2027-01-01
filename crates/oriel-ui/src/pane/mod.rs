//! Browsing state for one pane; no access to the window's thread-local App.
pub mod address;
pub mod address_command;
pub(crate) mod batch;
mod batch_ops;
pub mod bench;
pub mod breadcrumb;
pub mod browse;
mod checkbox;
mod client;
mod cloud_badge;
pub mod context_menu;
#[cfg(test)]
mod current_folder_tests;
pub(crate) mod dialog;
pub(crate) mod disk_page;
pub(crate) mod disk_view;
pub mod double_click;
pub(crate) mod drag;
pub(crate) mod edit_ops;
pub mod filter;
pub(crate) mod filter_bar;
pub mod format;
pub mod group;
pub mod home_page;
pub(crate) mod home_view;
pub mod icons;
pub mod known;
mod list_input;
pub mod log_page;
mod log_view;
pub(crate) mod marquee;
pub mod menu;
pub(crate) mod menus;
pub(crate) mod miller;
pub mod model;
pub(crate) mod nav_bench;
pub mod nav_popup;
pub(crate) mod navigate;
pub mod navigation;
pub(crate) mod ops;
pub(crate) mod parts;
pub(crate) mod password;
pub(crate) mod progress;
pub mod recycle_page;
pub(crate) mod recycle_view;
pub mod rename;
pub(crate) mod search;
pub mod selection;
pub mod shell;
pub(crate) mod sizes;
pub mod special;
pub(crate) mod split;
pub mod state;
pub mod status;
pub(crate) mod subfolders;
pub(crate) mod tabs;
pub(crate) mod thumb_bench;
pub mod thumbs;
pub(crate) mod thumbs_service;
pub(crate) mod toast;
pub mod tree;
pub(crate) mod tree_load;
pub mod typeahead;
pub mod types;
#[cfg(not(feature = "release"))]
mod vfs_hook;
mod view_ops;
pub(crate) mod watch;
use crate::window::{
    close_pane_forced as post_close_forced, error, invalidate_pane as invalidate, record,
    record_at, SharedDiagnostics,
};
use crate::window::{edit, platform};
use crate::{
    command::{Command, KeyChord},
    demo::Demo,
    views::{View, Views},
};
use bench::Bench;
use model::{FolderModel, SortState};
use oriel_core::view_mode::{Metrics, ViewPrefs};
use oriel_core::{cli::Cli, settings::Settings};
use oriel_render::{Frame, Gfx, TextEngine};
pub(crate) use parts::{PaneState, Services};
use std::{
    io,
    sync::{
        atomic::{AtomicIsize, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};
use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
pub(crate) const TIMER_TOOLTIP: usize = 5;
pub(crate) const TIMER_LOADING: usize = 6;
#[cfg(not(feature = "release"))]
pub(crate) const TIMER_TEST_HOOK: usize = 7;
/// Dev smoke runs: `--test-hook rename` opens F2 once the window has settled.
#[cfg(not(feature = "release"))]
pub(crate) const TIMER_TEST_RENAME: usize = 16;

/// One pane as the existing pane code sees it: the window's services plus this
/// pane's browsing state (M5.1). Built per call by the window; never stored.
pub(crate) struct Pane<'a> {
    pub(crate) w: &'a mut Services,
    pub(crate) s: &'a mut PaneState,
}

/// Temporary window resources for a pane operation; never owns App or TLS state.
pub(crate) struct PaneContext<'a> {
    pub hwnd: HWND,
    pub g: &'a Gfx,
    pub diag: &'a SharedDiagnostics,
    pub ui: &'a mut Demo,
    pub text: &'a mut Option<TextEngine>,
    pub nav_popup: &'a mut crate::window::nav_popup::State,
    pub settings: &'a mut Settings,
    pub store: Option<&'a oriel_core::settings::SettingsStore>,
    pub dirty: &'a mut bool,
    pub first_frame: bool,
    pub gpu_finished: bool,
    pub closing: bool,
    /// This pane is the tab's active pane (M5.7: status bar, title, background
    /// follow-ups that would take the focus only act for the active pane).
    pub active: bool,
}
impl PaneContext<'_> {
    pub(crate) fn changed(&mut self, dirty: bool) {
        if dirty {
            *self.dirty = true;
            invalidate(self.hwnd);
        }
    }
}

impl Pane<'_> {
    pub(crate) fn layout(&mut self, ctx: &mut PaneContext<'_>) {
        if !self.s.visible {
            return;
        }
        if self.s.log_page.open {
            if let Some(rect) = ctx.ui.rects.get(ctx.ui.content) {
                let scale = ctx.g.dpi().max(96.0) / 96.0;
                self.s.log_page.rect =
                    [rect.left, rect.top, rect.right, rect.bottom].map(|v| v as f32 / scale);
                self.s.log_page.clamp_scroll();
            }
            return;
        }
        if let Some(r) = ctx.ui.rects.get(ctx.ui.content) {
            let rect = [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32];
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            if self.s.location == special::Location::Folder {
                let rect = self.s.git_bar.layout(rect, scale);
                let rect = self.preview_list_rect(ctx, rect, scale);
                let rect = self.filter_layout(ctx.hwnd, rect, scale);
                let (model, metrics) = (&self.s.model, self.s.metrics);
                self.s
                    .views
                    .active_mut()
                    .layout(model, rect, ctx.g.dpi() as u32, metrics);
            } else if self.s.location == special::Location::RecycleBin {
                // The filter bar strip belongs to the bin while it is shown.
                let rect = self.filter_layout(ctx.hwnd, rect, scale);
                let metrics = self.s.metrics;
                self.s
                    .recycle
                    .layout_scaled(rect.map(|v| v / scale), metrics, scale);
            } else if let Some(disk) = &mut self.s.disk {
                disk.layout(rect.map(|v| v / scale), self.s.metrics.row);
            } else {
                self.s
                    .home_page
                    .layout(rect, ctx.g.dpi() as u32, self.s.metrics);
            }
        }
        // Progress panel / toast / dialogs cover the whole pane host (both
        // classic panes, M5.7); with one pane the host is its content.
        if let (Some(c), Some(s)) = (
            ctx.ui.rects.get(ctx.ui.host),
            ctx.ui.rects.get(ctx.ui.status),
        ) {
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            let content = [
                c.left as f32 / scale,
                c.top as f32 / scale,
                c.right as f32 / scale,
                c.bottom as f32 / scale,
            ];
            self.layout_overlays(
                content,
                [0.0, 0.0, s.right as f32 / scale, s.bottom as f32 / scale],
            );
        }
        if let Some(r) = ctx.ui.rects.get(ctx.ui.status) {
            self.w.status.layout(
                [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32],
                ctx.g.dpi() as u32,
            );
        }
        self.rename_relayout(ctx);
    }
    /// One pane with its own element bank (M5.7: both classic panes draw; the
    /// window-level status bar only from the active pane).
    pub(crate) fn draw_pane(
        &self,
        frame: &Frame<'_>,
        ui: &Demo,
        bank: &crate::demo::Bank,
        client: [f32; 2],
        active: bool,
        editing: bool,
    ) {
        if self.s.log_page.open {
            self.s
                .log_page
                .draw(frame, ui.input.keyboard_cues && ui.input.active);
            return;
        }
        self.prepare_fallback_icons(frame);
        let list_focus =
            ui.input.focused == Some(bank.content) && ui.input.active && ui.input.keyboard_cues;
        self.s.address.draw(frame, ui, bank, editing);
        if self.s.location != special::Location::Folder {
            if self.s.location == special::Location::Home {
                self.s
                    .home_page
                    .draw(frame, list_focus, &self.s.model.icons);
            } else if let Some(disk) = &self.s.disk {
                disk.draw(
                    frame,
                    &self.s.model.icons,
                    list_focus,
                    ui.input.active,
                    client,
                );
            } else {
                self.s.recycle.draw(frame, list_focus, ui.input.active);
                self.draw_filter_bar(frame);
            }
            if active && bank.multi.is_none() {
                self.w.status.draw(frame);
            }
            if bank.multi.is_none() {
                self.s.menu.draw(frame);
                self.s.home_page.draw_recent_tip(frame, client);
                self.s.address.draw_tooltip(frame, ui, client);
            }
            return;
        }
        let drop_target = self
            .w
            .drag
            .highlight
            .filter(|_| self.w.drag.highlight_pane == Some(self.s.id))
            .map(|h| (h.column, h.id));
        self.s.views.active().draw_with_drop_target(
            &self.s.model,
            frame,
            list_focus,
            ui.input.active,
            drop_target,
        );
        self.draw_filter_bar(frame);
        if bank.multi.is_none() {
            if let Some(tip) = &self.s.cloud_tip {
                tip.draw(frame, client);
            }
        }
        self.draw_rename_error(frame);
        self.draw_marquee(frame, frame.dpi_scale());
        self.draw_drop_highlight(frame);
        self.s.preview.draw(frame, self.s.model.strings);
        self.s.git_bar.draw(frame);
        self.s.git_bar.draw_flyout(frame);
        if active && bank.multi.is_none() {
            self.w.status.draw(frame);
        }
        if bank.multi.is_none() {
            self.s.menu.draw(frame);
            self.s.address.draw_tooltip(frame, ui, client);
        }
    }
    pub(crate) fn draw_multi_overlays(
        &self,
        frame: &Frame<'_>,
        ui: &Demo,
        client: [f32; 2],
        active: bool,
        hovered: bool,
    ) {
        if active {
            self.w.status.draw(frame);
            self.s.address.draw_path_error(frame, client);
            self.s.menu.draw(frame);
        }
        if hovered {
            self.s.home_page.draw_recent_tip(frame, client);
            if let Some(tip) = &self.s.cloud_tip {
                tip.draw(frame, client);
            }
            self.s.address.draw_tooltip(frame, ui, client);
        }
    }
    pub(crate) fn draw_fallback(&self, frame: &Frame<'_>, active: bool) {
        if self.s.log_page.open {
            self.s.log_page.draw(frame, false);
            return;
        }
        if self.s.location != special::Location::Folder {
            if self.s.location == special::Location::Home {
                self.s.home_page.draw(frame, false, &self.s.model.icons);
            } else if let Some(disk) = &self.s.disk {
                disk.draw(frame, &self.s.model.icons, false, active, [0.; 2]);
            } else {
                self.s.recycle.draw(frame, false, active);
            }
            return;
        }
        self.prepare_fallback_icons(frame);
        self.s
            .views
            .active()
            .draw(&self.s.model, frame, false, active);
    }
    fn prepare_fallback_icons(&self, frame: &Frame<'_>) {
        // Warm the generic file and folder icons before drawing any
        // thumbnails, including the first frame after GPU upgrade/device loss.
        // Zero opacity only warms the cache; every deferred cell can then draw
        // its resident file/folder fallback without spending an upload.
        for folder in [false, true] {
            if let Some(i) = self.s.model.icons.generic_icon(folder) {
                frame.bitmap(
                    [0.0, 0.0, 1.0, 1.0],
                    i.width,
                    i.height,
                    i.stride,
                    &i.pixels,
                    0.0,
                );
            }
        }
    }
    pub(crate) fn view(&self) -> &dyn View {
        self.s.views.active()
    }
    pub(crate) fn ensure_focus_visible(&mut self) {
        if self.s.location != special::Location::Folder {
            return;
        }
        let model = &self.s.model;
        self.s.views.active_mut().ensure_focus_visible(model);
    }
    pub(crate) fn current_path(&self) -> &std::path::Path {
        if self.s.location != special::Location::Folder || self.s.log_page.open {
            return std::path::Path::new("");
        }
        if self.in_miller() {
            return self
                .s
                .views
                .miller
                .path(self.s.views.miller.active_index())
                .unwrap_or(std::path::Path::new(""));
        }
        &self.s.navigation.current
    }
    /// Where a command of the user starts. Unlike [`Self::reported_folder_path`], a search
    /// still belongs to the folder in which the user has started it.
    pub(crate) fn folder_for_commands(&self) -> std::path::PathBuf {
        let is_in_folder = self.s.location == special::Location::Folder && !self.s.log_page.open;
        if is_in_folder && self.s.search.active() && !self.s.has_no_folder() {
            return self.s.navigation.current.clone();
        }
        self.reported_folder_path()
    }
    /// The current-folder query reports this folder for the compact open/save
    /// dialog's open folders list, using only the active pane's state.
    pub(crate) fn reported_folder_path(&self) -> std::path::PathBuf {
        use oriel_core::location::VirtualLocation;
        use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};

        let current = &self.s.navigation.current;
        if self.s.location != special::Location::Folder
            || self.s.log_page.open
            || self.s.search.active()
            || !self.s.views.mode.is_folder_view()
            || self.category().is_some()
            || current
                .to_str()
                .and_then(|p| p.get(..9))
                .is_some_and(|p| p.eq_ignore_ascii_case("labels://"))
        {
            return PathBuf::new();
        }
        if !self.in_miller() {
            return current.clone();
        }
        let miller = &self.s.views.miller;
        let idx = miller.active_index();
        let Some(col_path) = miller.path(idx) else {
            return PathBuf::new();
        };
        let child = miller.model_at(&self.s.model, idx).and_then(|model| {
            if model.selection.selected.len() != 1 {
                return None;
            }
            let entry = model.entry(*model.selection.selected.iter().next()?)?;
            if !entry.is_dir() || entry.name() == [46] || entry.name() == [46, 46] {
                return None;
            }
            match VirtualLocation::from_path(col_path) {
                Some(location) => location.child_path(&entry.name_string()),
                None => Some(col_path.join(OsString::from_wide(entry.name()))),
            }
        });
        if let Some(child) = child {
            let expanded = miller
                .path(idx + 1)
                .is_some_and(|next| navigation::key(next) == navigation::key(&child));
            if expanded || (self.s.miller.single_click && self.s.rename.editor.is_none()) {
                return child;
            }
        }
        col_path.to_path_buf()
    }
    /// Window close, run on the active pane: window services plus this pane's
    /// workers (the window calls [`Self::shutdown_pane`] for every other pane).
    pub(crate) fn shutdown(&mut self, ctx: &mut PaneContext<'_>) {
        #[cfg(not(feature = "release"))]
        let mut step = crate::window::shutdown_trace(Some(ctx.diag.clone()));
        self.w.ops.shutdown();
        #[cfg(not(feature = "release"))]
        step("ops");
        self.w.menus.shutdown();
        #[cfg(not(feature = "release"))]
        step("menus");
        platform::kill_timer(ctx.hwnd, menus::TIMER_PREWARM);
        self.drag_shutdown(ctx);
        #[cfg(not(feature = "release"))]
        step("drag");
        self.shutdown_pane(ctx);
        #[cfg(not(feature = "release"))]
        step("pane");
        platform::kill_timer(ctx.hwnd, thumb_bench::TIMER_THUMB_BENCH);
        let thumb_start = std::time::Instant::now();
        let thumbs = self.w.thumbs.stop_service();
        platform::kill_timer(ctx.hwnd, thumbs_service::TIMER_THUMBS_CLEANUP);
        if let Some(service) = thumbs {
            let _ = service.wait_stopped(Duration::ZERO);
        }
        let thumb_ms = thumb_start.elapsed().as_secs_f64() * 1000.0;
        let icon_start = std::time::Instant::now();
        if let Some(service) = self.w.shell.take_service() {
            let exiting = crate::window::hub::process_exiting();
            let budget = if exiting {
                Duration::ZERO
            } else {
                Duration::from_millis(50)
            };
            #[cfg(not(feature = "release"))]
            record(
                ctx.diag,
                "shutdown_icon_stop",
                &[
                    ("exiting", &exiting.to_string()),
                    ("budget_ms", &budget.as_millis().to_string()),
                ],
            );
            // Icon workers own only in-memory queues/caches and STA resources;
            // no file writer or durable state needs a shutdown grace period.
            let _ = service.shutdown(budget);
        }
        record(
            ctx.diag,
            "shutdown_services",
            &[
                (
                    "icon_ms",
                    &format!("{:.3}", icon_start.elapsed().as_secs_f64() * 1000.0),
                ),
                ("thumbs_ms", &format!("{thumb_ms:.3}")),
            ],
        );
    }
    /// This pane's own workers (home, bin, rename, Miller, loader, watchers, sizes).
    pub(crate) fn shutdown_pane(&mut self, ctx: &mut PaneContext<'_>) {
        self.leave_password(ctx);
        #[cfg(not(feature = "release"))]
        let mut step = crate::window::shutdown_trace(Some(ctx.diag.clone()));
        self.s.search.token.cancel();
        self.w.search.cancel(self.s.id);
        self.s.preview.close_pdf(ctx.g);
        self.s.log_page.close();
        self.clear_home_hover(ctx);
        self.s.home.shutdown();
        self.shutdown_bin(ctx.hwnd);
        self.s.disk = None;
        self.shutdown_rename();
        #[cfg(not(feature = "release"))]
        step("pane_workers");
        self.finish_marquee(ctx);
        self.cancel_miller_open(ctx);
        self.clear_miller_watchers();
        self.s.miller.work.cancel();
        self.s.load.loader.cancel();
        #[cfg(not(feature = "release"))]
        step("loader_miller");
        // Watchers publish notifications only. During process exit the existing
        // reaper can cancel outstanding reads without sending the UI an ack.
        let wait = !crate::window::hub::process_exiting();
        self.stop_watch(ctx, wait);
        #[cfg(not(feature = "release"))]
        step(if wait { "watcher" } else { "watcher_no_wait" });
        self.s.sizes.shutdown();
        #[cfg(not(feature = "release"))]
        step("sizes");
    }
    /// Pane work routed by the window (`Services::outbox`, workspace::route).
    pub(crate) fn run_task(
        &mut self,
        ctx: &mut PaneContext<'_>,
        task: crate::workspace::route::PaneTask,
    ) {
        use crate::workspace::route::PaneTask;
        match task {
            PaneTask::Select(p) => self.accept_select(ctx, p),
            PaneTask::Rename(_) => {
                if self.s.visible {
                    ctx.ui
                        .input
                        .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
                }
                self.begin_rename(ctx);
            }
            PaneTask::Refresh(folders) => self.refresh_folders(ctx, &folders),
            PaneTask::Changed(paths) => {
                if let Some(disk) = &self.s.disk {
                    disk.changed(paths);
                }
            }
        }
    }
}

impl crate::workspace::HasId for PaneState {
    fn pane_id(&self) -> crate::workspace::PaneId {
        self.id
    }
}

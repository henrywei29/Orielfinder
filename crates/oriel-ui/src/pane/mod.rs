//! Browsing state for one pane; no access to the window's thread-local App.
pub mod address;
pub(crate) mod batch;
mod batch_ops;
pub mod bench;
pub mod breadcrumb;
pub mod browse;
mod client;
pub mod context_menu;
pub(crate) mod dialog;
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
pub(crate) mod navigate;
pub mod navigation;
pub(crate) mod ops;
pub(crate) mod progress;
pub mod recycle_page;
pub(crate) mod recycle_view;
pub mod rename;
pub mod selection;
pub mod shell;
pub(crate) mod sizes;
pub mod special;
pub mod state;
pub mod status;
pub(crate) mod thumb_bench;
pub mod thumbs;
pub(crate) mod thumbs_service;
pub(crate) mod toast;
pub mod tree;
pub(crate) mod tree_load;
pub mod typeahead;
pub mod types;
mod view_ops;
pub(crate) mod watch;
use crate::window::{
    close_pane as post_close, error, invalidate_pane as invalidate, record, record_at,
    SharedDiagnostics,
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
use std::{
    io,
    os::windows::ffi::OsStrExt,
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

pub(crate) struct Pane {
    pub(crate) location: special::Location,
    pub(crate) home_page: home_page::HomePage,
    pub(crate) home: home_view::Home,
    /// Recycle Bin page state (pure) and its service / dialogs.
    pub(crate) recycle: recycle_page::RecyclePage,
    pub(crate) bin: recycle_view::Bin,
    /// Last pointer y (DIP) for the bin marquee auto-scroll timer.
    pub(crate) bin_scroll_y: f32,
    /// The shared item model (listing, order, selection, type-ahead) of every view.
    pub(crate) model: FolderModel,
    pub(crate) miller: miller::State,
    pub(crate) views: Views,
    pub(crate) sort: SortState,
    pub(crate) prefs: ViewPrefs,
    /// False while a `--view` override is active and the user has not switched.
    pub(crate) persist_view: bool,
    pub(crate) metrics: Metrics,
    pub(crate) menu: menu::ViewMenu,
    pub(crate) navigation: crate::pane::navigation::Navigation,
    pub(crate) address: crate::pane::address::AddressBar,
    pub(crate) watch: watch::Watch,
    pub(crate) loading: crate::pane::state::Delay,
    pub(crate) nav_bench: Option<nav_bench::Run>,
    pub(crate) thumb_bench: Option<thumb_bench::Run>,
    #[cfg(not(feature = "release"))]
    pub(crate) test_hook: Option<oriel_core::cli::TestHook>,
    pub(crate) list_utf16: crate::pane::typeahead::Utf16Input,
    pub(crate) load: browse::StartupLoad,
    pub(crate) separator: String,
    pub(crate) decimal: String,
    pub(crate) shell: shell::Shell,
    pub(crate) thumbs: thumbs_service::Thumbs,
    pub(crate) sizes: sizes::Sizes,
    pub(crate) filter_bar: filter_bar::FilterBar,
    pub(crate) rename: rename::State,
    /// File-operation runtime (jobs, undo / redo, toasts, progress, dialogs; M4).
    pub(crate) ops: ops::Ops,
    /// Internal clipboard (copy / cut) and edit-command follow-ups (M4.3).
    pub(crate) clip: edit_ops::Clip,
    pub(crate) edit: edit_ops::EditState,
    /// Context menus: Shell menu STAs, ShellNew cache, pre-warm (M4.5).
    pub(crate) menus: menus::Menus,
    /// Action Log special page drawn over the content + status area.
    pub(crate) log_page: log_page::LogPage,
    pub(crate) tree_loads: tree_load::TreeLoads,
    pub(crate) status: crate::pane::status::StatusBar,
    pub(crate) first_list_frame: bool,
    pub(crate) bench: Option<Bench>,
    pub(crate) bench_frame: bool,
    tracking_client: bool,
    pub(crate) marquee: crate::views::marquee::Marquee,
    /// Drag source press / drop session (M4.6).
    pub(crate) drag: drag::Drag,
    marquee_timer: bool,
    marquee_cancel_generation: u64,
}

/// Temporary window resources for a pane operation; never owns App or TLS state.
pub(crate) struct PaneContext<'a> {
    pub hwnd: HWND,
    pub g: &'a Gfx,
    pub diag: &'a SharedDiagnostics,
    pub ui: &'a mut Demo,
    pub text: &'a mut Option<TextEngine>,
    pub settings: &'a mut Settings,
    pub dirty: &'a mut bool,
    pub first_frame: bool,
    pub gpu_finished: bool,
    pub closing: bool,
}
impl PaneContext<'_> {
    fn changed(&mut self, dirty: bool) {
        if dirty {
            *self.dirty = true;
            invalidate(self.hwnd);
        }
    }
}

impl Pane {
    pub(crate) fn new(
        cli: &Cli,
        settings: &Settings,
        load: browse::StartupLoad,
        window_slot: Arc<AtomicIsize>,
        action_log_path: std::path::PathBuf,
    ) -> Self {
        let strings = browse::strings();
        let mut model = FolderModel::new(strings);
        let sort = shell::sort_from_settings(settings);
        let mut prefs = ViewPrefs::load(settings);
        let persist_view = cli.view.is_none();
        if let Some(mode) = cli.view {
            prefs.mode = mode;
        }
        let mut views = Views::new(prefs.mode, strings);
        views.details =
            crate::views::details::Details::with_prefs(crate::views::details::columns::shared(
                crate::views::details::columns::Preferences::load(settings),
            ));
        views.miller.configure(settings);
        views
            .list
            .set_column_width(oriel_core::view_mode::list_column_width(
                settings.number_value(oriel_core::view_mode::KEY_LIST_COLUMN_WIDTH),
            ));
        model.order = sort.get(views.sort_slot());
        if views.mode == oriel_core::view_mode::ViewMode::Details {
            let group = views.details.prefs().borrow().prefs.group_by;
            model.set_group_by(group);
        }
        model.set_tree_enabled(matches!(
            views.mode,
            oriel_core::view_mode::ViewMode::Details | oriel_core::view_mode::ViewMode::List
        ));
        model.show_hidden = settings.bool_value("showHiddenFiles").unwrap_or(false);
        model.set_show_file_extensions(settings.bool_value("showFileExtensions").unwrap_or(true));
        let shell = shell::Shell::new(window_slot.clone());
        {
            let window = window_slot.clone();
            known::prefetch(move || {
                let raw = window.load(std::sync::atomic::Ordering::Acquire);
                if raw != 0 {
                    // Payload-free wake; a window created later reads the result directly.
                    let _ = platform::post(HWND(raw as *mut _), known::WM_KNOWN_FOLDERS);
                }
            });
        }
        let mut address = address::AddressBar::default();
        address.view_label = format!(
            "{}: {}",
            strings.view_button(),
            strings.view_name(views.mode)
        );
        Self {
            location: special::Location::Folder,
            home_page: Default::default(),
            home: home_view::Home::new(window_slot.clone()),
            recycle: Default::default(),
            bin: recycle_view::Bin::new(window_slot.clone()),
            bin_scroll_y: 0.0,
            model,
            miller: miller::State::new(window_slot.clone(), settings),
            views,
            sort,
            prefs,
            persist_view,
            metrics: Metrics::from_settings(settings),
            menu: Default::default(),
            navigation: crate::details::navigation::Navigation::new(load.path.clone()),
            address,
            watch: watch::Watch::new(window_slot.clone()),
            loading: Default::default(),
            nav_bench: nav_bench::Run::new(&cli.nav_bench, &load.path),
            thumb_bench: cli
                .thumb_bench_ui
                .as_ref()
                .map(|p| thumb_bench::Run::new(p.clone(), load.path.clone())),
            #[cfg(not(feature = "release"))]
            test_hook: cli.test_hook.clone(),
            list_utf16: Default::default(),
            load,
            separator: browse::separator(),
            decimal: browse::decimal(),
            shell,
            sizes: sizes::Sizes::new(window_slot.clone()),
            filter_bar: Default::default(),
            rename: rename::State::new(action_log_path, window_slot.clone()),
            ops: ops::Ops::new(window_slot.clone(), settings),
            clip: edit_ops::Clip::new(window_slot.clone()),
            menus: menus::Menus::new(window_slot.clone()),
            edit: Default::default(),
            log_page: Default::default(),
            tree_loads: tree_load::TreeLoads::new(window_slot.clone()),
            thumbs: thumbs_service::Thumbs::new(window_slot),
            status: Default::default(),
            first_list_frame: false,
            bench: cli.scroll_bench.then(|| {
                Bench::new(
                    cli.scroll_frames.unwrap_or(600),
                    cli.scroll_speed.unwrap_or(6000.0),
                )
            }),
            bench_frame: false,
            tracking_client: false,
            marquee: Default::default(),
            drag: Default::default(),
            marquee_timer: false,
            marquee_cancel_generation: 0,
        }
    }
    pub(crate) fn layout(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(r) = ctx.ui.rects.get(ctx.ui.content) {
            let rect = [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32];
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            if self.location == special::Location::Folder {
                let rect = self.filter_layout(ctx.hwnd, rect, scale);
                let (model, metrics) = (&self.model, self.metrics);
                self.views
                    .active_mut()
                    .layout(model, rect, ctx.g.dpi() as u32, metrics);
            } else if self.location == special::Location::RecycleBin {
                // The filter bar strip belongs to the bin while it is shown.
                let rect = self.filter_layout(ctx.hwnd, rect, scale);
                let metrics = self.metrics;
                self.recycle.layout(rect.map(|v| v / scale), metrics);
            } else {
                self.home_page
                    .layout(rect, ctx.g.dpi() as u32, self.metrics);
            }
        }
        if let (Some(c), Some(s)) = (
            ctx.ui.rects.get(ctx.ui.content),
            ctx.ui.rects.get(ctx.ui.status),
        ) {
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            self.log_page.rect = [
                c.left as f32 / scale,
                c.top as f32 / scale,
                c.right as f32 / scale,
                s.bottom as f32 / scale,
            ];
            self.log_page.clamp_scroll();
        }
        if let (Some(c), Some(s)) = (
            ctx.ui.rects.get(ctx.ui.content),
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
            self.status.layout(
                [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32],
                ctx.g.dpi() as u32,
            );
        }
        self.rename_relayout(ctx);
    }
    pub(crate) fn draw(&self, frame: &Frame<'_>, ui: &Demo, client: [f32; 2]) {
        self.draw_main(frame, ui, client);
        // Progress panel, toast and modal dialogs sit above every page.
        self.draw_overlays(frame);
    }
    fn draw_main(&self, frame: &Frame<'_>, ui: &Demo, client: [f32; 2]) {
        self.prepare_fallback_icons(frame);
        let editing = ui.input.focused == Some(ui.path);
        let list_focus =
            ui.input.focused == Some(ui.content) && ui.input.active && ui.input.keyboard_cues;
        self.address.draw(frame, ui, editing);
        if self.log_page.open {
            self.log_page
                .draw(frame, ui.input.keyboard_cues && ui.input.active);
            self.menu.draw(frame);
            self.address.draw_tooltip(frame, ui, client);
            return;
        }
        if self.location != special::Location::Folder {
            if self.location == special::Location::Home {
                self.home_page.draw(frame, list_focus);
            } else {
                self.recycle.draw(frame, list_focus, ui.input.active);
                self.draw_filter_bar(frame);
            }
            self.status.draw(frame);
            self.menu.draw(frame);
            self.address.draw_tooltip(frame, ui, client);
            return;
        }
        self.views
            .active()
            .draw(&self.model, frame, list_focus, ui.input.active);
        self.draw_filter_bar(frame);
        self.draw_rename_error(frame);
        self.draw_marquee(frame, frame.dpi_scale());
        self.draw_drop_highlight(frame);
        self.status.draw(frame);
        self.menu.draw(frame);
        self.address.draw_tooltip(frame, ui, client);
    }
    pub(crate) fn draw_fallback(&self, frame: &Frame<'_>, active: bool) {
        if self.location != special::Location::Folder {
            if self.location == special::Location::Home {
                self.home_page.draw(frame, false);
            } else {
                self.recycle.draw(frame, false, active);
            }
            return;
        }
        self.prepare_fallback_icons(frame);
        self.views.active().draw(&self.model, frame, false, active);
    }
    fn prepare_fallback_icons(&self, frame: &Frame<'_>) {
        // Warm the generic file and folder icons before drawing any
        // thumbnails, including the first frame after GPU upgrade/device loss.
        // Zero opacity only warms the cache; every deferred cell can then draw
        // its resident file/folder fallback without spending an upload.
        for folder in [false, true] {
            if let Some(i) = self.model.icons.generic_icon(folder) {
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
    pub(crate) fn layouts_created(&self) -> usize {
        self.views.active().layouts_created()
    }
    pub(crate) fn view(&self) -> &dyn View {
        self.views.active()
    }
    pub(crate) fn ensure_focus_visible(&mut self) {
        if self.location != special::Location::Folder {
            return;
        }
        let model = &self.model;
        self.views.active_mut().ensure_focus_visible(model);
    }
    pub(crate) fn current_path(&self) -> &std::path::Path {
        &self.navigation.current
    }
    pub(crate) fn edit_path(&self) -> Vec<u16> {
        if let Some(address) = self.location.address() {
            return address.encode_utf16().chain(Some(0)).collect();
        }
        self.navigation
            .loading
            .as_ref()
            .unwrap_or(&self.navigation.current)
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect()
    }
    pub(crate) fn shutdown(&mut self, ctx: &mut PaneContext<'_>) {
        self.ops.shutdown();
        self.menus.shutdown();
        platform::kill_timer(ctx.hwnd, menus::TIMER_PREWARM);
        self.clear_home_hover(ctx);
        self.home.shutdown();
        self.shutdown_bin(ctx.hwnd);
        self.shutdown_rename();
        self.finish_marquee(ctx);
        self.drag_shutdown(ctx);
        self.cancel_miller_open(ctx);
        self.clear_miller_watchers();
        self.miller.work.cancel();
        platform::kill_timer(ctx.hwnd, thumb_bench::TIMER_THUMB_BENCH);
        self.load.loader.cancel();
        self.stop_watch(ctx, true);
        let thumb_start = std::time::Instant::now();
        let thumbs = self.thumbs.stop_service();
        platform::kill_timer(ctx.hwnd, thumbs_service::TIMER_THUMBS_CLEANUP);
        if let Some(service) = thumbs {
            let _ = service.wait_stopped(Duration::ZERO);
        }
        let thumb_ms = thumb_start.elapsed().as_secs_f64() * 1000.0;
        self.sizes.shutdown();
        let icon_start = std::time::Instant::now();
        if let Some(service) = self.shell.take_service() {
            let _ = service.shutdown(Duration::from_millis(50));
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
}

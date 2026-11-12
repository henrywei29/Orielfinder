//! Browsing state for one pane; no access to the window's thread-local App.
pub mod address;
pub mod bench;
pub mod breadcrumb;
pub mod browse;
mod client;
pub mod double_click;
pub mod format;
pub mod icons;
mod list_input;
pub mod menu;
pub mod model;
pub(crate) mod nav_bench;
pub(crate) mod navigate;
pub mod navigation;
pub mod selection;
pub mod shell;
pub mod state;
pub mod status;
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

pub(crate) struct Pane {
    /// The shared item model (listing, order, selection, type-ahead) of every view.
    pub(crate) model: FolderModel,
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
    #[cfg(not(feature = "release"))]
    pub(crate) test_hook: Option<oriel_core::cli::TestHook>,
    pub(crate) list_utf16: crate::pane::typeahead::Utf16Input,
    pub(crate) load: browse::StartupLoad,
    pub(crate) separator: String,
    pub(crate) decimal: String,
    pub(crate) shell: shell::Shell,
    pub(crate) status: crate::pane::status::StatusBar,
    pub(crate) first_list_frame: bool,
    pub(crate) bench: Option<Bench>,
    pub(crate) bench_frame: bool,
    tracking_client: bool,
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
        views
            .list
            .set_column_width(oriel_core::view_mode::list_column_width(
                settings.number_value(oriel_core::view_mode::KEY_LIST_COLUMN_WIDTH),
            ));
        model.order = sort.get(views.sort_slot());
        model.show_hidden = settings.bool_value("showHiddenFiles").unwrap_or(false);
        model.set_show_file_extensions(settings.bool_value("showFileExtensions").unwrap_or(true));
        let shell = shell::Shell::new(window_slot.clone());
        let mut address = address::AddressBar::default();
        address.view_label = format!(
            "{}: {}",
            strings.view_button(),
            strings.view_name(views.mode)
        );
        Self {
            model,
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
            #[cfg(not(feature = "release"))]
            test_hook: cli.test_hook.clone(),
            list_utf16: Default::default(),
            load,
            separator: browse::separator(),
            decimal: browse::decimal(),
            shell,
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
        }
    }
    pub(crate) fn layout(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(r) = ctx.ui.rects.get(ctx.ui.content) {
            let rect = [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32];
            let (model, metrics) = (&self.model, self.metrics);
            self.views
                .active_mut()
                .layout(model, rect, ctx.g.dpi() as u32, metrics);
        }
        if let Some(r) = ctx.ui.rects.get(ctx.ui.status) {
            self.status.layout(
                [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32],
                ctx.g.dpi() as u32,
            );
        }
    }
    pub(crate) fn draw(&self, frame: &Frame<'_>, ui: &Demo, client: [f32; 2]) {
        let editing = ui.input.focused == Some(ui.path);
        let list_focus =
            ui.input.focused == Some(ui.content) && ui.input.active && ui.input.keyboard_cues;
        self.address.draw(frame, ui, editing);
        self.views
            .active()
            .draw(&self.model, frame, list_focus, ui.input.active);
        self.status.draw(frame);
        self.menu.draw(frame);
        self.address.draw_tooltip(frame, ui, client);
    }
    pub(crate) fn draw_fallback(&self, frame: &Frame<'_>, active: bool) {
        self.views.active().draw(&self.model, frame, false, active);
    }
    pub(crate) fn layouts_created(&self) -> usize {
        self.views.active().layouts_created()
    }
    pub(crate) fn view(&self) -> &dyn View {
        self.views.active()
    }
    pub(crate) fn ensure_focus_visible(&mut self) {
        let model = &self.model;
        self.views.active_mut().ensure_focus_visible(model);
    }
    pub(crate) fn current_path(&self) -> &std::path::Path {
        &self.navigation.current
    }
    pub(crate) fn edit_path(&self) -> Vec<u16> {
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
        self.load.loader.cancel();
        self.stop_watch(ctx, true);
        self.shell.shutdown();
    }
}

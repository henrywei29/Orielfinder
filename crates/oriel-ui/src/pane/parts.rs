//! The two halves of today's pane (M5.1, prd decision 3): window-level
//! [`Services`] (one per window) and per-pane [`PaneState`] (one per pane, keyed
//! by [`PaneId`] in the window's arena). [`super::Pane`] borrows one of each.
use super::*;
use crate::workspace::PaneId;
use std::os::windows::ffi::OsStrExt;

/// Window-level services shared by every pane of a window.
pub(crate) struct Services {
    pub(crate) search: crate::window::search::worker::Owner,
    pub(crate) preview: crate::window::preview::Worker,
    /// File-operation runtime (jobs, undo / redo, toasts, progress, dialogs; M4).
    pub(crate) ops: ops::Ops,
    /// Internal clipboard (copy / cut) and edit-command follow-ups (M4.3).
    pub(crate) clip: edit_ops::Clip,
    /// Delete confirmation and job → follow-up bookkeeping (window-level; every
    /// entry names the pane that issued it).
    pub(crate) edit: edit_ops::EditState,
    /// Context menus: Shell menu STAs, ShellNew cache, pre-warm (M4.5).
    pub(crate) menus: menus::Menus,
    /// Shell icon / type-name / open service (results routed by pane tag).
    pub(crate) shell: shell::Shell,
    pub(crate) thumbs: thumbs_service::Thumbs,
    /// Drag source press / drop session (M4.6).
    pub(crate) drag: drag::Drag,
    pub(crate) status: crate::pane::status::StatusBar,
    pub(crate) bench: Option<Bench>,
    pub(crate) bench_frame: bool,
    pub(crate) nav_bench: Option<nav_bench::Run>,
    pub(crate) thumb_bench: Option<thumb_bench::Run>,
    #[cfg(not(feature = "release"))]
    pub(crate) test_hook: Option<oriel_core::cli::TestHook>,
    pub(crate) first_list_frame: bool,
    /// Ctrl+N / `--new-window` (M5.3): request time; `window_new` is recorded
    /// with this window's first list frame.
    pub(crate) window_new: Option<std::time::Instant>,
    pub(crate) separator: String,
    pub(crate) decimal: String,
    /// WM_CHAR surrogate assembly (keyboard input belongs to the window).
    pub(crate) list_utf16: crate::pane::typeahead::Utf16Input,
    /// `TrackMouseEvent` state of the window's client area.
    pub(crate) tracking_client: bool,
    /// Pane work that a window-level service produced (job follow-ups, refreshes);
    /// drained by the window after every pane call and routed by pane id.
    pub(crate) outbox: Vec<crate::workspace::route::PaneTask>,
    pub(crate) tab_requests: Vec<crate::window::tabs::TabRequest>,
    pub(crate) session_fallbacks: Vec<(PaneId, &'static str)>,
    pub(crate) bin_changed: bool,
    pub(crate) emptying: Option<recycle_view::Emptying>,
    pub(crate) empty_check: Option<recycle_view::EmptyCheck>,
    /// The window's HWND slot (window-level wakes, `WPARAM` 0).
    pub(crate) window: Arc<AtomicIsize>,
    /// The action log (one store per window; rename, file operations, log page).
    pub(crate) action_log: Option<Arc<oriel_ops::action_log::ActionLog>>,
    pub(super) log_work: log_view::LogWork,
    pub(crate) action_log_path: std::path::PathBuf,
}

/// Browsing state of one pane.
pub(crate) struct PaneState {
    pub(crate) group_present: Option<std::time::Instant>,
    pub(super) cloud_tip: Option<super::cloud_badge::Tooltip>,
    pub(crate) password: super::password::State,
    pub(crate) archive_out: Option<Box<super::shell::ArchiveOut>>,
    pub(crate) shortcut: std::cell::LazyCell<super::shell::ShortcutInbox>,
    pub(crate) category_seq: u64,
    pub(crate) tag_lookup: Option<u64>,
    pub(crate) search: super::search::State,
    pub(crate) preview: crate::window::preview::State,
    pub(crate) git_bar: crate::window::git::PaneBar,
    pub(crate) id: PaneId,
    pub(crate) visible: bool,
    pub(crate) location: special::Location,
    pub(crate) disk: Option<Box<super::disk_view::DiskView>>,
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
    /// Reject touchpad deltas queued before a user reorder changed the viewport.
    pub(crate) user_sort_revision: u64,
    pub(crate) prefs: ViewPrefs,
    /// False while a `--view` override is active and the user has not switched.
    pub(crate) persist_view: bool,
    pub(crate) metrics: Metrics,
    pub(crate) menu: menu::ViewMenu,
    pub(crate) navigation: crate::pane::navigation::Navigation,
    pub(crate) address: crate::pane::address::AddressBar,
    pub(crate) watch: watch::Watch,
    pub(crate) loading: crate::pane::state::Delay,
    pub(crate) load: browse::StartupLoad,
    pub(crate) session_load: Option<u64>,
    pub(crate) session_start: Option<oriel_core::session::TabRecord>,
    pub(crate) lazy_started: Option<std::time::Instant>,
    pub(crate) filter_bar: filter_bar::FilterBar,
    pub(crate) rename: rename::State,
    /// Smart selection / rename waiting for this pane's next listing.
    pub(crate) pending_select: Option<edit_ops::PendingSelect>,
    /// Page state used by the Action Log tool.
    pub(crate) log_page: log_page::LogPage,
    pub(crate) tree_loads: tree_load::TreeLoads,
    /// Folder sizes of this pane's Details rows: per pane because navigation
    /// cancels every queued calculation and the bookkeeping maps rows of this
    /// listing (a shared pool would let one pane cancel another's work).
    pub(crate) sizes: sizes::Sizes,
    pub(crate) marquee: crate::views::marquee::Marquee,
    pub(crate) marquee_timer: bool,
    pub(crate) marquee_cancel_generation: u64,
    /// Per-pane planning keys of the shared icon / thumbnail services (M5.7):
    /// with two visible panes a window-wide key would make both re-plan (and
    /// rescan their listings) every frame.
    pub(crate) plan: PlanKeys,
}
#[derive(Default)]
pub(crate) struct PlanKeys {
    /// Listing whose distinct extensions were already planned for type names.
    pub(crate) typed_listing: (usize, u64, usize, usize),
    pub(crate) icons: Option<(usize, usize, u64, u64, u64)>,
    /// Listing already scanned for worker-only thumbnail types.
    pub(crate) thumbs_scanned: Option<Arc<oriel_fs::FolderListing>>,
}

impl Services {
    pub(crate) fn new(
        cli: &Cli,
        settings: &Settings,
        initial: &std::path::Path,
        window_slot: Arc<AtomicIsize>,
        action_log_path: std::path::PathBuf,
    ) -> Self {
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
        Self {
            preview: Default::default(),
            search: Default::default(),
            ops: ops::Ops::new(window_slot.clone(), settings),
            clip: edit_ops::Clip::new(window_slot.clone()),
            edit: Default::default(),
            menus: menus::Menus::new(window_slot.clone()),
            shell: shell::Shell::new(window_slot.clone()),
            thumbs: thumbs_service::Thumbs::new(window_slot.clone()),
            drag: Default::default(),
            status: Default::default(),
            bench: cli.scroll_bench.then(|| {
                Bench::new(
                    cli.scroll_frames.unwrap_or(600),
                    cli.scroll_speed.unwrap_or(6000.0),
                )
            }),
            bench_frame: false,
            nav_bench: nav_bench::Run::new(&cli.nav_bench, initial),
            thumb_bench: cli
                .thumb_bench_ui
                .as_ref()
                .map(|p| thumb_bench::Run::new(p.clone(), initial.to_path_buf())),
            #[cfg(not(feature = "release"))]
            test_hook: cli.test_hook.clone(),
            first_list_frame: false,
            window_new: None,
            separator: browse::separator(),
            decimal: browse::decimal(),
            list_utf16: Default::default(),
            tracking_client: false,
            outbox: Vec::new(),
            tab_requests: Vec::new(),
            session_fallbacks: Vec::new(),
            bin_changed: false,
            emptying: None,
            empty_check: None,
            window: window_slot,
            action_log: None,
            log_work: Default::default(),
            action_log_path,
        }
    }
}

impl PaneState {
    pub(crate) fn edit_path(&self) -> Vec<u16> {
        if let Some(disk) = &self.disk {
            return disk.root.as_os_str().encode_wide().chain(Some(0)).collect();
        }
        if let Some(address) = self.location.address() {
            return address.encode_utf16().chain(Some(0)).collect();
        }
        let path = match &self.navigation.loading {
            Some(loading) => loading,
            None if self.search.is_whole_computer() => return vec![0],
            None => &self.navigation.current,
        };
        if let Some(l) = oriel_core::location::VirtualLocation::from_path(path) {
            return l.display_text().encode_utf16().chain(Some(0)).collect();
        }
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    /// `view_override`: a `--view` mode for this pane (the cold-start pane only).
    pub(crate) fn new(
        id: PaneId,
        view_override: Option<oriel_core::view_mode::ViewMode>,
        settings: &Settings,
        load: browse::StartupLoad,
        window_slot: Arc<AtomicIsize>,
    ) -> Self {
        let wake = crate::workspace::Wake::new(window_slot, id);
        let strings = browse::strings();
        let mut model = FolderModel::new(strings);
        let sort = shell::sort_from_settings(settings);
        let mut prefs = ViewPrefs::load(settings);
        let persist_view = view_override.is_none();
        if let Some(mode) = view_override {
            prefs.mode = mode;
        }
        let mut views = Views::new(prefs.mode, strings);
        views.explicit_group_by = settings
            .string_value("ExplicitViewGroupBy")
            .and_then(super::group::GroupBy::from_id)
            .unwrap_or_default();
        views.details =
            crate::views::details::Details::with_prefs(crate::views::details::columns::shared(
                crate::views::details::columns::Preferences::load(settings),
            ));
        views.miller.configure(settings);
        views.set_checkboxes(settings.bool_value("ShowCheckboxes").unwrap_or(false));
        views
            .list
            .set_column_width(oriel_core::view_mode::list_column_width(
                settings.number_value(oriel_core::view_mode::KEY_LIST_COLUMN_WIDTH),
            ));
        model.order = sort.get(views.sort_slot());
        if views.mode == oriel_core::view_mode::ViewMode::Details {
            let group = views.details.prefs().borrow().prefs.group_by;
            model.configure_groups(group, true);
        } else if views.mode == oriel_core::view_mode::ViewMode::List || views.mode.is_icon() {
            model.configure_groups(views.explicit_group_by, true);
        }
        model.set_tree_enabled(matches!(
            views.mode,
            oriel_core::view_mode::ViewMode::Details | oriel_core::view_mode::ViewMode::List
        ));
        model.show_hidden = settings.bool_value("showHiddenFiles").unwrap_or(false);
        model.set_show_file_extensions(settings.bool_value("showFileExtensions").unwrap_or(true));
        Self {
            archive_out: None,
            password: Default::default(),
            group_present: None,
            shortcut: std::cell::LazyCell::new(Default::default),
            category_seq: 0,
            tag_lookup: None,
            preview: crate::window::preview::State::new(settings),
            git_bar: Default::default(),
            search: Default::default(),
            plan: PlanKeys::default(),
            id,
            visible: true,
            location: special::Location::Folder,
            disk: None,
            home_page: Default::default(),
            cloud_tip: None,
            home: home_view::Home::new(wake.clone()),
            recycle: Default::default(),
            bin: recycle_view::Bin::new(wake.clone()),
            bin_scroll_y: 0.0,
            model,
            miller: miller::State::new(wake.clone(), settings),
            views,
            sort,
            user_sort_revision: 0,
            prefs,
            persist_view,
            metrics: Metrics::from_settings(settings),
            menu: Default::default(),
            navigation: crate::details::navigation::Navigation::new(load.path.clone()),
            address: Default::default(),
            session_load: None,
            session_start: None,
            lazy_started: None,
            watch: watch::Watch::new(wake.clone()),
            loading: Default::default(),
            load,
            filter_bar: Default::default(),
            rename: rename::State::new(wake.clone()),
            pending_select: None,
            log_page: Default::default(),
            sizes: sizes::Sizes::new(wake.clone()),
            tree_loads: tree_load::TreeLoads::new(wake),
            marquee: Default::default(),
            marquee_timer: false,
            marquee_cancel_generation: 0,
        }
    }
}

/// Test-only owned pair (one pane with its own services) for pane unit tests.
#[cfg(test)]
pub(crate) struct OwnedPane {
    pub(crate) w: Services,
    pub(crate) s: PaneState,
}
#[cfg(test)]
impl OwnedPane {
    pub(crate) fn new(
        cli: &Cli,
        settings: &Settings,
        load: browse::StartupLoad,
        window_slot: Arc<AtomicIsize>,
        action_log_path: std::path::PathBuf,
    ) -> Self {
        let id = PaneId::next();
        load.wake.set_pane(id);
        Self {
            w: Services::new(
                cli,
                settings,
                &load.path,
                window_slot.clone(),
                action_log_path,
            ),
            s: PaneState::new(id, cli.view, settings, load, window_slot),
        }
    }
    pub(crate) fn as_pane(&mut self) -> super::Pane<'_> {
        super::Pane {
            w: &mut self.w,
            s: &mut self.s,
        }
    }
}

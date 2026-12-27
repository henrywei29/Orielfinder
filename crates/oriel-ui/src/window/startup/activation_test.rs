use super::*;
use crate::workspace::{Arrangement, Layout, Workspace};
use command_bar::{BAR_LAYOUTS, BAR_SYNCS, BAR_UPDATES};
use oriel_core::settings::SettingsStore;
use watch::WATCH_UPDATES;

thread_local! {
    pub(super) static BEFORE_SHOW: Cell<Option<fn(&mut App)>> = const { Cell::new(None) };
}

#[test]
fn repeated_grid_pane_activation_skips_watch_and_toolbar_updates() {
    with_hidden_app(check_grid);
}

pub(in crate::window) fn with_hidden_app(check: fn(&mut App)) {
    let root_guard = oriel_core::test_root::TestDir::new("tmp", "oriel-grid");
    let root = root_guard.path().to_owned();
    let folder = root.join("folder");
    std::fs::create_dir_all(&folder).unwrap();
    let paths = AppPaths::from_local_app_data(root);
    let clock = ProcessClock::new().unwrap();
    let log = Logger::open(&paths, clock).unwrap();
    let diag = Rc::new(RefCell::new(Diagnostics::new(log.clone(), None, clock)));
    let settings = Settings::default();
    let shared = hub::Shared {
        store: SettingsStore::new(&settings, paths.settings()),
        log,
        clock,
        paths,
        perf: None,
    };
    let spec = Spec {
        extract: None,
        no: 1,
        primary: true,
        rect: None,
        icon_size: None,
        started: None,
        follow: None,
        tool: None,
        transfer: None,
        session: None,
        session_id: None,
        restore_folder: false,
    };
    let cli = Cli::parse([folder.clone().into_os_string()]).unwrap();
    let load = start_load(Some(folder)).unwrap();
    BEFORE_SHOW.set(Some(check));
    run_window(&cli, diag, settings, &shared, load, spec).unwrap();
    assert!(BEFORE_SHOW.take().is_none());
}

fn check_grid(app: &mut App) {
    app.dev_multi_start(4);
    assert!(matches!(
        app.win.panes.active_tab().workspace,
        Workspace::Multi {
            layout: Layout::Tiled,
            arrangement: Arrangement::Grid,
            ..
        }
    ));
    let ids = app.win.panes.visible();
    assert_eq!(ids.len(), 4);
    assert!(BAR_LAYOUTS.get() > 0);
    assert!(BAR_UPDATES.get() > 0);
    // Positive control for the deferred watcher path, without pumping messages.
    let before = WATCH_UPDATES.get();
    app.on_pane(ids[0], |pane, ctx| pane.schedule_watch(ctx));
    assert_eq!(WATCH_UPDATES.get(), before + 1);

    for id in [ids[3], ids[0]] {
        let r = app
            .ui
            .rects
            .get(app.ui.bank(app.slot_of(id)).content)
            .unwrap();
        let point = POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        let syncs = BAR_SYNCS.get();
        assert_ne!(app.win.panes.active_id(), id);
        app.press_activates(point);
        assert_eq!(app.win.panes.active_id(), id);
        assert_eq!(BAR_SYNCS.get(), syncs + 1);
        let watches = WATCH_UPDATES.get();
        let layouts = BAR_LAYOUTS.get();
        let updates = BAR_UPDATES.get();
        for _ in 0..4 {
            let syncs = BAR_SYNCS.get();
            app.press_activates(point);
            assert!(!app.activate_pane(id, true));
            app.follow_focus();
            assert_eq!(app.win.panes.active_id(), id);
            assert_eq!(BAR_SYNCS.get(), syncs);
            // Normal pane dispatch checks toolbar state even when unchanged.
            app.after_pane_call();
            assert_eq!(WATCH_UPDATES.get(), watches);
            assert_eq!(BAR_LAYOUTS.get(), layouts);
            assert_eq!(BAR_UPDATES.get(), updates);
        }
    }
}

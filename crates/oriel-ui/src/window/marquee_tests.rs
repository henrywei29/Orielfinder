//! Pane/native-boundary regression: toolbar Input::pressed is deliberately None
//! for the content element. No mouse movement or OS input events are injected.
use super::*;
use crate::{
    pane::{browse::StartupLoad, model::FolderModel},
    strings::EN,
    views::{marquee::Phase, ViewMode},
};

struct TestWindow(HWND);
impl Drop for TestWindow {
    fn drop(&mut self) {
        // SAFETY: test-owned window, destroyed on its creating thread.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
#[test]
fn content_press_survives_preparation_drag_scroll_cancel_and_click_release() {
    // SAFETY: built-in STATIC class; hidden test window, no activation/input.
    let window = TestWindow(unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!("Marquee pane test"),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            900,
            600,
            HWND::default(),
            HMENU::default(),
            HINSTANCE::default(),
            None,
        )
        .unwrap()
    });
    // SAFETY: graphics and HWND stay on this test thread; shutdown before HWND.
    let g = unsafe { Gfx::new_soft(window.0, 96, |_| {}).unwrap() };
    let mut ui = Demo::new((900, 600), 96);
    let mut settings = Settings::default();
    let mut text = None;
    let mut dirty = false;
    let clock = oriel_core::perf::ProcessClock::new().unwrap();
    let paths = AppPaths::from_local_app_data(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../build")
            .join(format!("r2-pane-test-{}", std::process::id())),
    );
    let log = oriel_core::log::Logger::open(&paths, clock).unwrap();
    let diag = std::rc::Rc::new(std::cell::RefCell::new(
        super::diagnostics::Diagnostics::new(log, None, clock),
    ));
    let (sender, results) = mpsc::channel();
    let loader = oriel_fs::FolderLoader::new(move |result| {
        let _ = sender.send(result);
    })
    .unwrap();
    let wake = browse::Wake::default();
    let load = StartupLoad {
        loader,
        results,
        wake: wake.clone(),
        generation: 0,
        path: "D:/test".into(),
        initial_error: None,
        fallback: None,
    };
    let mut pane = crate::pane::parts::OwnedPane::new(
        &oriel_core::cli::Cli::default(),
        &settings,
        load,
        wake.window,
        paths.action_log(),
    );
    pane.s.views.set_mode(ViewMode::Details);
    pane.s.model = FolderModel::new(&EN);
    pane.s.model.set_listing(Arc::new(oriel_fs::FolderListing {
        entries: (0..100)
            .map(|i| {
                oriel_fs::Entry::new(
                    format!("a{i}.jpg").encode_utf16().collect(),
                    if i == 0 { 0x10 } else { 0 },
                    1,
                    2,
                )
                .unwrap()
            })
            .collect(),
        directory_mtime: 0,
        timings: Default::default(),
    }));
    let mut nav_popup = Default::default();
    let mut ctx = crate::pane::PaneContext {
        hwnd: window.0,
        g: &g,
        diag: &diag,
        ui: &mut ui,
        text: &mut text,
        nav_popup: &mut nav_popup,
        settings: &mut settings,
        store: None,
        dirty: &mut dirty,
        first_frame: true,
        gpu_finished: false,
        closing: false,
        active: true,
    };
    pane.as_pane().layout(&mut ctx);
    let body = pane.as_pane().view().body();
    let point = POINT {
        x: 800,
        y: body[1] as i32 + 2,
    };
    pane.s.model.typeahead.input('x', 0, |a, b| a == b);
    assert_eq!(
        pane.as_pane().pointer_down(&mut ctx, point, 0, false),
        Some(true)
    );
    assert!(ctx.ui.input.pressed.is_none());
    assert!(
        pane.s.model.typeahead.buffer().is_empty(),
        "blank presses must clear type-ahead like ordinary clicks"
    );
    assert_eq!(pane.s.marquee.phase(), Phase::Starting);
    pane.as_pane().prepare_details(&mut ctx);
    assert_eq!(
        pane.s.marquee.phase(),
        Phase::Starting,
        "content press must survive paint with no toolbar button pressed"
    );
    let end = POINT {
        x: 300,
        y: body[1] as i32 + 100,
    };
    pane.as_pane().mouse_move(&mut ctx, end);
    assert_eq!(pane.s.marquee.phase(), Phase::Active);
    assert!(!pane.s.model.selection.selected.is_empty());
    pane.s.views.active_mut().bench_scroll(&pane.s.model, 20.0);
    pane.as_pane().marquee_tick(&mut ctx);
    let r = pane.s.marquee.rect().unwrap();
    assert_eq!(
        r[3],
        100.0 + 20.0,
        "stationary pointer endpoint must follow scrolling"
    );
    let selected = pane.s.model.selection.selected.clone();
    // Frozen WM_CANCELMODE calls this existing method, even for content presses.
    ctx.ui.input.cancel_press();
    pane.as_pane().prepare_details(&mut ctx);
    assert_eq!(pane.s.marquee.phase(), Phase::Inactive);
    assert_eq!(pane.s.model.selection.selected, selected);
    pane.s.views.active_mut().set_scroll(&pane.s.model, 0.0);
    pane.s.model.selection.selected.clear();
    pane.as_pane().pointer_down(&mut ctx, point, 0, false);
    pane.as_pane().prepare_details(&mut ctx);
    pane.as_pane().pointer_up(&mut ctx, point);
    assert!(pane.s.model.selection.selected.contains(&0));
    // A Shell/job rename follow-up to a hidden tab must not move another tab's
    // focus or create a native editor. It can start after normal activation.
    ctx.ui.input.focus(&ctx.ui.tree, Some(ctx.ui.path), false);
    pane.s.visible = false;
    let id = pane.s.id;
    pane.as_pane()
        .run_task(&mut ctx, crate::workspace::route::PaneTask::Rename(id));
    assert_eq!(ctx.ui.input.focused, Some(ctx.ui.path));
    assert!(pane.s.rename.editor.is_none());
    assert!(pane.s.rename.deferred);
    pane.s.visible = true;
    ctx.ui
        .input
        .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
    pane.as_pane().begin_rename(&mut ctx);
    assert!(pane.s.rename.editor.is_some());
    assert!(!pane.s.rename.deferred);
    pane.as_pane().finish_rename(&mut ctx, true, false);
    let generation = pane.s.load.generation;
    pane.as_pane().pointer_down(&mut ctx, point, 0, true);
    assert!(
        pane.s.load.generation > generation,
        "second blank-area click must still open the selected folder"
    );
    pane.as_pane().pointer_up(&mut ctx, point);
    pane.as_pane().shutdown(&mut ctx);
    drop(pane);
    g.shutdown();
}

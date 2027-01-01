//! Pane/native-boundary regressions for content and Details headers.
//! No mouse movement or OS input events are injected.
use super::*;
use crate::{
    pane::{browse::StartupLoad, model::FolderModel, parts::OwnedPane, PaneContext},
    strings::EN,
    views::{details::columns::Column, marquee::Phase, View, ViewMode},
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
pub(crate) fn with_pane(test: fn(&mut OwnedPane, &mut PaneContext<'_>)) {
    // SAFETY: built-in STATIC class; hidden test window, no activation/input.
    let window = TestWindow(unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!("Marquee pane test"),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            1400,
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
    let mut ui = Demo::new((1400, 600), 96);
    let mut settings = Settings::default();
    let mut text = None;
    let mut dirty = false;
    let clock = oriel_core::perf::ProcessClock::new().unwrap();
    let dir = oriel_core::test_root::TestDir::new("r2-pane-test", "pane");
    let paths = AppPaths::from_local_app_data(dir.path());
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
    test(&mut pane, &mut ctx);
    pane.as_pane().shutdown(&mut ctx);
    drop(pane);
    g.shutdown();
}

#[test]
fn details_groups_click_and_paint() {
    with_pane(|owned, ctx| {
        use crate::{pane::group::GroupBy, theme::Palette, views::Metrics};
        let mut pane = owned.as_pane();
        pane.s.model.set_strings(&crate::strings::ZH);
        pane.s.model.set_listing(Arc::new(oriel_fs::FolderListing {
            entries: [
                "产品说明.pdf",
                "会议记录.pdf",
                "设计草图.png",
                "界面示例.png",
                "更新说明.txt",
                "项目计划.txt",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                oriel_fs::Entry::new(name.encode_utf16().collect(), 0, 4200 + i as u64 * 900, 0)
                    .unwrap()
            })
            .collect(),
            directory_mtime: 0,
            timings: Default::default(),
        }));
        pane.s.views.details.prefs().borrow_mut().prefs.group_by = GroupBy::Type;
        pane.apply_grouping();
        let engine = oriel_render::TextEngine::new().unwrap();
        let size = [880, 330];
        let rect = [0., 0., size[0] as f32, size[1] as f32];
        let view = &mut pane.s.views.details;
        let client = view.rect;
        view.set_checkboxes(true);
        view.layout(&pane.s.model, rect, 96, Metrics::default());
        let row = view.columns.row_height;
        let top = view.body()[1];
        let old_palette = crate::theme::palette();
        let click = |pane: &mut crate::pane::Pane<'_>, ctx: &mut PaneContext<'_>, r: usize| {
            let body = pane.s.views.details.body();
            let point = POINT {
                x: (body[0] + 80.) as i32,
                y: (body[1] + (r as f32 + 0.5) * row) as i32,
            };
            pane.pointer_down(ctx, point, 0, false);
            pane.pointer_up(ctx, point);
            assert_eq!(pane.s.marquee.phase(), Phase::Inactive);
        };
        for (state, clicks, count) in [
            ("expanded", &[][..], 6),
            ("collapsed", &[3][..], 4),
            ("all-collapsed", &[0, 2][..], 0),
        ] {
            pane.s
                .views
                .details
                .layout(&pane.s.model, client, 96, Metrics::default());
            for &r in clicks {
                click(&mut pane, ctx, r);
            }
            assert_eq!(pane.s.model.indices.len(), count);
            if count == 4 {
                pane.select_all_shortcut(ctx);
                let target = pane.file_target(ctx).unwrap();
                assert_eq!(target.items.len(), 4);
                assert!(target.items.iter().all(|item| !matches!(item.id, 2 | 3)));
                pane.s.model.selection.selected.clear();
            }
            let m = &pane.s.model;
            let v = &mut pane.s.views.details;
            v.layout(m, rect, 96, Metrics::default());
            for (name, palette) in [
                ("light", Palette::light(None)),
                ("dark", Palette::dark(None)),
            ] {
                crate::theme::apply(palette, 1);
                v.prepare(m, &engine, &|_| "2026-12-28".into(), ",")
                    .unwrap();
                let pixels = ctx
                    .g
                    .draw_in_memory(size, |frame| v.draw(m, frame, false, true))
                    .unwrap();
                // Every header must contain ink, even with no file rows left.
                for (i, group) in m.groups.iter().enumerate() {
                    let y = (top + (group.start + i) as f32 * row) as usize;
                    let stride = size[0] as usize * 4;
                    let band = &pixels[y * stride..(y + row as usize) * stride];
                    let (pixels, _) = band.as_chunks::<4>();
                    assert!(pixels.iter().any(|pixel| pixel != &pixels[0]));
                }
                if let Some(dir) = std::env::var_os("ORIEL_DETAILS_GROUP_IMAGES") {
                    let path = std::path::PathBuf::from(dir);
                    std::fs::create_dir_all(&path).unwrap();
                    let mut bmp = b"BM".to_vec();
                    for field in [54 + pixels.len() as u32, 0, 54, 40, size[0]] {
                        bmp.extend(field.to_le_bytes());
                    }
                    bmp.extend((-(size[1] as i32)).to_le_bytes());
                    bmp.extend(1u16.to_le_bytes());
                    bmp.extend(32u16.to_le_bytes());
                    bmp.resize(54, 0);
                    bmp.extend(pixels);
                    std::fs::write(path.join(format!("{name}-{state}.bmp")), bmp).unwrap();
                }
            }
        }
        // Reopen each header through the same pane dispatch, in reverse order.
        pane.s
            .views
            .details
            .layout(&pane.s.model, client, 96, Metrics::default());
        for i in (0..3).rev() {
            click(&mut pane, ctx, i);
            assert_eq!(pane.s.model.indices.len(), (3 - i) * 2);
        }
        crate::theme::apply(old_palette, 1);
    });
}

#[test]
fn content_press_survives_preparation_drag_scroll_cancel_and_click_release() {
    with_pane(content_press);
}

fn content_press(pane: &mut OwnedPane, ctx: &mut PaneContext<'_>) {
    let body = pane.as_pane().view().body();
    let point = POINT {
        x: 800,
        y: body[1] as i32 + 2,
    };
    pane.s.model.typeahead.input('x', 0, |a, b| a == b);
    assert_eq!(
        pane.as_pane().pointer_down(ctx, point, 0, false),
        Some(true)
    );
    assert!(ctx.ui.input.pressed.is_none());
    assert!(
        pane.s.model.typeahead.buffer().is_empty(),
        "blank presses must clear type-ahead like ordinary clicks"
    );
    assert_eq!(pane.s.marquee.phase(), Phase::Starting);
    pane.as_pane().prepare_details(ctx);
    assert_eq!(
        pane.s.marquee.phase(),
        Phase::Starting,
        "content press must survive paint with no toolbar button pressed"
    );
    let end = POINT {
        x: 300,
        y: body[1] as i32 + 100,
    };
    pane.as_pane().mouse_move(ctx, end);
    assert_eq!(pane.s.marquee.phase(), Phase::Active);
    assert!(!pane.s.model.selection.selected.is_empty());
    pane.s.views.active_mut().bench_scroll(&pane.s.model, 20.0);
    pane.as_pane().marquee_tick(ctx);
    let r = pane.s.marquee.rect().unwrap();
    assert_eq!(
        r[3],
        100.0 + 20.0,
        "stationary pointer endpoint must follow scrolling"
    );
    let selected = pane.s.model.selection.selected.clone();
    // Frozen WM_CANCELMODE calls this existing method, even for content presses.
    ctx.ui.input.cancel_press();
    pane.as_pane().prepare_details(ctx);
    assert_eq!(pane.s.marquee.phase(), Phase::Inactive);
    assert_eq!(pane.s.model.selection.selected, selected);
    pane.s.views.active_mut().set_scroll(&pane.s.model, 0.0);
    pane.s.model.selection.selected.clear();
    pane.as_pane().pointer_down(ctx, point, 0, false);
    pane.as_pane().prepare_details(ctx);
    pane.as_pane().pointer_up(ctx, point);
    assert!(pane.s.model.selection.selected.contains(&0));
    // A Shell/job rename follow-up to a hidden tab must not move another tab's
    // focus or create a native editor. It can start after normal activation.
    ctx.ui.input.focus(&ctx.ui.tree, Some(ctx.ui.path), false);
    pane.s.visible = false;
    let id = pane.s.id;
    pane.as_pane()
        .run_task(ctx, crate::workspace::route::PaneTask::Rename(id));
    assert_eq!(ctx.ui.input.focused, Some(ctx.ui.path));
    assert!(pane.s.rename.editor.is_none());
    assert!(pane.s.rename.deferred);
    pane.s.visible = true;
    ctx.ui
        .input
        .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
    pane.as_pane().begin_rename(ctx);
    assert!(pane.s.rename.editor.is_some());
    assert!(!pane.s.rename.deferred);
    pane.as_pane().finish_rename(ctx, true, false);
    let generation = pane.s.load.generation;
    pane.as_pane().pointer_down(ctx, point, 0, true);
    assert!(
        pane.s.load.generation > generation,
        "second blank-area click must still open the selected folder"
    );
    pane.as_pane().pointer_up(ctx, point);
}

fn header(pane: &OwnedPane, column: Column) -> POINT {
    let view = &pane.s.views.details;
    assert!(view.columns.shows(column));
    POINT {
        x: (view.rect[0] + view.columns.start(column) + view.columns.width(column) / 2.) as i32,
        y: view.rect[1] as i32 + 10,
    }
}

#[test]
fn details_header_rapid_clicks_sort_on_both_releases() {
    with_pane(|pane, ctx| {
        for column in [Column::Name, Column::Modified, Column::Type, Column::Size] {
            let point = header(pane, column);
            let mut expected = pane.s.model.effective_order();
            for msg in [WM_LBUTTONDOWN, WM_LBUTTONDBLCLK] {
                *ctx.dirty = false;
                assert_eq!(
                    pane.as_pane()
                        .pointer_down(ctx, point, 0, msg == WM_LBUTTONDBLCLK),
                    Some(true),
                    "{column:?}"
                );
                assert!(*ctx.dirty);
                assert_eq!(pane.s.views.details.pressed_column(), Some(column));
                assert_eq!(pane.s.model.effective_order(), expected);
                pane.as_pane().pointer_up(ctx, point);
                assert_eq!(pane.s.views.details.pressed_column(), None);
                crate::pane::model::toggle_sort(&mut expected, column.sort_column().unwrap());
                assert_eq!(pane.s.model.effective_order(), expected, "{column:?}");
            }
        }
    });
}

#[test]
fn details_header_double_click_respects_checkbox_menu_and_non_sortable_columns() {
    with_pane(|pane, ctx| {
        pane.s.model.cloud_folder = true;
        pane.as_pane().layout(ctx);
        let order = pane.s.model.effective_order();
        for column in [Column::CloudStatus, Column::ColorTag] {
            let point = header(pane, column);
            for double in [false, true] {
                assert_eq!(
                    pane.as_pane().pointer_down(ctx, point, 0, double),
                    Some(true)
                );
                assert_eq!(pane.s.views.details.pressed_column(), None);
                pane.as_pane().pointer_up(ctx, point);
                assert_eq!(pane.s.model.effective_order(), order);
            }
        }
        pane.s.views.set_checkboxes(true);
        let r = pane.s.views.details.checkbox_header_rect().unwrap();
        let point = POINT {
            x: ((r[0] + r[2]) / 2.) as i32,
            y: ((r[1] + r[3]) / 2.) as i32,
        };
        for double in [false, true] {
            assert_eq!(
                pane.as_pane().pointer_down(ctx, point, 0, double),
                Some(false)
            );
            pane.as_pane().pointer_up(ctx, point);
            assert_eq!(
                pane.s.model.selection.selected.len(),
                if double { 0 } else { 100 }
            );
            assert_eq!(pane.s.model.effective_order(), order);
        }
        pane.s
            .menu
            .open_header([0., 0.], [900., 600.], &[], pane.s.model.group_by());
        let point = header(pane, Column::Name);
        assert_eq!(pane.as_pane().pointer_down(ctx, point, 0, true), None);
        pane.as_pane().pointer_up(ctx, point);
        assert!(pane.s.menu.is_open());
        assert_eq!(pane.s.model.effective_order(), order);
    });
}

#[test]
fn details_divider_capture_loss_repaints_and_saves_width() {
    use crate::views::details::columns::Preferences;
    with_pane(|pane, ctx| {
        let column = Column::Type;
        let mut edge = header(pane, column);
        let view = &pane.s.views.details;
        let width = view.columns.width(column);
        edge.x = (view.rect[0] + view.columns.start(column) + width + 1.) as i32;
        pane.as_pane().pointer_down(ctx, edge, 0, false);
        edge.x += 24;
        pane.as_pane().mouse_move(ctx, edge);
        assert_eq!(pane.s.views.details.columns.width(column), width + 24.);
        assert_eq!(Preferences::load(ctx.settings).width(column), Some(width));

        *ctx.dirty = false;
        pane.as_pane().capture_changed(ctx);
        assert!(*ctx.dirty);
        assert_eq!(
            Preferences::load(ctx.settings).width(column),
            Some(width + 24.)
        );
    });
}

#[test]
fn details_header_autofit_capture_loss_and_reorder_never_sort() {
    with_pane(|pane, ctx| {
        let order = pane.s.model.effective_order();
        let column = Column::Type;
        let mut edge = header(pane, column);
        let view = &pane.s.views.details;
        let width = view.columns.width(column);
        edge.x = (view.rect[0] + view.columns.start(column) + width + 1.) as i32;
        assert_eq!(view.divider_hit(edge.x as f32, edge.y as f32), Some(column));
        for double in [false, true] {
            pane.as_pane().pointer_down(ctx, edge, 0, double);
            pane.as_pane().pointer_up(ctx, edge);
        }
        let engine = oriel_render::TextEngine::new().unwrap();
        pane.s
            .views
            .details
            .prepare(&pane.s.model, &engine, &|_| String::new(), ",")
            .unwrap();
        assert_ne!(pane.s.views.details.columns.width(column), width);
        assert_eq!(pane.s.model.effective_order(), order);

        let from = header(pane, column);
        let to = header(pane, Column::Name);
        pane.as_pane().pointer_down(ctx, from, 0, false);
        *ctx.dirty = false;
        pane.as_pane().capture_changed(ctx);
        assert!(*ctx.dirty);
        pane.as_pane().pointer_up(ctx, from);
        assert_eq!(pane.s.model.effective_order(), order);
        let before = pane.s.views.details.columns.visible.clone();
        pane.as_pane().pointer_down(ctx, from, 0, false);
        pane.as_pane().mouse_move(ctx, to);
        assert_eq!(pane.s.views.details.pressed_column(), None);
        pane.as_pane().pointer_up(ctx, to);
        assert_ne!(pane.s.views.details.columns.visible, before);
        let point = header(pane, column);
        pane.as_pane().pointer_down(ctx, point, 0, true);
        pane.as_pane().pointer_up(ctx, point);
        assert_eq!(pane.s.model.effective_order(), order);
    });
}

#[test]
fn direct_paint_consumes_only_the_current_update_region() {
    // Hidden windows discard invalidations. Keep this popup off-screen and inactive.
    // SAFETY: Built-in STATIC class, no input or user data, owned by this test thread.
    let window = TestWindow(unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!(""),
            WS_POPUP | WS_VISIBLE,
            -32000,
            -32000,
            8,
            8,
            HWND::default(),
            HMENU::default(),
            HINSTANCE::default(),
            None,
        )
        .unwrap()
    });
    // SAFETY: Query only, on the owner thread of the test HWND.
    let pending = || unsafe { GetUpdateRect(window.0, None, false).as_bool() };
    invalidate(window.0);
    assert!(pending());
    render::validate_direct_paint(window.0);
    assert!(!pending());
    invalidate(window.0);
    assert!(pending());
}

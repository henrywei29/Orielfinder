use super::*;
use crate::window::startup::activation_test::with_hidden_app;

fn details(app: &mut App) {
    app.win.active_mut().views.set_mode(ViewMode::Details);
    app.sync_toolbar_state();
    assert_eq!(app.command_bar.state.checked_view, Some(ViewMode::Details));
    assert!(app.win.active().model.selection.selected.is_empty());
    app.text = Some(TextEngine::new().unwrap());
    app.first_frame = true;
}

fn center(app: &App, hit: BarHit) -> POINT {
    let [l, t, r, b] = if app.command_bar.overflow {
        app.overflow_panel().unwrap().cell(hit).unwrap()
    } else {
        app.bar_layout().rect(hit).unwrap()
    };
    let scale = app.bar_scale();
    POINT {
        x: ((l + r) * 0.5 * scale).round() as i32,
        y: ((t + b) * 0.5 * scale).round() as i32,
    }
}

fn pointer(app: &mut App, msg: u32, point: POINT) -> PointerEffects {
    if app.command_bar.overflow {
        app.overflow_pointer(msg, point)
    } else {
        app.bar_pointer(msg, point, false)
    }
    .expect("the toolbar consumes the message")
}

fn fold(app: &mut App) {
    app.ui.resize((420, 600), 96);
    app.open_overflow(false);
}

fn check_extract(app: &mut App) {
    let point = center(app, BarHit::Extract);
    assert!(!app.command_bar.state.enabled(BarHit::Extract));
    pointer(app, WM_MOUSEMOVE, point);
    assert_eq!(app.command_bar.hover, Some(BarHit::Extract));
    assert!(app.command_bar.tooltip.is_none());
    app.bar_tooltip_tick();
    assert!(app.command_bar.tooltip.is_some());
    assert!(app.bar_button_rect(BarHit::Extract).is_none());
}

#[test]
fn bug088_details_without_selection_shows_extract_right_of_delete() {
    with_hidden_app(|app| {
        details(app);
        let bar = app.bar_layout();
        assert!(bar.rect(BarHit::Delete).unwrap()[2] <= bar.rect(BarHit::Extract).unwrap()[0]);
        check_extract(app);
    });
}

#[test]
fn bug088_overflow_shows_disabled_extract() {
    with_hidden_app(|app| {
        details(app);
        fold(app);
        check_extract(app);
    });
}

#[test]
fn bug088_disabled_press_is_consumed_without_capture_or_click() {
    with_hidden_app(|app| {
        details(app);
        for folded in [false, true] {
            if folded {
                fold(app);
            }
            let point = center(app, BarHit::Extract);
            for msg in [WM_LBUTTONDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONUP] {
                let effects = pointer(app, msg, point);
                assert!(!effects.capture && effects.click.is_none());
                assert!(app.command_bar.press.is_none());
            }
            assert_eq!(app.command_bar.overflow, folded);
        }
    });
}

#[test]
fn bug088_timer_allows_disabled_buttons_and_ignores_mouse_leave() {
    with_hidden_app(|app| {
        details(app);
        app.set_bar_hover(Some(BarHit::Extract));
        app.bar_tooltip_tick();
        assert!(app.command_bar.tooltip.is_some());
        app.clear_bar_hover();
        app.bar_tooltip_tick();
        assert!(app.command_bar.tooltip.is_none());
    });
}

#[test]
fn bug088_disabled_hover_has_no_highlight() {
    with_hidden_app(|app| {
        details(app);
        app.set_bar_hover(Some(BarHit::Extract));
        assert_eq!(app.command_bar.fade.fingerprint(0.).0, None);
    });
}

#[test]
fn bug088_stationary_pointer_keeps_tooltip_across_selection_changes() {
    with_hidden_app(|app| {
        details(app);
        for folded in [false, true] {
            if folded {
                fold(app);
            }
            let point = center(app, BarHit::Delete);
            pointer(app, WM_MOUSEMOVE, point);
            app.bar_tooltip_tick();
            for selected in [true, false, true] {
                let items = &mut app.win.active_mut().model.selection.selected;
                if selected {
                    items.insert(1);
                } else {
                    items.clear();
                }
                app.sync_toolbar_state();
                assert_eq!(app.command_bar.state.enabled(BarHit::Delete), selected);
                assert_eq!(app.command_bar.hover, Some(BarHit::Delete));
                assert_eq!(app.command_bar.fade.fingerprint(0.).0.is_some(), selected);
                assert!(app.command_bar.tooltip.is_some());
            }
            assert!(pointer(app, WM_LBUTTONDOWN, point).capture);
            app.win.active_mut().model.selection.selected.clear();
            app.sync_toolbar_state();
            assert!(app.command_bar.press.is_none());
            let release = pointer(app, WM_LBUTTONUP, point);
            assert!(release.release && release.click.is_none());
        }
    });
}

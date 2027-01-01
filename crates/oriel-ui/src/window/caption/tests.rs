use super::*;
#[cfg(not(feature = "release"))]
use crate::window::startup::activation_test::with_hidden_app;
use crate::{
    command_bar::{BarHit, BarMode},
    demo::Slot,
    workspace::{PaneId, Side, Workspace},
};

fn rows(ui: &Demo, expanded: bool) -> Rows {
    let row = ui.dip_rect(ui.rects.get(ui.command_bar).unwrap());
    let bar = BarLayout::for_row(row, BarMode::FolderOrHome, ui.has_headers(), None, expanded);
    let mut rows = Rows::default();
    rows.update(ui, bar);
    rows
}

#[test]
fn imp070_command_gaps_exclude_buttons_overflow_and_expanded_search() {
    for dpi in [96, 120, 144, 192] {
        for width in [720, 2400] {
            let ui = Demo::new((width, 900), dpi);
            let row = ui.rects.get(ui.command_bar).unwrap();
            for expanded in [false, true] {
                let rows = rows(&ui, expanded);
                let (_, bar) = rows.command.as_ref().unwrap();
                let y = (row.top + row.bottom) / 2;
                let mut gaps = 0;
                for x in row.left..row.right {
                    let (dx, dy) = (x as f32 / rows.scale, y as f32 / rows.scale);
                    let control = contains(bar.search, dx, dy)
                        || BarHit::ALL
                            .into_iter()
                            .any(|b| bar.rect(b).is_some_and(|r| contains(r, dx, dy)));
                    let expected = if control {
                        Hit::Client
                    } else {
                        gaps += 1;
                        Hit::Caption
                    };
                    assert_eq!(rows.hit(Hit::Client, x, y, false), expected);
                }
                assert!(gaps > 0);
                assert_eq!(
                    rows.hit(Hit::Client, row.left, row.bottom, false),
                    Hit::Client
                );
            }
        }
    }
}

#[test]
fn imp070_address_padding_preserves_edit_controls_and_split_headers() {
    let mut ui = Demo::new((1600, 900), 144);
    let row = ui.rects.get(ui.toolbar).unwrap();
    let mut layout = rows(&ui, false);
    let y = (row.top + row.bottom) / 2;
    assert_eq!(layout.hit(Hit::Client, row.left, y, false), Hit::Caption);
    let path = ui.rects.get(ui.path).unwrap();
    assert_eq!(
        layout.hit(Hit::Client, path.right - 1, y, false),
        Hit::Client
    );
    for &id in ui.tree.get(ui.toolbar).unwrap().children() {
        let r = ui.rects.get(id).unwrap();
        assert_eq!(layout.hit(Hit::Client, r.left, y, false), Hit::Client);
    }
    ui.set_workspace(&mut Workspace::Classic {
        left: PaneId(1),
        right: PaneId(2),
        active: Side::Left,
        ratio: 0.5,
    });
    let split = rows(&ui, false);
    layout.update(&ui, split.command.unwrap().1);
    for slot in [Slot::Left, Slot::Right] {
        let header = ui.rects.get(ui.bank(slot).header.unwrap().row).unwrap();
        assert_eq!(
            layout.hit(Hit::Client, header.left, header.top, false),
            Hit::Client
        );
    }
}

#[test]
fn imp070_modal_menu_and_native_frame_take_priority() {
    let ui = Demo::new((1200, 800), 96);
    let mut rows = rows(&ui, false);
    let r = ui.rects.get(ui.command_bar).unwrap();
    assert_eq!(rows.hit(Hit::Client, r.left, r.top, false), Hit::Caption);
    assert_eq!(rows.hit(Hit::Client, r.left, r.top, true), Hit::Client);
    assert_eq!(rows.hit(Hit::Right, r.right - 1, r.top, false), Hit::Right);
    rows.blocked = true;
    assert_eq!(rows.hit(Hit::Client, r.left, r.top, false), Hit::Client);
}

#[test]
fn imp070_reentrant_hit_uses_painted_rows_except_in_fullscreen_or_native_menus() {
    let ui = Demo::new((1200, 800), 96);
    let r = ui.rects.get(ui.toolbar).unwrap();
    let hit = || resolve(Hit::Client, r.left, r.top);
    assert_eq!(hit(), Hit::Client);
    ROWS.replace(Some(Box::new(rows(&ui, false))));
    APP.with_borrow_mut(|_| {
        assert_eq!(hit(), Hit::Caption);
        FULLSCREEN.set(true);
        assert_eq!(hit(), Hit::Client);
        FULLSCREEN.set(false);
        IN_MENU.set(true);
        assert_eq!(hit(), Hit::Client);
        IN_MENU.set(false);
        assert_eq!(hit(), Hit::Caption);
    });
    ROWS.take();
}

#[cfg(not(feature = "release"))]
#[test]
fn imp070_popups_take_the_next_click_before_paint() {
    use crate::pane::nav_popup::{Kind, State};
    with_hidden_app(|app| {
        let row = app.ui.rects.get(app.ui.toolbar).unwrap();
        let hit = || resolve(Hit::Client, row.left, row.top);
        publish(app, app.bar_layout());
        assert_eq!(hit(), Hit::Client);
        sync(app);
        assert_eq!(hit(), Hit::Caption);
        app.nav_popup.popup.open(
            Kind::Suggest,
            app.win.panes.active_id(),
            [0.; 4],
            vec![],
            State::Loading,
        );
        sync(app);
        assert_eq!(hit(), Hit::Client);
        app.nav_popup.close();
        sync(app);
        assert_eq!(hit(), Hit::Caption);
        app.win
            .active_mut()
            .menu
            .open_header([0.; 2], [800., 600.], &[], Default::default());
        sync(app);
        assert_eq!(hit(), Hit::Client);
        app.win.active_mut().menu.close();
        app.command_bar.overflow = true;
        sync(app);
        assert_eq!(hit(), Hit::Client);
        ROWS.take();
    });
}

#[cfg(not(feature = "release"))]
#[test]
fn imp070_search_claims_the_old_gap_before_paint() {
    with_hidden_app(|app| {
        app.ui.resize((1600, 900), 96);
        let bar = app.bar_layout();
        let old_left = bar.search[0];
        publish(app, bar);
        sync(app);
        app.search.focus = true;
        let [left, top, _, bottom] = app.bar_layout().search;
        assert!(left < old_left);
        let x = left.ceil() as i32;
        let y = ((top + bottom) / 2.) as i32;
        let hit = || resolve(Hit::Client, x, y);
        assert_eq!(hit(), Hit::Caption);
        sync(app);
        assert_eq!(hit(), Hit::Client);
        app.search.focus = false;
        app.search.syncing = true;
        sync(app);
        assert_eq!(hit(), Hit::Client);
        app.search.syncing = false;
        app.win.active_mut().search.text = "q".into();
        publish(app, app.bar_layout());
        sync(app);
        assert_eq!(hit(), Hit::Client);
        let row = app.ui.rects.get(app.ui.command_bar).unwrap();
        assert_eq!(resolve(Hit::Client, row.left, row.top), Hit::Caption);
        ROWS.take();
    });
}

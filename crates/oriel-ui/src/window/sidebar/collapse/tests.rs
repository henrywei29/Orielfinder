use super::*;

fn collapsed() -> Collapse {
    Collapse::new(true, true)
}

/// A free pointer: no menu, nothing held, nothing in the panel in use.
fn at(zone: Zone) -> Pointer {
    Pointer {
        zone,
        may_reveal: true,
        held: Held::Nothing,
        panel_in_use: false,
    }
}
fn in_use(zone: Zone) -> Pointer {
    Pointer {
        panel_in_use: true,
        ..at(zone)
    }
}
fn dragging(zone: Zone) -> Pointer {
    Pointer {
        held: Held::Files,
        ..at(zone)
    }
}
fn pressing(zone: Zone) -> Pointer {
    Pointer {
        held: Held::Button,
        ..at(zone)
    }
}
fn blocked(zone: Zone) -> Pointer {
    Pointer {
        may_reveal: false,
        ..at(zone)
    }
}

/// Rests in `zone` from `start` and returns how long the panel takes to open.
fn opens_after(s: &mut Collapse, start: f64, pointer: Pointer) -> Option<f64> {
    s.pointer(start, pointer);
    (0..=1000).map(f64::from).find(|ms| {
        s.tick(start + ms, false);
        s.open()
    })
}

#[test]
fn touching_the_rail_opens_at_once_and_the_files_never_do() {
    assert_eq!(opens_after(&mut collapsed(), 0., at(Zone::Rail)), Some(0.));
    for zone in [Zone::Panel, Zone::Outside] {
        assert_eq!(opens_after(&mut collapsed(), 0., at(zone)), None);
    }
}

#[test]
fn touching_the_rail_starts_the_slide_from_there() {
    let mut s = collapsed();
    s.pointer(1000., at(Zone::Rail));
    s.tick(1000., true);
    assert!(s.open() && s.progress == 0.);
    s.tick(1075., true);
    assert_eq!(s.progress, 0.5);
}

#[test]
fn the_panel_floats_without_taking_layout_width() {
    let mut s = collapsed();
    assert_eq!(s.layout_width(222.), None);
    opens_after(&mut s, 0., at(Zone::Rail));
    assert_eq!(s.progress, 1.);
    assert_eq!(s.layout_width(222.), None);
    s.configure(false, true, false);
    assert_eq!(s.layout_width(222.), Some(222.));
}

#[test]
fn collapsing_and_escape_keep_the_rail_until_the_pointer_has_left_it() {
    let mut s = Collapse::new(false, true);
    s.configure(true, true, true);
    assert_eq!(opens_after(&mut s, 0., at(Zone::Rail)), None);
    // A menu opening over the rail is not the pointer leaving it.
    s.pointer(1100., blocked(Zone::Rail));
    assert_eq!(opens_after(&mut s, 1200., at(Zone::Rail)), None);
    s.pointer(2300., at(Zone::Panel));
    assert_eq!(opens_after(&mut s, 2400., at(Zone::Rail)), Some(0.));

    s.escape(2600.);
    assert_eq!(opens_after(&mut s, 2601., at(Zone::Rail)), None);
    s.pointer(3700., at(Zone::Outside));
    assert_eq!(opens_after(&mut s, 3800., at(Zone::Rail)), Some(0.));
}

#[test]
fn dragged_files_open_after_dwelling_anywhere_on_the_rail_unless_they_leave_early() {
    let mut s = collapsed();
    assert_eq!(opens_after(&mut s, 0., dragging(Zone::Rail)), Some(150.));

    for exit in [Zone::Panel, Zone::Outside] {
        let mut s = collapsed();
        s.pointer(0., dragging(Zone::Rail));
        s.tick(149., true);
        assert!(!s.open() && s.deadline() == Some(150.));
        s.pointer(149., dragging(exit));
        assert_eq!(s.deadline(), None);
        s.tick(300., true);
        assert!(!s.open() && s.progress == 0.);
    }
}

#[test]
fn nothing_opens_when_turned_off_or_while_something_else_is_open() {
    let mut s = Collapse::new(true, false);
    assert_eq!(opens_after(&mut s, 0., at(Zone::Rail)), None);
    assert_eq!(opens_after(&mut s, 0., dragging(Zone::Rail)), None);
    s.keyboard();
    assert!(s.open(), "the keyboard still opens it");

    let mut s = collapsed();
    assert_eq!(opens_after(&mut s, 0., blocked(Zone::Rail)), None);

    let mut s = collapsed();
    s.pointer(0., at(Zone::Rail));
    s.configure(true, false, false);
    assert!(!s.open(), "turned off while it was open");
}

#[test]
fn leaving_the_panel_closes_it_at_once() {
    let mut s = collapsed();
    opens_after(&mut s, 0., at(Zone::Rail));
    s.pointer(500., at(Zone::Panel));
    assert!(s.open(), "still on the panel");
    s.pointer(1000., at(Zone::Outside));
    assert!(!s.open());
    assert_eq!(s.deadline(), None);
    s.tick(1075., true);
    assert_eq!(s.progress, 0.5);
    s.tick(1150., true);
    assert!(!s.animating() && s.progress == 0.);
}

#[test]
fn a_held_button_does_not_open_the_panel_and_letting_go_on_the_rail_neither() {
    let mut s = collapsed();
    s.pointer(0., pressing(Zone::Panel));
    assert_eq!(opens_after(&mut s, 10., pressing(Zone::Rail)), None);
    assert_eq!(opens_after(&mut s, 1100., at(Zone::Rail)), None);
    s.pointer(2200., at(Zone::Panel));
    assert_eq!(opens_after(&mut s, 2300., at(Zone::Rail)), Some(0.));
}

#[test]
fn a_held_button_keeps_the_open_panel_but_does_not_bring_it_back() {
    let mut s = collapsed();
    opens_after(&mut s, 0., at(Zone::Rail));
    // The hand moves a little during a right-click on a panel row.
    s.pointer(500., pressing(Zone::Panel));
    assert!(s.open());
    s.pointer(600., at(Zone::Outside));
    s.tick(660., true);
    s.pointer(661., pressing(Zone::Panel));
    assert!(!s.open(), "selecting files near the closing panel");
}

#[test]
fn a_menu_rename_drag_or_focus_keeps_the_panel_until_it_ends() {
    let mut s = collapsed();
    s.keyboard();
    s.pointer(0., in_use(Zone::Outside));
    s.tick(5000., true);
    assert!(s.open());
    s.pointer(5001., at(Zone::Outside));
    assert!(!s.open());
}

#[test]
fn animation_reversal_uses_current_progress() {
    let mut s = collapsed();
    s.pointer(0., dragging(Zone::Rail));
    s.pointer(150., dragging(Zone::Rail));
    s.tick(270., true);
    assert!((s.progress - 0.8).abs() < 0.001);
    s.pointer(270., at(Zone::Outside));
    s.tick(345., true);
    assert!((s.progress - 0.3).abs() < 0.001);
    s.pointer(345., at(Zone::Panel));
    s.tick(375., true);
    assert!((s.progress - 0.5).abs() < 0.001);
    s.tick(375., false);
    assert_eq!(s.progress, 1.);
    assert!(!s.animating());
}

#[test]
fn escape_does_not_reverse_on_motion_inside_the_closing_panel() {
    let mut s = collapsed();
    s.keyboard();
    s.escape(100.);
    s.tick(130., true);
    s.pointer(131., at(Zone::Panel));
    s.tick(260., true);
    assert_eq!(s.progress, 0.);
    assert!(!s.open());
}

#[test]
fn zones_run_from_the_resize_border_to_the_files() {
    let zone = |x| Zone::at(x, 206.);
    assert_eq!(zone(-2.), Zone::Rail);
    assert_eq!(zone(0.), Zone::Rail);
    assert_eq!(zone(55.9), Zone::Rail);
    assert_eq!(zone(56.), Zone::Panel);
    assert_eq!(zone(206.), Zone::Outside);
}

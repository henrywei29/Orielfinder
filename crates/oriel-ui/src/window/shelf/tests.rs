use super::*;
fn item(id: &str) -> ShelfItem {
    ShelfItem {
        id: id.into(),
        path: id.into(),
        name: id.into(),
        source_folder: String::new(),
        is_dir: false,
        file_size: 0,
        is_pinned: true,
    }
}
#[test]
fn transitions_respect_animation_cooldown_and_empty_panel() {
    let mut s = ShelfState::default();
    let now = Instant::now();
    assert_eq!(s.mode, Mode::Hidden);
    s.transition(Mode::Full, true, now);
    s.tick(now + Duration::from_millis(100));
    assert!(s.width > 135. && s.width < 270.);
    s.tick(now + Duration::from_millis(200));
    assert_eq!(s.width, 270.);
    assert!(s.animation.is_none());
    assert!(!s.auto_collapse(true));
    s.items.push(item("a"));
    assert!(s.auto_collapse(true));
    assert!(!s.auto_collapse(false));
    s.entered = true;
    s.drag_over = true;
    assert!(!s.auto_collapse(true));
    s.drag_over = false;
    s.menu = true;
    assert!(!s.auto_collapse(true));
    s.menu = false;
    s.marquee = Some(([0., 0.], [20., 20.]));
    assert!(!s.auto_collapse(true));
    s.marquee = None;
    s.transition(Mode::Collapsed, true, now);
    assert!(!s.entered);
    s.tick(now + Duration::from_millis(250));
    assert_eq!((s.width, s.opacity), (36., 0.));
    assert!(s.cooling(now + Duration::from_millis(599)));
    assert!(!s.cooling(now + Duration::from_millis(600)));
    s.transition(Mode::Full, true, now);
    s.tick(now + Duration::from_millis(49));
    assert_eq!(s.opacity, 0.);
    s.transition(Mode::Full, false, now);
    assert_eq!((s.width, s.opacity), (270., 1.));
    assert!(s.animation.is_none());
    s.transition(Mode::Hidden, false, now);
    s.transition(s.resting(), false, now);
    assert_eq!(s.width, 36.);
}
#[test]
fn hiding_cancels_every_reserved_timer_and_keeps_items_for_restore() {
    let mut s = ShelfState {
        items: vec![item("a")],
        active_timers: [true; 4],
        ..Default::default()
    };
    let now = Instant::now();
    s.transition(Mode::Full, true, now);
    s.transition(Mode::Hidden, false, now);
    let mut killed = vec![];
    s.cancel_timers(|id| killed.push(id));
    assert_eq!(killed, [36, 37, 38, 39]);
    assert_eq!(s.active_timers, [false; 4]);
    assert_eq!((s.mode, s.width, s.opacity), (Mode::Hidden, 0., 0.));
    assert!(s.animation.is_none());
    s.transition(s.resting(), false, now);
    assert_eq!(s.width, 36.);
    assert_eq!(s.items[0].id, "a");
}

#[test]
fn extended_selection_delete_includes_pins() {
    let mut s = ShelfState {
        items: ["a", "b", "c", "d"].map(item).into(),
        ..Default::default()
    };
    s.click(1, false, false);
    s.click(3, true, false);
    assert_eq!(s.selected.len(), 2);
    s.click(1, false, true);
    assert_eq!(s.selected.len(), 3);
    s.click(2, true, false);
    assert!(!s.selected.contains("c"));
    s.delete_selection();
    assert_eq!(
        s.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
        ["a", "c"]
    );
}

#[test]
fn header_buttons_hit_cleanly_without_overlapping_title() {
    let s = ShelfState {
        mode: Mode::Full,
        width: 270.,
        opacity: 1.,
        rect: [730., 80., 1000., 680.],
        ..Default::default()
    };
    assert_eq!(s.hit([730. + 100., 96.]), Some(input::Hit::Background));
    assert_eq!(s.hit([730. + 188., 96.]), Some(input::Hit::AutoCollapse));
    assert_eq!(s.hit([730. + 218., 96.]), Some(input::Hit::Clear));
    assert_eq!(s.hit([730. + 248., 96.]), Some(input::Hit::Close));
}

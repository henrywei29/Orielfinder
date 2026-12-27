use super::*;
use crate::window::sidebar::fixtures::{drive, favorite, full_sidebar, listed};

fn press(hit: SideHit) -> Option<Press> {
    Some(Press {
        hit: Some(hit),
        middle: false,
        chevron: false,
        start: [20, 10],
    })
}

fn start_drag(side: &mut SidebarState, source: SideHit) {
    side.press = press(source);
    assert!(side.begin_reorder([20, 60], (4, 4), None));
}

/// Drags `source` over a row and drops it. `part` is how far down that row the
/// pointer is. Returns whether anything moved.
fn drag(side: &mut SidebarState, source: SideHit, over: SideHit, part: f32) -> bool {
    start_drag(side, source);
    let layout = side.layout(900.);
    let [_, top, _, bottom] = layout.rect(over).unwrap();
    let drag = side.drag.as_mut().unwrap();
    drag.point = [20., top + (bottom - top) * part];
    drag.target = drag.landing(&layout);
    let (source, target) = side.finish_reorder(true).unwrap();
    let arrangement = target.and_then(|target| side.rearranged(source, target));
    let moved = arrangement.is_some();
    if let Some(arrangement) = arrangement {
        side.arrangement = arrangement;
    }
    moved
}

#[test]
fn sidebar_drag_puts_a_drive_between_two_favorites() {
    let mut side = full_sidebar();
    assert!(drag(
        &mut side,
        SideHit::Drive(0),
        SideHit::Favorite(0),
        0.9
    ));
    assert_eq!(
        listed(&side, Section::Favorites).unwrap(),
        ["favorites:a", r"drives:C:\", "favorites:b"]
    );
    assert_eq!(listed(&side, Section::Drives).unwrap(), [r"drives:D:\"]);
    // The other drive ends up below it, although both are in a foreign group.
    assert!(drag(&mut side, SideHit::Drive(1), SideHit::Drive(0), 0.9));
    assert_eq!(
        listed(&side, Section::Favorites).unwrap(),
        ["favorites:a", r"drives:C:\", r"drives:D:\", "favorites:b"]
    );
    assert_eq!(listed(&side, Section::Drives), None);
}

#[test]
fn sidebar_drag_puts_a_label_among_the_favorites_and_back() {
    let mut side = full_sidebar();
    let labels = listed(&side, Section::Labels);
    let red = SideHit::ColorLabel(0);
    assert!(drag(&mut side, red, SideHit::Favorite(1), 0.9));
    assert_eq!(
        listed(&side, Section::Favorites).unwrap(),
        ["favorites:a", "favorites:b", "labels:Red"]
    );
    assert_eq!(listed(&side, Section::Labels).unwrap().len(), 6);
    assert!(drag(&mut side, red, SideHit::ColorLabel(1), 0.1));
    assert_eq!(listed(&side, Section::Labels), labels);
}

#[test]
fn sidebar_drag_back_to_the_same_place_changes_nothing() {
    let mut side = full_sidebar();
    for (over, part) in [
        (SideHit::GroupToggle, 0.9),
        (SideHit::Drive(0), 0.1),
        (SideHit::Drive(0), 0.9),
        (SideHit::Drive(1), 0.1),
    ] {
        let moved = drag(&mut side, SideHit::Drive(0), over, part);
        assert!(!moved, "{over:?} {part}");
    }
    for (over, part) in [(SideHit::GroupToggle, 0.1), (SideHit::Drive(1), 0.9)] {
        assert!(!drag(&mut side, SideHit::GroupToggle, over, part));
    }
    assert_eq!(
        side.arrangement,
        Arrangement::from_settings(&Settings::default())
    );
}

#[test]
fn sidebar_order_hidden_sections_keep_their_initial_slots() {
    use Section::*;
    for hidden in [Favorites, Labels, Network] {
        let mut side = full_sidebar();
        match hidden {
            Favorites => side.show.favorites = false,
            Labels => side.show.color_labels = false,
            _ => side.show.network = false,
        }
        assert!(drag(
            &mut side,
            SideHit::CloudToggle,
            SideHit::GroupToggle,
            0.1
        ));
        let sections: Vec<_> = side.arrangement.sections().collect();
        assert_eq!(
            sections,
            [Favorites, Labels, Cloud, Drives, Network],
            "{hidden:?}"
        );
    }
}

#[test]
fn sidebar_order_source_ignores_metadata_and_unrelated_updates() {
    for dragging in [false, true] {
        let mut side = full_sidebar();
        side.press = press(SideHit::Drive(0));
        if dragging {
            assert!(side.begin_reorder([20, 60], (4, 4), None));
        }
        let before = side.source_snapshot();
        side.drives[0].free = Some(12);
        side.drives[0].label = "renamed".into();
        side.favorites.rows.push(favorite("c", 0));
        side.show.labels_expanded = false;
        side.cloud_drives.clear();
        side.network_drives.push(drive('Y'));
        assert!(!side.source_changed(&before));
        side.drives.swap(0, 1);
        assert!(side.source_changed(&before));
        side.drives.swap(0, 1);
        side.show.drives_expanded = false;
        assert!(side.source_changed(&before));
        side.show.drives_expanded = true;
        side.show.drives = false;
        assert!(side.source_changed(&before));
    }
}

#[test]
fn sidebar_order_source_checks_only_its_own_rows() {
    for hit in [SideHit::Cloud(0), SideHit::Network(0)] {
        let mut side = full_sidebar();
        side.press = press(hit);
        let before = side.source_snapshot();
        side.drives.clear();
        side.cloud_drives[0].label.clear();
        side.network_drives[0].free = None;
        assert!(!side.source_changed(&before));
        side.cloud_drives[0] = drive('E');
        assert_eq!(side.source_changed(&before), hit == SideHit::Cloud(0));
        side.network_drives[0] = drive('F');
        assert!(side.source_changed(&before));
    }

    let mut labels = full_sidebar();
    labels.press = press(SideHit::ColorLabel(0));
    let before = labels.source_snapshot();
    labels.favorites.rows.clear();
    assert!(!labels.source_changed(&before));
    labels.show.labels_expanded = false;
    assert!(labels.source_changed(&before));

    let mut side = full_sidebar();
    side.press = press(SideHit::Favorite(1));
    let before = side.source_snapshot();
    side.favorites.rows[1].folder.name.clear();
    assert!(!side.source_changed(&before));
    side.favorites.rows[1].depth = 1;
    assert!(side.source_changed(&before));
    side.favorites.rows[1] = favorite("other", 0);
    assert!(side.source_changed(&before));
}

#[test]
fn sidebar_order_source_header_tracks_sections_not_row_counts() {
    let mut side = full_sidebar();
    start_drag(&mut side, SideHit::GroupToggle);
    let before = side.source_snapshot();
    side.favorites.rows.push(favorite("c", 0));
    side.show.labels_expanded = false;
    side.drives.push(drive('E'));
    assert!(!side.source_changed(&before));
    side.show.favorites = false;
    assert!(side.source_changed(&before));
    side.show.favorites = true;
    let standard = side.arrangement.clone();
    side.arrangement.move_section(Section::Labels, None);
    assert!(side.source_changed(&before));
    side.arrangement = standard;
    side.show.drives_expanded = false;
    assert!(side.source_changed(&before));
}

#[test]
fn sidebar_order_tab_requires_visible_favorites_even_when_labels_come_first() {
    let mut side = full_sidebar();
    side.arrangement
        .move_section(Section::Labels, Some(Section::Favorites));
    let first = |side: &SidebarState| side.keyboard_rows().first().copied();
    assert!(side.tab_focusable());
    assert_eq!(first(&side), Some(SideHit::ColorLabel(0)));
    side.show.favorites = false;
    assert!(!side.tab_focusable());
    side.show.favorites = true;
    side.favorites.rows.clear();
    assert!(!side.tab_focusable());
    assert_eq!(first(&side), Some(SideHit::ColorLabel(0)));
}

const TARGET: Target = Target::Group {
    before: None,
    line: 42.,
};

#[test]
fn sidebar_order_state_requires_threshold_and_row_exit_then_finishes_once() {
    let mut side = full_sidebar();
    let source = SideHit::Drive(0);
    side.press = press(source);
    assert!(!side.begin_reorder([20, 14], (4, 4), None));
    assert!(!side.begin_reorder([80, 11], (4, 4), Some(source)));
    assert!(side.begin_reorder([20, 35], (4, 4), Some(SideHit::Drive(1))));
    side.drag.as_mut().unwrap().target = Some(TARGET);
    assert!(matches!(side.finish_reorder(true), Some((_, Some(_)))));
    assert!(side.finish_reorder(true).is_none());
    assert!(side.press.is_none());
}

#[test]
fn sidebar_order_escape_capture_loss_and_data_change_discard_valid_target() {
    let mut side = full_sidebar();
    side.press = press(SideHit::ColorLabel(0));
    side.press.as_mut().unwrap().middle = true;
    assert!(!side.begin_reorder([20, 42], (4, 4), None));
    side.press.as_mut().unwrap().middle = false;
    assert!(side.begin_reorder([20, 42], (4, 4), None));
    side.drag.as_mut().unwrap().target = Some(TARGET);
    // All three cancellation paths use finish_reorder(false).
    assert!(matches!(side.finish_reorder(false), Some((_, None))));
    assert!(side.finish_reorder(true).is_none());
    assert!(!side.owns_pointer());
}

#[test]
fn sidebar_order_keyboard_follows_the_listed_order() {
    let mut settings = Settings::default();
    settings.set_string(
        "SidebarSectionOrderJson",
        r#"["labels","labels","missing"]"#,
    );
    settings.set_string("SidebarLabelOrderJson", r#"["Blue","Blue","Red"]"#);
    let mut side = full_sidebar();
    side.arrangement = Arrangement::from_settings(&settings);
    let labels = [4, 0, 1, 2, 3, 5, 6].map(SideHit::ColorLabel);
    let favorites = [0, 1].map(SideHit::Favorite);
    assert_eq!(side.keyboard_rows(), [&labels[..], &favorites].concat());

    // Among the favorites, a label is reached between its neighbors.
    assert!(drag(&mut side, labels[0], favorites[0], 0.9));
    let expected = [&labels[1..], &[favorites[0], labels[0], favorites[1]]].concat();
    assert_eq!(side.keyboard_rows(), expected);

    side.arrangement = Arrangement::from_settings(&Settings::default());
    assert_eq!(side.keyboard_rows().first(), Some(&favorites[0]));
}

#[test]
fn sidebar_order_tree_drag_moves_only_roots_past_whole_subtrees() {
    let mut side = full_sidebar();
    side.favorites.tree = true;
    side.favorites.rows = [("a", 0), ("child", 1), ("nested", 2), ("b", 0), ("c", 0)]
        .map(|(name, depth)| favorite(name, depth))
        .into();
    side.press = press(SideHit::Favorite(1));
    assert!(!side.begin_reorder([20, 80], (4, 4), None));

    let last = SideHit::Favorite(4);
    assert!(drag(&mut side, last, SideHit::Favorite(1), 0.2));
    let names = |names: [&str; 5]| Some(names.map(|name| format!("favorites:{name}")).into());
    assert_eq!(
        listed(&side, Section::Favorites),
        names(["a", "child", "nested", "c", "b"])
    );
    assert!(drag(&mut side, last, SideHit::Favorite(0), 0.2));
    assert_eq!(
        listed(&side, Section::Favorites),
        names(["c", "a", "child", "nested", "b"])
    );
}

#[test]
fn sidebar_drag_outside_the_list_has_no_target() {
    let mut side = full_sidebar();
    start_drag(&mut side, SideHit::Drive(0));
    let layout = SidebarLayout::compute_scaled(200., 500., 12., side.show, &side.groups(), 1.25);
    let y = layout.rect(SideHit::Favorite(1)).unwrap()[1] + 4.;
    let drag = side.drag.as_mut().unwrap();
    drag.point = [10., y];
    assert!(drag.landing(&layout).is_some());
    for point in [[-1., y], [200., y], [10., 10.], [10., 490.]] {
        drag.point = point;
        assert!(drag.landing(&layout).is_none(), "{point:?}");
    }
}

#[test]
fn collapsed_keyboard_rows_include_root_favorites_and_labels_in_rail_order() {
    let mut side = full_sidebar();
    side.favorites.tree = true;
    side.favorites.rows = vec![
        favorite("root-a", 0),
        favorite("child", 1),
        favorite("root-b", 0),
    ];
    assert!(drag(
        &mut side,
        SideHit::ColorLabel(0),
        SideHit::Favorite(0),
        0.9
    ));
    side.show.labels_expanded = false;
    side.reveal.state.configure(true, false, false);
    assert_eq!(
        side.keyboard_rows(),
        [
            SideHit::Favorite(0),
            SideHit::ColorLabel(0),
            SideHit::Favorite(2),
            SideHit::ColorLabel(1),
            SideHit::ColorLabel(2),
            SideHit::ColorLabel(3),
            SideHit::ColorLabel(4),
            SideHit::ColorLabel(5),
            SideHit::ColorLabel(6),
        ]
    );
}

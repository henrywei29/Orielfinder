use super::*;
use crate::window::sidebar::fixtures::{favorite, full_sidebar, listed};
use Section::*;

fn place(side: &mut SidebarState, hit: SideHit, to: Section, after: Option<SideHit>) {
    let entry = side.entry_id(hit).unwrap();
    let after = after.and_then(|hit| side.entry_id(hit));
    let present = side.present_ids();
    side.arrangement
        .move_entry(&entry, to, after.as_ref(), &present);
}

#[test]
fn a_kind_that_is_switched_off_is_hidden_wherever_it_was_moved() {
    let mut side = full_sidebar();
    place(&mut side, SideHit::Drive(0), Favorites, None);
    place(&mut side, SideHit::ColorLabel(0), Drives, None);
    assert_eq!(
        listed(&side, Favorites).unwrap(),
        [r"drives:C:\", "favorites:a", "favorites:b"]
    );

    side.show.drives = false;
    assert_eq!(
        listed(&side, Favorites).unwrap(),
        ["favorites:a", "favorites:b"]
    );
    // The label that was moved there is still shown.
    assert_eq!(listed(&side, Drives).unwrap(), ["labels:Red"]);

    side.show.color_labels = false;
    assert_eq!(listed(&side, Drives), None);
    assert_eq!(listed(&side, Labels), None);

    side.show.drives = true;
    assert_eq!(listed(&side, Drives).unwrap(), [r"drives:D:\"]);
}

#[test]
fn a_group_disappears_when_its_last_entry_is_moved_away_and_returns_with_a_new_one() {
    let mut side = full_sidebar();
    place(&mut side, SideHit::Cloud(0), Drives, None);
    assert_eq!(listed(&side, Cloud), None);
    side.cloud_drives.push(fixtures::drive('T'));
    assert_eq!(listed(&side, Cloud).unwrap(), [r"cloud:T:\"]);

    for i in 0..2 {
        place(&mut side, SideHit::Favorite(i), Drives, None);
        place(&mut side, SideHit::Drive(i), Labels, None);
    }
    side.cloud_drives.clear();
    assert_eq!(listed(&side, Favorites), None);
    assert_eq!(
        listed(&side, Drives).unwrap(),
        ["favorites:b", "favorites:a"]
    );
}

#[test]
fn only_favorites_and_drives_keep_a_caption_without_any_entries() {
    let mut side = SidebarState::new(&Settings::default());
    side.show.favorites = true;
    side.show.color_labels = false;
    let sections = |side: &SidebarState| -> Vec<_> {
        let groups = side.groups().into_iter();
        groups.map(|group| group.section).collect()
    };
    assert_eq!(sections(&side), [Favorites, Drives]);
    side.show.favorites = false;
    side.show.drives = false;
    assert_eq!(sections(&side), []);
}

#[test]
fn folders_inside_a_favorite_follow_it_to_another_group() {
    let mut side = full_sidebar();
    side.favorites.rows = vec![
        favorite("a", 0),
        favorite("a1", 1),
        favorite("a2", 2),
        favorite("b", 0),
    ];
    place(
        &mut side,
        SideHit::Favorite(0),
        Drives,
        Some(SideHit::Drive(0)),
    );
    let groups = side.groups();
    let drives = groups.iter().find(|group| group.section == Drives).unwrap();
    let rows: Vec<_> = drives
        .rows
        .iter()
        .map(|row| (row.hit, row.nested))
        .collect();
    assert_eq!(
        rows,
        [
            (SideHit::Drive(0), false),
            (SideHit::Favorite(0), false),
            (SideHit::Favorite(1), true),
            (SideHit::Favorite(2), true),
            (SideHit::Drive(1), false),
        ]
    );
    assert_eq!(listed(&side, Favorites).unwrap(), ["favorites:b"]);
}

#[test]
fn favorites_are_shared_in_the_order_they_are_listed_from_top_to_bottom() {
    let mut side = full_sidebar();
    side.favorites.rows.insert(1, favorite("a1", 1));
    let order = |side: &SidebarState| -> Vec<_> {
        let paths = side.favorite_order().into_iter();
        paths.map(|p| p.to_string_lossy().into_owned()).collect()
    };
    assert_eq!(order(&side), ["a", "b"]);
    place(&mut side, SideHit::Favorite(0), Drives, None);
    assert_eq!(order(&side), ["b", "a"]);
    side.arrangement.move_section(Drives, Some(Favorites));
    assert_eq!(order(&side), ["a", "b"]);
}

#[test]
fn only_entries_outside_their_own_group_can_be_moved_back() {
    let mut side = full_sidebar();
    side.favorites.rows = vec![favorite("a", 0), favorite("a1", 1), favorite("b", 0)];
    let everything = [
        SideHit::Favorite(0),
        SideHit::Favorite(2),
        SideHit::ColorLabel(0),
        SideHit::Drive(0),
        SideHit::Cloud(0),
        SideHit::Network(0),
    ];
    for hit in everything {
        assert_eq!(side.moved_entry(hit), None, "{hit:?}");
    }
    for hit in everything {
        let other = if hit.section() == Some(Drives) {
            Labels
        } else {
            Drives
        };
        place(&mut side, hit, other, None);
        assert_eq!(side.moved_entry(hit), side.entry_id(hit), "{hit:?}");
    }
    // A folder inside a favorite goes where the favorite goes.
    assert_eq!(side.moved_entry(SideHit::Favorite(1)), None);
    assert_eq!(side.moved_entry(SideHit::GroupToggle), None);

    // Also when the group it is in is collapsed: the icon bar still lists it.
    side.show.drives_expanded = false;
    let cloud = side.moved_entry(SideHit::Cloud(0)).unwrap();
    let present = side.present_ids();
    side.arrangement.move_home(&cloud, &present);
    assert_eq!(side.moved_entry(SideHit::Cloud(0)), None);
    assert_eq!(listed(&side, Cloud).unwrap(), [r"cloud:S:\"]);
}

#[test]
fn restore_order_is_offered_only_on_entries_captions_and_blank_area_when_customized() {
    use SideHit::*;
    let allowed = [
        None,
        Some(Favorite(0)),
        Some(Favorite(1)),
        Some(ColorLabel(0)),
        Some(Drive(0)),
        Some(Cloud(0)),
        Some(Network(0)),
        Some(FavoritesCaption),
        Some(ColorLabelsToggle),
        Some(GroupToggle),
        Some(CloudToggle),
        Some(NetworkCaption),
    ];
    let excluded = [
        Some(Toggle),
        Some(Home),
        Some(TagDot(0)),
        Some(TagDot(7)),
        Some(Bin),
        Some(Help),
        Some(Log),
        Some(Workspace),
        Some(Settings),
    ];

    let standard = super::Settings::default();
    for hit in allowed.into_iter().chain(excluded) {
        assert!(!offers_restore_order(hit, &standard), "{hit:?}");
    }

    let mut customized = super::Settings::default();
    customized.set_string(
        "SidebarLayoutJson",
        r#"[{"section":"drives","entries":["labels:Red"]}]"#,
    );
    for hit in allowed {
        assert!(offers_restore_order(hit, &customized), "{hit:?}");
    }
    for hit in excluded {
        assert!(!offers_restore_order(hit, &customized), "{hit:?}");
    }
}

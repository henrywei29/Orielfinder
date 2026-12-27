use super::*;
use Section::*;

fn drive(root: &str) -> EntryId {
    EntryId::new(Drives, root)
}
fn favorite(path: &str) -> EntryId {
    EntryId::new(Favorites, path)
}
fn label(name: &str) -> EntryId {
    EntryId::new(Labels, name)
}
fn settings(values: &[(&str, &str)]) -> Settings {
    let mut settings = Settings::default();
    for (key, value) in values {
        settings.set_string(key, value);
    }
    settings
}

/// What the sidebar would list, for example `favorites: favorites:D:\Docs`.
fn shown(arrangement: &Arrangement, present: &[EntryId]) -> Vec<String> {
    let groups = arrangement.arrange(present).into_iter();
    groups
        .filter(|(_, entries)| !entries.is_empty())
        .map(|(section, entries)| {
            let entries: Vec<_> = entries.iter().map(|&i| present[i].to_string()).collect();
            format!("{}: {}", section.name(), entries.join(", "))
        })
        .collect()
}
fn section_names(arrangement: &Arrangement) -> Vec<&'static str> {
    arrangement.sections().map(Section::name).collect()
}

#[test]
fn the_old_settings_keep_their_order() {
    let settings = settings(&[
        (OLD_SECTIONS, r#"["labels","labels","missing","cloud"]"#),
        (OLD_LABELS, r#"["Blue","Blue","Red"]"#),
        (OLD_DRIVES, r#"["e:\\","missing","D:\\","E:\\"]"#),
    ]);
    let arrangement = Arrangement::from_settings(&settings);
    assert_eq!(
        section_names(&arrangement),
        ["labels", "cloud", "favorites", "drives", "network"]
    );
    let present = [
        favorite(r"D:\Two"),
        favorite(r"D:\One"),
        label("Red"),
        label("Orange"),
        label("Blue"),
        drive(r"C:\"),
        drive(r"D:\"),
        drive(r"E:\"),
        drive(r"F:\"),
    ];
    assert_eq!(
        shown(&arrangement, &present),
        [
            "labels: labels:Blue, labels:Red, labels:Orange",
            r"favorites: favorites:D:\Two, favorites:D:\One",
            r"drives: drives:E:\, drives:D:\, drives:C:\, drives:F:\",
        ]
    );
}

#[test]
fn damaged_settings_mean_the_standard_order() {
    let standard = Arrangement::from_settings(&Settings::default());
    assert_eq!(section_names(&standard), Section::ALL.map(Section::name));
    for bad in ["", "[", "[3]", r#"["sftp://example@host/x"]"#] {
        let settings = settings(&[(OLD_SECTIONS, bad), (OLD_DRIVES, bad)]);
        assert_eq!(Arrangement::from_settings(&settings), standard, "{bad}");
    }
    for bad in [
        "{}",
        "[3]",
        r#"[{"section":"drives"}]"#,
        r#"[{"section":"other","entries":[]}]"#,
        r#"[{"section":"drives","entries":[3]}]"#,
        r#"[{"section":"drives","entries":["C:\\"]}]"#,
        r#"[{"section":"drives","entries":["drives: "]}]"#,
        r#"[{"section":"network","entries":["network:sftp://example@host/x"]}]"#,
        r#"[{"section":"drives","entries":[]},{"section":"drives","entries":[]}]"#,
    ] {
        assert!(!is_valid(&serde_json::from_str(bad).unwrap()), "{bad}");
        let settings = settings(&[(LAYOUT, bad)]);
        assert_eq!(Arrangement::from_settings(&settings), standard, "{bad}");
    }
}

#[test]
fn an_entry_moves_to_another_group_and_is_no_longer_in_its_own() {
    let present = [
        favorite(r"D:\Docs"),
        favorite(r"D:\Pictures"),
        label("Red"),
        label("Orange"),
        drive(r"C:\"),
        drive(r"D:\"),
    ];
    let mut arrangement = Arrangement::from_settings(&Settings::default());
    arrangement.move_entry(&present[4], Favorites, Some(&present[0]), &present);
    arrangement.move_entry(&present[2], Favorites, None, &present);
    let mixed = [
        r"favorites: labels:Red, favorites:D:\Docs, drives:C:\, favorites:D:\Pictures",
        "labels: labels:Orange",
        r"drives: drives:D:\",
    ];
    assert_eq!(shown(&arrangement, &present), mixed);

    let mut settings = Settings::default();
    arrangement.save(&mut settings);
    let saved = Arrangement::from_settings(&settings);
    assert_eq!(saved, arrangement);
    assert_eq!(shown(&saved, &present), mixed);

    arrangement.move_home(&present[4], &present);
    arrangement.move_home(&present[2], &present);
    assert_eq!(
        shown(&arrangement, &present),
        [
            r"favorites: favorites:D:\Docs, favorites:D:\Pictures",
            "labels: labels:Orange, labels:Red",
            r"drives: drives:D:\, drives:C:\",
        ]
    );
}

#[test]
fn moving_home_works_when_the_entry_is_already_last_there() {
    let present = [drive(r"C:\"), drive(r"D:\")];
    let mut arrangement = Arrangement::from_settings(&Settings::default());
    arrangement.move_home(&present[1], &present);
    assert_eq!(
        shown(&arrangement, &present),
        [r"drives: drives:C:\, drives:D:\"]
    );
}

#[test]
fn a_move_saves_only_the_group_it_changes() {
    let present = [favorite(r"D:\Docs"), drive(r"C:\"), drive(r"D:\")];
    let mut arrangement = Arrangement::from_settings(&Settings::default());
    arrangement.move_entry(&present[2], Drives, None, &present);
    let mut settings = Settings::default();
    arrangement.save(&mut settings);
    let saved = settings.string_value(LAYOUT).unwrap();
    // Favorites still follow the order shared with the home page.
    assert!(!saved.contains("Docs"), "{saved}");
    assert_eq!(
        shown(&arrangement, &present),
        [
            r"favorites: favorites:D:\Docs",
            r"drives: drives:D:\, drives:C:\"
        ]
    );
}

#[test]
fn missing_entries_keep_their_place_and_new_ones_go_home() {
    let all = [
        favorite(r"D:\Docs"),
        drive(r"C:\"),
        drive(r"U:\"),
        drive(r"X:\"),
    ];
    let mut arrangement = Arrangement::from_settings(&Settings::default());
    // U: goes to the favorites, then it is unplugged while C: is moved as well.
    arrangement.move_entry(&all[2], Favorites, Some(&all[0]), &all);
    let present = [all[0].clone(), all[1].clone(), all[3].clone()];
    arrangement.move_entry(&all[1], Favorites, None, &present);
    let new = drive(r"N:\");
    let with_new = [&present[..], std::slice::from_ref(&new)].concat();
    assert_eq!(
        shown(&arrangement, &with_new),
        [
            r"favorites: drives:C:\, favorites:D:\Docs",
            r"drives: drives:X:\, drives:N:\",
        ]
    );
    assert_eq!(
        shown(&arrangement, &all),
        [
            r"favorites: drives:C:\, favorites:D:\Docs, drives:U:\",
            r"drives: drives:X:\",
        ]
    );
}

#[test]
fn ids_ignore_case_and_never_confuse_a_favorite_with_a_drive() {
    assert_eq!(drive(r"D:\"), drive("d:"));
    assert_eq!(favorite(r"D:\Docs\"), favorite(r"d:\docs"));
    assert_ne!(favorite(r"D:\"), drive(r"D:\"));
    let address = |path| EntryId::new(Network, format!("sftp://h/{path}"));
    assert_ne!(address("A"), address("a"));
}

#[test]
fn network_ids_never_contain_a_user_name() {
    let address = "sftp://example@host:22/path";
    let id = |root, connection| EntryId::network(root, connection).to_string();
    assert_eq!(id(address, Some("42")), "network:connection:42");
    assert_eq!(id(address, None), "network:sftp://host:22/path");
    for root in ["sftp://host:22/path@name", r"\\host\share"] {
        assert_eq!(id(root, Some("42")), format!("network:{root}"));
    }
    assert_eq!(
        EntryId::parse("network:connection:42"),
        Some(EntryId::network(address, Some("42")))
    );
}

#[test]
fn sections_that_are_not_shown_keep_their_place() {
    // Cloud goes in front of Drives, whichever other section is hidden.
    let mut arrangement = Arrangement::from_settings(&Settings::default());
    arrangement.move_section(Cloud, Some(Drives));
    assert_eq!(
        section_names(&arrangement),
        ["favorites", "labels", "cloud", "drives", "network"]
    );
    arrangement.move_section(Favorites, None);
    assert_eq!(
        section_names(&arrangement),
        ["labels", "cloud", "drives", "network", "favorites"]
    );
}

#[test]
fn reset_clears_every_order_and_only_a_changed_order_can_be_reset() {
    assert!(!is_customized(&Settings::default()));
    for key in all_keys() {
        let mut settings = settings(&[(key, r#"["x"]"#)]);
        assert!(is_customized(&settings), "{key}");
        reset(&mut settings);
        assert!(!is_customized(&settings), "{key}");
        assert_eq!(settings.string_value(key), Some(EMPTY));
    }
}

#[test]
fn restore_publishes_once_clears_all_orders_and_keeps_other_settings() {
    let dir = crate::test_root::TestDir::new("tmp", "sidebar-restore");
    let mut initial = settings(&[
        (
            LAYOUT,
            r#"[{"section":"drives","entries":["drives:D:\\"]}]"#,
        ),
        (OLD_SECTIONS, r#"["drives","favorites"]"#),
        (OLD_LABELS, r#"["Blue"]"#),
        (OLD_DRIVES, r#"["D:\\"]"#),
        (OLD_CLOUD, r#"["S:\\"]"#),
        (OLD_NETWORK, r#"["Z:\\"]"#),
        (FAVORITES, r#"["D:\\Docs"]"#),
        ("Theme", "dark"),
    ]);
    initial.set_bool("SidebarShowHome", false);
    initial.set_number("CustomSidebarWidth", 260.);

    let store = SettingsStore::new(&initial, dir.path().join("settings.json"));
    let published = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = published.clone();
    store.on_change(move |record| seen.lock().unwrap().push(record.keys));

    restore(&store).unwrap();
    let after = store.snapshot();
    assert!(!is_customized(&after));
    for key in all_keys() {
        assert_eq!(after.string_value(key), Some(EMPTY), "{key}");
    }
    assert_eq!(after.string_value("Theme"), Some("dark"));
    assert_eq!(after.bool_value("SidebarShowHome"), Some(false));
    assert_eq!(after.number_value("CustomSidebarWidth"), Some(260.));

    // Restoring when already in the standard order must not broadcast again.
    restore(&store).unwrap();
    let records = published.lock().unwrap();
    assert_eq!(records.len(), 1);
    let mut changed = records[0].clone();
    let mut expected: Vec<_> = all_keys().map(str::to_owned).collect();
    changed.sort();
    expected.sort();
    assert_eq!(changed, expected);
    drop(records);
    store.close().unwrap();
}

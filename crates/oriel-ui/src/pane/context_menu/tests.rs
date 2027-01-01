use super::*;
use crate::strings::{EN, ZH};

#[test]
fn uia_native_menu_access_keys_cover_labels_and_reserve_preferred_keys() {
    fn check(nodes: &[Node]) {
        let keys = menu_keys(nodes);
        let mut used = std::collections::BTreeSet::new();
        for (node, key) in nodes.iter().zip(keys) {
            let label = match node {
                Node::Item { label, .. } | Node::Loading(label) => label,
                Node::Sub {
                    label, children, ..
                } => {
                    check(children);
                    label
                }
                Node::Separator => {
                    assert!(key.is_none());
                    continue;
                }
            };
            let key = key.expect("every labelled native menu row has an access key");
            assert!(used.insert(key), "duplicate access key in one menu");
            for lang in [
                oriel_core::language::Lang::En,
                oriel_core::language::Lang::ZhHans,
            ] {
                assert!(menu_text(label, Some(key), None, lang).contains('&'));
            }
        }
    }
    for labels in [&EN, &ZH] {
        check(&file_menu(labels, &info("exe", 1, true)));
        check(&folder_menu(labels, &info("", 1, true), Some(false)));
        check(&favorite_menu(labels, true, false));
        let folder = folder_menu(labels, &info("", 1, true), Some(false));
        check(&with_change_icon(folder, labels));
        let drive = drive_menu(labels, DriveKind::Fixed, false, None);
        check(&with_change_icon(drive, labels));
        check(&blank_menu(
            labels,
            &BlankInfo {
                view: ViewMode::List,
                sort: SortOrder::default(),
                group: GroupBy::None,
                paste: true,
                has_folder: true,
                shellnew: ShellNewState::Loading,
            },
        ));
        let tab = labels.tab_menu();
        let keys = access_keys(tab.iter().map(|s| (*s, None)));
        assert!(keys.iter().all(Option::is_some));
        let shelf = [
            crate::strings::shelf::Label::Open,
            crate::strings::shelf::Label::Source,
            crate::strings::shelf::Label::Pin,
            crate::strings::shelf::Label::Remove,
        ];
        assert!(access_keys(shelf.iter().map(|s| (labels.shelf(*s), None)))
            .iter()
            .all(Option::is_some));
    }
    assert_eq!(
        access_keys([("Open", None), ("Other", Some('O')), ("", None)]),
        [Some('P'), Some('O'), None]
    );
    assert_eq!(
        access_keys([("", Some('F')), ("File", None)]),
        [None, Some('I')]
    );
}

#[test]
fn copilot_setting_adds_only_the_requested_menu_item() {
    let nodes = vec![item(&EN, Cmd::Open, None, None)];
    assert_eq!(with_copilot(nodes.clone(), false, &EN), nodes);
    assert!(with_copilot(nodes, true, &EN).iter().any(|n| matches!(
        n,
        Node::Item {
            cmd: Cmd::Copilot,
            ..
        }
    )));
}

#[test]
fn change_icon_comes_after_the_ways_to_open_and_the_color_label() {
    let mut info = info("", 1, true);
    info.tag = Some(oriel_core::tags::FolderTagColor::Red);
    let folder = folder_menu(&ZH, &info, Some(false));
    let folder = rows(&with_change_icon(folder, &ZH));
    assert_eq!(folder[..2], ["Open(O)", "OpenInNewTab"]);
    let label = folder.iter().position(|row| row.starts_with("ColorTag>"));
    assert_eq!(folder[label.unwrap() + 1], "ChangeIcon");

    let drive = drive_menu(&ZH, DriveKind::Fixed, false, Some("10 GB".into()));
    let drive = rows(&with_change_icon(drive, &ZH));
    assert_eq!(drive[..3], ["Open(O)", "OpenInNewTab", "ChangeIcon"]);
}

/// (command, access key, enabled, radio-checked) of the top level; `Sub` / separator
/// / loading rows as marker commands.
fn rows(nodes: &[Node]) -> Vec<String> {
    nodes
        .iter()
        .map(|n| match n {
            Node::Item {
                cmd,
                key,
                enabled,
                check,
                ..
            } => format!(
                "{cmd:?}{}{}{}",
                key.map(|k| format!("({k})")).unwrap_or_default(),
                if *enabled { "" } else { "-" },
                if *check == Check::Radio { "*" } else { "" }
            ),
            Node::Sub { kind, key, .. } => {
                format!(
                    "{kind:?}>{}",
                    key.map(|k| format!("({k})")).unwrap_or_default()
                )
            }
            Node::Loading(_) => "Loading".into(),
            Node::Separator => "|".into(),
        })
        .collect()
}
fn sub(nodes: &[Node], want: SubKind) -> Vec<Node> {
    nodes
        .iter()
        .find_map(|n| match n {
            Node::Sub { kind, children, .. } if *kind == want => Some(children.clone()),
            _ => None,
        })
        .unwrap()
}
fn info(ext: &str, count: usize, paste: bool) -> ItemInfo {
    ItemInfo {
        local: true,
        extract: false,
        tag: None,
        dir: false,
        ext: ext.into(),
        count,
        paste,
    }
}

#[test]
fn file_menu_order_keys_and_hidden_later_items() {
    let m = file_menu(&ZH, &info("txt", 1, false));
    assert_eq!(
        rows(&m),
        [
            "Open(O)",
            "OpenWith(A)",
            "|",
            "Cut(X)",
            "Copy(C)",
            "CompressToZip",
            "Delete(D)",
            "Rename(M)",
            "|",
            "CopyPath(H)",
            "OpenInExplorer(L)",
            "Properties(R)",
            "|",
            "ShellMenu",
        ]
    );
    // Run as administrator only for .exe / .msi / .bat / .cmd.
    for ext in ["exe", "msi", "bat", "cmd"] {
        assert!(commands(&file_menu(&ZH, &info(ext, 1, false))).contains(&Cmd::RunAsAdmin));
    }
    for ext in ["txt", "lnk", "ps1", ""] {
        assert!(!commands(&file_menu(&ZH, &info(ext, 1, false))).contains(&Cmd::RunAsAdmin));
    }
    // Multi-selection: open with / run as admin act on one file only.
    let many = commands(&file_menu(&ZH, &info("exe", 3, false)));
    assert!(!many.contains(&Cmd::OpenWith) && !many.contains(&Cmd::RunAsAdmin));
    assert!(many.contains(&Cmd::Delete) && many.contains(&Cmd::ShellMenu));
}

#[test]
fn archive_commands_respect_file_type_and_location() {
    let mut f = info("zip", 1, false);
    f.extract = true;
    let local = commands(&file_menu(&ZH, &f));
    assert!(
        local.contains(&Cmd::ExtractHere)
            && local.contains(&Cmd::ExtractToFolder)
            && local.contains(&Cmd::CompressToZip)
    );
    f.local = false;
    assert!(!commands(&file_menu(&ZH, &f)).contains(&Cmd::CompressToZip));
    f.dir = true;
    f.local = true;
    assert!(!commands(&folder_menu(&ZH, &f, None)).contains(&Cmd::ExtractHere));
}
#[test]
fn folder_menu_paste_rule_terminal_and_more_options() {
    let folder = |count, paste| ItemInfo {
        local: true,
        extract: false,
        tag: None,
        dir: true,
        ext: String::new(),
        count,
        paste,
    };
    let m = folder_menu(&ZH, &folder(1, true), Some(false));
    assert_eq!(
        rows(&m),
        [
            "Open(O)",
            "OpenInNewTab",
            "OpenTerminal(E)",
            "|",
            "Cut(X)",
            "Copy(C)",
            "Paste(V)",
            "CompressToZip",
            "Delete(D)",
            "Rename(M)",
            "Favorite(true)(I)",
            "|",
            "CopyPath(H)",
            "OpenInExplorer(L)",
            "Properties(R)",
            "|",
            "ShellMenu",
        ]
    );
    assert!(
        rows(&folder_menu(&ZH, &folder(1, false), Some(false))).contains(&"Paste(V)-".to_string())
    );
    assert!(
        rows(&folder_menu(&ZH, &folder(2, true), Some(false))).contains(&"Paste(V)-".to_string())
    );
}

#[test]
fn blank_menu_submenus_checks_and_shellnew_states() {
    let entries = [
        NewEntry {
            name: "Text Document".into(),
            ext: ".txt".into(),
        },
        NewEntry {
            name: "Bitmap".into(),
            ext: ".bmp".into(),
        },
    ];
    let info = BlankInfo {
        view: ViewMode::List,
        sort: SortOrder {
            column: SortColumn::Size,
            direction: SortDirection::Descending,
        },
        group: GroupBy::Type,
        paste: false,
        has_folder: true,
        shellnew: ShellNewState::Loaded(&entries),
    };
    let m = blank_menu(&ZH, &info);
    assert_eq!(
        rows(&m),
        [
            "New>(W)",
            "Paste(V)-",
            "|",
            "View>(O)",
            "Sort>(D)",
            "Group>(G)",
            "Select>(S)",
            "|",
            "Refresh(F)",
            "Undo(Z)",
            "|",
            "OpenTerminal(E)",
            "Properties(P)",
            "|",
            "ShellMenu",
        ]
    );
    // View includes List (fixes 91 §04 #19) and checks the current view.
    assert_eq!(
        rows(&sub(&m, SubKind::View)),
        [
            "View(MillerColumns)(M)",
            "View(Details)(D)",
            "View(List)(T)*",
            "|",
            "View(IconExtraLarge)(X)",
            "View(IconLarge)(L)",
            "View(IconMedium)(E)",
            "View(IconSmall)(S)",
        ]
    );
    assert_eq!(
        rows(&sub(&m, SubKind::Sort)),
        [
            "Sort(Name)(N)",
            "Sort(Modified)(D)",
            "Sort(Size)(S)*",
            "Sort(Type)(T)",
            "|",
            "Direction(Ascending)(A)",
            "Direction(Descending)(E)*",
        ]
    );
    assert_eq!(
        rows(&sub(&m, SubKind::Group)),
        [
            "Group(None)(O)",
            "Group(Name)(N)",
            "Group(Type)(T)*",
            "Group(Modified)(D)",
            "Group(Size)(S)",
        ]
    );
    assert_eq!(
        rows(&sub(&m, SubKind::Select)),
        ["SelectAll(A)", "SelectNone(N)", "InvertSelection(I)"]
    );
    assert_eq!(
        rows(&sub(&m, SubKind::New)),
        ["NewFolder(F)", "|", "NewFile(0)", "NewFile(1)"]
    );
    // Loading: disabled placeholder; empty scan: only the folder (no dangling separator).
    let loading = blank_menu(
        &ZH,
        &BlankInfo {
            shellnew: ShellNewState::Loading,
            paste: true,
            ..info.clone()
        },
    );
    assert_eq!(
        rows(&sub(&loading, SubKind::New)),
        ["NewFolder(F)", "|", "Loading"]
    );
    assert!(rows(&loading).contains(&"Paste(V)".to_string()));
    let category = blank_menu(
        &EN,
        &BlankInfo {
            shellnew: ShellNewState::Disabled,
            paste: false,
            has_folder: false,
            ..info.clone()
        },
    );
    assert!(sub(&category, SubKind::New).is_empty());
    let unusable = |row: &str| rows(&category).contains(&format!("{row}-"));
    assert!(
        ["Paste(V)", "OpenTerminal(E)", "Properties(P)", "ShellMenu"].map(unusable) == [true; 4]
    );
    let empty = blank_menu(
        &ZH,
        &BlankInfo {
            shellnew: ShellNewState::Loaded(&[]),
            ..info
        },
    );
    assert_eq!(rows(&sub(&empty, SubKind::New)), ["NewFolder(F)"]);
    // Ids walk the submenus depth first: the first ShellNew entry follows New folder.
    let ids = commands(&m);
    assert_eq!(
        &ids[..3],
        &[Cmd::NewFolder, Cmd::NewFile(0), Cmd::NewFile(1)]
    );
    assert_eq!(ids.last(), Some(&Cmd::ShellMenu));
}

#[test]
fn drive_menus_by_kind_capacity_and_cloud() {
    let fixed = drive_menu(&ZH, DriveKind::Fixed, false, Some("10 GB 可用".into()));
    assert_eq!(
        rows(&fixed),
        [
            "Open(O)",
            "OpenInNewTab",
            "Capacity-",
            "|",
            "Format",
            "DiskCleanup",
            "|",
            "CopyPath(H)",
            "OpenInExplorer(L)",
            "|",
            "Properties(R)",
        ]
    );
    let usb = drive_menu(&ZH, DriveKind::Removable, false, None);
    assert_eq!(
        rows(&usb),
        [
            "Open(O)",
            "OpenInNewTab",
            "|",
            "Eject(J)",
            "|",
            "Format",
            "DiskCleanup",
            "|",
            "CopyPath(H)",
            "OpenInExplorer(L)",
            "|",
            "Properties(R)",
        ]
    );
    assert_eq!(
        commands(&drive_menu(&ZH, DriveKind::CdRom, false, None))[2],
        Cmd::Eject
    );
    let net = drive_menu(&ZH, DriveKind::Network, false, Some("x".into()));
    assert_eq!(
        rows(&net),
        [
            "Open(O)",
            "OpenInNewTab",
            "Capacity-",
            "|",
            "Disconnect(N)",
            "|",
            "CopyPath(H)",
            "OpenInExplorer(L)",
            "|",
            "Properties(R)",
        ]
    );
    let cloud = drive_menu(&ZH, DriveKind::Fixed, true, Some("x".into()));
    assert_eq!(
        rows(&cloud),
        [
            "Open(O)",
            "OpenInNewTab",
            "|",
            "CopyPath(H)",
            "OpenInExplorer(L)"
        ]
    );
}

#[test]
fn recent_card_and_heading_commands() {
    assert_eq!(rows(&recent_heading_menu(&ZH)), ["ClearRecent"]);
    assert_eq!(
        rows(&recent_file_menu(&ZH, false)),
        [
            "Open(O)",
            "OpenContainingFolder",
            "CopyPath(H)",
            "|",
            "RemoveRecent"
        ]
    );
    assert_eq!(
        rows(&recent_file_menu(&ZH, true)).last().unwrap(),
        "ClearRecent"
    );
    for pinned in [true, false] {
        let mut expected = rows(&favorite_menu(&ZH, pinned, false));
        expected.extend(["|".into(), "RemoveRecent".into()]);
        assert_eq!(rows(&recent_menu(&ZH, pinned, false)), expected);
        expected.push("ClearRecent".into());
        assert_eq!(rows(&recent_menu(&ZH, pinned, true)), expected);
    }
}

#[test]
fn favorite_and_bin_menus() {
    let bin_menu =
        |labels: &dyn Labels, selected, empty| bin_menu_items(labels, selected, empty, true);
    assert_eq!(
        rows(&favorite_menu(&ZH, true, false)),
        [
            "Open(O)",
            "|",
            "Favorite(false)(I)",
            "|",
            "CopyPath(H)",
            "OpenInExplorer(L)",
            "|",
            "Properties(R)"
        ]
    );
    assert_eq!(
        rows(&bin_menu(&ZH, 1, false)),
        [
            "Bin(Restore)",
            "Bin(Delete)",
            "|",
            "Bin(OpenLocation)",
            "|",
            "Bin(Properties)"
        ]
    );
    assert_eq!(
        rows(&bin_menu(&ZH, 3, false)),
        ["Bin(Restore)", "Bin(Delete)"]
    );
    assert_eq!(
        rows(&bin_menu(&ZH, 0, true)),
        ["Bin(Empty)-", "|", "Bin(Refresh)"]
    );
    assert_eq!(
        rows(&bin_menu(&ZH, 0, false)),
        ["Bin(Empty)", "|", "Bin(Refresh)"]
    );
}

#[test]
fn recycle_busy_only_disables_restore_and_empty() {
    assert_eq!(
        rows(&bin_menu_items(&ZH, 3, false, false)),
        ["Bin(Restore)-", "Bin(Delete)"]
    );
    assert_eq!(
        rows(&bin_menu_items(&ZH, 0, false, false)),
        ["Bin(Empty)-", "|", "Bin(Refresh)"]
    );
}

#[test]
fn menu_text_access_keys_escaping_and_shortcuts() {
    assert_eq!(
        menu_text("打开", Some('O'), None, oriel_core::language::Lang::ZhHans),
        "打开(&O)"
    );
    assert_eq!(
        menu_text(
            "剪切",
            Some('X'),
            Some("Ctrl+X"),
            oriel_core::language::Lang::ZhHans
        ),
        "剪切(&X)\tCtrl+X"
    );
    assert_eq!(
        menu_text("Open", Some('O'), None, oriel_core::language::Lang::En),
        "&Open"
    );
    assert_eq!(
        menu_text("Copy path", Some('H'), None, oriel_core::language::Lang::En),
        "Copy pat&h"
    );
    assert_eq!(
        menu_text("Format…", Some('X'), None, oriel_core::language::Lang::En),
        "Format… (&X)"
    );
    assert_eq!(
        menu_text("A&B", None, None, oriel_core::language::Lang::En),
        "A&&B"
    );
    assert_eq!(
        menu_text(
            "Refresh",
            Some('F'),
            Some("F5"),
            oriel_core::language::Lang::En
        ),
        "Re&fresh\tF5"
    );
    // Every labelled item of every English menu gets a real access key.
    let m = blank_menu(
        &EN,
        &BlankInfo {
            view: ViewMode::Details,
            sort: SortOrder::default(),
            group: GroupBy::None,
            paste: true,
            has_folder: true,
            shellnew: ShellNewState::Loading,
        },
    );
    for n in &m {
        if let Node::Item {
            label,
            key: Some(k),
            ..
        } = n
        {
            assert!(menu_text(label, Some(*k), None, oriel_core::language::Lang::En).contains('&'));
        }
    }
}

#[test]
fn keyboard_anchor_is_the_focused_cells_bottom_left_in_every_view() {
    // Details: body below the header, rows in content space, scrolled 40 px.
    let body = [10.0, 50.0, 810.0, 650.0];
    assert_eq!(
        keyboard_anchor(body, [0.0, 40.0], Some([0.0, 100.0, 800.0, 124.0])),
        [10.0, 134.0]
    );
    // Icon / List: a cell to the right, horizontally scrolled List.
    assert_eq!(
        keyboard_anchor(body, [0.0, 0.0], Some([200.0, 96.0, 296.0, 192.0])),
        [210.0, 242.0]
    );
    assert_eq!(
        keyboard_anchor(body, [150.0, 0.0], Some([300.0, 0.0, 500.0, 24.0])),
        [160.0, 74.0]
    );
    // Miller: the cell x is relative to the view body (the active column's left).
    assert_eq!(
        keyboard_anchor(
            [0.0, 40.0, 900.0, 600.0],
            [0.0, 0.0],
            Some([500.0, 48.0, 750.0, 72.0])
        ),
        [500.0, 112.0]
    );
    // Off-screen cells clamp into the body; no item → the body centre.
    assert_eq!(
        keyboard_anchor(body, [0.0, 0.0], Some([0.0, 2000.0, 800.0, 2024.0])),
        [10.0, 650.0]
    );
    assert_eq!(keyboard_anchor(body, [0.0, 0.0], None), [410.0, 350.0]);
}

#[test]
fn right_click_selection_rule() {
    let selected: std::collections::BTreeSet<u32> = [2, 3].into_iter().collect();
    assert_eq!(right_select(Some(3), &selected), RightSelect::Keep);
    assert_eq!(right_select(Some(7), &selected), RightSelect::Only(7));
    assert_eq!(right_select(None, &selected), RightSelect::Clear);
    assert_eq!(
        right_select(Some(1), &Default::default()),
        RightSelect::Only(1)
    );
}

#[test]
fn tidy_drops_edge_and_repeated_separators_recursively() {
    let a = item(&EN, Cmd::Open, None, None);
    let nodes = vec![
        Node::Separator,
        a.clone(),
        Node::Separator,
        Node::Separator,
        Node::Sub {
            kind: SubKind::Select,
            label: "x".into(),
            key: None,
            glyph: None,
            children: vec![Node::Separator, a.clone(), Node::Separator],
        },
        Node::Separator,
    ];
    let t = tidy(nodes);
    assert_eq!(rows(&t), ["Open", "|", "Select>"]);
    assert_eq!(rows(&sub(&t, SubKind::Select)), ["Open"]);
}

#[test]
fn local_tag_menus_keep_the_bitmap_and_mark_the_current_colour() {
    use oriel_core::tags::{FolderTagColor, DOT_COLORS};
    for dir in [false, true] {
        let mut info = info("txt", 1, false);
        info.dir = dir;
        assert!(!info.menu(&EN, None).iter().any(|n| matches!(
            n,
            Node::Sub {
                kind: SubKind::ColorTag,
                ..
            }
        )));
        for current in [FolderTagColor::Red, FolderTagColor::None] {
            info.tag = Some(current);
            let nodes = info.menu(&EN, None);
            let children = sub(&nodes, SubKind::ColorTag);
            assert_eq!(children[7], Node::Separator);
            assert_eq!(commands(&children), DOT_COLORS.map(Cmd::ColorTag));
            for node in children {
                if let Node::Item {
                    cmd: Cmd::ColorTag(c),
                    label,
                    check,
                    ..
                } = node
                {
                    assert_eq!(label.ends_with("  ✓"), c == current);
                    assert_eq!(check, Check::None);
                }
            }
        }
    }
}

#[test]
fn moving_an_entry_home_is_the_last_row_or_the_only_one() {
    use oriel_core::sidebar_arrangement::Section;
    let entry = EntryId::new(Section::Drives, r"C:\");
    let move_row = format!("MoveHome({entry:?})");
    let base = favorite_menu(&EN, true, false);
    let base_rows = rows(&base);
    let cases: &[(Option<EntryId>, bool, &[&str])] = &[
        (None, false, &[]),
        (Some(entry.clone()), false, &[move_row.as_str()]),
        (None, true, &["RestoreSidebarOrder"]),
        (
            Some(entry.clone()),
            true,
            &[move_row.as_str(), "RestoreSidebarOrder"],
        ),
    ];
    for (moved, restore, tail) in cases {
        let mut only = Vec::new();
        append_sidebar_order(&mut only, &EN, moved.clone(), *restore);
        assert_eq!(rows(&only), *tail, "empty menu: {moved:?} {restore}");

        let mut with_own = base.clone();
        append_sidebar_order(&mut with_own, &EN, moved.clone(), *restore);
        let mut expected = base_rows.clone();
        if !tail.is_empty() {
            expected.push("|".into());
            expected.extend(tail.iter().map(|s| (*s).to_owned()));
        }
        assert_eq!(rows(&with_own), expected, "full menu: {moved:?} {restore}");
        for labels in [&EN, &ZH] {
            let mut localized = favorite_menu(labels, true, false);
            append_sidebar_order(&mut localized, labels, moved.clone(), *restore);
            let keys: Vec<_> = menu_keys(&localized).into_iter().flatten().collect();
            let unique: std::collections::BTreeSet<_> = keys.iter().copied().collect();
            assert_eq!(keys.len(), unique.len());
        }
    }
}

/// Separators are empty texts.
fn commands_for(info: SearchResultInfo<'_>) -> Vec<String> {
    let command = |node: &Node| match node {
        Node::Item {
            cmd,
            enabled,
            shortcut,
            ..
        } => {
            assert!(enabled);
            assert!(shortcut.is_none());
            format!("{cmd:?}")
        }
        Node::Separator => String::new(),
        other => panic!("unexpected {other:?}"),
    };
    search_result_menu(&EN, info).iter().map(command).collect()
}

fn search_result_commands(dir: bool, ext: &str, in_folder: bool, local: bool) -> Vec<String> {
    commands_for(SearchResultInfo::File(FoundFileInfo {
        dir,
        ext,
        in_folder,
        local,
    }))
}

#[test]
fn local_search_results_offer_file_commands_after_opening() {
    let after_opening = [
        "OpenTerminal",
        "",
        "Cut",
        "Copy",
        "Delete",
        "",
        "CopyPath",
        "",
        "Properties",
        "",
        "ShellMenu",
    ];
    assert_eq!(
        search_result_commands(false, "txt", true, true),
        [
            &["Open", "OpenWith", "OpenContainingFolder"][..],
            &after_opening
        ]
        .concat()
    );
    for program in ["exe", "EXE"] {
        assert_eq!(
            search_result_commands(false, program, true, true),
            [
                &["Open", "OpenWith", "RunAsAdmin", "OpenContainingFolder"][..],
                &after_opening
            ]
            .concat()
        );
    }
    assert_eq!(
        search_result_commands(true, "", true, true),
        [&["Open", "OpenContainingFolder"][..], &after_opening].concat()
    );
}

#[test]
fn a_drive_has_a_shell_menu_but_cannot_be_cut_or_deleted() {
    assert_eq!(
        search_result_commands(true, "", false, true),
        [
            "Open",
            "OpenTerminal",
            "",
            "Copy",
            "",
            "CopyPath",
            "",
            "Properties",
            "",
            "ShellMenu"
        ]
    );
}

#[test]
fn the_actions_of_the_user_are_at_the_end_and_have_no_access_keys() {
    let names: Vec<String> = (0..30).map(|number| format!("Tool & {number}")).collect();
    for count in [0, 1, 30] {
        let mut nodes = search_result_menu(&ZH, SearchResultInfo::Program(Some("exe")));
        let without = nodes.clone();
        let actions = names[..count].iter().map(|name| CustomActionItem {
            name,
            enabled: name != "Tool & 7",
        });
        append_custom_actions(&mut nodes, actions);
        let (before, own) = nodes.split_at(without.len());
        assert_eq!(before, without);
        let Some((line, own)) = own.split_first() else {
            assert_eq!(count, 0, "no line without actions");
            continue;
        };
        assert_eq!((line, own.len()), (&Node::Separator, count));
        for (place, node) in own.iter().enumerate() {
            let Node::Item {
                cmd,
                label,
                enabled,
                ..
            } = node
            else {
                panic!("unexpected {node:?}");
            };
            assert_eq!(*cmd, Cmd::CustomAction(place));
            assert_eq!(*label, names[place]);
            assert_eq!(*enabled, place != 7);
        }
        let keys = menu_keys(&nodes);
        assert_eq!(keys[..without.len()], menu_keys(&without));
        assert!(keys[without.len()..].iter().all(Option::is_none));
    }
}

#[test]
fn an_archive_member_has_no_local_file_commands() {
    assert_eq!(
        search_result_commands(false, "txt", true, false),
        ["Open", "OpenWith", "", "CopyPath"]
    );
}

#[test]
fn a_server_folder_has_no_local_file_commands() {
    assert_eq!(
        search_result_commands(true, "", true, false),
        ["Open", "", "CopyPath"]
    );
}

#[test]
fn the_menu_of_a_program_depends_on_the_file_that_it_starts() {
    let of_program = |extension| commands_for(SearchResultInfo::Program(extension));
    assert_eq!(
        of_program(Some("exe")),
        ["Open", "RunAsAdmin", "OpenContainingFolder", "", "CopyPath"]
    );
    // The start menu also has web pages and help files.
    assert_eq!(
        of_program(Some("chm")),
        ["Open", "OpenContainingFolder", "", "CopyPath"]
    );
    assert_eq!(of_program(None), ["Open"]);
}

#[test]
fn a_setting_can_only_be_opened() {
    assert_eq!(commands_for(SearchResultInfo::Setting), ["Open"]);
}

#[test]
fn the_address_of_a_website_can_be_copied() {
    assert_eq!(
        commands_for(SearchResultInfo::Website),
        ["Open", "", "CopyAddress"]
    );
}

#[test]
fn a_command_of_the_user_can_start_as_administrator_and_be_copied() {
    assert_eq!(
        commands_for(SearchResultInfo::Command),
        ["Open", "RunAsAdmin", "", "CopyCommandLine"]
    );
}

#[test]
fn every_command_of_a_search_result_has_its_own_access_key() {
    let file = SearchResultInfo::File(FoundFileInfo {
        dir: false,
        ext: "exe",
        in_folder: true,
        local: true,
    });
    let program = SearchResultInfo::Program(Some("exe"));
    for labels in [&EN, &ZH] {
        for (info, commands) in [
            (file, 11),
            (program, 4),
            (SearchResultInfo::Website, 2),
            (SearchResultInfo::Command, 3),
        ] {
            let nodes = search_result_menu(labels, info);
            let keys: Vec<char> = menu_keys(&nodes).into_iter().flatten().collect();
            let different: std::collections::BTreeSet<char> = keys.iter().copied().collect();
            assert_eq!(keys.len(), commands);
            assert_eq!(different.len(), keys.len());
        }
    }
}

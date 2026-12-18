use super::*;
use crate::{demo::Demo, strings::EN};

fn input(tab_kind: TabKind) -> ToolbarInput {
    ToolbarInput {
        tab_kind,
        view_mode: ViewMode::Details,
        has_target: tab_kind == TabKind::Folder,
        selected_count: 0,
        extract: false,
        internal_clip_has_paths: false,
        system_clip_has_files: false,
        sort: SortOrder::default(),
        group_by: GroupBy::None,
        split: false,
        multi: None,
    }
}

#[test]
fn multi_keeps_active_pane_controls_and_scrolls_to_the_split_button() {
    let tiled = MultiToolbar {
        arrangement: Some(Arrangement::Grid),
        add_enabled: true,
    };
    let state = toolbar_state(ToolbarInput {
        split: true,
        multi: Some(tiled),
        ..input(TabKind::Folder)
    });
    assert!(state.split);
    for hit in [
        BarHit::ViewDropdown,
        BarHit::SortDropdown,
        BarHit::AddPane,
        BarHit::Arrangement,
        BarHit::Split,
    ] {
        assert!(state.enabled(hit));
    }
    let rect = [0.0, 0.0, 260.0, ROW_HEIGHT];
    let start = BarLayout::with_workspace(rect, state.mode, 0.0, state.split, state.multi);
    assert!(start.max_scroll > 0.0);
    assert!(start.visible_rect(BarHit::AddPane).is_some());
    let end = BarLayout::with_workspace(rect, state.mode, f32::MAX, state.split, state.multi);
    let split = end.visible_rect(BarHit::Split).unwrap();
    assert_eq!(end.hit(split[0] + 2.0, split[1] + 2.0), Some(BarHit::Split));
    let floating = MultiToolbar {
        arrangement: None,
        add_enabled: false,
    };
    let state = toolbar_state(ToolbarInput {
        split: true,
        multi: Some(floating),
        ..input(TabKind::Folder)
    });
    assert!(!state.enabled(BarHit::AddPane));
    assert!(!state.enabled(BarHit::Arrangement));
    let bar = BarLayout::with_workspace(rect, state.mode, 0.0, state.split, state.multi);
    assert!(bar.rect(BarHit::AddPane).is_some());
    assert!(bar.rect(BarHit::Arrangement).is_none());
}

#[test]
fn workspace_radio_menus_have_one_choice_and_home_has_no_view_check() {
    for strings in [&crate::strings::EN, &crate::strings::ZH] {
        let choices = arrangement_nodes(strings, Arrangement::Vertical);
        assert_eq!(choices.len(), 3);
        assert!(matches!(&choices[1], Node::Item {
            cmd: Cmd::Arrange(Arrangement::Vertical), check: Check::Radio, label, ..
        } if label == strings.pane_arrangement(Arrangement::Vertical)));
        let checked = |nodes: &[Node]| {
            nodes
                .iter()
                .filter(|item| {
                    matches!(
                        item,
                        Node::Item {
                            check: Check::Radio,
                            ..
                        }
                    )
                })
                .count()
        };
        assert_eq!(checked(&choices), 1);
        assert_eq!(pane_view_nodes(strings, None).len(), 4);
        assert_eq!(checked(&pane_view_nodes(strings, None)), 0);
        assert_eq!(
            checked(&pane_view_nodes(strings, Some(ViewMode::IconSmall))),
            1
        );
    }
}

#[test]
fn folder_actions_follow_target_and_selection() {
    for (case, selected_count) in [("none", 0), ("file", 1), ("folder", 1), ("multi", 3)] {
        for has_target in [false, true] {
            let state = toolbar_state(ToolbarInput {
                selected_count,
                has_target,
                ..input(TabKind::Folder)
            });
            assert!(state.view_enabled);
            assert_eq!(state.active_view, Some(ViewHighlight::Details));
            assert_eq!(state.checked_view, Some(ViewMode::Details));
            for hit in [BarHit::Cut, BarHit::Copy, BarHit::Rename, BarHit::Delete] {
                assert_eq!(
                    state.enabled(hit),
                    has_target && selected_count > 0,
                    "{case}"
                );
            }
            for hit in [BarHit::NewFolder, BarHit::NewDropdown, BarHit::SortDropdown] {
                assert_eq!(state.enabled(hit), has_target);
            }
        }
    }
}

#[test]
fn paste_accepts_either_clipboard_source_on_a_loaded_target() {
    for has_target in [false, true] {
        for internal_clip_has_paths in [false, true] {
            for system_clip_has_files in [false, true] {
                let state = toolbar_state(ToolbarInput {
                    has_target,
                    internal_clip_has_paths,
                    system_clip_has_files,
                    ..input(TabKind::Folder)
                });
                assert_eq!(
                    state.enabled(BarHit::Paste),
                    has_target && (internal_clip_has_paths || system_clip_has_files)
                );
            }
        }
    }
}

#[test]
fn home_and_bin_have_distinct_actions() {
    for (kind, mode) in [
        (TabKind::Home, BarMode::FolderOrHome),
        (TabKind::Bin, BarMode::RecycleBin),
    ] {
        for selected_count in [0, 2] {
            let state = toolbar_state(ToolbarInput {
                selected_count,
                system_clip_has_files: true,
                ..input(kind)
            });
            assert_eq!(state.mode, mode);
            assert_eq!((state.active_view, state.checked_view), (None, None));
            for hit in BarHit::ALL {
                let expected = match hit {
                    BarHit::DirectMiller
                    | BarHit::DirectDetails
                    | BarHit::DirectList
                    | BarHit::DirectIcons
                    | BarHit::ViewDropdown => kind == TabKind::Home,
                    BarHit::BinRestore | BarHit::BinDeletePermanent => {
                        kind == TabKind::Bin && selected_count > 0
                    }
                    BarHit::BinEmpty | BarHit::BinRefresh => kind == TabKind::Bin,
                    // Home can split (05: only the bin refuses).
                    BarHit::Split => kind == TabKind::Home,
                    _ => false,
                };
                assert_eq!(state.enabled(hit), expected, "{kind:?} / {hit:?}");
            }
        }
    }
}

#[test]
fn every_folder_view_highlights_its_direct_button() {
    use ViewHighlight as H;
    use ViewMode as V;
    for (mode, expected) in [
        (V::MillerColumns, Some(H::Miller)),
        (V::Details, Some(H::Details)),
        (V::List, Some(H::List)),
        (V::IconExtraLarge, Some(H::Icons)),
        (V::IconLarge, Some(H::Icons)),
        (V::IconMedium, Some(H::Icons)),
        (V::IconSmall, Some(H::Icons)),
        (V::Home, None),
        (V::Settings, None),
        (V::RecycleBin, None),
        (V::ActionLog, None),
    ] {
        assert_eq!(view_highlight(Location::Folder, mode), expected);
        assert_eq!(view_highlight(Location::Home, mode), None);
        assert_eq!(view_highlight(Location::RecycleBin, mode), None);
    }
}

#[test]
fn extract_requires_a_nonempty_archive_selection() {
    let mut selection = input(TabKind::Folder);
    selection.extract = true;
    assert!(!toolbar_state(selection).enabled(BarHit::Extract));
    selection.selected_count = 2;
    assert!(toolbar_state(selection).enabled(BarHit::Extract));
    selection.extract = false;
    assert!(!toolbar_state(selection).enabled(BarHit::Extract));
}
#[test]
fn wide_bar_right_aligns_both_action_groups() {
    for (mode, last, width) in [
        (BarMode::FolderOrHome, BarHit::Split, 28.0),
        (BarMode::RecycleBin, BarHit::BinRefresh, 28.0),
    ] {
        let bar = BarLayout::compute([206.0, 76.0, 900.0, 110.0], mode, 80.0, false);
        assert_eq!((bar.scroll, bar.max_scroll), (0.0, 0.0));
        assert_eq!(bar.rect(last), Some([892.0 - width, 79.0, 892.0, 107.0]));
    }
}

#[test]
fn narrow_bar_clamps_scroll_and_clips_hits() {
    let rect = [200.0, 76.0, 400.0, 110.0];
    let start = BarLayout::compute(rect, BarMode::FolderOrHome, -1.0, false);
    assert_eq!((start.scroll, start.max_scroll), (0.0, 330.0));
    assert_eq!(start.hit(210.0, 79.0), Some(BarHit::DirectMiller));
    assert_eq!(
        start.visible_rect(BarHit::NewFolder),
        Some([361.0, 79.0, 389.0, 107.0])
    );
    assert_eq!(
        start.visible_rect(BarHit::NewDropdown),
        Some([389.0, 79.0, 400.0, 107.0])
    );
    assert_eq!(start.hit(400.0, 85.0), None);
    let end = BarLayout::compute(rect, BarMode::FolderOrHome, 999.0, false);
    assert_eq!(end.scroll, end.max_scroll);
    assert_eq!(end.visible_rect(BarHit::DirectMiller), None);
    assert_eq!(end.hit(380.0, 85.0), Some(BarHit::Split));
    assert_eq!(end.hit(340.0, 85.0), Some(BarHit::SortDropdown));
    let bin = BarLayout::compute(
        [0.0, 0.0, 80.0, ROW_HEIGHT],
        BarMode::RecycleBin,
        100.0,
        false,
    );
    assert_eq!((bin.max_scroll, bin.scroll), (68.0, 68.0));
    assert_eq!(bin.visible_rect(BarHit::BinRestore), None);
    assert_eq!(bin.hit(71.0, 18.0), Some(BarHit::BinRefresh));
    for (rect, mode) in [
        ([0.0, 0.0, 0.0, ROW_HEIGHT], BarMode::FolderOrHome),
        ([0.0, ROW_HEIGHT, 400.0, 0.0], BarMode::RecycleBin),
    ] {
        let bar = BarLayout::compute(rect, mode, 42.0, false);
        assert_eq!((bar.scroll, bar.max_scroll), (0.0, 0.0));
        assert!(BarHit::ALL.into_iter().all(|hit| bar.rect(hit).is_none()));
    }
}

#[test]
fn demo_address_and_command_rows_are_compact_and_aligned() {
    for dpi in [96, 144, 192] {
        let px = |dip| dip * dpi as i32 / 96;
        let size = (px(900), px(600));
        let mut demo = Demo::new(size, dpi);
        let address = demo.rects.get(demo.toolbar).unwrap();
        assert_eq!((address.top, address.bottom), (px(40), px(76)));
        let copy = demo.current().copy.unwrap();
        for id in [
            demo.back,
            demo.forward,
            demo.up,
            demo.refresh,
            demo.path,
            copy,
        ] {
            let r = demo.rects.get(id).unwrap();
            assert_eq!((r.top, r.bottom), (px(44), px(72)));
        }
        assert_eq!(
            demo.rects.get(demo.back).unwrap().left,
            address.left + px(8)
        );
        assert_eq!(demo.rects.get(copy).unwrap().right, address.right - px(8));
        let row = demo.rects.get(demo.command_bar).unwrap();
        assert_eq!((row.left, row.top, row.bottom), (px(206), px(76), px(110)));
        let bar = BarLayout::compute(
            [206.0, 76.0, 900.0, 110.0],
            BarMode::FolderOrHome,
            0.0,
            false,
        );
        assert_eq!(
            bar.rect(BarHit::DirectMiller),
            Some([216.0, 79.0, 244.0, 107.0])
        );
        assert_eq!(demo.rects.get(demo.content).unwrap().top, px(110));
        demo.set_command_bar(false);
        demo.resize(size, dpi);
        assert!(demo.rects.get(demo.command_bar).is_none());
        assert_eq!(demo.rects.get(demo.content).unwrap().top, px(76));
    }
}

fn checked(nodes: &[cm::Node]) -> Vec<&cm::Cmd> {
    nodes
        .iter()
        .flat_map(|node| match node {
            cm::Node::Item {
                cmd,
                check: cm::Check::Radio,
                ..
            } => vec![cmd],
            cm::Node::Sub { children, .. } => checked(children),
            _ => Vec::new(),
        })
        .collect()
}

#[test]
fn view_dropdown_checks_the_exact_mode_including_icon_size() {
    for mode in oriel_core::view_mode::WHEEL_SEQUENCE {
        let nodes = view_dropdown_nodes(&EN, Some(mode));
        assert_eq!(checked(&nodes), [&cm::Cmd::View(mode)]);
        assert_eq!(nodes[2], cm::Node::Separator);
        assert_eq!(nodes[4], cm::Node::Separator);
        assert!(matches!(&nodes[5], cm::Node::Sub { label, children, .. }
            if label == "Icons" && children.len() == 4));
    }
    assert!(checked(&view_dropdown_nodes(&EN, None)).is_empty());
}

#[test]
fn sort_dropdown_checks_field_direction_and_group_and_uses_segoe_glyphs() {
    for (column, glyph) in [
        (SortColumn::Name, 0xE8C1),
        (SortColumn::Modified, 0xE787),
        (SortColumn::Size, 0xE7C6),
        (SortColumn::Type, 0xE7C3),
    ] {
        assert_eq!(sort_field_glyph(column), glyph);
        for (direction, arrow) in [
            (SortDirection::Ascending, 0xE74A),
            (SortDirection::Descending, 0xE74B),
        ] {
            assert_eq!(sort_dir_glyph(direction), arrow);
            for group in GroupBy::ALL {
                let nodes = sort_dropdown_nodes(&EN, SortOrder { column, direction }, group);
                assert_eq!(
                    checked(&nodes),
                    [
                        &cm::Cmd::Sort(column),
                        &cm::Cmd::Direction(direction),
                        &cm::Cmd::Group(group)
                    ]
                );
                for (cmd, glyph) in [
                    (cm::Cmd::Sort(column), glyph),
                    (cm::Cmd::Direction(direction), arrow),
                ] {
                    assert!(nodes.iter().any(|n| matches!(n, cm::Node::Item { cmd: c, glyph: Some(g), .. } if *c == cmd && *g == glyph)));
                }
            }
        }
    }
}

#[test]
fn fullscreen_retains_normal_or_maximized_restore_state() {
    for maximized in [false, true] {
        let placement = Placement {
            x: 20.0,
            y: 60.0,
            width: 900.0,
            height: 600.0,
            maximized,
        };
        let current = Some(Placement {
            width: 1920.0,
            height: 1080.0,
            ..placement
        });
        let saved = SavedWindow {
            style: 23,
            ex_style: 44,
            normal_rect: [20, 60, 920, 660],
            maximized,
            placement: Some(placement),
        };
        let mut state = FullscreenState::default();
        assert_eq!(state.placement_for_save(current), current);
        assert!(state.enter(saved));
        assert!(state.is_active());
        assert!(!state.enter(SavedWindow {
            placement: None,
            ..saved
        }));
        assert_eq!(state.placement_for_save(current), Some(placement));
        assert_eq!(state.leave(), Some(saved));
        assert_eq!(state.leave(), None);
        assert!(!state.is_active());
        assert_eq!(state.placement_for_save(current), current);
        assert!(state.enter(SavedWindow {
            placement: None,
            ..saved
        }));
        assert_eq!(state.placement_for_save(current), None);
    }
}

#[test]
fn view_dropdown_opens_the_log_as_an_unchecked_command() {
    for strings in [&crate::strings::EN, &crate::strings::ZH] {
        let nodes = view_dropdown_nodes(strings, Some(ViewMode::Details));
        assert!(matches!(
            nodes.last(),
            Some(Node::Item {
                cmd: cm::Cmd::OpenActionLog,
                label,
                glyph: Some(0xE81C),
                enabled: true,
                check: cm::Check::None,
                ..
            }) if label == strings.log_title()
        ));
    }
}

#[test]
fn split_bar_drops_view_and_sort_dropdowns_keeps_the_split_button() {
    let split = BarLayout::compute([206.0, 40.0, 900.0, 74.0], BarMode::FolderOrHome, 0.0, true);
    assert_eq!(split.rect(BarHit::ViewDropdown), None);
    assert_eq!(split.rect(BarHit::SortDropdown), None);
    assert_eq!(split.rect(BarHit::Split), Some([864.0, 43.0, 892.0, 71.0]));
    assert_eq!(
        split.rect(BarHit::Preview),
        Some([647.0, 43.0, 675.0, 71.0])
    );
    // Pill: four direct view buttons only; new folder follows it.
    assert_eq!(
        split.pill,
        Some([214.0, 43.0, 214.0 + 4.0 + 4.0 * 28.0, 71.0])
    );
    assert_eq!(
        split.rect(BarHit::NewFolder).map(|r| r[0]),
        Some(214.0 + 116.0 + 13.0)
    );
    // The bin has no split button.
    let bin = BarLayout::compute(
        [0.0, 0.0, 900.0, ROW_HEIGHT],
        BarMode::RecycleBin,
        0.0,
        true,
    );
    assert_eq!(bin.rect(BarHit::Split), None);
    assert_eq!(bin.rect(BarHit::Preview), None);
    // State: split hides view ▼ / sort ▼ and is lit; the bin cannot split.
    let on = toolbar_state(ToolbarInput {
        split: true,
        ..input(TabKind::Folder)
    });
    assert!(on.split && on.enabled(BarHit::Split));
    assert!(!on.enabled(BarHit::ViewDropdown) && !on.enabled(BarHit::SortDropdown));
    assert!(on.enabled(BarHit::DirectDetails));
    assert!(!toolbar_state(input(TabKind::Bin)).enabled(BarHit::Split));
    assert!(toolbar_state(input(TabKind::Home)).enabled(BarHit::Split));
    let nodes = sort_dropdown_nodes_without_group(&EN, SortOrder::default());
    assert_eq!(nodes.len(), 7, "4 fields, separator, 2 directions");
    assert!(!nodes.iter().any(|n| matches!(n, Node::Sub { .. })));
}

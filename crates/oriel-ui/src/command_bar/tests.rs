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
fn multi_keeps_active_pane_controls_when_folded() {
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
    let bar = BarLayout::with_workspace(rect, state.mode, state.split, state.multi);
    for hit in [BarHit::AddPane, BarHit::Arrangement, BarHit::Split] {
        assert!(bar.overflow.contains(&hit) && bar.rect(hit).is_none());
        assert_eq!(bar.anchor(hit), bar.rect(BarHit::Overflow));
    }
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
    let bar = BarLayout::with_workspace(rect, state.mode, state.split, state.multi);
    assert!(bar.anchor(BarHit::AddPane).is_some());
    assert!(bar.anchor(BarHit::Arrangement).is_none());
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
                    BarHit::Overflow => true,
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
        let bar = BarLayout::compute([206.0, 76.0, 900.0, 110.0], mode, false);
        assert!(bar.overflow.is_empty() && bar.rect(BarHit::Overflow).is_none());
        assert_eq!(bar.rect(last), Some([892.0 - width, 79.0, 892.0, 107.0]));
    }
}

const WORKSPACES: [(BarMode, bool, Option<MultiToolbar>); 6] = {
    const fn multi(arrangement: Option<Arrangement>) -> Option<MultiToolbar> {
        Some(MultiToolbar {
            arrangement,
            add_enabled: true,
        })
    }
    [
        (BarMode::FolderOrHome, false, None),
        (BarMode::FolderOrHome, true, None),
        (BarMode::FolderOrHome, true, multi(None)),
        (
            BarMode::FolderOrHome,
            true,
            multi(Some(Arrangement::Horizontal)),
        ),
        (BarMode::RecycleBin, false, None),
        (BarMode::RecycleBin, true, None),
    ]
};

#[test]
fn a_bar_with_room_keeps_every_button_where_it_was() {
    // Left edge and width of each button before folding existed, for a bar at x 100..1100.
    let expected: [&[(BarHit, f32, f32)]; 3] = [
        &[
            (BarHit::DirectMiller, 110.0, 28.0),
            (BarHit::DirectDetails, 138.0, 28.0),
            (BarHit::DirectList, 166.0, 28.0),
            (BarHit::DirectIcons, 194.0, 28.0),
            (BarHit::ViewDropdown, 222.0, 24.0),
            (BarHit::NewFolder, 261.0, 28.0),
            (BarHit::NewDropdown, 289.0, 20.0),
            (BarHit::Preview, 800.0, 28.0),
            (BarHit::Cut, 830.0, 28.0),
            (BarHit::Copy, 860.0, 28.0),
            (BarHit::Paste, 890.0, 28.0),
            (BarHit::Rename, 920.0, 28.0),
            (BarHit::Delete, 950.0, 28.0),
            (BarHit::Extract, 980.0, 28.0),
            (BarHit::SortDropdown, 1017.0, 38.0),
            (BarHit::Split, 1064.0, 28.0),
        ],
        &[
            (BarHit::DirectMiller, 110.0, 28.0),
            (BarHit::DirectDetails, 138.0, 28.0),
            (BarHit::DirectList, 166.0, 28.0),
            (BarHit::DirectIcons, 194.0, 28.0),
            (BarHit::ViewDropdown, 222.0, 24.0),
            (BarHit::NewFolder, 261.0, 28.0),
            (BarHit::NewDropdown, 289.0, 20.0),
            (BarHit::AddPane, 315.0, 86.0),
            (BarHit::Arrangement, 407.0, 100.0),
            (BarHit::Cut, 830.0, 28.0),
            (BarHit::Copy, 860.0, 28.0),
            (BarHit::Paste, 890.0, 28.0),
            (BarHit::Rename, 920.0, 28.0),
            (BarHit::Delete, 950.0, 28.0),
            (BarHit::Extract, 980.0, 28.0),
            (BarHit::SortDropdown, 1017.0, 38.0),
            (BarHit::Split, 1064.0, 28.0),
        ],
        &[
            (BarHit::BinRestore, 960.0, 28.0),
            (BarHit::BinDeletePermanent, 990.0, 28.0),
            (BarHit::BinEmpty, 1027.0, 28.0),
            (BarHit::BinRefresh, 1064.0, 28.0),
        ],
    ];
    for (mode, split, multi) in WORKSPACES {
        let buttons = match (mode, multi) {
            (BarMode::RecycleBin, _) => expected[2],
            (_, Some(_)) => expected[1],
            _ => expected[0],
        };
        let bar = BarLayout::for_row([100., 76., 1336., 110.], mode, split, multi, false);
        assert_eq!(bar.viewport, [100., 76., 1100., 110.]);
        assert_eq!(bar.search, [1108., 79., 1328., 107.]);
        assert!(bar.overflow.is_empty());
        for hit in BarHit::ALL {
            let want = buttons
                .iter()
                .find(|(h, ..)| *h == hit)
                .and_then(|&(_, x, w)| {
                    use BarHit::*;
                    let x = match hit {
                        Arrangement if multi?.arrangement.is_none() => return None,
                        _ if !split || multi.is_some() => x,
                        ViewDropdown | SortDropdown => return None,
                        NewFolder | NewDropdown => x - 24.,
                        Preview | Cut | Copy | Paste | Rename | Delete | Extract => x + 47.,
                        _ => x,
                    };
                    Some([x, 79.0, x + w, 107.0])
                });
            assert_eq!(bar.rect(hit), want, "{mode:?} {hit:?}");
        }
        if mode == BarMode::FolderOrHome {
            let end = if split && multi.is_none() { 224. } else { 248. };
            assert_eq!(bar.pill, Some([108.0, 79.0, end, 107.0]));
        }
    }
}

#[test]
fn folding_loses_nothing_at_any_width() {
    for (mode, split, multi) in WORKSPACES {
        let make = |w: f32| {
            BarLayout::with_workspace([50.0, 0.0, 50.0 + w, ROW_HEIGHT], mode, split, multi)
        };
        let wide = make(2000.0);
        let all: Vec<BarHit> = BarHit::ALL
            .into_iter()
            .filter(|&h| wide.rect(h).is_some())
            .collect();
        let mut previous = usize::MAX;
        for w in 0..=2000 {
            let w = w as f32;
            let bar = make(w);
            let what = format!("{mode:?} split={split} {multi:?} w={w}");
            for &hit in &all {
                assert!(
                    bar.rect(hit).is_some() != bar.overflow.contains(&hit),
                    "{what} {hit:?}"
                );
            }
            assert!(
                bar.overflow.len() <= previous,
                "{what}: refolds while growing"
            );
            previous = bar.overflow.len();
            let mut shown: Vec<_> = BarHit::ALL
                .into_iter()
                .filter_map(|h| Some((h, bar.rect(h)?)))
                .collect();
            assert_eq!(shown.len() + bar.overflow.len() - all.len(), {
                usize::from(!bar.overflow.is_empty() && w >= BTN_SIZE)
            });
            shown.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
            for pair in shown.windows(2) {
                assert!(pair[0].1[2] <= pair[1].1[0], "{what}: {pair:?} overlap");
            }
            for &(hit, [l, t, r, b]) in &shown {
                assert!(
                    l >= 50.0 && r <= 50.0 + w && t >= 0.0 && b <= ROW_HEIGHT,
                    "{what}"
                );
                assert_eq!(bar.hit((l + r) * 0.5, (t + b) * 0.5), Some(hit), "{what}");
            }
            if let Some(&(hit, _)) = shown.last().filter(|_| !bar.overflow.is_empty()) {
                assert_eq!(
                    hit,
                    BarHit::Overflow,
                    "{what}: the arrow is the last button"
                );
            }
        }
        assert!(make(2000.0).overflow.is_empty());
    }
}

#[test]
fn buttons_fold_from_the_right_one_at_a_time() {
    use BarHit::*;
    for (mode, split, multi) in WORKSPACES {
        let mut order = Vec::new();
        if mode == BarMode::RecycleBin {
            order.extend([BinRefresh, BinEmpty, BinDeletePermanent, BinRestore]);
        } else {
            order.push(Split);
            if !split || multi.is_some() {
                order.push(SortDropdown);
            }
            order.extend([Extract, Delete, Rename, Paste, Copy, Cut]);
            if let Some(m) = multi {
                if m.arrangement.is_some() {
                    order.push(Arrangement);
                }
                order.push(AddPane);
            } else {
                order.push(Preview);
            }
            order.extend([NewDropdown, NewFolder]);
            if !split || multi.is_some() {
                order.push(ViewDropdown);
            }
            order.extend([DirectIcons, DirectList, DirectDetails, DirectMiller]);
        }
        let mut count = 0;
        for w in (0..=2000).rev() {
            let bar = BarLayout::for_row([0., 0., w as f32, ROW_HEIGHT], mode, split, multi, false);
            if bar.overflow.len() != count {
                count += match order[count] {
                    NewDropdown => 2,
                    ViewDropdown => 5,
                    DirectIcons => 4,
                    _ => 1,
                };
            }
            assert_eq!(
                bar.overflow,
                order[..count].iter().rev().copied().collect::<Vec<_>>(),
                "{mode:?} {split} {multi:?} {w}"
            );
        }
        assert_eq!(count, order.len());
    }
}

#[test]
fn search_shrinks_before_folding_and_never_takes_space_back() {
    for ((mode, split, multi), full) in WORKSPACES
        .into_iter()
        .zip([530., 459., 592., 698., 148., 148.])
    {
        for dpi in [96, 120, 144, 192] {
            let scale = dpi as f32 / 96.;
            let mut previous = 0.;
            for w in 0..=2000 {
                // Like the window, convert both pixel edges back to DIPs.
                let dip = |x: f32| (x * scale).round() * (96. / dpi as f32);
                let right = dip(206. + w as f32);
                let row = [dip(206.), 76., right, 110.];
                let width = right - row[0];
                let bar = BarLayout::for_row(row, mode, split, multi, false);
                let [l, t, r, b] = bar.search;
                let field = r - l;
                let available = width - 16.;
                let expected = if available >= full + 120. {
                    (available - full).min(220.)
                } else if available >= 56. {
                    (available - 28.).min(120.)
                } else if available >= 28. {
                    28.
                } else {
                    0.
                };
                assert!(
                    (field - expected).abs() < 0.001,
                    "{mode:?} {split} {multi:?} {width}: {field} vs {expected}"
                );
                assert!(field >= previous && l >= bar.viewport[2] && r <= right);
                previous = field;
                assert_eq!(
                    bar.overflow.is_empty(),
                    available >= full + 120.,
                    "{dpi} {mode:?} {row:?} {field}"
                );
                assert_eq!(
                    bar.rect(BarHit::Overflow).is_some(),
                    (56.0..full + 120.).contains(&available)
                );
                if field > 0. {
                    assert_eq!((t, b), (79., 107.));
                }
                let mut end = row[0];
                let mut visible: Vec<_> = BarHit::ALL
                    .into_iter()
                    .filter_map(|h| Some((h, bar.rect(h)?)))
                    .collect();
                visible.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
                for (hit, [x, y, z, bottom]) in visible {
                    assert!(
                        x >= end
                            && x < z
                            && z <= bar.viewport[2]
                            && y >= row[1]
                            && bottom <= row[3]
                    );
                    assert_eq!(bar.hit((x + z) * 0.5, (y + bottom) * 0.5), Some(hit));
                    end = z;
                }
            }
        }
    }
}

#[test]
fn an_empty_bar_has_no_buttons_and_a_folded_menu_opens_at_the_end() {
    for (rect, mode) in [
        ([0.0, 0.0, 0.0, ROW_HEIGHT], BarMode::FolderOrHome),
        ([0.0, ROW_HEIGHT, 400.0, 0.0], BarMode::RecycleBin),
    ] {
        let bar = BarLayout::compute(rect, mode, false);
        assert!(BarHit::ALL.into_iter().all(|hit| bar.rect(hit).is_none()));
        assert!(OverflowPanel::new(&bar, [800.0, 600.0]).is_none());
    }
    let bar = BarLayout::compute([10.0, 0.0, 30.0, 34.0], BarMode::FolderOrHome, false);
    assert!(BarHit::ALL.into_iter().all(|hit| bar.rect(hit).is_none()));
    assert_eq!(
        bar.anchor(BarHit::NewDropdown),
        Some([30.0, 0.0, 30.0, 34.0])
    );
    assert_eq!(bar.anchor(BarHit::BinEmpty), None);
}

#[test]
fn the_panel_shows_only_folded_buttons_in_a_grid_inside_the_window() {
    for (mode, split, multi) in WORKSPACES {
        for w in 28..700 {
            let bar = BarLayout::with_workspace(
                [200.0, 76.0, 200.0 + w as f32, 110.0],
                mode,
                split,
                multi,
            );
            let client = [200.0 + w as f32 + SEARCH_MAX + 2. * PADDING_X, 500.0];
            let Some(panel) = OverflowPanel::new(&bar, client) else {
                assert!(bar.overflow.is_empty());
                continue;
            };
            let hits: Vec<_> = panel.cells.iter().map(|(h, _)| *h).collect();
            assert_eq!(hits, bar.overflow);
            let [l, t, r, b] = panel.rect;
            assert!(l >= 0.0 && t >= 110.0 && r <= client[0] && b <= client[1]);
            for (i, &(hit, c)) in panel.cells.iter().enumerate() {
                assert!(c[0] > l && c[1] > t && c[2] < r && c[3] < b);
                assert_eq!((c[2] - c[0], c[3] - c[1]), (BTN_SIZE, BTN_SIZE));
                assert_eq!(panel.hit(c[0] + 1.0, c[3] - 1.0), Some(hit));
                assert_eq!(panel.cell(hit), Some(c));
                assert_eq!(c[1], panel.cells[i / PANEL_COLUMNS * PANEL_COLUMNS].1[1]);
            }
        }
    }
    // A short window: the panel moves up instead of leaving it.
    let bar = BarLayout::compute([0.0, 76.0, 60.0, 110.0], BarMode::FolderOrHome, false);
    let panel = OverflowPanel::new(&bar, [300.0, 150.0]).unwrap();
    assert!(panel.rect[3] <= 150.0);
}

#[test]
fn panel_keys_move_by_cell_and_skip_disabled_buttons() {
    use BarHit::*;
    let bar = BarLayout::compute([0.0, 0.0, 44.0, 34.0], BarMode::FolderOrHome, false);
    let panel = OverflowPanel::new(&bar, [900.0, 600.0]).unwrap();
    assert_eq!(panel.cells.len(), 16);
    let all = |from, key| panel.step(from, key, |_| true).unwrap();
    assert_eq!(all(None, PanelKey::Next), DirectMiller);
    assert_eq!(all(None, PanelKey::Previous), Split);
    assert_eq!(all(None, PanelKey::Down), DirectMiller);
    assert_eq!(all(Some(DirectMiller), PanelKey::Left), DirectMiller);
    assert_eq!(all(Some(DirectMiller), PanelKey::Previous), Split);
    assert_eq!(all(Some(Split), PanelKey::Next), DirectMiller);
    assert_eq!(all(Some(Split), PanelKey::Right), Split);
    assert_eq!(all(Some(DirectMiller), PanelKey::Down), NewDropdown);
    assert_eq!(all(Some(NewDropdown), PanelKey::Up), DirectMiller);
    assert_eq!(all(Some(Copy), PanelKey::Home), DirectMiller);
    assert_eq!(all(Some(Copy), PanelKey::End), Split);
    let state = toolbar_state(input(TabKind::Home));
    let on = |h| state.enabled(h);
    assert_eq!(
        panel.step(Some(ViewDropdown), PanelKey::Right, on),
        Some(Split)
    );
    assert_eq!(
        panel.step(Some(Split), PanelKey::Left, on),
        Some(ViewDropdown)
    );
    assert_eq!(panel.step(None, PanelKey::Home, |_| false), None);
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
        let bar = BarLayout::compute([206.0, 76.0, 900.0, 110.0], BarMode::FolderOrHome, false);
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
    let split = BarLayout::compute([206.0, 40.0, 900.0, 74.0], BarMode::FolderOrHome, true);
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
    let bin = BarLayout::compute([0.0, 0.0, 900.0, ROW_HEIGHT], BarMode::RecycleBin, true);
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

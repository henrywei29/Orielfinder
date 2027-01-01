use super::*;
use crate::{
    pane::{
        group::{Group, GroupBy},
        model::FolderModel,
        selection::Move,
    },
    strings::EN,
    views::{icon::Icon, list::List, Metrics, View, ViewMode},
};
use oriel_fs::{Entry, FolderListing};
use std::sync::Arc;

fn model() -> FolderModel {
    let mut m = FolderModel::new(&EN);
    m.root = r"C:\group-test".into();
    m.set_listing(Arc::new(FolderListing {
        entries: ["z.txt", "b.png", "a.txt", "folder", "README"]
            .iter()
            .map(|n| {
                Entry::new(
                    n.encode_utf16().collect(),
                    if *n == "folder" { 16 } else { 0 },
                    42,
                    0,
                )
                .unwrap()
            })
            .collect(),
        directory_mtime: 0,
        timings: Default::default(),
    }));
    m
}
fn spans() -> Vec<Group> {
    vec![
        Group {
            label: "A".into(),
            start: 0,
            len: 3,
            count: 3,
        },
        Group {
            label: "B".into(),
            start: 3,
            len: 0,
            count: 2,
        },
        Group {
            label: "C".into(),
            start: 3,
            len: 2,
            count: 2,
        },
    ]
}

#[test]
fn details_groups_share_arrows_and_remember_collapse_in_the_same_folder() {
    let mut m = model();
    m.configure_groups(GroupBy::Type, true);
    let txt = m.groups.iter().position(|g| g.label == ".TXT").unwrap();
    assert_eq!(m.group_heading(txt), "⌄ .TXT (2)");
    assert!(m.toggle_group(txt));
    m.configure_groups(GroupBy::Name, true);
    assert_eq!(m.indices.len(), 5);
    m.configure_groups(GroupBy::Type, true);
    assert_eq!(m.group_heading(txt), "› .TXT (2)");
    assert_eq!(m.indices.len(), 3);
    m.root = r"D:\other".into();
    m.resort();
    assert_eq!(m.group_heading(txt), "⌄ .TXT (2)");
}

#[test]
fn details_groups_adjacent_headers_stay_clickable_after_all_collapse() {
    use crate::views::details::Details;
    let mut m = model();
    m.configure_groups(GroupBy::Type, true);
    let mut v = Details::new();
    v.layout(&m, [15., 20., 223., 420.], 144, Metrics::default());
    v.horizontal_key(true);
    let [left, top, right, bottom] = v.body();
    let row = v.columns.row_height;
    assert!(v.scroll_offset()[0] > 0.);
    assert_eq!(v.group_header_at(left, top - 1.), None);
    assert_eq!(v.group_header_at(right, top), None);
    assert_eq!(v.group_header_at(left, bottom), None);
    assert_eq!(v.group_header_at(left, top + row), None);
    for i in 0..m.groups.len() {
        let y = top + row * (i as f32 + 0.5);
        assert_eq!(v.group_header_at(left + 2., y), Some(i));
        assert_eq!(v.row_at(&m, left + 2., y), None);
        assert!(m.toggle_group(i));
        v.refresh(&m);
    }
    assert!(m.indices.is_empty());
    assert!(m.message.is_empty());
    assert_eq!(v.visible_range(&m), 0..0);
    for i in (0..m.groups.len()).rev() {
        let y = top + row * (i as f32 + 0.5);
        assert_eq!(v.group_header_at(right - 1., y), Some(i));
        assert!(m.toggle_group(i));
        v.refresh(&m);
        assert_eq!(v.row_of(0), i + 1);
    }
    assert_eq!(m.indices.len(), 5);
    v.layout(&m, [0., 0., 180., 100.], 96, Metrics::default());
    v.set_scroll(&m, v.columns.row_height * 2.);
    assert_eq!(v.group_header_at(5., v.body()[1] + 2.), Some(1));
}

#[test]
fn details_groups_keep_labels_through_filter_sort_and_checkbox_changes() {
    use crate::views::{
        checkbox::{header_state, Header},
        details::Details,
    };
    let mut m = model();
    m.configure_groups(GroupBy::Type, true);
    let mut v = Details::new();
    v.set_checkboxes(true);
    v.layout(&m, [0., 0., 800., 360.], 96, Metrics::default());
    let txt = m.groups.iter().position(|g| g.label == ".TXT").unwrap();
    assert!(m.toggle_group(txt));
    m.set_filter("*.txt");
    v.refresh(&m);
    assert_eq!(m.groups.len(), 1);
    assert_eq!(m.groups[0].count, 2);
    assert!(!m.panel.filter_empty);
    assert_eq!(v.group_header_at(60., v.body()[1] + 1.), Some(0));
    assert!(m.indices.is_empty());
    m.set_filter("");
    m.set_order(oriel_fs::SortOrder {
        direction: oriel_fs::SortDirection::Descending,
        ..Default::default()
    });
    v.refresh(&m);
    assert_eq!(m.indices.len(), 3);
    let [x, y, _, _] = v.checkbox_header_rect().unwrap();
    assert!(v.checkbox_press(&mut m, x + 1., y + 1.));
    assert_eq!(header_state(&m.selection, &m.indices), Header::All);
    assert!(m.toggle_group(txt));
    v.refresh(&m);
    assert_eq!(header_state(&m.selection, &m.indices), Header::Some);
    let start = m.groups[txt].start;
    assert_eq!(m.indices[start..start + 2], [0, 2]);
    assert!(v.checkbox_press(&mut m, x + 1., y + 1.));
    assert!(v.checkbox_press(&mut m, x + 1., y + 1.));
    assert_eq!(header_state(&m.selection, &m.indices), Header::None);
}

#[test]
#[ignore = "manual timings for IMP-050"]
fn details_groups_cost_25000() {
    use crate::views::checkbox::{header_state, Header};
    use std::{hint::black_box, time::Instant};
    let mut m = model();
    m.set_listing(Arc::new(FolderListing {
        entries: (0..25_000)
            .map(|i| {
                let name = format!("item{i:05}.ext{}", i % 10);
                Entry::new(name.encode_utf16().collect(), 0, 42, 0).unwrap()
            })
            .collect(),
        directory_mtime: 0,
        timings: Default::default(),
    }));
    m.configure_groups(GroupBy::Type, true);
    fn measure(name: &str, mut run: impl FnMut()) {
        let mut times = Vec::new();
        for _ in 0..21 {
            let start = Instant::now();
            run();
            times.push(start.elapsed());
        }
        times.sort();
        eprintln!("{name}: median {:?}, p95 {:?}", times[10], times[19]);
    }
    for state in [Header::None, Header::All, Header::Some] {
        match state {
            Header::None => m.selection.selected.clear(),
            Header::All => m.selection.select_all(&m.indices),
            Header::Some => {
                m.selection.selected.remove(m.indices.last().unwrap());
            }
        }
        measure(state.name(), || {
            assert_eq!(
                header_state(black_box(&m.selection), black_box(&m.indices)),
                state
            );
        });
    }
    measure("split", || {
        black_box(crate::pane::group::split(
            &m.indices,
            &m.listing.as_ref().unwrap().entries,
            GroupBy::Type,
            &crate::pane::group::Clock::now(),
            &EN,
        ));
    });
    measure("toggle", || assert!(m.toggle_group(0)));
}

#[test]
fn grouped_layout_headers_cells_hit_keys_and_marquee() {
    for flow in [
        Flow::List {
            rows: 2,
            cell: [100., 20.],
        },
        Flow::Icons {
            columns: 2,
            cell: [80., 30.],
            margin: 2.,
            padding: 16.,
        },
    ] {
        let mut l = Layout::default();
        l.update(
            &spans(),
            1,
            Config {
                flow,
                width: 240.,
                header: 24.,
            },
        );
        assert_eq!(l.cells.len(), 5);
        assert_eq!(l.cells[3].group, 2);
        assert_eq!((l.cells[0].row, l.cells[0].col), (0, 0));
        let h = l.blocks[1].header;
        assert_eq!(l.header_at(h[0] + 1., h[1] + 1.), Some(1));
        assert_eq!(l.hit(h[0] + 1., h[1] + 1.), None);
        for (p, c) in l.cells.iter().enumerate() {
            assert_eq!(l.hit(c.rect[0] + 1., c.rect[1] + 1.), Some(p));
        }
        assert_eq!(l.target(None, Move::End, 100.), Some(4));
        assert_eq!(l.target(Some(3), Move::Home, 100.), Some(0));
        let forward = if matches!(flow, Flow::List { .. }) {
            Move::Down
        } else {
            Move::Right
        };
        assert_eq!(l.target(Some(2), forward, 100.), Some(3));
        let backward = if matches!(flow, Flow::List { .. }) {
            Move::Up
        } else {
            Move::Left
        };
        assert_eq!(l.target(Some(3), backward, 100.), Some(2));
        let across = if matches!(flow, Flow::List { .. }) {
            Move::Right
        } else {
            Move::Down
        };
        assert_eq!(l.target(Some(2), across, 100.), Some(3));
        assert!(l.target(Some(0), Move::PageDown, 100.).unwrap() > 0);
        assert_eq!(l.target(Some(4), Move::PageUp, 1000.), Some(0));
        let r = [0., 0., 10000., 10000.];
        assert_eq!(l.intersected(r).positions, vec![0, 1, 2, 3, 4]);
        assert!(l.intersected(h).positions.is_empty());
        let ptr = l.cells.as_ptr();
        l.update(
            &spans(),
            1,
            Config {
                flow,
                width: 240.,
                header: 24.,
            },
        );
        assert_eq!(ptr, l.cells.as_ptr(), "unchanged layout must not allocate");
    }
}
#[test]
fn grouped_views_reuse_details_order_all_modes_and_skip_collapsed_items() {
    for by in GroupBy::ALL {
        let mut details = model();
        details.set_group_by(by);
        for icon in [false, true] {
            let mut m = model();
            m.configure_groups(by, true);
            assert_eq!(m.indices, details.indices);
            assert_eq!(m.groups, details.groups);
            let mut v: Box<dyn View> = if icon {
                Box::new(Icon::new(ViewMode::IconSmall))
            } else {
                let mut l = List::new();
                l.set_up(&m, true);
                Box::new(l)
            };
            v.layout(&m, [0., 0., 800., 300.], 96, Metrics::default());
            if by == GroupBy::None {
                continue;
            }
            assert_eq!(v.group_header_at(9., if icon { 23. } else { 5. }), Some(0));
            let hidden: Vec<_> =
                m.indices[m.groups[0].start..m.groups[0].start + m.groups[0].len].to_vec();
            assert!(m.toggle_group(0));
            assert_eq!(m.groups[0].len, 0);
            assert!(!m.indices.iter().any(|id| hidden.contains(id)));
            v.refresh(&m);
            v.key_move(&mut m, Move::Home, false, false);
            for _ in 0..10 {
                v.key_move(&mut m, Move::Down, false, false);
            }
            assert!(m.selection.focus.is_none_or(|id| !hidden.contains(&id)));
            v.select_all(&mut m);
            assert_eq!(m.selection.selected.len(), m.indices.len());
            v.key_move(&mut m, Move::Home, false, false);
            v.key_move(&mut m, Move::End, false, true);
            assert_eq!(m.selection.selected.len(), m.indices.len());
            assert_eq!(
                v.marquee_cells(&m, [0., 0., 10000., 10000.])
                    .positions
                    .len(),
                m.indices.len()
            );
            while let Some(i) = m.groups.iter().position(|g| g.len > 0) {
                m.toggle_group(i);
            }
            v.refresh(&m);
            assert!(m.indices.is_empty());
            v.set_scroll(&m, 0.);
            assert_eq!(v.group_header_at(9., if icon { 23. } else { 5. }), Some(0));
            m.configure_groups(by, false);
            assert_eq!(m.indices, details.indices, "collapse disabled");
            m.configure_groups(by, true);
            assert!(m.indices.is_empty(), "collapse remains in this pane/folder");
            m.root = r"C:\other".into();
            m.resort();
            assert_eq!(m.indices, details.indices, "folder change resets collapse");
        }
    }
}

#[test]
fn grouped_typeahead_pointer_checkboxes_and_focus_geometry_use_expanded_items() {
    for icon in [false, true] {
        let mut m = model();
        m.configure_groups(GroupBy::Type, true);
        let mut v: Box<dyn View> = if icon {
            Box::new(Icon::new(ViewMode::IconSmall))
        } else {
            Box::new(List::new())
        };
        v.set_checkboxes(true);
        v.layout(&m, [0., 0., 500., 180.], 144, Metrics::default());
        assert_eq!(
            m.character('z', 1, crate::window::platform::equal_prefix),
            crate::pane::model::CharResult::Moved
        );
        assert_eq!(
            m.entry(m.selection.focus.unwrap()).unwrap().name_string(),
            "z.txt"
        );
        let txt = m.groups.iter().position(|g| g.label == ".TXT").unwrap();
        m.toggle_group(txt);
        v.refresh(&m);
        m.character('z', 2000, crate::window::platform::equal_prefix);
        assert_ne!(
            m.entry(m.selection.focus.unwrap()).unwrap().name_string(),
            "z.txt"
        );
        for p in 0..m.indices.len() {
            m.selection.focus = Some(m.indices[p]);
            v.ensure_focus_visible(&m);
            let r = v.cell_rect(&m, p).unwrap();
            let body = v.body();
            let offset = v.scroll_offset();
            let point = [
                body[0] + r[0] - offset[0] + 3.,
                body[1] + r[1] - offset[1] + 3.,
            ];
            assert_eq!(
                v.item_at(&m, point[0], point[1]),
                Some(crate::views::Item::Entry(m.indices[p]))
            );
            v.select_pointer(&mut m, point[0], point[1], false, false);
            assert_eq!(m.selection.focus, Some(m.indices[p]));
            assert!(v.rename_box(&m, m.indices[p]).is_some());
            let check = v.checkbox_rect(&m, p).unwrap();
            assert!(v.checkbox_press(
                &mut m,
                (check[0] + check[2]) * 0.5,
                (check[1] + check[3]) * 0.5
            ));
            assert!(m.selection.selected.is_empty());
        }
    }
}

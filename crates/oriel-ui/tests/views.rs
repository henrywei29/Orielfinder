//! M3.1 view framework: List geometry / keyboard, `..`, sort slots, shared
//! selection across view switches, metrics-driven row heights.
use oriel_fs::{Entry, FolderListing, SortColumn, SortDirection, SortOrder};
use oriel_ui::{
    pane::{
        model::{SortSlot, SortState},
        selection::Move,
    },
    strings::EN,
    views::{
        details::Details,
        list::{Geometry, List},
        testing::Harness,
        Item, Metrics, View, ViewMode, Views,
    },
};
use std::sync::Arc;

fn listing(n: usize) -> Arc<FolderListing> {
    Arc::new(FolderListing {
        entries: (0..n)
            .map(|i| {
                Entry::new(format!("item{i:03}.txt").encode_utf16().collect(), 0, 10, 0).unwrap()
            })
            .collect(),
        directory_mtime: 0,
        timings: Default::default(),
    })
}

#[test]
fn details_visible_range_during_navigation_to_a_shorter_folder() {
    let mut h = Harness::details(&EN);
    h.layout([0.0, 0.0, 800.0, 600.0], 96);
    for (first, count) in [(9, 4), (24, 4), (9, 0), (2, 4)] {
        h.set_listing(listing(64));
        h.v.set_scroll(&h.m, first as f32 * h.v.columns.row_height);
        assert_eq!(h.v.visible_range(&h.m).start, first);

        // UI Automation can query after the model changes but before view refresh.
        h.m.set_listing(listing(count));
        assert_eq!(h.v.visible_range(&h.m), first.min(count)..count);
        h.v.refresh(&h.m);
        assert_eq!(h.v.scroll(), 0.0);
        assert_eq!(h.v.visible_range(&h.m), 0..count);
    }
}

#[test]
fn list_geometry_flows_column_major_and_wraps() {
    // 10 items, 3 rows per column (body 90 px / row 28 px), item width 250.
    let g = Geometry::new(10, 90.0, 250.0, 28.0);
    assert_eq!(g.rows, 3);
    assert_eq!(g.columns(), 4);
    assert_eq!(g.extent(), 1000.0);
    assert_eq!(g.cell(0), (0, 0));
    assert_eq!(g.cell(2), (0, 2));
    assert_eq!(g.cell(3), (1, 0));
    assert_eq!(g.origin(4), (250.0, 28.0));
    assert_eq!(g.origin(9), (750.0, 0.0));
    // Hit-test: items, below the last row, right of the last column, the empty
    // tail of the last (partial) column.
    assert_eq!(g.hit(10.0, 10.0), Some(0));
    assert_eq!(g.hit(260.0, 60.0), Some(5));
    assert_eq!(g.hit(10.0, 85.0), None);
    assert_eq!(g.hit(760.0, 30.0), None);
    assert_eq!(g.hit(1010.0, 10.0), None);
    assert_eq!(g.hit(-1.0, 10.0), None);
    // A body shorter than one row still holds one row.
    assert_eq!(Geometry::new(5, 10.0, 250.0, 28.0).rows, 1);
    assert_eq!(Geometry::new(0, 90.0, 250.0, 28.0).extent(), 0.0);
}

#[test]
fn list_geometry_visible_range_and_keep_visible() {
    let g = Geometry::new(10, 90.0, 250.0, 28.0);
    assert_eq!(g.visible(0.0, 400.0), 0..6);
    assert_eq!(g.visible(260.0, 400.0), 3..9);
    assert_eq!(g.visible(600.0, 400.0), 6..10);
    assert_eq!(g.page_columns(400.0), 1);
    assert_eq!(g.page_columns(760.0), 3);
    // Focus in column 3 from offset 0, viewport 400 → right edge aligned.
    assert_eq!(g.keep_visible(0.0, 400.0, 9), 600.0);
    // Back to column 0 → left edge.
    assert_eq!(g.keep_visible(600.0, 400.0, 1), 0.0);
    // Already visible → unchanged.
    assert_eq!(g.keep_visible(250.0, 400.0, 4), 250.0);
}

#[test]
fn list_keyboard_geometry_is_column_major_with_clamps() {
    let g = Geometry::new(10, 90.0, 250.0, 28.0); // columns: 0-2 | 3-5 | 6-8 | 9
    let t = |current, m| g.target(Some(current), m, 1);
    assert_eq!(t(0, Move::Up), Some(0));
    assert_eq!(t(2, Move::Down), Some(3)); // crosses into the next column
    assert_eq!(t(3, Move::Up), Some(2));
    assert_eq!(t(9, Move::Down), Some(9));
    assert_eq!(t(4, Move::Right), Some(7));
    assert_eq!(t(4, Move::Left), Some(1));
    assert_eq!(t(1, Move::Left), Some(1)); // first column stays
    assert_eq!(t(8, Move::Right), Some(9)); // shorter last column → its last item
    assert_eq!(t(7, Move::Right), Some(9));
    assert_eq!(t(9, Move::Right), Some(9)); // last column stays
    assert_eq!(t(5, Move::Home), Some(0));
    assert_eq!(t(5, Move::End), Some(9));
    assert_eq!(g.target(Some(1), Move::PageDown, 2), Some(7));
    assert_eq!(g.target(Some(8), Move::PageDown, 2), Some(9));
    assert_eq!(g.target(Some(8), Move::PageUp, 2), Some(2));
    assert_eq!(g.target(Some(2), Move::PageUp, 2), Some(0));
    assert_eq!(g.target(None, Move::Down, 1), Some(0));
    assert_eq!(
        Geometry::new(0, 90.0, 250.0, 28.0).target(None, Move::Down, 1),
        None
    );
}

#[test]
fn list_view_lays_out_horizontally_with_up_item_first() {
    let mut h = Harness::list(&EN);
    h.layout([0.0, 0.0, 600.0, 300.0], 96);
    h.set_listing(listing(30));
    h.v.set_up(&h.m, true);
    // 300 px tall: horizontal scrollbar needed (31 items × 28 px > 10 rows × 2.4 cols),
    // so rows come from 300 − 14 = 286 px → 10 rows per column.
    assert_eq!(h.v.geometry.rows, 10);
    assert_eq!(h.v.geometry.count, 31);
    assert_eq!(h.v.geometry.extent(), 4.0 * 250.0);
    assert!(h.v.bar.is_some());
    assert_eq!(h.v.item_at(&h.m, 5.0, 5.0), Some(Item::Up));
    assert_eq!(h.v.item_at(&h.m, 5.0, 33.0), Some(Item::Entry(0)));
    assert_eq!(h.v.item_at(&h.m, 255.0, 5.0), Some(Item::Entry(9)));
    // Visible model positions exclude `..`.
    assert_eq!(h.v.visible_range(&h.m), 0..29);
    // Drive / share roots: no `..`.
    h.v.set_up(&h.m, false);
    assert_eq!(h.v.geometry.count, 30);
    assert_eq!(h.v.item_at(&h.m, 5.0, 5.0), Some(Item::Entry(0)));
}

#[test]
fn precise_wheel_updates_list_content_and_scrollbar_without_a_tick() {
    let mut h = Harness::list(&EN);
    h.layout([0.0, 0.0, 600.0, 300.0], 96);
    h.set_listing(listing(100));
    let before = h.v.bar.unwrap().thumb[0];
    h.v.wheel(&h.m, -30, false, 3, 0.0);
    assert!(h.v.scroll() > 0.0);
    assert!(!h.v.animating());
    assert!(
        h.v.bar.unwrap().thumb[0] > before,
        "thumb must follow the immediate movement"
    );
}

#[test]
fn up_item_takes_focus_but_never_enters_the_selection_or_typeahead() {
    let mut h = Harness::list(&EN);
    h.layout([0.0, 0.0, 600.0, 300.0], 96);
    h.set_listing(listing(30));
    h.v.set_up(&h.m, true);
    h.click(3, false, false);
    // Up from the first item lands on `..`: selection cleared, model focus kept.
    h.key_move(Move::Home, false, false);
    assert_eq!(h.v.focused_item(&h.m), Some(Item::Up));
    assert!(h.m.selection.selected.is_empty());
    assert!(h.m.selected_items().next().is_none());
    // Clicking `..` behaves the same.
    h.click(5, false, false);
    assert_eq!(
        h.v.select_pointer(&mut h.m, 5.0, 5.0, false, false),
        Some(Item::Up)
    );
    assert_eq!(h.v.focused_item(&h.m), Some(Item::Up));
    assert!(h.m.selection.selected.is_empty());
    // Ctrl+A selects real items only.
    h.v.select_all(&mut h.m);
    assert_eq!(h.m.selection.selected.len(), 30);
    assert_ne!(h.v.focused_item(&h.m), Some(Item::Up));
    // Down from `..` goes to the first real item.
    h.key_move(Move::Home, false, false);
    h.key_move(Move::Down, false, false);
    assert_eq!(h.v.focused_item(&h.m), Some(Item::Entry(0)));
    assert_eq!(
        h.m.selection.selected.iter().copied().collect::<Vec<_>>(),
        [0]
    );
    // Type-ahead matches real names only and moves focus off `..`.
    h.key_move(Move::Home, false, false);
    use oriel_ui::pane::model::CharResult;
    assert_eq!(h.m.character('i', 1, |a, b| a == b), CharResult::Moved);
    h.v.selection_changed();
    assert!(matches!(h.v.focused_item(&h.m), Some(Item::Entry(_))));
}

#[test]
fn list_keyboard_moves_scroll_horizontally_to_keep_focus_visible() {
    let mut h = Harness::list(&EN);
    h.layout([0.0, 0.0, 600.0, 300.0], 96);
    h.set_listing(listing(30));
    h.key_move(Move::End, false, false);
    assert_eq!(h.m.selection.focus, Some(29));
    assert_eq!(h.v.x.position, h.v.max_x());
    h.key_move(Move::Home, false, false);
    assert_eq!(h.v.x.position, 0.0);
    // Right moves one column (10 rows), Shift extends from the anchor.
    h.key_move(Move::Right, false, true);
    assert_eq!(h.m.selection.focus, Some(10));
    assert_eq!(h.m.selection.selected.len(), 11);
    // Ctrl moves focus only.
    h.key_move(Move::Down, true, false);
    assert_eq!(h.m.selection.focus, Some(11));
    assert_eq!(h.m.selection.selected.len(), 11);
}

#[test]
fn switching_views_keeps_selection_focus_anchor_and_scrolls_focus_into_view() {
    let model_listing = listing(200);
    let mut views = Views::new(ViewMode::Details, &EN);
    let mut m = oriel_ui::pane::model::FolderModel::new(&EN);
    let rect = [0.0, 0.0, 600.0, 300.0];
    let metrics = Metrics::default();
    views.active_mut().layout(&m, rect, 96, metrics);
    m.set_listing(model_listing);
    views.active_mut().refresh(&m);
    m.selection.click(&m.indices, 150, false, false);
    m.selection.click(&m.indices, 160, false, true);
    views.active_mut().ensure_focus_visible(&m);
    let before = (
        m.selection.selected.clone(),
        m.selection.focus,
        m.selection.anchor,
    );
    for mode in [
        ViewMode::List,
        ViewMode::IconMedium,
        ViewMode::MillerColumns,
        ViewMode::Details,
        ViewMode::List,
    ] {
        assert!(views.set_mode(mode));
        views.active_mut().selection_changed();
        views.active_mut().layout(&m, rect, 96, metrics);
        views.active_mut().ensure_focus_visible(&m);
        assert_eq!(
            (
                m.selection.selected.clone(),
                m.selection.focus,
                m.selection.anchor
            ),
            before
        );
    }
    assert!(!views.set_mode(ViewMode::List));
    // The focused item (position 160) is on screen in List.
    let range = views.active().visible_range(&m);
    assert!(range.contains(&160), "{range:?}");
    views.set_mode(ViewMode::Details);
    views.active_mut().layout(&m, rect, 96, metrics);
    views.active_mut().ensure_focus_visible(&m);
    assert!(views.active().visible_range(&m).contains(&160));
    // Special views scheduled for a later milestone still use the placeholder.
    views.set_mode(ViewMode::Home);
    assert!(!views
        .active_mut()
        .key_move(&mut m, Move::Down, false, false));
    assert_eq!(views.active().visible_range(&m), 0..0);
}

#[test]
fn sort_slots_are_one_owner_with_details_and_miller_list_slots() {
    let mut sort = SortState::default();
    let name_asc = SortOrder::default();
    assert_eq!(sort.get(SortSlot::Details), name_asc);
    // Header click writes the Details slot only.
    let order = sort.toggle(SortSlot::Details, SortColumn::Size);
    assert_eq!(order.column, SortColumn::Size);
    assert_eq!(order.direction, SortDirection::Ascending);
    assert_eq!(sort.get(SortSlot::MillerList), name_asc);
    let order = sort.toggle(SortSlot::Details, SortColumn::Size);
    assert_eq!(order.direction, SortDirection::Descending);
    // The view decides the slot; switching re-sorts the model and keeps selection.
    let views = Views::new(ViewMode::List, &EN);
    assert_eq!(views.sort_slot(), SortSlot::MillerList);
    assert_eq!(
        Views::new(ViewMode::Details, &EN).sort_slot(),
        SortSlot::Details
    );
    let mut m = oriel_ui::pane::model::FolderModel::new(&EN);
    m.set_listing(listing(5));
    m.selection.click(&m.indices, 3, false, false);
    assert!(m.set_order(SortOrder {
        column: SortColumn::Name,
        direction: SortDirection::Descending,
    }));
    assert_eq!(m.indices, [4, 3, 2, 1, 0]);
    assert!(m.selection.selected.contains(&3));
    assert!(!m.set_order(m.order));
    // Persistence round-trip of both slots.
    let mut settings = oriel_core::settings::Settings::default();
    oriel_ui::pane::shell::store_sort(&mut settings, &sort);
    assert_eq!(settings.string_value("detailsSortColumn"), Some("Size"));
    assert_eq!(settings.bool_value("detailsSortAscending"), Some(false));
    assert_eq!(settings.string_value("millerSortColumn"), Some("Name"));
    assert_eq!(oriel_ui::pane::shell::sort_from_settings(&settings), sort);
}

#[test]
fn density_and_zoom_drive_row_heights_in_both_views() {
    for (spacing, row) in [(0.0, 24.0), (2.0, 28.0), (4.0, 32.0)] {
        let mut d = Harness::details(&EN);
        d.metrics = Metrics::new(spacing, 0.0);
        d.layout([0.0, 0.0, 800.0, 400.0], 96);
        d.set_listing(listing(100));
        assert_eq!(d.v.columns.row_height, row);
        let mut l = Harness::list(&EN);
        l.metrics = Metrics::new(spacing, 0.0);
        l.layout([0.0, 0.0, 800.0, 400.0], 96);
        l.set_listing(listing(100));
        assert_eq!(l.v.geometry.row_height, row);
    }
    // Zoom 2 at 150 % DPI: (20 + 2 + 4 + 4) × 1.5 = 45 px.
    let mut d = Harness::details(&EN);
    d.metrics = Metrics::new(2.0, 2.0);
    d.layout([0.0, 0.0, 1200.0, 600.0], 144);
    d.set_listing(listing(10));
    assert_eq!(d.v.columns.row_height, 45.0);
    // Details keeps the M2 numbers at the default metrics.
    let mut d = Details::new();
    let m = oriel_ui::pane::model::FolderModel::new(&EN);
    d.layout(&m, [0.0, 0.0, 800.0, 400.0], 96, Metrics::default());
    assert_eq!(d.columns.row_height, 28.0);
    let _ = List::new();
}

#[test]
fn history_scroll_is_the_active_views_axis() {
    let mut l = Harness::list(&EN);
    l.layout([0.0, 0.0, 600.0, 300.0], 96);
    l.set_listing(listing(100));
    l.click(80, false, false);
    l.ensure_focus_visible();
    let state = l.view_state();
    assert!(state.scroll_y > 0.0);
    l.set_listing(listing(100));
    assert_eq!(l.v.x.position, 0.0);
    l.restore_view(&state);
    assert_eq!(l.m.selection.focus, Some(80));
    assert_eq!(l.v.scroll(), state.scroll_y);
}

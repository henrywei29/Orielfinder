use super::*;
use crate::pane::recycle_view::fake;
use std::path::PathBuf;

fn item(n: u64, name: &str, folder: &str, deleted: Option<u64>, size: Option<u64>) -> BinItem {
    BinItem {
        id: BinItemId::from_bytes(&n.to_le_bytes()),
        name: name.into(),
        original_folder: PathBuf::from(folder),
        deleted,
        size,
        type_text: if size.is_none() {
            "File folder".into()
        } else {
            "Text Document".into()
        },
        modified: None,
        is_folder: size.is_none(),
    }
}
fn page(items: Vec<BinItem>) -> RecyclePage {
    let mut p = RecyclePage::default();
    p.layout([0.0, 0.0, 1000.0, 600.0], Metrics::new(2.0, 0.0));
    let n = items.len();
    p.set_items(items, vec![None; n]);
    p
}
fn names(p: &RecyclePage) -> Vec<&str> {
    p.view
        .iter()
        .map(|&i| p.items[i as usize].name.as_str())
        .collect()
}
fn sample() -> Vec<BinItem> {
    vec![
        item(1, "b10.txt", r"C:\Users\a", Some(300), Some(10)),
        item(2, "b2.TXT", r"D:\work", Some(100), Some(2048)),
        item(3, "photo.png", r"C:\Users\a\Pictures", Some(200), Some(0)),
        item(4, "Docs", r"D:\work", Some(400), None),
        item(5, "notes.md", r"E:\keep", None, Some(5)),
    ]
}

#[test]
fn toolbar_search_is_literal_and_composes_with_inline_filter() {
    let mut p = page(sample());
    p.set_search_filter("ext:txt");
    assert!(names(&p).is_empty());
    p.set_search_filter("B2");
    assert_eq!(names(&p), ["b2.TXT"]);
    p.set_filter("ext:png");
    assert!(names(&p).is_empty());
    p.set_search_filter("");
    assert_eq!(names(&p), ["photo.png"]);
}
#[test]
fn filter_rules_follow_the_legacy_table() {
    for (text, expected) in [
        ("", Filter::All),
        ("   ", Filter::All),
        ("ext:png", Filter::Suffix(".png".into())),
        ("EXT:.PNG", Filter::Suffix(".png".into())),
        ("ext:", Filter::All),
        ("*.Txt", Filter::Suffix(".txt".into())),
        ("*oto*", Filter::NameContains("oto".into())),
        ("**", Filter::Any("**".into())),
        ("*a", Filter::Any("*a".into())),
        ("Work", Filter::Any("work".into())),
    ] {
        assert_eq!(Filter::parse(text), expected, "{text}");
    }
    let mut p = page(sample());
    p.set_filter("ext:txt");
    assert_eq!(names(&p), ["b10.txt", "b2.TXT"]);
    p.set_filter("*oto*");
    assert_eq!(names(&p), ["photo.png"]);
    // Substring over name, original location and type.
    p.set_filter("work");
    assert_eq!(names(&p), ["Docs", "b2.TXT"]);
    p.set_filter("folder");
    assert_eq!(names(&p), ["Docs"]);
    p.set_filter("zzz");
    assert!(p.view.is_empty() && !p.items.is_empty());
    assert!(p.filter_active());
}

#[test]
fn default_sort_is_date_deleted_descending_and_headers_flip_or_start_ascending() {
    let mut p = page(sample());
    assert_eq!(p.sort, Sort::default());
    // None (unknown date) last when descending.
    assert_eq!(
        names(&p),
        ["Docs", "b10.txt", "photo.png", "b2.TXT", "notes.md"]
    );
    p.sort_by(Column::Deleted);
    assert!(p.sort.ascending);
    assert_eq!(names(&p)[0], "notes.md");
    // A new column starts ascending; Name is natural (b2 < b10), case-insensitive.
    p.sort_by(Column::Name);
    assert_eq!(
        p.sort,
        Sort {
            column: Column::Name,
            ascending: true
        }
    );
    assert_eq!(
        names(&p),
        ["b2.TXT", "b10.txt", "Docs", "notes.md", "photo.png"]
    );
    p.sort_by(Column::Name);
    assert!(!p.sort.ascending);
    assert_eq!(names(&p)[0], "photo.png");
    // Size: folder (None) < 0 < n.
    p.sort_by(Column::Size);
    assert_eq!(
        names(&p),
        ["Docs", "photo.png", "notes.md", "b10.txt", "b2.TXT"]
    );
    // Location: ordinal ignore case; ties → newest deletion first.
    p.sort_by(Column::Location);
    assert_eq!(
        names(&p),
        ["b10.txt", "photo.png", "Docs", "b2.TXT", "notes.md"]
    );
    // The icon column does not sort.
    let before = p.sort;
    p.sort_by(Column::Icon);
    assert_eq!(p.sort, before);
}

#[test]
fn sort_and_filter_compose_in_both_orders() {
    // Fixes 91 §04 #14: sorting keeps the filter, filtering keeps the sort.
    let mut a = page(sample());
    a.set_filter("ext:txt");
    a.sort_by(Column::Name);
    let mut b = page(sample());
    b.sort_by(Column::Name);
    b.set_filter("ext:txt");
    assert_eq!(names(&a), ["b2.TXT", "b10.txt"]);
    assert_eq!(names(&a), names(&b));
    assert_eq!(a.filter_text, "ext:txt");
    a.sort_by(Column::Name);
    assert_eq!(names(&a), ["b10.txt", "b2.TXT"]);
    a.set_filter("");
    assert_eq!(a.view.len(), 5);
    assert!(!a.sort.ascending && a.sort.column == Column::Name);
}

#[test]
fn selection_follows_item_identity_across_reloads_sort_and_filter() {
    let mut p = page(sample());
    // Select b2 and Docs, focus Docs.
    let pos = |p: &RecyclePage, name: &str| {
        p.view
            .iter()
            .position(|&i| p.items[i as usize].name == name)
            .unwrap()
    };
    let b2 = p.view[pos(&p, "b2.TXT")];
    let docs = p.view[pos(&p, "Docs")];
    p.selection.click(&p.view.clone(), b2, false, false);
    p.selection.click(&p.view.clone(), docs, true, false);
    p.sort_by(Column::Name);
    assert_eq!(p.selected_items().len(), 2);
    // Reload in another order, Docs gone, a same-name copy of b2 added: the
    // selection keeps exactly the old b2 identity.
    let mut items = sample();
    items.retain(|i| i.name != "Docs");
    items.reverse();
    items.push(item(9, "b2.TXT", r"D:\work", Some(50), Some(1)));
    p.set_items(items, vec![None; 5]);
    let selected = p.selected_items();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].id, BinItemId::from_bytes(&2u64.to_le_bytes()));
    assert_eq!(p.selection.focus, None, "the focused item vanished");
    // Filtering an item out deselects it.
    p.set_filter("ext:png");
    assert!(p.selected_ids().is_empty());
}

#[test]
fn clicks_ranges_select_all_and_keyboard_moves() {
    let mut p = page(fake::items(50));
    let row_y = |p: &RecyclePage, position: usize| p.row_rect(position)[1] + 2.0;
    assert!(!p.press(300.0, row_y(&p, 2), false, false));
    assert!(!p.press(300.0, row_y(&p, 5), false, true));
    assert_eq!(p.selection.selected.len(), 4);
    p.press(300.0, row_y(&p, 9), true, false);
    assert_eq!(p.selection.selected.len(), 5);
    p.select_all();
    assert_eq!(p.selection.selected.len(), 50);
    p.press(300.0, row_y(&p, 0), false, false);
    assert!(p.move_key(0x28, false, true));
    assert!(p.move_key(0x28, false, true));
    assert_eq!(p.selection.selected.len(), 3);
    assert!(p.move_key(0x23, false, false));
    assert_eq!(p.selection.focus, p.view.last().copied());
    assert!(p.scroll > 0.0, "End scrolls the focus into view");
    assert!(!p.move_key(0x25, false, false));
}

#[test]
fn marquee_starts_only_on_empty_space_and_selects_the_rows_it_spans() {
    let mut p = page(fake::items(5));
    let y0 = p.row_rect(0)[1] + 2.0;
    // On a row: no marquee (plain selection).
    assert!(!p.press(300.0, y0, false, false));
    assert!(!p.marquee_active());
    // Below the rows: marquee, dragged up over rows 1..=4.
    let below = p.row_rect(4)[3] + 40.0;
    assert!(p.press(300.0, below, false, false));
    assert!(p.marquee_active());
    assert!(p.selection.selected.is_empty());
    p.pointer(250.0, p.row_rect(1)[1] + 3.0);
    assert_eq!(p.selection.selected.len(), 4);
    assert!(p.marquee_rect().is_some());
    assert!(!p.release());
    assert!(!p.marquee_active());
    // Ctrl keeps the previous selection.
    p.press(300.0, y0, false, false);
    assert!(p.press(300.0, below, true, false));
    p.pointer(300.0, p.row_rect(4)[1] + 3.0);
    assert_eq!(p.selection.selected.len(), 2);
    p.release();
    // Header presses never start a marquee.
    assert!(!p.press(300.0, 5.0, false, false));
    assert!(!p.marquee_active());
}

#[test]
fn header_and_divider_hits_and_resizing_respect_minimum_widths() {
    let mut p = page(sample());
    let cols = p.columns();
    // Name fills: 1000 - (32 + 200 + 200 + 100 + 150).
    assert_eq!(cols[Column::Name.index()], (32.0, 318.0));
    assert_eq!(p.hit(100.0, 10.0), Hit::Header(Column::Name));
    assert_eq!(p.hit(10.0, 10.0), Hit::Header(Column::Icon));
    let name_edge = 32.0 + 318.0;
    assert_eq!(p.hit(name_edge + 1.0, 10.0), Hit::Divider(Column::Name));
    assert!(p.over_divider(name_edge, 10.0));
    let deleted_edge = cols[Column::Deleted.index()].0 + 200.0;
    assert_eq!(
        p.hit(deleted_edge - 2.0, 10.0),
        Hit::Divider(Column::Deleted)
    );
    // Widen Date deleted by 50.
    assert!(p.press(deleted_edge, 10.0, false, false));
    assert!(p.pointer(deleted_edge + 50.0, 10.0));
    assert!(p.release());
    assert_eq!(p.columns()[Column::Deleted.index()].1, 250.0);
    // Shrink below the minimum: clamped to 80.
    let edge = p.columns()[Column::Deleted.index()].0 + 250.0;
    p.press(edge, 10.0, false, false);
    p.pointer(edge - 500.0, 10.0);
    p.release();
    assert_eq!(p.columns()[Column::Deleted.index()].1, 80.0);
    // The divider right of Name resizes Original location inversely.
    let edge = p.columns()[Column::Name.index()].0 + p.columns()[Column::Name.index()].1;
    p.press(edge, 10.0, false, false);
    p.pointer(edge + 30.0, 10.0);
    p.release();
    assert_eq!(p.columns()[Column::Location.index()].1, 170.0);
    // Name never shrinks below its minimum.
    p.layout([0.0, 0.0, 300.0, 600.0], Metrics::new(2.0, 0.0));
    assert_eq!(p.columns()[Column::Name.index()].1, 100.0);
    // A new visit resets the widths (not persisted).
    p.reset();
    p.layout([0.0, 0.0, 1000.0, 600.0], Metrics::new(2.0, 0.0));
    assert_eq!(p.columns()[Column::Location.index()].1, 200.0);
}

#[test]
fn date_and_size_texts() {
    assert_eq!(date_text(Some([2026, 3, 7, 9, 5])), "2026-03-07 09:05");
    assert_eq!(date_text(None), "");
    let file = |size| item(1, "a", "", None, Some(size));
    assert_eq!(size_text(&file(0), "."), "");
    assert_eq!(size_text(&file(1023), "."), "1023 B");
    assert_eq!(size_text(&file(1024), "."), "1.0 KB");
    assert_eq!(size_text(&file(3 * 512 * 1024), ","), "1,5 MB");
    assert_eq!(size_text(&file(1 << 40), "."), "1.0 TB");
    assert_eq!(size_text(&item(1, "d", "", None, None), "."), "");
    let mut unknown = file(5);
    unknown.size = None;
    unknown.is_folder = false;
    assert_eq!(size_text(&unknown, "."), "");
}

#[test]
fn status_counts_sizes_and_filtered_totals() {
    let mut p = page(sample());
    let s = p.status();
    assert_eq!((s.visible, s.total, s.visible_bytes), (5, 5, 10 + 2048 + 5));
    assert!(!s.filtered);
    p.set_filter("ext:txt");
    let first = p.view[0];
    p.selection.click(&p.view.clone(), first, false, false);
    let s = p.status();
    assert_eq!((s.visible, s.total, s.selected), (2, 5, 1));
    assert_eq!(s.visible_bytes, 2058);
    assert!(s.filtered);
    assert!(s.selected_bytes == 10 || s.selected_bytes == 2048);
}

#[test]
fn empty_no_match_and_failed_states() {
    let mut p = RecyclePage::default();
    assert!(!p.loaded);
    p.set_items(vec![], vec![]);
    assert!(p.loaded && p.items.is_empty());
    p.set_failed();
    assert!(p.failed);
    p.set_items(sample(), vec![None; 5]);
    assert!(!p.failed);
    p.set_filter("nothing-matches");
    assert!(p.view.is_empty() && !p.items.is_empty());
}

#[test]
fn five_thousand_items_draw_only_visible_rows() {
    let mut p = page(fake::items(5000));
    let rows = p.visible_rows();
    assert!(rows.len() < 40, "{rows:?}");
    p.bench_scroll(1_000_000.0);
    assert_eq!(p.scroll, p.max_scroll());
    let rows = p.visible_rows();
    assert_eq!(rows.end, 5000);
    assert!(p.wheel(120, 3));
    assert!(p.scroll < p.max_scroll());
}

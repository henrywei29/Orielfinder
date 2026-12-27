use super::*;
use oriel_fs::{Entry, FolderListing, Timings};
use std::sync::Arc;

#[test]
fn m91_disabling_existing_miller_animation_clears_entrance_without_resetting_widths() {
    let mut miller = Miller::default();
    let path = Path::new(r"D:\fixture");
    miller.widths.set(path, 333.);
    miller.entrance = Some((0, Instant::now()));
    miller.set_animations_enabled(false);
    assert!(!miller.animations);
    assert!(miller.entrance.is_none());
    assert_eq!(miller.widths.get(path), Some(333.));
    miller.set_animations_enabled(true);
    assert!(miller.animations);
    assert!(miller.entrance.is_none());
}

#[test]
fn rename_captures_and_places_in_non_deepest_column_and_relocates_chain() {
    for dpi in [96, 144] {
        let mut m = FolderModel::new(&crate::strings::EN);
        m.root = r"C:\".into();
        m.set_listing(listing(&[("first", 16), ("second", 16)]));
        let mut v = Miller::default();
        v.show_path(Path::new(r"C:\"), &mut m, None, true, false);
        v.take_current_model(Path::new(r"C:\"), &mut m);
        m.root = r"C:\first".into();
        m.set_listing(listing(&[("child.txt", 0)]));
        v.show_path(
            Path::new(r"C:\first"),
            &mut m,
            Some(Path::new(r"C:\")),
            false,
            false,
        );
        let s = dpi as f32 / 96.0;
        v.layout(&m, [0., 0., 900. * s, 600. * s], dpi, Metrics::default());
        assert_ne!(v.active_index(), v.current_index());
        let paths = v.paths();
        let t = crate::pane::rename::capture_target(
            crate::views::ViewMode::MillerColumns,
            Some((v.active_index(), &paths)),
            v.active_model(&m),
            false,
        )
        .unwrap();
        assert_eq!(t.path, PathBuf::from(r"C:\first"));
        let r = v.rename_box(&m, t.id).unwrap();
        assert_eq!(r.padding, 2. * s);
        assert!(r.rect[0] >= v.columns[0].bounds[0] && r.rect[2] <= v.columns[0].bounds[2]);
        assert!(r.rect[2] < v.columns[1].bounds[0]);
        v.layout(&m, [0., 0., 150. * s, 600. * s], dpi, Metrics::default());
        v.x.jump(v.max_x(), v.max_x());
        v.relayout(&m);
        assert!(v.rename_box(&m, t.id).is_none());
        v.reveal(&m, t.column.unwrap());
        assert!(v.rename_box(&m, t.id).is_some());
        v.model_at_mut(&mut m, 0)
            .unwrap()
            .rename_item(t.id, "renamed", None)
            .unwrap();
        v.relocate(&mut m, Path::new(r"C:\first"), Path::new(r"C:\renamed"));
        assert_eq!(v.path(1), Some(Path::new(r"C:\renamed")));
        assert_eq!(m.root, PathBuf::from(r"C:\renamed"));
        assert_eq!(v.active_index(), 0);
        assert_eq!(m.entry(0).unwrap().name_string(), "child.txt");
    }
}

fn listing(rows: &[(&str, u32)]) -> Arc<FolderListing> {
    Arc::new(FolderListing {
        entries: rows
            .iter()
            .map(|(name, attrs)| Entry::new(name.encode_utf16().collect(), *attrs, 0, 0).unwrap())
            .collect(),
        directory_mtime: 0,
        timings: Timings::default(),
    })
}

#[test]
fn checkbox_toggles_in_old_and_new_columns_keep_the_chain_and_column_selections() {
    let mut m = FolderModel::new(&crate::strings::EN);
    m.root = r"C:\".into();
    m.set_listing(listing(&[("first", 16), ("second", 16)]));
    let mut v = Miller::default();
    v.set_checkboxes(true);
    v.show_path(Path::new(r"C:\"), &mut m, None, true, false);
    v.layout(&m, [0., 0., 900., 600.], 96, Metrics::default());
    for p in [0, 1] {
        let r = v.checkbox_rect(&m, p).unwrap();
        assert!(v.checkbox_press(&mut m, (r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5));
    }
    assert_eq!(m.selection.selected, [0, 1].into());
    assert_eq!(v.paths(), vec![PathBuf::from(r"C:\")]);
    v.take_current_model(Path::new(r"C:\"), &mut m);
    m.root = r"C:\first".into();
    m.set_listing(listing(&[("child", 16), ("file", 0)]));
    v.show_path(
        Path::new(r"C:\first"),
        &mut m,
        Some(Path::new(r"C:\")),
        false,
        false,
    );
    v.layout(&m, [0., 0., 900., 600.], 96, Metrics::default());
    v.activate_column(1, &mut m);
    let chain = v.paths();
    let r = v.checkbox_rect(&m, 0).unwrap();
    assert!(v.checkbox_press(&mut m, (r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5));
    assert_eq!(v.paths(), chain);
    assert_eq!(v.active_model(&m).selection.selected, [0].into());
    v.activate_column(0, &mut m);
    let r = v.checkbox_rect(&m, 1).unwrap();
    assert!(v.checkbox_press(&mut m, (r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5));
    assert_eq!(v.active_model(&m).selection.selected, [0].into());
    assert_eq!(m.selection.selected, [0].into());
    assert_eq!(v.paths(), chain);
}

#[test]
fn replace_sibling_keeps_parent_and_ignores_retired_column_result() {
    let mut m = FolderModel::new(&crate::strings::EN);
    let mut view = Miller::default();
    let root = Path::new(r"C:\");
    let first = root.join("first");
    let second = root.join("second");
    m.set_listing(listing(&[("first", 0x10), ("second", 0x10)]));
    view.show_path(root, &mut m, None, true, false);
    view.layout(&m, [0.0, 0.0, 640.0, 480.0], 96, Metrics::default());
    m.selection.click(&m.indices, 0, false, false);
    view.take_current_model(root, &mut m);
    m.set_listing(listing(&[("original.txt", 0)]));
    view.show_path(&first, &mut m, Some(root), false, false);
    let generation = view.columns[1].generation;
    assert!(view.entrance.is_some());
    assert_eq!(view.active_index(), 0);
    assert_eq!(view.active_model(&m).selection.focus, Some(0));
    assert_eq!(view.adjacent_child(&first), Some(1));
    view.take_current_model(&first, &mut m);
    m.set_listing(listing(&[("replacement.txt", 0)]));
    view.show_path(&second, &mut m, Some(root), false, false);
    assert!(view.entrance.is_none());
    assert!(!view.set_column_listing(generation, Ok(listing(&[("late", 0)]))));
    assert_eq!(view.path(1), Some(second.as_path()));
    assert_eq!(m.entry(0).unwrap().name_string(), "replacement.txt");
    view.focus_column(1, &mut m, true);
    assert_eq!(view.active_index(), 1);
    assert_eq!(view.active_model(&m).selection.selected.len(), 1);
    assert!(view.key_move(&mut m, Move::Down, false, false));
    assert!(view.visible_range(&m).contains(&0));
}

#[test]
fn preserved_suffix_uses_the_clicked_ancestor_selection() {
    let mut m = FolderModel::new(&crate::strings::EN);
    let mut view = Miller::default();
    let root = Path::new(r"C:\");
    let child = root.join("folder");
    let parent_listing = listing(&[("folder", 0x10), ("outside.txt", 0)]);
    m.set_listing(parent_listing.clone());
    view.show_path(root, &mut m, None, true, false);
    view.take_current_model(root, &mut m);
    m.set_listing(listing(&[("inside.txt", 0)]));
    view.show_path(&child, &mut m, Some(root), false, false);
    let parent = view.active_model_mut(&mut m);
    parent.selection.click(&parent.indices, 1, false, false);
    view.take_current_model(&child, &mut m);
    m.set_listing(parent_listing);
    view.show_path(root, &mut m, Some(root), true, true);
    assert_eq!(view.path(1), Some(child.as_path()));
    assert_eq!(view.current_index(), 0);
    assert_eq!(m.selection.focus, Some(1));
}

#[test]
fn path_background_survives_selection_moving_to_sibling() {
    let palette = crate::theme::palette();
    let mut model = FolderModel::new(&crate::strings::EN);
    model.set_listing(listing(&[("folder", 0x10), ("file.txt", 0)]));
    let mut column = Column::new(PathBuf::from(r"C:\"), 1);
    column.on_path = Some(0);
    column.hover = Some(0);

    let base = palette.content.rgb;
    let path = palette.path_highlight.blend_over(base);
    model.selection.click(&model.indices, 0, false, false);
    assert_eq!(column.row_highlight(&model, 0, base, &palette), path);

    model.selection.click(&model.indices, 1, false, false);
    assert_eq!(column.row_highlight(&model, 0, base, &palette), path);
    assert_eq!(
        column.row_highlight(&model, 1, base, &palette),
        crate::pane::selection::row_background(base, false, true, true)
    );
}

#[test]
fn recount_column_after_a_child_folder_changed() {
    // M4.6 manual check: a drop into the deepest column's folder left its item count
    // in the parent column stale.
    let mut m = FolderModel::new(&crate::strings::EN);
    let root = Path::new(r"C:\");
    let first = root.join("first");
    m.set_listing(listing(&[("first", 0x10), ("second", 0x10)]));
    let mut v = Miller::default();
    v.show_path(root, &mut m, None, true, false);
    v.take_current_model(root, &mut m);
    m.set_listing(listing(&[("deep", 0x10)]));
    v.show_path(&first, &mut m, Some(root), false, false);
    v.layout(&m, [0.0, 0.0, 900.0, 600.0], 96, Metrics::default());
    v.columns[0].loaded = true;
    let generation = v.columns[0].generation;
    let text = v.model_at(&m, 0).unwrap().text_generation;
    assert!(v.set_child_count(&m, generation, text, 0, false, Some(0)));
    let of = |v: &Miller, m: &FolderModel, g: u64| {
        v.count_jobs(m)
            .into_iter()
            .filter(|(t, _)| matches!(t, Target::Count(cg, ..) if *cg == g))
            .count()
    };
    assert_eq!(
        of(&v, &m, generation),
        2,
        "both folders of column 0 are counted"
    );
    // The deepest folder changed → its parent column is recounted, listing kept.
    assert!(v.recount_column(Path::new(r"c:\")));
    assert!(v.columns[0].counts.is_empty());
    assert_ne!(v.columns[0].generation, generation);
    assert!(v.columns[0].loaded);
    assert_eq!(of(&v, &m, generation), 0, "old count targets are gone");
    assert_eq!(
        of(&v, &m, v.columns[0].generation),
        2,
        "recounted under the new generation"
    );
    assert_eq!(v.model_at(&m, 0).unwrap().indices.len(), 2);
    // The current (deepest) column once loaded; an unknown folder → nothing.
    v.mark_current_loaded();
    assert!(v.recount_column(&first));
    assert!(!v.recount_column(Path::new(r"C:\elsewhere")));
}

/// Two columns: `C:\` (2 folders, no vertical overflow) and `C:\first` with
/// `rows` files (vertical overflow when `rows` is large).
fn two_columns(rows: usize, dpi: u32, width_dip: f32) -> (Miller, FolderModel) {
    let mut m = FolderModel::new(&crate::strings::EN);
    m.root = r"C:\".into();
    m.set_listing(listing(&[("first", 16), ("second", 16)]));
    let mut v = Miller::default();
    v.show_path(Path::new(r"C:\"), &mut m, None, true, false);
    v.take_current_model(Path::new(r"C:\"), &mut m);
    m.root = r"C:\first".into();
    let names: Vec<String> = (0..rows).map(|i| format!("f{i:03}.txt")).collect();
    let rows: Vec<(&str, u32)> = names.iter().map(|n| (n.as_str(), 0)).collect();
    m.set_listing(listing(&rows));
    v.show_path(
        Path::new(r"C:\first"),
        &mut m,
        Some(Path::new(r"C:\")),
        false,
        false,
    );
    v.animations = false;
    let s = dpi as f32 / 96.0;
    v.layout(
        &m,
        [0., 0., width_dip * s, 400. * s],
        dpi,
        Metrics::default(),
    );
    (v, m)
}

#[test]
fn watch_refresh_keeps_the_slow_listing_and_schedules_one_follow_up() {
    let (mut v, mut m) = two_columns(1, 96, 900.);
    let root = Path::new(r"C:\");
    let parent = v.model_at_mut(&mut m, 0).unwrap();
    parent.selection.click(&parent.indices, 1, false, false);
    v.refresh_column(root);
    let generation = v.columns[0].generation;
    v.refresh_column(root);
    v.refresh_column(root);
    assert_eq!(v.model_at(&m, 0).unwrap().indices.len(), 2);
    assert!(v.set_column_listing(generation, Ok(listing(&[("second", 16)]))));
    let parent = v.model_at(&m, 0).unwrap();
    assert_eq!(parent.selection.focus, Some(0));
    assert!(parent.selection.selected.contains(&0));
    let next = v.columns[0].generation;
    assert_ne!(generation, next);
    assert_eq!(v.listing_jobs().count(), 1);
    assert!(v.set_column_listing(next, Ok(listing(&[("second", 16), ("last", 0)]))));
    assert_eq!(v.listing_jobs().count(), 0);
    assert_eq!(v.model_at(&m, 0).unwrap().indices.len(), 2);
}

#[test]
fn visible_parent_column_follows_the_current_tag_preference() {
    let (mut view, mut model) = two_columns(1, 96, 900.);
    let engine = TextEngine::new().unwrap();
    for enabled in [true, false] {
        model.tags_enabled = enabled;
        view.prepare(&model, &engine, &|n| n.to_string(), "")
            .unwrap();
        assert_eq!(view.model_at(&model, 0).unwrap().tags_enabled, enabled);
    }
}

#[test]
fn touchpad_preserves_pressed_and_only_clears_hover_on_movement() {
    use crate::views::{ViewMode, Views};
    let (miller, model) = two_columns(200, 96, 300.);
    let mut views = Views::new(ViewMode::MillerColumns, &crate::strings::EN);
    views.miller = miller;
    views.miller.columns[1].pressed = Some(1);
    views.miller.columns[1].hover = Some(2);
    assert!(!views.touchpad(&model, Some(1), [0., 10.]));
    assert_eq!(views.miller.columns[1].hover, Some(2));
    assert!(views.touchpad(&model, Some(1), [0., -10.]));
    assert_eq!(views.miller.columns[1].hover, None);
    assert_eq!(views.miller.columns[1].pressed, Some(1));
}

#[test]
fn touchpad_pixels_are_independent_of_view_dpi_and_wheel_target() {
    use crate::views::{ViewMode, Views};
    for dpi in [96, 144] {
        let (mut miller, model) = two_columns(200, dpi, 300.);
        miller.x.jump(0., miller.max_x());
        miller.relayout(&model);
        let left = miller.columns[1].bounds[0];
        let column = miller.touchpad_column(&model, [left + 1., 80.]);
        assert_eq!(column, Some(1));
        let short = miller.touchpad_column(&model, [5., 80.]);
        assert_eq!(short, None);
        let mut views = Views::new(ViewMode::MillerColumns, &crate::strings::EN);
        views.miller = miller;
        assert!(!views.touchpad(&model, short, [0., 10.]));
        assert!(views.touchpad(&model, short, [0., -17.25]));
        assert_eq!(views.miller.x.position, 17.25);
        views.touchpad(&model, column, [-30., -1.]);
        assert_eq!(views.miller.x.position, 47.25);
        views.touchpad(&model, column, [1., -17.25]);
        assert_eq!(views.miller.columns[1].y.position, 17.25);
        assert_eq!(views.miller.columns[0].y.position, 0.);
        for mode in [ViewMode::Details, ViewMode::List, ViewMode::IconLarge] {
            views.set_mode(mode);
            views
                .active_mut()
                .layout(&model, [0., 0., 280., 240.], dpi, Metrics::default());
            let axis = usize::from(mode != ViewMode::List);
            views.touchpad(&model, None, [1., -17.25]);
            assert_eq!(views.active().scroll_offset()[axis], 17.25, "{mode:?}");
            views.active_mut().wheel(&model, -120, false, 3, 0.);
            assert!(views.active_mut().tick(40.));
            let at = views.active().scroll_offset()[axis];
            views.touchpad(&model, None, [0., 3.5]);
            assert!(!views.active_mut().tick(300.));
            assert_eq!(views.active().scroll_offset()[axis], at - 3.5);
            views.touchpad(&model, None, [0., 10000.]);
            assert!(!views.touchpad(&model, None, [0., 5.]));
            assert!(views.touchpad(&model, None, [0., -0.25]));
            assert_eq!(views.active().scroll_offset()[axis], 0.25);
            if mode != ViewMode::IconLarge {
                views.touchpad(&model, None, [-9.5, 1.]);
                assert_eq!(
                    views.active().scroll_offset()[0],
                    if axis == 0 { 9.75 } else { 9.5 }
                );
            }
        }
    }
}

#[test]
fn vertical_wheel_scrolls_the_strip_sideways_unless_the_column_can_scroll() {
    for dpi in [96, 144] {
        let s = dpi as f32 / 96.0;
        // Narrow strip: the columns overflow horizontally; column 1 overflows vertically.
        let (mut v, m) = two_columns(200, dpi, 300.0);
        let max = v.max_x();
        assert!(max > 0.0, "the columns overflow the strip");
        v.x.jump(0.0, max);
        v.relayout(&m);
        let c0 = v.columns[0].bounds;
        let over_c0 = [(c0[0] + c0[2]) / 2.0, c0[1] + 10.0 * s];
        // A notch down over the 2-row column scrolls right, a notch up back left.
        v.wheel_point(&m, Some(over_c0), -120, false, 3, 0.0);
        let right = v.x.position;
        assert!(right > 0.0, "dpi {dpi}");
        v.wheel_point(&m, Some(over_c0), 120, false, 3, 0.0);
        assert_eq!(v.x.position, 0.0);
        // Touchpad-sized deltas scroll proportionally less.
        v.wheel_point(&m, Some(over_c0), -15, false, 3, 0.0);
        assert!(v.x.position > 0.0 && v.x.position < right);
        v.x.jump(0.0, max);
        v.relayout(&m);
        // Over the 200-row column: that column scrolls vertically, the strip stays.
        let c1 = v.columns[1].bounds;
        let over_c1 = [
            (c1[0].max(0.0) + c1[2].min(300.0 * s)) / 2.0,
            c1[1] + 10.0 * s,
        ];
        assert_eq!(v.column_at(over_c1), Some(1));
        v.wheel_point(&m, Some(over_c1), -120, false, 3, 0.0);
        assert_eq!(v.x.position, 0.0);
        assert!(v.columns[1].y.position > 0.0);
        // Tilt / Shift over the same column scroll sideways, clamped to the extent.
        v.wheel_point(&m, Some(over_c1), -12000, true, 3, 0.0);
        assert_eq!(v.x.position, v.max_x());
        // Blank strip area with no column under it (horizontal bar row) scrolls sideways.
        let below = [10.0 * s, 400.0 * s - 2.0];
        assert_eq!(v.column_at(below), None);
        v.wheel_point(&m, Some(below), 12000, false, 3, 0.0);
        assert_eq!(v.x.position, 0.0);
        // No point: the active column scrolls as before.
        let before = v.columns[v.active_index()].y.position;
        v.wheel_point(&m, None, -120, false, 3, 0.0);
        assert_eq!(v.x.position, 0.0);
        assert!(v.columns[v.active_index()].y.position >= before);
    }
}

#[test]
fn wheel_does_nothing_sideways_when_nothing_overflows() {
    let (mut v, m) = two_columns(3, 144, 1200.0);
    assert_eq!(v.max_x(), 0.0);
    let c0 = v.columns[0].bounds;
    v.wheel_point(&m, Some([c0[0] + 5.0, c0[1] + 5.0]), -120, false, 3, 0.0);
    v.wheel_point(&m, Some([c0[0] + 5.0, c0[1] + 5.0]), -120, true, 3, 0.0);
    assert_eq!(v.x.position, 0.0);
    // Blank area right of the last column.
    let right = [1150.0 * 1.5, 50.0];
    assert_eq!(v.column_at(right), None);
    v.wheel_point(&m, Some(right), -120, false, 3, 0.0);
    assert_eq!(v.x.position, 0.0);
}

#[test]
fn wheel_zone_setting_defaults_and_clamps() {
    assert_eq!(wheel_zone_dip(None), 64.0);
    assert_eq!(wheel_zone_dip(Some(100.0)), 100.0);
    assert_eq!(wheel_zone_dip(Some(500.0)), 240.0);
    assert_eq!(wheel_zone_dip(Some(-5.0)), 0.0);
    assert_eq!(wheel_zone_dip(Some(f64::NAN)), 64.0);
    let mut v = Miller::default();
    let mut settings = Settings::default();
    v.configure(&settings);
    assert_eq!(v.wheel_zone, 64.0);
    settings.set_number(WHEEL_ZONE_KEY, 120.0);
    v.configure(&settings);
    assert_eq!(v.wheel_zone, 120.0);
}

#[test]
fn bottom_band_scrolls_the_strip_even_over_a_long_column() {
    for dpi in [96, 144, 192] {
        let s = dpi as f32 / 96.0;
        let (mut v, m) = two_columns(200, dpi, 300.0);
        let bottom = 400.0 * s;
        // Zone hit test: default 64 DIP up from the bottom edge.
        assert!(v.in_wheel_zone([20.0 * s, bottom - 1.0]));
        assert!(v.in_wheel_zone([20.0 * s, bottom - 63.0 * s]));
        assert!(!v.in_wheel_zone([20.0 * s, bottom - 65.0 * s]));
        assert!(!v.in_wheel_zone([20.0 * s, bottom + 1.0]));
        let max = v.max_x();
        assert!(max > 0.0);
        v.x.jump(0.0, max);
        v.relayout(&m);
        let c1 = v.columns[1].bounds;
        let x1 = (c1[0].max(0.0) + c1[2].min(300.0 * s)) / 2.0;
        // Inside the band over the 200-row column: the strip moves, the column does not.
        let band = [x1, bottom - 30.0 * s];
        assert_eq!(v.column_at(band), Some(1), "dpi {dpi}");
        v.wheel_point(&m, Some(band), -120, false, 3, 0.0);
        assert!(v.x.position > 0.0, "dpi {dpi}");
        assert_eq!(v.columns[1].y.position, 0.0);
        // Above the band the long column scrolls itself (M5.6c rule).
        let x_before = v.x.position;
        let above = [x1, bottom - 100.0 * s];
        if v.column_at(above) == Some(1) {
            v.wheel_point(&m, Some(above), -120, false, 3, 0.0);
            assert_eq!(v.x.position, x_before);
            assert!(v.columns[1].y.position > 0.0);
        }
        // Zone 0: only the horizontal scroll-bar row (10 DIP) counts.
        v.wheel_zone = 0.0;
        assert!(v.in_wheel_zone([20.0 * s, bottom - 5.0 * s]));
        assert!(!v.in_wheel_zone([20.0 * s, bottom - 12.0 * s]));
    }
}

#[test]
fn bottom_band_leaves_long_columns_alone_when_nothing_overflows() {
    let (mut v, m) = two_columns(200, 144, 1400.0);
    assert_eq!(v.max_x(), 0.0);
    let c1 = v.columns[1].bounds;
    let band = [(c1[0] + c1[2]) / 2.0, 400.0 * 1.5 - 20.0];
    v.wheel_point(&m, Some(band), -120, false, 3, 0.0);
    assert_eq!(v.x.position, 0.0);
    assert!(
        v.columns[1].y.position > 0.0,
        "no overflow: the column keeps its scroll"
    );
}
#[test]
fn scale_updates_default_and_equalized_columns_but_preserves_dragged_widths() {
    let (mut miller, model) = two_columns(12, 96, 800.);
    miller.equalize(&model);
    miller.set_width(0, 333., false, true);
    miller.layout(&model, [0., 0., 800., 400.], 96, Metrics::new(2., 2.5));
    assert_eq!(miller.columns[0].width, 333.);
    assert_eq!(miller.columns[1].width, 235.);
    miller.equalize(&model);
    assert!(miller.columns.iter().all(|c| c.width == 235.));
}

#[test]
fn m913_new_column_slides_and_scrolls_smoothly_unless_animations_are_off() {
    for enabled in [true, false] {
        crate::anim::set_enabled(enabled);
        let mut m = FolderModel::new(&crate::strings::EN);
        m.root = r"C:\".into();
        m.set_listing(listing(&[("first", 16), ("second", 16)]));
        // Open alignment 1: the new column is aligned to the left edge.
        let mut v = Miller {
            alignment: 1,
            ..Default::default()
        };
        v.show_path(Path::new(r"C:\"), &mut m, None, true, false);
        // Narrow strip: the second column overflows, so A3 must scroll.
        v.layout(&m, [0., 0., 250., 600.], 96, Metrics::default());
        assert!(!v.entrance_active(), "the root column never slides in");
        v.take_current_model(Path::new(r"C:\"), &mut m);
        m.root = r"C:\first".into();
        m.set_listing(listing(&[("child.txt", 0)]));
        v.show_path(
            Path::new(r"C:\first"),
            &mut m,
            Some(Path::new(r"C:\")),
            true,
            false,
        );
        let target = v.x.target;
        assert!(target > 0.0, "aligned to the new column");
        if enabled {
            assert!(v.entrance_active(), "A1 / A2 entrance");
            assert!(v.scrolling_x(), "A3 smooth scroll");
            assert_eq!(v.x.position, 0.0);
            v.tick(1000.0);
            assert!(v.x.position < target);
            v.tick(1060.0);
            assert!(v.x.position > 0.0 && v.x.position < target);
            v.tick(1200.0);
            assert_eq!(v.x.position, target);
            // Cancel = jump to the end state.
            v.entrance = Some((1, Instant::now()));
            v.x.retarget_deferred(0.0, v.max_x());
            v.finish_animations();
            assert!(!v.entrance_active() && !v.scrolling_x());
            assert_eq!(v.x.position, 0.0);
            // A4: the keyboard column move scrolls back smoothly.
            v.focus_column_animated(1, &mut m, false);
            assert!(v.scrolling_x());
        } else {
            assert!(!v.entrance_active() && !v.scrolling_x(), "instant when off");
            assert_eq!(v.x.position, target);
            v.x.jump(0.0, v.max_x());
            v.relayout(&m);
            v.focus_column_animated(1, &mut m, false);
            assert!(!v.scrolling_x());
            assert!(v.x.position > 0.0);
        }
    }
    crate::anim::set_enabled(true);
}

#[test]
fn m913_one_level_deeper_slides_in_past_the_deep_path_cap() {
    crate::anim::set_enabled(true);
    let mut m = FolderModel::new(&crate::strings::EN);
    let mut v = Miller::default();
    // 9 levels below the drive: the 9-column window (8 ancestors + root) is full.
    let mut path = std::path::PathBuf::from(r"C:\");
    for i in 0..9 {
        path.push(format!("l{i}"));
    }
    m.root = path.clone();
    m.set_listing(listing(&[("deeper", 16)]));
    v.show_path(&path, &mut m, None, true, false);
    assert_eq!(
        v.columns.len(),
        9,
        "deep path: last 8 levels + start column"
    );
    assert!(!v.entrance_active(), "a jump never slides in");
    v.take_current_model(&path, &mut m);
    let parent = path.clone();
    path.push("deeper");
    m.root = path.clone();
    m.set_listing(listing(&[("child.txt", 0)]));
    v.show_path(&path, &mut m, Some(&parent), true, false);
    assert_eq!(v.columns.len(), 9, "the window slides by one");
    assert!(
        v.entrance_active(),
        "one level deeper still slides in (A1 / A2)"
    );
    // A sideways replace at the same depth never slides in.
    v.finish_animations();
    let mut sibling = parent.clone();
    sibling.push("other");
    m.root = sibling.clone();
    v.show_path(&sibling, &mut m, Some(&parent), true, false);
    assert!(!v.entrance_active(), "same-level replace");
}

#[test]
fn m913_entrance_visual_follows_the_spring_and_the_fade_curve() {
    use std::time::Duration;
    assert_eq!(entrance_visual(Duration::ZERO), (30.0, 0.0));
    let (slide, opacity) = entrance_visual(Duration::from_millis(40));
    assert!(slide.abs() < 0.5, "settled within ~40 ms: {slide}");
    // cubic-bezier(0,0,0.2,1) at x = 0.5.
    assert!((opacity - 0.839).abs() < 0.002, "{opacity}");
    let (_, opacity) = entrance_visual(Duration::from_millis(80));
    assert_eq!(opacity, 1.0, "opaque at 40 % of 200 ms");
}

#[test]
fn s2_archive_batch_keeps_local_parent_and_virtual_type_icons() {
    use oriel_shell::{IconBitmap, IconSize, IconSource};

    for target in [
        r"archive://D:\sample.zip/inner.7z/sub",
        "sftp://host/sub",
        "ftp://host/sub",
    ] {
        let mut view = Miller::default();
        let mut model = FolderModel::new(&crate::strings::EN);
        let paths = column_paths(Path::new(target));
        for (i, path) in paths.iter().enumerate() {
            let parent = i.checked_sub(1).map(|j| paths[j].as_path());
            if let Some(parent) = parent {
                view.take_current_model(parent, &mut model);
            }
            model.root.clone_from(path);
            model.set_listing(if path.is_absolute() {
                listing(&[("local.txt", 0)])
            } else {
                listing(&[("sub", 16), ("program.exe", 0)])
            });
            view.show_path(path, &mut model, parent, true, false);
        }
        // A resolved search result must not override its column's virtual root.
        model.search_paths = Some(Arc::new(vec![r"D:\sub".into(), r"D:\program.exe".into()]));
        view.layout(&model, [0., 0., 2000., 400.], 96, Metrics::default());
        let size = IconSize::new(16);
        let batch = view.plan_icons(&mut model, size).unwrap();
        let generation = model.icons.generation;
        assert!(batch
            .iter()
            .any(|r| matches!(&r.source, IconSource::Extension(ext) if ext == "exe")));
        assert!(batch.iter().any(|r| matches!(r.source, IconSource::Folder)));
        assert!(view.plan_icons(&mut model, size).is_none());
        for request in batch {
            assert!(matches!(
                request.source,
                IconSource::Extension(_) | IconSource::Folder
            ));
            let bitmap = IconBitmap {
                width: 1,
                height: 1,
                stride: 4,
                pixels: Arc::from([0; 4]),
            };
            assert!(view.accept_icon(&mut model, generation, request.key, Ok(bitmap)));
        }
        for (i, path) in paths.iter().enumerate() {
            let column = view.model_at(&model, i).unwrap();
            for &id in &column.indices {
                let entry = column.entry(id).unwrap();
                assert!(column.icons.icon(id, entry).is_some(), "{path:?} row {id}");
            }
        }
        assert!(view.plan_icons(&mut model, size).is_none());
    }
}

#[test]
fn unc_thumbnails_only_read_the_open_share_and_local_results() {
    let mut view = Miller::default();
    let mut model = FolderModel::new(&crate::strings::EN);
    let open = Path::new(r"\\localhost\D$\open");
    model.root = open.to_owned();
    model.set_listing(listing(&[("one.jpg", 0), ("two.jpg", 0), ("three.jpg", 0)]));
    let paths = vec![
        open.join("one.jpg"),
        PathBuf::from(r"\\localhost\D$\other\two.jpg"),
        PathBuf::from(r"D:\three.jpg"),
    ];
    model.search_paths = Some(Arc::new(paths.clone()));
    view.show_path(open, &mut model, None, true, false);
    view.layout(&model, [0., 0., 2000., 400.], 96, Metrics::default());
    let size = oriel_shell::thumbs::ThumbSize::for_pixels(64);
    let requests = view.plan_thumbnails(&mut model, size).unwrap();
    assert_eq!(requests.len(), 2);
    for index in [0, 2] {
        assert!(requests.iter().any(|request| request.path == paths[index]));
    }
}

#[test]
fn miller_scrolling_same_types_keeps_pending_icon_batch() {
    let (mut view, mut model) = two_columns(100, 96, 900.);
    let size = oriel_shell::IconSize::new(16);
    let batch = view.plan_icons(&mut model, size).unwrap();
    assert_eq!(batch.len(), 2);
    view.scroll_column_by(&model, 1, 100.);
    assert!(view.columns[1].y.position > 0.);
    assert!(view.plan_icons(&mut model, size).is_none());
    model.icons.new_listing();
    assert_eq!(view.plan_icons(&mut model, size).unwrap().len(), 2);
}

#[test]
fn a_column_of_the_whole_computer_has_no_width_of_its_own() {
    use crate::window::search::SearchScope;

    let archive = PathBuf::from(r"archive://D:\sample.zip/sub");
    for (scope, is_remembered) in [
        (SearchScope::Folder(archive), true),
        (SearchScope::Computer, false),
    ] {
        let mut view = Miller::default();
        view.show_search(&scope);
        view.set_width(0, 333., false, true);
        assert_eq!(view.columns[0].width, 333.);
        let remembered = view.widths.get(&scope.current_folder());
        assert_eq!(remembered.is_some(), is_remembered);
    }
}

use super::*;
use crate::{
    pane::{model::FolderModel, selection::Selection},
    strings::EN,
    views::{details::Details, icon::Icon, list::List, miller::Miller, View, ViewMode},
};
use oriel_fs::{Entry, FolderListing, Timings};
use std::sync::Arc;

fn model() -> FolderModel {
    let mut m = FolderModel::new(&EN);
    m.root = r"C:\".into();
    m.set_listing(Arc::new(FolderListing {
        entries: ["a", "b", "c", "d"]
            .iter()
            .map(|s| Entry::new(s.encode_utf16().collect(), 16, 0, 0).unwrap())
            .collect(),
        directory_mtime: 0,
        timings: Timings::default(),
    }));
    m
}

#[test]
fn checkbox_toggle_preserves_others_moves_anchor_and_shift_extends_from_it() {
    let mut s = Selection::default();
    let ids = [10, 20, 30, 40];
    s.click(&ids, 10, false, false);
    s.checkbox_toggle(&ids, 20);
    assert_eq!(s.selected, [10, 20].into());
    assert_eq!((s.focus, s.anchor), (Some(20), Some(20)));
    s.checkbox_toggle(&ids, 20);
    assert_eq!(s.selected, [10].into());
    s.click(&ids, 40, false, true);
    assert_eq!(s.selected, [20, 30, 40].into());
    s.space(true);
    assert_eq!(s.selected, [20, 30].into());
    s.checkbox_toggle(&ids, 999);
    assert_eq!(s.selected, [20, 30].into());
}

#[test]
fn header_counts_only_the_current_universe_including_inline_children() {
    let mut s = Selection::default();
    let ids = [0, 2, 100];
    assert_eq!(header_state(&s, &ids), Header::None);
    s.selected.insert(999);
    assert_eq!(header_state(&s, &ids), Header::None);
    s.checkbox_toggle(&ids, 100);
    assert_eq!(header_state(&s, &ids), Header::Some);
    s.select_all(&ids);
    assert_eq!(header_state(&s, &ids), Header::All);
    s.selected = ids
        .iter()
        .filter(|id| !s.selected.contains(id))
        .copied()
        .collect();
    assert_eq!(header_state(&s, &ids), Header::None);
    assert_eq!(header_state(&s, &[]), Header::None);
}

#[test]
fn four_views_hit_boxes_and_keep_off_geometry_at_two_scales_and_densities() {
    for (dpi, metrics) in [(96, Metrics::new(0., 0.)), (192, Metrics::new(12., 5.))] {
        let mut m = model();
        let mut miller = Miller::default();
        miller.show_path(std::path::Path::new(r"C:\"), &mut m, None, true, false);
        let mut views: Vec<Box<dyn View>> = vec![
            Box::new(Details::new()),
            Box::new(List::new()),
            Box::new(Icon::new(ViewMode::IconMedium)),
            Box::new(Icon::new(ViewMode::IconSmall)),
            Box::new(Icon::new(ViewMode::IconLarge)),
            Box::new(Icon::new(ViewMode::IconExtraLarge)),
            Box::new(miller),
        ];
        for v in &mut views {
            v.layout(&m, [0., 0., 1200., 900.], dpi, metrics);
            let before = (v.cell_rect(&m, 0), v.rename_box(&m, 0), v.body());
            assert!(v.checkbox_rect(&m, 0).is_none());
            v.set_checkboxes(true);
            v.layout(&m, [0., 0., 1200., 900.], dpi, metrics);
            let r = v.checkbox_rect(&m, 0).unwrap();
            assert!(r[2] - r[0] >= 16. * dpi as f32 / 96.);
            assert!(r[3] - r[1] >= 16. * dpi as f32 / 96.);
            let [x, y] = centre(r);
            assert_eq!(v.checkbox_hit(&m, x, y), Some(Hit::Item(0)));
            assert_eq!(v.checkbox_hit(&m, r[2] + 2., y), None);
            assert!(v.checkbox_press(&mut m, x, y));
            assert_eq!(m.selection.selected, [0].into());
            let [x, y] = centre(v.checkbox_rect(&m, 1).unwrap());
            assert!(v.checkbox_press(&mut m, x, y));
            assert_eq!(m.selection.selected, [0, 1].into());
            // The row body still follows Extended selection, including ranges.
            v.select_pointer(&mut m, x + 40. * dpi as f32 / 96., y, false, false);
            assert_eq!(m.selection.selected, [1].into());
            let [x2, y2] = centre(v.checkbox_rect(&m, 2).unwrap());
            v.select_pointer(&mut m, x2 + 40. * dpi as f32 / 96., y2, true, false);
            assert_eq!(m.selection.selected, [1, 2].into());
            v.select_pointer(&mut m, x, y, false, true);
            assert_eq!(m.selection.selected, [1, 2].into());
            v.select_all(&mut m);
            assert_eq!(m.selection.selected, [0, 1, 2, 3].into());
            v.set_checkboxes(false);
            v.layout(&m, [0., 0., 1200., 900.], dpi, metrics);
            assert_eq!(before, (v.cell_rect(&m, 0), v.rename_box(&m, 0), v.body()));
            assert!(v.checkbox_hit(&m, x, y).is_none());
            assert_eq!(m.selection.selected, [0, 1, 2, 3].into());
            m.selection = Selection::default();
        }
    }
}

#[test]
fn details_header_toggles_the_same_universe_as_select_all() {
    let mut m = model();
    let mut v = Details::new();
    v.set_checkboxes(true);
    v.layout(&m, [0., 0., 900., 600.], 96, Metrics::default());
    let [x, y] = centre(v.checkbox_header_rect().unwrap());
    m.selection.checkbox_toggle(&m.indices, 0);
    assert_eq!(header_state(&m.selection, &m.indices), Header::Some);
    assert!(v.checkbox_press(&mut m, x, y));
    assert_eq!(header_state(&m.selection, &m.indices), Header::All);
    assert!(v.checkbox_press(&mut m, x, y));
    assert!(m.selection.selected.is_empty());
}

#[test]
fn details_inline_tree_and_list_parent_use_the_existing_selection_universes() {
    let mut m = model();
    m.set_tree_enabled(true);
    let folder = m.toggle_expanded(0).unwrap();
    let children = Arc::new(FolderListing {
        entries: vec![Entry::new("nested".encode_utf16().collect(), 16, 0, 0).unwrap()],
        directory_mtime: 0,
        timings: Timings::default(),
    });
    assert!(m.tree_loaded(&folder, Ok(children)));
    let mut v = Details::new();
    v.set_checkboxes(true);
    v.layout(&m, [0., 0., 900., 600.], 96, Metrics::default());
    let child = m.indices[1];
    assert!(child >= crate::pane::tree::BASE);
    let r = v.checkbox_rect(&m, 1).unwrap();
    let [x, y] = centre(r);
    assert_eq!(v.tree_button_at(&m, x, y), None);
    assert!(v.checkbox_press(&mut m, x, y));
    assert_eq!(m.selection.selected, [child].into());
    let [x, y] = centre(v.checkbox_header_rect().unwrap());
    assert!(v.checkbox_press(&mut m, x, y));
    assert!(m.selection.selected.contains(&child));
    assert_eq!(m.selection.selected.len(), m.indices.len());
    // Collapsing may retain a hidden selection: the header still measures the
    // visible Ctrl+A universe, rather than just comparing two collection sizes.
    m.toggle_expanded(0);
    v.refresh(&m);
    assert_eq!(header_state(&m.selection, &m.indices), Header::All);
    assert!(v.checkbox_press(&mut m, x, y));
    assert!(m.selection.selected.is_empty());

    let mut list = List::new();
    list.set_up(&m, true);
    list.set_checkboxes(true);
    list.layout(&m, [0., 0., 900., 600.], 96, Metrics::default());
    assert_eq!(list.item_at(&m, 10., 10.), Some(crate::views::Item::Up));
    assert_eq!(list.checkbox_hit(&m, 10., 10.), None);
    list.select_all(&mut m);
    assert_eq!(m.selection.selected.len(), m.indices.len());
    assert!(!m.selection.selected.contains(&u32::MAX));
}

#[test]
fn checkbox_glyph_is_shaped_once_then_reused_for_all_rows_and_selection_states() {
    let engine = TextEngine::new().unwrap();
    let mut m = model();
    let mut miller = Miller::default();
    miller.show_path(std::path::Path::new(r"C:\"), &mut m, None, true, false);
    let mut views: Vec<Box<dyn View>> = vec![
        Box::new(Details::new()),
        Box::new(List::new()),
        Box::new(Icon::new(ViewMode::IconMedium)),
        Box::new(miller),
    ];
    for v in &mut views {
        v.set_checkboxes(true);
        v.layout(&m, [0., 0., 900., 600.], 96, Metrics::default());
        v.prepare(&m, &engine, &|_| String::new(), ".").unwrap();
        for id in [0, 1, 2, 3, 0, 1, 2, 3] {
            m.selection.checkbox_toggle(&m.indices, id);
            v.prepare(&m, &engine, &|_| String::new(), ".").unwrap();
            assert_eq!(v.layouts_created(), 0);
        }
    }
}

#[test]
fn checkbox_palette_states_use_control_tokens_and_system_high_contrast_colors() {
    use crate::{
        controls::Visual,
        theme::{Palette, SysColors},
    };
    for p in [
        Palette::light(None),
        Palette::dark(None),
        Palette::high_contrast(SysColors::DARK_HIGH_CONTRAST),
    ] {
        let normal = Visual::default();
        assert_eq!(
            paint(p, Header::None, normal, true).border,
            p.text_secondary
        );
        assert_eq!(
            paint(p, Header::All, normal, true).fill,
            p.controls().check_box
        );
        let hover = Visual {
            hover: true,
            ..normal
        };
        assert_eq!(
            paint(p, Header::All, hover, true).fill,
            p.controls().check_box_hover
        );
        let pressed = Visual {
            pressed: true,
            ..normal
        };
        assert_eq!(
            paint(p, Header::Some, pressed, true).fill,
            p.controls().check_box_pressed
        );
        assert_eq!(paint(p, Header::All, normal, false).border, p.text_disabled);
        assert_eq!(
            paint(p, Header::All, normal, false).fill,
            if p.is_high_contrast {
                p.bg_layer3
            } else {
                p.controls().accent_button_disabled
            }
        );
        if p.is_high_contrast {
            let disabled = paint(p, Header::All, normal, false);
            assert_eq!(disabled.foreground, p.text_disabled);
            assert_eq!(disabled.opacity, 1.);
        }
        assert_eq!(
            paint(p, Header::All, normal, true).foreground,
            p.controls().accent_button_text
        );
    }
}

fn centre(r: [f32; 4]) -> [f32; 2] {
    [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5]
}

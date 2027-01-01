use super::*;

#[test]
fn bug088_disabled_shortcut_reset_keeps_its_tooltip_target() {
    let mut view = View::new();
    view.frame = [220., 110., 960., 780.];
    view.layout(740., 0.);
    let reset = view.rows[0].reset;
    let button = &view.buttons[reset];
    assert!(!button.control.enabled && !button.control.tooltip.is_empty());
    let [l, t, r, b] = view.translated(button.rect, false);
    let point = [(l + r) / 2., (t + b) / 2.];
    assert_eq!(view.hit(point), Some(reset));
    view.buttons[reset].visible = false;
    assert_eq!(view.hit(point), None);
}

#[test]
fn l10n_shortcut_buttons_fit_long_captions_and_share_edit_width() {
    let engine = TextEngine::new().unwrap();
    let mut view = View::new();
    let mut first_edit = true;
    for b in &mut view.buttons {
        if matches!(b.action, Action::Record(_)) {
            b.label = if first_edit {
                "[!! Réinitialiser les raccourcis~~~~ !!]"
            } else {
                "Edit"
            }
            .into();
            first_edit = false;
        } else if !matches!(
            b.action,
            Action::Category(_) | Action::Remove(..) | Action::Reset(_)
        ) {
            b.label = "[!! Réinitialiser les raccourcis~~~~ !!]".into();
        }
    }
    view.prepare(&engine, [0., 0., 1000., 800.], 0., (1, 1, 96), 0.)
        .unwrap();
    let expected = shape(
        &engine,
        "[!! Réinitialiser les raccourcis~~~~ !!]",
        10000.,
        11.,
    )
    .unwrap()
    .width()
        + 24.;
    for b in view.buttons.iter().filter(|b| {
        b.visible
            && matches!(
                b.action,
                Action::ResetAll | Action::Save | Action::Discard | Action::Record(_)
            )
    }) {
        assert!(
            b.rect[2] - b.rect[0] >= expected,
            "caption clipped at {:?}, needs {expected}",
            b.rect
        );
        assert!(b.rect[0] >= 0. && b.rect[2] <= 1000.);
    }
    let edit_widths: Vec<_> = view
        .buttons
        .iter()
        .filter(|b| matches!(b.action, Action::Record(_)))
        .map(|b| b.rect[2] - b.rect[0])
        .collect();
    assert!(edit_widths
        .iter()
        .all(|w| (*w - edit_widths[0]).abs() < 0.01));
    view.prepare(&engine, [0., 0., 400., 800.], 0., (1, 1, 96), 0.)
        .unwrap();
    let header_bottom = view.buttons[..3]
        .iter()
        .map(|b| b.rect[3])
        .fold(0_f32, f32::max);
    assert!(view.categories[0].rect[1] >= header_bottom + 16.);
    assert!(view.buttons[..3].iter().all(|b| b.rect[2] <= 400.));
}

#[test]
fn uia_shortcuts_list_exposes_named_commands_and_keys_before_scroll() {
    use windows::Win32::UI::Accessibility::*;
    let mut view = View::new();
    view.frame = [220., 110., 960., 780.];
    view.layout(740., 0.);
    let elements = view.uia_elements(1, true, None);
    let list = elements
        .iter()
        .find(|e| e.control_type == UIA_ListControlTypeId.0)
        .unwrap();
    assert!(!list.name.is_empty());
    let rows: Vec<_> = elements
        .iter()
        .filter(|e| e.control_type == UIA_ListItemControlTypeId.0)
        .collect();
    assert_eq!(rows.len(), view.rows.len());
    assert!(rows.iter().all(|e| !e.name.is_empty() && e.value.is_some()));
    assert!(rows.iter().any(|e| !e.accel.is_empty()));
    view.editor.start("span.edit.copy");
    view.rebuild();
    view.layout(740., 0.);
    let recording = view.uia_elements(1, true, None);
    assert_eq!(
        recording
            .iter()
            .filter(|e| e.control_type == UIA_ListItemControlTypeId.0)
            .count(),
        view.rows.len()
    );
    let editor = recording
        .iter()
        .find(|e| e.control_type == UIA_DocumentControlTypeId.0)
        .unwrap();
    assert!(editor.focused && !editor.name.is_empty() && editor.value.is_some());
}

#[test]
fn screenshot_badges_use_shaped_width_and_hide_remove_buttons_during_recording() {
    let mut v = View::new();
    let engine = TextEngine::new().unwrap();
    v.layout(740., 0.);
    v.prepare(&engine, [0., 0., 740., 700.], 0., (1, 1, 96), 0.)
        .unwrap();
    let row = v
        .rows
        .iter()
        .find(|r| r.entry.id == "span.navigate.addressBar")
        .unwrap();
    assert_eq!(row.keys.len(), 3);
    for (badge, text) in row.badges.iter().zip(&row.key_text) {
        assert!(
            (badge[2] - badge[0] - text.width() - 34.).abs() < 0.01,
            "badge must fit measured text plus its 34 DIP padding/remove affordance"
        );
    }
    v.editor.start("span.edit.newFolder");
    v.rebuild();
    v.layout(740., 0.);
    assert!(v
        .buttons
        .iter()
        .filter(|b| matches!(b.action, Action::Remove(..)))
        .all(|b| !b.visible));
}
#[test]
fn screenshot_real_text_metrics_centre_headers_names_badges_and_confirmation_buttons() {
    let engine = TextEngine::new().unwrap();
    for label in [
        "导航",
        "Navigation",
        "New folder",
        "Ctrl+Shift+C",
        "(无)",
        "请按键…",
    ] {
        let t = shape(&engine, label, 500., 13.).unwrap();
        let owner = [20., 100., 620., 136.];
        for center in [false, true] {
            let origin = geometry::text_rect(owner, t.bounds(), center);
            let bounds = t.bounds();
            assert!(origin[1] + bounds[1] >= owner[1] && origin[1] + bounds[3] <= owner[3]);
            assert!(
                ((origin[1] + bounds[1] + origin[1] + bounds[3]) - (owner[1] + owner[3])).abs()
                    < 0.01
            );
        }
    }
    let mut v = View::new();
    v.editor.ask(Prompt::ResetAll);
    v.rebuild();
    v.layout(740., 0.);
    v.prepare(&engine, [0., 0., 740., 600.], 1800., (1, 1, 96), 0.)
        .unwrap();
    let bottom = v
        .buttons
        .iter()
        .filter(|b| b.visible)
        .map(|b| b.rect[3])
        .fold(0_f32, f32::max);
    assert!((v.prompt_rect[3] - bottom - 12.).abs() < 0.01);
    for b in v.buttons.iter().filter(|b| b.visible) {
        let text = b.text.as_ref().unwrap();
        let bounds = text.bounds();
        let origin = geometry::text_rect(b.rect, bounds, true);
        assert!(
            ((origin[0] + bounds[0] + origin[0] + bounds[2]) - (b.rect[0] + b.rect[2])).abs()
                < 0.01
        );
    }
}
#[test]
fn screenshot_wrapped_badges_and_inline_prompt_stay_inside_rows_and_can_be_revealed() {
    let engine = TextEngine::new().unwrap();
    let mut v = View::new();
    v.layout(400., 0.);
    v.prepare(&engine, [0., 0., 400., 600.], 0., (1, 1, 96), 0.)
        .unwrap();
    let row = v
        .rows
        .iter()
        .find(|r| r.entry.id == "span.navigate.addressBar")
        .unwrap();
    for (i, badge) in row.badges.iter().enumerate() {
        assert!(badge[0] >= layout::name_width(400.) && badge[2] <= 400. - 108.);
        assert!(badge[1] >= row.main_rect[1] && badge[3] <= row.main_rect[3]);
        let remove = v.buttons[row.remove[i]].rect;
        assert!(remove[0] >= badge[0] && remove[2] <= badge[2]);
    }
    assert!(
        row.badges[2][1] > row.badges[0][1],
        "third address-bar key wraps to the next line"
    );
    v.editor.start("span.shelf.clear");
    v.editor.key("Ctrl+C".parse().unwrap(), language::strings());
    v.rebuild();
    v.layout(400., 0.);
    v.prepare(&engine, [0., 0., 400., 180.], 0., (1, 1, 96), 0.)
        .unwrap();
    let r = v.recording_rect().unwrap();
    let row = v
        .rows
        .iter()
        .find(|r| r.entry.id == "span.shelf.clear")
        .unwrap();
    assert!(row.notice_rect[1] >= row.main_rect[3]);
    assert!(row.notice_rect[3] <= r[3]);
    let mut scroll = Scroll::default();
    scroll.layout(v.height, 180.);
    scroll.reveal(r[1], r[3]);
    assert!(r[1] >= scroll.offset && r[3] <= scroll.offset + 180.);
    let reset = v
        .buttons
        .iter()
        .find(|b| matches!(b.action, Action::Reset(_)) && b.text.is_some())
        .unwrap();
    assert!(
        reset.text.as_ref().unwrap().bounds()[3] - reset.text.as_ref().unwrap().bounds()[1] >= 16.
    );
}

#[test]
fn only_visible_rows_are_shaped_and_scrolled_rows_keep_their_layouts_until_generation_changes() {
    let mut v = View::new();
    let engine = TextEngine::new().unwrap();
    v.layout(740., 0.);
    let visible = [0., 0., 740., 300.];
    v.prepare(&engine, visible, 0., (1, 1, 96), 0.).unwrap();
    let first = v.rows.iter().filter(|r| r.name_text.is_some()).count();
    assert!(first > 0 && first < v.rows.len());
    v.prepare(&engine, visible, 0., (1, 1, 96), 0.).unwrap();
    assert_eq!(
        v.rows.iter().filter(|r| r.name_text.is_some()).count(),
        first
    );
    v.prepare(&engine, visible, 650., (1, 1, 96), 0.).unwrap();
    assert!(v.rows.iter().filter(|r| r.name_text.is_some()).count() > first);
    v.layout(740., 0.);
    v.prepare(&engine, visible, 0., (1, 1, 96), 0.).unwrap();
    assert!(v.rows.iter().filter(|r| r.name_text.is_some()).count() > first);
    for generation in [(2, 1, 96), (2, 2, 96), (2, 2, 144)] {
        v.prepare(&engine, visible, 0., generation, 0.).unwrap();
        assert_eq!(
            v.rows.iter().filter(|r| r.name_text.is_some()).count(),
            first
        );
    }
}

#[test]
fn confirmation_defaults_to_cancel_is_fixed_when_scrolled_and_hides_underlying_actions() {
    let mut v = View::new();
    v.editor.remove("span.edit.newFolder", 0);
    v.editor.ask(Prompt::Discard);
    v.rebuild();
    v.layout(740., 0.);
    assert_eq!(
        v.buttons[v.default_focus().unwrap()].control.id,
        "shortcuts.cancel"
    );
    assert!(v
        .buttons
        .iter()
        .filter(|b| matches!(b.action, Action::Category(_) | Action::Record(_)))
        .all(|b| !b.visible));
    v.frame = [200., 126., 940., 700.];
    v.offset = 1800.;
    let i = v.default_focus().unwrap();
    let r = v.translated(v.buttons[i].rect, true);
    assert_eq!(v.hit([(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5]), Some(i));
    v.editor.cancel_prompt();
    v.rebuild();
    v.layout(740., 0.);
    let fixed = v
        .buttons
        .iter()
        .find(|b| b.control.id == "shortcuts.span.view.fullscreen.record")
        .unwrap();
    assert!(!fixed.control.enabled);
    let reset = v
        .buttons
        .iter()
        .find(|b| b.control.id == "shortcuts.span.edit.copy.reset")
        .unwrap();
    assert!(!reset.control.enabled);
    assert!(!reset.control.tooltip.is_empty());
}

#[test]
fn category_height_tracks_rotation_and_reverses_without_jumping() {
    let mut v = View::new();
    v.frame = [0., 0., 740., 900.];
    v.layout(740., 0.);
    let expanded = v.height;
    let next = v.categories[1].rect[1];
    v.categories[0].collapse.toggle(0, true);
    v.categories[0].collapse.tick(100, true);
    v.layout(740., 0.);
    let half = v.height;
    assert!(half < expanded);
    assert_eq!(next - v.categories[1].rect[1], expanded - half);
    v.categories[0].collapse.toggle(100, true);
    v.layout(740., 0.);
    assert_eq!(v.height, half);
    v.categories[0].collapse.tick(150, true);
    v.layout(740., 0.);
    assert!(v.height > half && v.height < expanded);
    v.categories[0].collapse.toggle(150, false);
    v.layout(740., 0.);
    assert_eq!(2. * half, expanded + v.height);
    assert!(v
        .rows
        .iter()
        .filter(|r| r.category == 0)
        .all(|r| !v.buttons[r.record].visible));
    v.categories[0].collapse.toggle(210, false);
    v.layout(740., 0.);
    assert_eq!(v.height, expanded);
    assert!(!v.running());
}

#[test]
fn animated_clip_limits_hits_focus_and_screen_reader_bounds() {
    let mut v = View::new();
    v.frame = [10., 20., 410., 920.];
    v.offset = 12.;
    v.layout(400., 4.);
    let first = &v.rows[0];
    let record = first.record;
    let rect = v.buttons[record].rect;
    let edge = (rect[1] + rect[3]) / 2.;
    let top = first.rect[1];
    let full = v.categories[1].rect[1] - 12. - top;
    v.categories[0].collapse.toggle(0, true);
    v.categories[0].collapse.angle = -90. * (1. - (edge - top) / full);
    v.layout(400., 4.);
    let x = rect[0] + 12.;
    let y = edge + 8.;
    assert_eq!(v.hit([x, y - 1.]), Some(record));
    assert_eq!(v.hit([x, y + 1.]), None);
    assert!(!v.buttons[v.rows[1].record].visible);
    let elements = v.uia_elements(1, true, Some(record));
    let focused = elements.iter().find(|e| e.focused).unwrap();
    assert!((focused.rect[3] - y).abs() < 0.01);
    assert!(elements
        .iter()
        .any(|e| e.name == v.rows[0].data.name && (e.rect[3] - y).abs() < 0.01));
    assert!(!elements.iter().any(|e| e.name == v.rows[1].data.name));
}

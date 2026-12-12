use super::*;

#[test]
fn round3_combo_text_stops_before_chevron_and_popup_scrollbar() {
    let engine = oriel_render::TextEngine::new().unwrap();
    for image in [false, true] {
        let mut combo = Combo::new(
            vec!["Automatyczne (kodowanie systemowe) — bardzo długi tekst".into()],
            0,
        );
        if image {
            combo.row_height = 56.;
        }
        let c = Control::new("combo", "Encoding", Kind::Combo(combo));
        let text = ControlText::new(&engine, &c, 700., 4.).unwrap();
        let box_r = control_box_rect(&c, [0., 0., 700., 100.]);
        let image_width = if image { 50. } else { 0. };
        let selected_width = box_r[2] - 25. - (box_r[0] + 10. + image_width);
        let item_width = box_r[2] - 10. - (box_r[0] + 10. + image_width);
        assert!(
            text.value.max_width() <= selected_width,
            "selected value overlaps chevron"
        );
        assert!(
            text.items[0].max_width() <= item_width,
            "popup value overlaps scrollbar"
        );
        assert_eq!(
            text.overflow_tooltip(&c),
            Some("Automatyczne (kodowanie systemowe) — bardzo długi tekst")
        );
    }
}

#[test]
fn round3_card_button_preserves_measured_padding_until_card_limit() {
    let engine = oriel_render::TextEngine::new().unwrap();
    let c = Control::new(
        "replay",
        "Obejrzyj wprowadzenie ponownie — pełne wprowadzenie",
        Kind::Button(ButtonStyle::Normal),
    );
    let measured = engine
        .layout_sized(
            &c.name.encode_utf16().collect::<Vec<_>>(),
            10000.,
            48.,
            oriel_render::TextStyle::Strong,
            false,
            Some(18.),
        )
        .unwrap()
        .width();
    let controls = [Control::new("header", "About", Kind::Group), c];
    let cards = [Card::new(0).row(CardRow::buttons(vec![1]))];
    for width in [700_f32, 300.] {
        let text = ControlText::new(&engine, &controls[1], width, 4.).unwrap();
        let layout = PageLayout::new(
            &controls,
            &cards,
            &[0., button_width(text.value.width(), f32::MAX)],
            width,
            4.,
            0.,
        );
        let hit = layout.slots[1].hit;
        assert!(
            hit[2] - hit[0] >= (measured + 24.).min(width - 32.),
            "caption padding lost"
        );
        assert!(hit[0] >= 16. && hit[2] <= width - 16.);
        assert!(text.value.max_width() <= hit[2] - hit[0] - 24.);
        assert_eq!(
            text.overflow_tooltip(&controls[1]).is_some(),
            measured + 24. > width - 32.
        );
    }
}

#[test]
fn round3_truncated_popup_item_exposes_its_own_full_value() {
    let engine = oriel_render::TextEngine::new().unwrap();
    let mut combo = Combo::new(
        vec![
            "Short".into(),
            "Übergeordnete Spalte links ausrichten — vollständiger Wert".into(),
        ],
        0,
    );
    combo.open = true;
    combo.highlight = 1;
    let c = Control::new("combo", "Alignment", Kind::Combo(combo));
    let text = ControlText::new(&engine, &c, 700., 0.).unwrap();
    assert_eq!(
        text.overflow_tooltip(&c),
        Some("Übergeordnete Spalte links ausrichten — vollständiger Wert")
    );
}

#[test]
fn screenshot_disabled_accent_button_uses_its_disabled_token() {
    for p in [
        crate::theme::Palette::light(None),
        crate::theme::Palette::dark(None),
    ] {
        let disabled = button_paint(p, ButtonStyle::Accent, false, Visual::default());
        assert_eq!(disabled.fill, p.controls().accent_button_disabled);
    }
}
#[test]
fn integer_slider_labels_do_not_change_density_or_scale_precision() {
    assert_eq!(slider_label(&Slider::new(150., 500., 1., 25., 250.)), "250");
    assert_eq!(slider_label(&Slider::new(150., 500., 1., 25., 500.)), "500");
    assert_eq!(density_label(2.), "2.0 px");
    assert_eq!(
        format!("{} px", slider_label(&Slider::new(13., 18., 0.05, 1., 13.))),
        "13 px"
    );
    assert_eq!(slider_label(&Slider::new(13., 18., 0.05, 1., 16.5)), "16.5");
}

#[test]
fn radio_geometry_is_reused_after_a_value_refresh_and_rebuilt_only_for_a_new_width() {
    let mut old = Radio::new(vec!["light".into(), "dark".into()], 0);
    old.layout(700.);
    let geometry = old.geometry.clone();
    let mut refreshed = Radio::new(vec!["Light".into(), "Dark".into()], 1);
    refreshed.inherit_geometry(&old);
    for _ in 0..11 {
        refreshed.layout(700.);
        assert!(std::sync::Arc::ptr_eq(&geometry, &refreshed.geometry));
    }
    assert_eq!(
        refreshed.rect(1, [10., 20., 710., 400.]),
        [194., 94., 350., 176.]
    );
    refreshed.layout(500.);
    assert!(!std::sync::Arc::ptr_eq(&geometry, &refreshed.geometry));
}

#[test]
fn localized_combo_binds_the_stored_enum_and_reloads_without_writing() {
    let mut c = Control::new(
        "general.startupView",
        "View",
        Kind::Combo(Combo::with_values(
            vec!["米勒".into(), "详细".into(), "列表".into(), "图标".into()],
            vec![0.into(), 1.into(), 8.into(), 3.into()],
        )),
    );
    c.binding = Some("Tab1StartupViewMode");
    let mut settings = Settings::default();
    settings.set_json("Tab1StartupViewMode", 8.into());
    let mut binding = Binding::default();
    binding.load(std::slice::from_mut(&mut c), &settings);
    assert_eq!(c.data().value, "列表");
    assert_eq!(c.value(), Value::from(8));
    assert!(c.set_value(&Value::from(3)));
    assert_eq!(binding.change(&c), Some(("Tab1StartupViewMode", 3.into())));
    binding.loading = true;
    assert_eq!(binding.change(&c), None);
}

#[test]
fn standard_button_has_control_chrome_and_disabled_keeps_its_shape() {
    for p in [
        crate::theme::Palette::light(None),
        crate::theme::Palette::dark(None),
    ] {
        let normal = button_paint(p, ButtonStyle::Normal, true, Visual::default());
        let disabled = button_paint(
            p,
            ButtonStyle::Normal,
            false,
            Visual {
                hover: true,
                pressed: true,
                ..Default::default()
            },
        );
        assert_eq!(normal.fill, p.bg_layer2);
        assert_eq!(normal.border, p.border_control);
        assert_eq!(disabled.fill, normal.fill);
        assert_eq!(disabled.border, normal.border);
        assert_eq!(disabled.opacity, 0.3);
        let hot = button_paint(
            p,
            ButtonStyle::Normal,
            true,
            Visual {
                hover: true,
                ..Default::default()
            },
        );
        let down = button_paint(
            p,
            ButtonStyle::Normal,
            true,
            Visual {
                pressed: true,
                ..Default::default()
            },
        );
        assert_ne!(hot.fill, normal.fill);
        assert_ne!(down.fill, hot.fill);
    }
}

#[test]
fn single_line_labels_and_inset_edit_share_the_card_centre_line() {
    let card = [20., 100., 760., 182.];
    let bounds = [0., 8., 100., 28.];
    let label = card_label_rect(card, bounds, false);
    assert_eq!(label[0], card[0] + 16.);
    assert_eq!(
        label[1] + (bounds[1] + bounds[3]) * 0.5,
        (card[1] + card[3]) * 0.5
    );
    assert!(card_label_rect(card, bounds, true)[1] < label[1]);
    let outer = edit_box_rect(card);
    let inner = edit_content_rect(outer, 21.);
    assert_eq!(inner[0], outer[0] + 8.);
    assert_eq!(inner[2], outer[2] - 8.);
    assert_eq!(inner[3] - inner[1], 21.);
    assert_eq!((inner[1] + inner[3]) * 0.5, (outer[1] + outer[3]) * 0.5);
    assert!(inner[1] > outer[1] && inner[3] < outer[3]);
}

#[test]
fn navigation_text_and_icon_bounds_share_the_row_centre_at_every_scale() {
    for level in 0..=5 {
        let row = [10., 100., 200., 132. + level as f32];
        for bounds in [[0., 18., 80., 35.], [0., 0., 20., 16.], [0., 9., 90., 34.]] {
            let origin = nav_text_rect(row, bounds);
            for dpi in [96., 144., 192.] {
                let text_centre = (origin[1] + (bounds[1] + bounds[3]) * 0.5) * dpi / 96.;
                let row_centre = (row[1] + row[3]) * 0.5 * dpi / 96.;
                assert!((text_centre - row_centre).abs() < 0.001);
            }
        }
    }
}

#[test]
fn navigation_hc_selection_and_hover_use_highlight_and_highlight_text() {
    let sys = crate::theme::SysColors::DARK_HIGH_CONTRAST;
    let p = crate::theme::Palette::high_contrast(sys);
    for (selected, hover) in [(true, false), (true, true), (false, true)] {
        let (bg, fg) = nav_colors(p, selected, hover);
        assert_eq!(bg.rgb, sys.highlight);
        assert_eq!(fg.rgb, sys.highlight_text);
    }
    assert_eq!(p.focus_stroke_width, 2.);
}

#[test]
fn navigation_skips_headers_and_separator_and_builds_once() {
    let mut nav = Navigation::default();
    assert_eq!(
        NAV_ROWS
            .iter()
            .filter(|r| matches!(r, NavRow::Header(_)))
            .count(),
        3
    );
    assert_eq!(
        NAV_ROWS
            .iter()
            .filter(|r| matches!(r, NavRow::Separator))
            .count(),
        1
    );
    assert!(nav.visit(Page::General));
    assert!(!nav.visit(Page::General));
    for page in Page::ALL.into_iter().skip(1) {
        assert_eq!(nav.move_by(1), page);
    }
    assert_eq!(nav.move_by(1), Page::OpenSource);
    assert_eq!(nav.move_by(-1), Page::About);
    assert!(nav.visit(Page::Sidebar));
    assert!(!nav.visit(Page::Sidebar));
}

#[test]
fn nav_headers_are_groups_and_nonfocusable_and_initial_page_is_built_once() {
    let mut navigation = Navigation::default();
    assert!(navigation.visit(Page::Sidebar));
    assert_eq!(navigation.built.iter().filter(|b| **b).count(), 1);
    assert!(!navigation.built[Page::General as usize]);
    for row in NAV_ROWS {
        let data = row.data("Localized name", Page::Sidebar);
        if let NavRow::Page(page) = row {
            assert!(row.focusable());
            assert_eq!(data.role, Role::TabItem);
            assert_eq!(data.value, (page == Page::Sidebar).to_string());
        } else {
            assert!(!row.focusable());
            assert_eq!(data.role, Role::Group);
        }
        if let NavRow::Header(_) = row {
            assert!(row.height(0.) >= 36.);
        }
    }
    #[cfg(not(feature = "release"))]
    {
        navigation.visit(Page::Gallery);
        assert_eq!(navigation.move_by(1), Page::General);
        navigation.visit(Page::Gallery);
        assert_eq!(navigation.move_by(-1), Page::OpenSource);
    }
}

#[test]
fn toggle_activation_and_disabled_focus_order() {
    let mut controls = vec![
        Control::toggle("a", "A", "", "SidebarShowHome", true),
        Control::toggle("b", "B", "", "SidebarShowCloud", true),
    ];
    controls[0].enabled = false;
    assert!(!controls[0].key(Key::Space, 0));
    assert_eq!(next_focus(&controls, None, false), Some(1));
    assert_eq!(next_focus(&controls, Some(1), true), Some(1));
    assert!(controls[1].key(Key::Enter, 0));
    assert_eq!(controls[1].data().value, "false");
}

#[test]
fn combo_hover_highlight_does_not_define_the_list_viewport() {
    let mut c = Combo::new((0..20).map(|i| format!("Item {i}")).collect(), 0);
    c.key(Key::Space, 0);
    c.key(Key::End, 1);
    let first = c.first_visible();
    assert_eq!(first, 12);
    // Hovering the penultimate visible row must leave the viewport in place.
    c.highlight = 18;
    assert_eq!(c.first_visible(), first);
}

#[test]
fn combo_open_prefers_selected_at_top_and_clamps_at_the_end() {
    let mut c = Combo::new((0..20).map(|i| format!("Item {i}")).collect(), 9);
    c.key(Key::Space, 0);
    assert_eq!(c.highlight, 9);
    assert_eq!(c.first_visible(), 9);
    c.key(Key::Esc, 1);
    c.selected = 19;
    c.key(Key::Space, 2);
    assert_eq!(c.highlight, 19);
    assert_eq!(c.first_visible(), 12);
}

#[test]
fn combo_wheel_scroll_is_independent_of_highlight_and_clamps_both_ends() {
    let mut c = Combo::new((0..20).map(|i| i.to_string()).collect(), 0);
    c.key(Key::Space, 0);
    c.scroll.wheel(-96., false);
    assert_eq!(c.scroll.offset, 96.);
    assert_eq!(c.first_visible(), 3);
    assert_eq!(c.highlight, 0);
    c.scroll.wheel(-1000., true);
    assert_eq!(c.scroll.target, 384.);
    assert_eq!(c.scroll.offset, 96.);
    for _ in 0..50 {
        c.scroll.tick();
    }
    assert_eq!(c.scroll.offset, 384.);
    assert!(!c.scroll.animating());
    assert_eq!(c.highlight, 0);
    c.scroll.wheel(1000., false);
    assert_eq!(c.scroll.offset, 0.);
    assert_eq!(c.scroll.target, 0.);
    assert_eq!(c.highlight, 0);
}

#[test]
fn combo_hover_hits_partial_rows_without_scrolling_or_committing() {
    let mut c = Combo::new((0..20).map(|i| i.to_string()).collect(), 0);
    c.key(Key::Space, 0);
    c.scroll.wheel(-20., false);
    assert_eq!(c.first_visible(), 0);
    assert_eq!(c.hit_row(0.), Some(0));
    assert_eq!(c.hit_row(11.9), Some(0));
    assert_eq!(c.hit_row(12.), Some(1));
    assert_eq!(c.hit_row(43.9), Some(1));
    assert_eq!(c.hit_row(44.), Some(2));
    assert_eq!(c.hit_row(255.), Some(8));
    assert_eq!(c.hit_row(-1.), None);
    assert_eq!(c.hit_row(256.), None);
    assert!(c.hover(12.));
    assert!(!c.hover(20.));
    assert!(!c.hover(-1.));
    assert!(!c.hover(256.));
    assert_eq!(c.highlight, 1);
    assert_eq!(c.selected, 0);
    assert_eq!(c.scroll.offset, 20.);
}

#[test]
fn combo_keyboard_reveals_highlight_by_the_minimum_with_viewport_sized_pages() {
    let mut c = Combo::new((0..20).map(|i| format!("Item {i}")).collect(), 0);
    c.layout(112.);
    c.key(Key::Space, 0);
    for _ in 0..4 {
        c.key(Key::Down, 1);
    }
    assert_eq!(c.highlight, 4);
    assert_eq!(c.scroll.offset, 48.);
    c.key(Key::Up, 2);
    assert_eq!(c.highlight, 3);
    assert_eq!(c.scroll.offset, 48.);
    c.key(Key::Home, 3);
    assert_eq!(c.scroll.offset, 0.);
    c.key(Key::PageDown, 4);
    assert_eq!(c.highlight, 3);
    assert_eq!(c.scroll.offset, 16.);
    c.key(Key::PageUp, 5);
    assert_eq!(c.highlight, 0);
    assert_eq!(c.scroll.offset, 0.);
    c.key(Key::End, 6);
    assert_eq!(c.highlight, 19);
    assert_eq!(c.scroll.offset, 528.);
    c.key(Key::Char('i'), 7);
    assert_eq!(c.highlight, 0);
    assert_eq!(c.scroll.offset, 0.);
}

#[test]
fn combo_stationary_pointer_tracks_smooth_scroll_and_close_preserves_viewport() {
    let mut c = Combo::new((0..20).map(|i| i.to_string()).collect(), 0);
    c.key(Key::Space, 0);
    c.hover(48.);
    c.scroll.wheel(-96., true);
    for _ in 0..50 {
        c.scroll.tick();
        c.hover(48.);
        assert_eq!(c.highlight, ((48. + c.scroll.offset) / 32.) as usize);
    }
    assert_eq!(c.highlight, 4);
    assert_eq!(c.scroll.offset, 96.);
    c.key(Key::Esc, 1);
    assert!(!c.open);
    assert_eq!(c.highlight, 4);
    assert_eq!(c.scroll.offset, 96.);
    assert_eq!(c.selected, 0);
    c.key(Key::Space, 2);
    assert_eq!(c.highlight, 0);
    assert_eq!(c.scroll.offset, 0.);
}

#[test]
fn combo_popup_keyboard_cancel_commit_prefix_timeout_and_flip() {
    let mut c = Combo::new(
        vec![
            "Alpha".into(),
            "Beta".into(),
            "Bravo".into(),
            "Charlie".into(),
        ],
        0,
    );
    assert!(!c.key(Key::AltDown, 0));
    assert!(c.open);
    c.key(Key::Char('b'), 10);
    assert_eq!(c.highlight, 1);
    c.key(Key::Char('r'), 900);
    assert_eq!(c.highlight, 2);
    c.key(Key::Esc, 910);
    assert_eq!(c.selected, 0);
    c.key(Key::F4, 950);
    c.key(Key::Char('c'), 2001);
    assert_eq!(c.highlight, 3);
    assert!(c.key(Key::Enter, 2002));
    assert_eq!(c.selected, 3);
    c.key(Key::Space, 2100);
    c.key(Key::Home, 2101);
    c.key(Key::PageDown, 2102);
    assert_eq!(c.highlight, 3);
    c.key(Key::PageUp, 2103);
    assert_eq!(c.highlight, 0);
    assert!(c.popup([10., 450., 210., 482.], [600., 500.])[1] < 450.);
}

#[test]
fn slider_rounds_to_step_clamps_and_supports_keyboard_and_drag() {
    let mut s = Slider::new(13., 18., 0.05, 1., 13.023);
    assert_eq!(s.value, 13.);
    s.key(Key::Right);
    assert!((s.value - 13.05).abs() < 0.00001);
    s.key(Key::PageUp);
    assert!((s.value - 14.05).abs() < 0.00001);
    s.key(Key::End);
    assert_eq!(s.value, 18.);
    assert!(!s.key(Key::Up));
    s.key(Key::Home);
    s.key(Key::Down);
    assert_eq!(s.value, 13.);
    s.drag(1000., 0., 200.);
    assert_eq!(s.value, 18.);
    s.drag(-10., 0., 200.);
    assert_eq!(s.value, 13.);
}

#[test]
fn radio_arrows_select_and_edit_commit_revert() {
    let mut radio = Radio::new(vec!["Light".into(), "Dark".into()], 0);
    assert!(radio.key(Key::Right));
    assert_eq!(radio.selected, 1);
    assert!(!radio.key(Key::Down));
    assert!(radio.key(Key::Home));
    let mut edit = TextBox::new("before");
    edit.text = "after".into();
    assert!(edit.commit());
    edit.text = "cancelled".into();
    edit.revert();
    assert_eq!(edit.text, "after");
}

#[test]
fn loading_bound_values_never_writes_and_user_change_has_one_schema_key() {
    let mut controls = vec![Control::toggle("a", "A", "", "SidebarShowHome", true)];
    let mut binding = Binding { loading: true };
    controls[0].key(Key::Space, 0);
    assert!(binding.change(&controls[0]).is_none());
    let mut settings = oriel_core::settings::Settings::default();
    settings.set_bool("SidebarShowHome", true);
    binding.load(&mut controls, &settings);
    assert!(!binding.loading);
    assert_eq!(controls[0].data().value, "true");
    controls[0].key(Key::Space, 0);
    let (key, value) = binding.change(&controls[0]).unwrap();
    assert_eq!(key, "SidebarShowHome");
    assert_eq!(value, false);
}

#[test]
fn scroll_clamps_pages_animates_and_finishes_without_idle_ticks() {
    let mut s = Scroll::default();
    s.layout(1200., 400.);
    s.key(Key::PageDown);
    assert_eq!(s.offset, 360.);
    s.key(Key::End);
    assert_eq!(s.offset, 800.);
    s.wheel(-200., true);
    assert!(!s.animating());
    s.wheel(200., true);
    assert!(s.animating());
    for _ in 0..100 {
        s.tick();
    }
    assert!(!s.animating());
    assert_eq!(s.offset, 600.);
    s.layout(100., 400.);
    assert_eq!(s.offset, 0.);
    s.key(Key::Home);
    assert_eq!(s.offset, 0.);
}

#[test]
fn radio_cards_wrap_and_pointer_selects_the_hit_card() {
    let mut control = Control::new(
        "theme",
        "Theme",
        Kind::Radio(Radio::new(vec!["A".into(), "B".into(), "C".into()], 0)),
    );
    let bounds = [0., 0., 360., 300.];
    assert_eq!(Radio::card_rect(2, bounds), [16., 168., 172., 250.]);
    assert!(control.click([30., 180.], bounds, 0));
    assert_eq!(control.data().value, "C");
    assert_eq!(control.height(360., 0., 0.), 274.);
    control.enabled = false;
    assert!(!control.click([30., 100.], bounds, 0));
    assert_eq!(control.data().role, Role::RadioButton);
}

#[test]
fn buttons_links_info_and_text_expose_roles_and_keyboard_actions() {
    for kind in [
        Kind::Button(ButtonStyle::Normal),
        Kind::Button(ButtonStyle::Accent),
        Kind::Button(ButtonStyle::Danger),
        Kind::Hyperlink,
    ] {
        let mut c = Control::new("action", "Action", kind);
        assert!(c.key(Key::Space, 0));
        c.enabled = false;
        assert!(!c.key(Key::Enter, 0));
        assert!(!c.focusable());
    }
    let mut info = Control::new(
        "info",
        "Information",
        Kind::Info {
            warning: false,
            closable: true,
            closed: false,
        },
    );
    assert!(info.focusable());
    assert!(info.key(Key::Enter, 0));
    assert!(!info.focusable());
    for kind in [
        Kind::Text,
        Kind::Group,
        Kind::Swatch(crate::theme::palette().accent),
    ] {
        assert!(!Control::new("text", "Text", kind).focusable());
    }
}

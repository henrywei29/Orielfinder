use super::*;
use oriel_core::{
    identity::{DEV, RELEASE},
    paths::AppPaths,
};
use oriel_shell::file_dialog_reg::RegState;

fn model() -> advanced_page::Model {
    let mut m = advanced_page::Model::new(AppPaths::from_local_app_data(r"D:\fixture"));
    m.filedlg_loaded = true;
    m.filedlg_isolated = false;
    m
}

fn decorated(m: &advanced_page::Model, identity: &oriel_core::identity::Identity) -> Vec<Control> {
    let mut rows = build();
    m.decorate_takeover(&mut rows, identity, false);
    rows
}

#[test]
fn imp014_recommended_rows_bind_in_both_directions_in_list_order() {
    let model = model();
    let mut settings = Settings::default();
    let mut rows = decorated(&model, &DEV);
    let mut original = [Page::General, Page::Browsing, Page::Search, Page::Tools]
        .into_iter()
        .flat_map(|p| pages::build(p, &settings))
        .collect::<Vec<_>>();
    original.extend(advanced_page::build(&model));
    model.decorate_takeover(&mut original, &DEV, false);
    original.extend(appearance_page::build(&settings, Default::default()));
    let ids = [
        "preview",
        "layout",
        "shelf",
        "explorerTakeover",
        "tray",
        "autostart",
        "quickLook",
        "indexEnabled",
        "tags",
    ];
    assert_eq!(rows.len(), ids.len() + 1);
    assert!(!rows[0].focusable());
    assert!(rows[1..]
        .iter()
        .map(|c| c.glyph.unwrap())
        .eq([0xe8a1, 0xe8a9, 0xe8b7, 0xe8ab, 0xe7f4, 0xe768, 0xe890, 0xe721, 0xe8ec,]));
    let mut binding = Binding::default();
    binding.load(&mut rows, &settings);
    binding.load(&mut original, &settings);
    for (i, id) in ids.into_iter().enumerate() {
        let i = i + 1;
        assert_eq!(rows[i].id, format!("recommended.{id}"));
        assert!(rows[i].glyph.is_some() && !rows[i].description.is_empty());
        if id == "autostart" {
            assert!(rows[i].binding.is_none());
            continue;
        }
        let j = original
            .iter()
            .position(|c| c.id.ends_with(&format!(".{id}")))
            .unwrap();
        let initial = rows[i].value();
        let changed = if id == "layout" {
            2.into()
        } else {
            (!initial.as_bool().unwrap()).into()
        };
        assert!(rows[i].set_value(&changed));
        let (key, value) = binding.change(&rows[i]).unwrap();
        assert_eq!(original[j].binding, Some(key));
        settings.set_json(key, value);
        binding.load(&mut original, &settings);
        assert_eq!(original[j].value(), changed);
        assert!(original[j].set_value(&initial));
        let (key, value) = binding.change(&original[j]).unwrap();
        settings.set_json(key, value);
        binding.load(&mut rows, &settings);
        assert_eq!(rows[i].value(), initial);
    }
    let mut focus = None;
    for (i, _) in rows.iter().enumerate().filter(|(_, c)| c.focusable()) {
        focus = controls::next_focus(&rows, focus, false);
        assert_eq!(focus, Some(i));
    }
}

#[test]
fn imp014_recommended_system_states_use_shared_reasons_without_writes() {
    let s = language::strings();
    let mut m = model();
    assert!(decorated(&m, &DEV)[4]
        .description
        .contains(s.t(TextKey::Settings_DefaultFMDevDisabled)));
    assert!(decorated(&m, &RELEASE)[4]
        .description
        .contains(s.t(TextKey::Settings_DefaultFMChecking)));
    m.filedlg = Some(RegState {
        sibling_owner: Some(RELEASE.display_name),
        ..Default::default()
    });
    let rows = decorated(&m, &DEV);
    assert!(matches!(rows[4].kind, Kind::Toggle(false)) && rows[4].enabled);
    assert!(rows[4].description.contains(RELEASE.display_name));
}

#[test]
fn recommended_text_placement_preserves_plain_cards() {
    let mut c = Control::new("plain", "Title", Kind::Toggle(false));
    let card = [10., 20., 510., 120.];
    let name = [0., 2., 120., 22.];
    let note = [0., 3., 180., 19.];
    c.description = "Description".into();
    assert_eq!(
        c.card_text_positions(card, name, note),
        ([26., 34., 494., 120.], 57.)
    );
    c.description.clear();
    assert_eq!(
        c.card_text_positions(card, name, note).0,
        [26., 58., 494., 120.]
    );
}

#[test]
fn imp014_recommended_layout_wraps_and_hits_the_painted_cards_in_every_language() {
    let _guard = crate::test_language::ProcessLanguage::capture();
    let engine = TextEngine::new().unwrap();
    let mut m = model();
    m.filedlg_loaded = true;
    m.filedlg = Some(RegState {
        sibling_owner: Some(RELEASE.display_name),
        ..Default::default()
    });
    for lang in oriel_core::language::Lang::ALL {
        let mut settings = Settings::default();
        settings.set_string("Language", lang.code());
        assert_eq!(language::initialize(&settings), lang);
        let rows = decorated(&m, &DEV);
        for level in [0., 3., 5.] {
            let threshold = 732. + level * 40.;
            for width in [240., 400., threshold - 1., threshold, 741., 1100.] {
                let initial = layout(&rows, &[], width, level, 0.);
                let text: Vec<_> = rows
                    .iter()
                    .zip(&initial.slots)
                    .map(|(c, slot)| {
                        ControlText::new(&engine, c, slot.rect[2] - slot.rect[0], level).unwrap()
                    })
                    .collect();
                let arranged = layout(&rows, &text, width, level, 0.);
                let slots = &arranged.slots;
                assert_eq!(slots[6].rect[0] > 0., width >= threshold);
                assert_eq!(slots[5].rect[0], 0.);
                if width == threshold {
                    let combo = slots[2].rect;
                    assert_eq!(combo[2] - combo[0], 360. + level * 20.);
                    assert!(!rows[2].stacked_action(combo[2] - combo[0]));
                    let action = controls::control_box_rect(&rows[2], combo);
                    assert_eq!(action[1] + action[3], combo[1] + combo[3]);
                }
                for (i, slot) in slots.iter().enumerate() {
                    let r = slot.rect;
                    let c = &rows[i];
                    let t = &text[i];
                    assert_eq!(arranged.cards[i].rect, r);
                    assert!(r[0] >= 0. && r[2] <= width && r[3] <= arranged.height);
                    for other in &slots[..i] {
                        let b = other.rect;
                        assert!(b[2] <= r[0] || b[3] <= r[1]);
                    }
                    if i == 0 {
                        assert!(t.name.bounds()[2] <= width - 32.);
                        assert!(t.name.height() <= r[3] - r[1]);
                        continue;
                    }
                    let box_r = controls::control_box_rect(c, r);
                    assert!(box_r[0] >= r[0] && box_r[2] <= r[2] && box_r[3] <= r[3]);
                    let name = t.name.bounds();
                    let note = t.description.bounds();
                    let (label, y) = c.card_text_positions(r, name, note);
                    let top = label[1] + name[1];
                    let bottom = y + note[3];
                    let right = label[0] + name[2].max(note[2]);
                    assert!((y + note[1] - (label[1] + name[3]) - 4.).abs() < 0.01);
                    assert!(label[0] + name[0].min(note[0]) >= r[0] + 16. + c.glyph_indent());
                    assert!(right <= r[2] - 16. && top >= r[1] && bottom <= r[3]);
                    if c.stacked_action(r[2] - r[0]) {
                        assert!((top - r[1] - 16.).abs() < 0.01);
                        assert!(bottom <= box_r[1]);
                    } else {
                        assert!(right <= box_r[0], "{lang:?} {} {width} {level}", c.id);
                        let above = top - r[1];
                        let below = r[3] - bottom;
                        assert!(above >= 15.99 && below >= 15.99);
                        assert!((above - below).abs() < 0.01);
                    }
                    assert!(t.overflow_tooltip(c).is_none(), "{lang:?} {}", c.id);
                    assert!(t
                        .items
                        .iter()
                        .all(|item| item.width() <= t.value.max_width() + 0.5));
                    let point = [(box_r[0] + box_r[2]) * 0.5, (box_r[1] + box_r[3]) * 0.5];
                    assert_eq!(arranged.hit(&rows, point), c.focusable().then_some(i));
                }
            }
        }
    }
}

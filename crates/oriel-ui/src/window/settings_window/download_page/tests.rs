use super::*;

#[test]
fn external_downloader_hides_local_limits_and_keeps_an_uninstalled_choice() {
    let model = Model {
        program: program::Model::sample(Some(oriel_downloader::KnownDownloader::MisterDm), true),
        ..Default::default()
    };
    let controls = model.build(&Settings::default());
    assert!(!controls
        .iter()
        .any(|c| c.id == "DownloaderMaxActive" || c.id == "DownloaderSpeedLimit"));
    let picker = controls.iter().find(|c| c.id == "dl.program").unwrap();
    let Kind::Combo(combo) = &picker.kind else {
        panic!("expected picker")
    };
    assert_eq!(combo.items[combo.selected], "Mister DM");
    assert_eq!(combo.items.len(), 3);
    assert_eq!(
        picker.description,
        language::strings().t(Key::Downloader_ProgramMissing)
    );
    assert!(controls.iter().any(|c| c.id == "dl.takeover"));
}

#[test]
fn excluded_sites_have_their_own_card_and_can_be_removed() {
    let mut settings = Settings::default();
    let controls = Model::default().build(&settings);
    assert!(!controls.iter().any(|c| c.id == EXCLUDED_TITLE));

    settings.set_string(
        "DownloadTakeoverExcludedJson",
        r#"["portal.test","images.test"]"#,
    );
    let controls = Model::default().build(&settings);
    let title = controls.iter().position(|c| c.id == EXCLUDED_TITLE);
    let title = title.unwrap();
    assert_eq!(controls.len(), title + 3);
    assert_eq!(controls[title + 2].id, "dl.include.1");
    assert_eq!(
        controls[title + 2].row_label.as_deref(),
        Some("images.test")
    );
    let cards = download_cards(&controls, true);
    assert_eq!(cards.last().unwrap().header, title);
    let takeover = controls.iter().position(|c| c.id == "dl.browsers");
    assert_eq!(cards[cards.len() - 2].header, takeover.unwrap());
}

#[test]
fn downloader_card_has_two_bound_rows_and_byte_limits() {
    let controls = Model::default().build(&Settings::default());
    let i = controls
        .iter()
        .position(|c| c.binding == Some("DownloaderMaxActive"))
        .unwrap();
    assert_eq!(controls[i + 1].binding, Some("DownloaderSpeedLimit"));
    let values = |i: usize| match &controls[i].kind {
        Kind::Combo(c) => c.values.clone(),
        _ => panic!("expected a combo"),
    };
    assert_eq!(values(i), (1..=10).map(Value::from).collect::<Vec<_>>());
    assert_eq!(
        values(i + 1),
        [0, 1, 2, 5, 10, 20, 50].map(|n| Value::from(n * 1_048_576))
    );
    assert!(download_cards(&controls, true)
        .iter()
        .any(|c| c.header + 1 == i && controls[c.header].id == "dl.program"));
}

fn preview(count: usize) -> (Settings, Model) {
    let rule = Rule::new(
        "portal.test",
        vec![r"D:\Atlas".into(), r"E:\Backup".into()],
        true,
    )
    .unwrap();
    let mut rules = Rules::default();
    rules.add(rule.clone()).unwrap();
    let mut settings = Settings::default();
    settings.set_string(RULES, &rules.to_json());
    let rows = (0..count)
        .map(|i| Choice {
            item: Download {
                path: PathBuf::from(r"D:\Inbox").join(format!("Sample-{i}.pdf")),
                id: oriel_downloads::FileId {
                    volume: 1,
                    number: (i as u128).to_le_bytes(),
                },
                size: 100,
                modified: 0,
                site: rule.host().into(),
                rule: rule.clone(),
                marked: true,
            },
            checked: false,
            submitted: false,
            failed: false,
        })
        .collect();
    (
        settings,
        Model {
            preview: Some(rows),
            ..Default::default()
        },
    )
}

#[test]
fn select_all_precedes_cancel_and_apply() {
    let (settings, model) = preview(3);
    let controls = model.build(&settings);
    let cards = download_cards(&controls, false);
    let row = cards[1].rows.last().unwrap();
    let ids: Vec<_> = row
        .controls
        .iter()
        .map(|&i| controls[i].id.as_str())
        .collect();
    assert_eq!(ids, ["dl.all", "dl.dismiss", "dl.apply"]);
    let layout = layout(&controls, &[], &vec![80.; controls.len()], 396., 0., 0.);
    assert_eq!(layout.slots[row.controls[0]].hit[0], 16.);
}

#[test]
fn preview_buttons_fit_at_minimum_width_in_every_language() {
    use oriel_core::language::Lang;
    let (mut settings, model) = preview(1);
    let engine = TextEngine::new().unwrap();
    for lang in Lang::ALL {
        settings.set_string("Language", lang.code());
        assert_eq!(language::initialize(&settings), lang);
        let controls = model.build(&settings);
        let make = |c: &Control, w| advanced_page::prepare_text(&engine, c, w, 0.).unwrap();
        let text: Vec<_> = controls.iter().map(|c| make(c, 396.)).collect();
        let widths: Vec<_> = text
            .iter()
            .map(|t| controls::button_width(t.value.width(), f32::MAX))
            .collect();
        let layout = layout(&controls, &text, &widths, 396., 0., 0.);
        for (i, c) in controls.iter().enumerate().filter(|(_, c)| {
            matches!(
                c.binding,
                Some("DownloaderMaxActive" | "DownloaderSpeedLimit")
            )
        }) {
            let slot = &layout.slots[i];
            let name = make(c, slot.rect[2] - slot.rect[0]).name;
            assert!(name.width() <= name.max_width(), "{lang:?} {}", c.id);
        }
        let first = controls.iter().position(|c| c.id == "dl.all").unwrap();
        let slots = &layout.slots[first..first + 3];
        eprintln!(
            "{lang:?}: {:?}, one row: {}",
            &widths[first..first + 3],
            slots[0].hit[1] == slots[1].hit[1]
        );
        for (slot, c) in slots.iter().zip(&controls[first..]) {
            let t = make(c, slot.rect[2] - slot.rect[0]);
            assert!(slot.visible && slot.hit[0] >= 0. && slot.hit[2] <= 396.);
            assert!(t.value.width() <= t.value.max_width(), "{lang:?} {}", c.id);
        }
        assert_eq!(slots[1].hit[1], slots[2].hit[1]);
        assert!(slots[1].hit[2] < slots[2].hit[0]);
        if lang == Lang::De || widths[first..first + 3].iter().sum::<f32>() <= 348. {
            assert_eq!(slots[0].hit[1], slots[1].hit[1]);
        }
        assert!(slots[0].hit[3] < slots[1].hit[1] || slots[0].hit[2] < slots[1].hit[0]);
    }
}

#[test]
fn select_all_skips_submitted_files_in_both_directions() {
    let (settings, mut model) = preview(3);
    let rows = model.preview.as_mut().unwrap();
    rows[0].checked = true;
    rows[1].submitted = true;
    rows[2].failed = true;
    let mut controls = model.build(&settings);
    for checked in [true, false] {
        model.toggle_all(&mut controls);
        let rows = model.preview.as_ref().unwrap();
        assert_eq!(
            [rows[0].checked, rows[1].checked, rows[2].checked],
            [checked, false, checked]
        );
        assert!(rows[1].submitted && rows[2].failed);
        for c in &controls {
            match c.id.as_str() {
                "dl.check.0" | "dl.check.2" => assert_eq!(c.value(), checked),
                "dl.check.1" => assert!(!c.enabled && matches!(c.kind, Kind::Toggle(false))),
                "dl.apply" => assert_eq!(c.enabled, checked),
                _ => {}
            }
        }
    }
    for checked in [true, false] {
        model.set_checked(&mut controls, 2, checked);
        assert_eq!(model.preview.as_ref().unwrap()[2].checked, checked);
        assert_eq!(
            controls
                .iter()
                .find(|c| c.id == "dl.apply")
                .unwrap()
                .enabled,
            checked
        );
    }
}

#[test]
fn preview_shapes_names_as_they_enter_the_viewport() {
    let (settings, mut model) = preview(80);
    let engine = TextEngine::new().unwrap();
    let mut page = PageState {
        controls: model.build(&settings),
        text: Vec::new(),
        layout: controls::PageLayout::default(),
        scroll: Scroll::default(),
    };
    model.prepare(&mut page, &engine, 396., 0.).unwrap();
    page.layout = layout(&page.controls, &page.text, &[], 396., 0., 0.);
    page.scroll.layout(page.layout.height, 734.);
    let first = page
        .controls
        .iter()
        .position(|c| c.id == "dl.check.0")
        .unwrap();
    let last = first + 79;
    let spoken = page.controls[last].data().name;
    assert_eq!(spoken, "Sample-79.pdf");
    model.prepare_visible(&mut page, &engine, 0.).unwrap();
    assert!(!model.pending[first] && model.pending[last]);
    page.scroll.jump(page.scroll.max);
    model.prepare_visible(&mut page, &engine, 0.).unwrap();
    assert!(!model.pending[last] && model.pending[first + 40]);
    let expected = advanced_page::prepare_text(&engine, &page.controls[last], 396., 0.).unwrap();
    assert_eq!(page.text[last].name.width(), expected.name.width());
    for (width, level, lang) in [(580., 0., "de"), (396., 2., "zh-Hans")] {
        let mut settings = settings.clone();
        settings.set_string("Language", lang);
        language::initialize(&settings);
        model.rebuild(&mut page.controls, &settings, None);
        page.text.clear();
        model.prepare(&mut page, &engine, width, level).unwrap();
        page.layout = layout(&page.controls, &page.text, &[], width, level, 0.);
        page.scroll.layout(page.layout.height, 300.);
        page.scroll.jump(page.layout.slots[first + 40].rect[3] + 2.);
        model.prepare_visible(&mut page, &engine, level).unwrap();
        assert!(model.pending[first] && model.pending[last]);
        for i in first + 40..=first + 43 {
            assert!(!model.pending[i]);
            let expected =
                advanced_page::prepare_text(&engine, &page.controls[i], width, level).unwrap();
            assert_eq!(page.text[i].name.width(), expected.name.width());
            assert_eq!(page.text[i].name.max_width(), expected.name.max_width());
        }
        assert_eq!(page.controls[last].data().name, spoken);
    }
}

#[test]
#[ignore = "Offscreen timing of a large download preview"]
fn time_download_preview() {
    let (settings, mut model) = preview(2000);
    let engine = TextEngine::new().unwrap();
    let mut page = PageState {
        controls: Vec::new(),
        text: Vec::new(),
        layout: controls::PageLayout::default(),
        scroll: Scroll::default(),
    };
    let start = Instant::now();
    model.rebuild(&mut page.controls, &settings, None);
    Binding::default().load(&mut page.controls, &settings);
    model.prepare(&mut page, &engine, 396., 0.).unwrap();
    let widths: Vec<_> = page
        .text
        .iter()
        .map(|t| controls::button_width(t.value.width(), f32::MAX))
        .collect();
    page.layout = layout(&page.controls, &page.text, &widths, 396., 0., 0.);
    for (i, slot) in page.layout.slots.iter().enumerate() {
        let w = slot.rect[2] - slot.rect[0];
        if slot.visible && page.text[i].width != w {
            page.text[i] = advanced_page::prepare_text(&engine, &page.controls[i], w, 0.).unwrap();
        }
    }
    page.scroll.layout(page.layout.height, 734.);
    model.prepare_visible(&mut page, &engine, 0.).unwrap();
    let first = start.elapsed();
    let row = page
        .controls
        .iter()
        .position(|c| c.id == "dl.check.3")
        .unwrap();
    let start = Instant::now();
    page.controls[row].key(controls::Key::Space, 0);
    let checked = page.controls[row].value().as_bool().unwrap();
    model.set_checked(&mut page.controls, 3, checked);
    model.prepare_visible(&mut page, &engine, 0.).unwrap();
    eprintln!("first: {first:?}, check: {:?}", start.elapsed());
    assert!(model.preview.unwrap()[3].checked);
    assert!(
        page.controls
            .iter()
            .find(|c| c.id == "dl.apply")
            .unwrap()
            .enabled
    );
}

#[test]
fn browser_site_selects_without_saving_or_losing_a_draft() {
    let mut model = Model::default();
    let mut rules = Rules::default();
    assert_eq!(
        model.select_site("portal.test".into(), &rules).as_deref(),
        Some("dl.pick")
    );
    assert!(rules.entries().is_empty());
    assert!(model.select_site("other.test".into(), &rules).is_none());
    assert_eq!(model.host.as_deref(), Some("portal.test"));
    rules
        .add(Rule::new("portal.test", vec![r"D:\one".into()], true).unwrap())
        .unwrap();
    assert_eq!(
        model.select_site("portal.test".into(), &rules).as_deref(),
        Some("dl.add.0")
    );
    assert_eq!(model.expanded.as_deref(), Some("portal.test"));
}

#[test]
fn incomplete_or_invalid_drafts_never_become_settings() {
    let root = oriel_core::test_root::TestDir::new("downloads", "site");
    let folder = root.path().to_owned();
    assert!(draft("portal.test", None).is_err());
    assert!(draft("not valid", Some(folder.clone())).is_err());
    let rule = draft("PORTAL.test", Some(folder)).unwrap();
    assert_eq!(rule.host(), "portal.test");
    assert!(rule.enabled());
    assert_eq!(rule.folders().len(), 1);
    let mut settings = Settings::default();
    settings.set_bool(ENABLED, false);
    let store = oriel_core::settings::SettingsStore::new(&settings, root.path().join("prefs.json"));
    let (tx, rx) = std::sync::mpsc::channel();
    store.on_change(move |record| tx.send(record).unwrap());
    store.add_download_site(rule.clone()).unwrap();
    let change = rx.try_recv().unwrap();
    assert_eq!(change.keys.len(), 2);
    assert_eq!(change.get(ENABLED), Some(true.into()));
    assert!(change.get(RULES).is_some());
    assert!(rx.try_recv().is_err());
    store.set(ENABLED, false.into()).unwrap();
    let rules = store.snapshot().download_rules();
    rx.try_recv().unwrap();
    store.toggle_download_site("portal.test").unwrap();
    assert_eq!(rx.try_recv().unwrap().get(ENABLED), Some(true.into()));
    assert!(rx.try_recv().is_err());
    assert!(store.snapshot().download_rules().entries()[0].enabled());
    store.toggle_download_site("portal.test").unwrap();
    assert!(!store.snapshot().download_rules().entries()[0].enabled());
    store.set(ENABLED, false.into()).unwrap();
    assert!(store.add_download_site(rule).is_err());
    assert_eq!(store.snapshot().get_bool(ENABLED), Some(false));
    store
        .add_download_site(draft("another.test", Some(root.path().into())).unwrap())
        .unwrap();
    assert_eq!(store.snapshot().get_bool(ENABLED), Some(true));
    store.toggle_download_site("another.test").unwrap();
    store.set(ENABLED, false.into()).unwrap();
    while rx.try_recv().is_ok() {}
    store.toggle_download_site("portal.test").unwrap();
    assert_eq!(rx.try_recv().unwrap().keys.len(), 2);
    assert!(rx.try_recv().is_err());
    let updated = store.snapshot().download_rules();
    assert!(updated.entries()[0].enabled());
    assert!(!updated.entries()[1].enabled());
    store.close().unwrap();
    settings.set_string(RULES, &rules.to_json());
    let controls = Model::default().build(&settings);
    let site = controls.iter().find(|c| c.id == "dl.site.0").unwrap();
    assert!(site.enabled && matches!(site.kind, Kind::Toggle(false)));
}

#[test]
fn order_is_preserved_and_duplicates_do_not_add_another_target() {
    let first = PathBuf::from(r"D:\one");
    let second = PathBuf::from(r"D:\two");
    let rule = Rule::new(
        "images.test",
        vec![first.clone(), second.clone(), first.clone()],
        false,
    )
    .unwrap();
    let mut rules = Rules::default();
    rules.add(rule).unwrap();
    let updated = edit(&rules, 0, Edit::Up, 1).unwrap();
    assert_eq!(updated.entries()[0].folders(), [second, first]);
    assert!(!updated.entries()[0].enabled());
    assert!(edit(&updated, 0, Edit::Up, 0).is_none());
    assert!(edit(&updated, 0, Edit::Delete, 0)
        .unwrap()
        .entries()
        .is_empty());
}

#[test]
fn rebuild_follows_ids_instead_of_row_numbers() {
    let before = vec![button("dl.pick", "pick"), button("dl.cancel", "cancel")];
    let after = vec![
        button("dl.error", "error"),
        button("dl.pick", "pick"),
        button("dl.cancel", "cancel"),
    ];
    let mut focus = Focus::Control(0);
    let mut pressed = Some(Target::Control(1));
    remap(&before, &after, &mut focus, &mut pressed);
    assert!(matches!(focus, Focus::Control(1)));
    assert_eq!(pressed, Some(Target::Control(2)));
    remap(&after, &after[..1], &mut focus, &mut pressed);
    assert!(matches!(focus, Focus::Nav));
    assert!(pressed.is_none());
}

#[test]
fn inline_values_are_keyboard_targets_even_when_sorting_is_off() {
    let mut rules = Rules::default();
    rules
        .add(Rule::new("portal.test", vec![r"D:\One".into()], false).unwrap())
        .unwrap();
    let mut settings = Settings::default();
    settings.set_string(RULES, &rules.to_json());
    settings.set_bool(ENABLED, false);
    let model = Model {
        expanded: Some("portal.test".into()),
        ..Default::default()
    };
    let mut controls = model.build(&settings);
    for (id, value) in [("dl.path.0.0", r"D:\One"), ("dl.name.0", "portal.test")] {
        let c = controls.iter_mut().find(|c| c.id == id).unwrap();
        assert!(c.focusable(), "{id}");
        assert!(c
            .data()
            .name
            .contains(language::strings().t(Key::Settings_KeysEdit)));
        assert!(c.data().name.contains(value));
        assert!(c.key(controls::Key::Enter, 0));
    }
}

#[test]
fn site_buttons_name_their_objects() {
    let mut controls = Vec::new();
    let rule = Rule::new(
        "portal.test",
        vec![r"D:\One".into(), r"E:\Two".into()],
        true,
    )
    .unwrap();
    Model {
        expanded: Some("portal.test".into()),
        ..Default::default()
    }
    .site(&mut controls, 0, &rule, true);
    for id in [
        "dl.expand.0",
        "dl.delete.0",
        "dl.up.0.1",
        "dl.down.0.0",
        "dl.remove.0.1",
    ] {
        let c = controls.iter().find(|c| c.id == id).unwrap();
        let name = c.data().name;
        assert!(name.contains("portal.test"), "{id}");
        if id.ends_with(".1") {
            assert!(name.contains(r"E:\Two"));
        }
        if !id.starts_with("dl.delete") && !id.starts_with("dl.remove") {
            assert!(c.button_icon.is_some());
        }
    }
}

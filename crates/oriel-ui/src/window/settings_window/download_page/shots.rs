use super::*;
use oriel_downloads::{Destination, FileId, Snapshot};
use oriel_render::{Frame, Gfx, TextEngine};

fn transfers(engine: &TextEngine, state: &str, frame: &Frame<'_>) {
    use crate::window::downloads::direct::Row;
    use oriel_downloader::{Failure, Phase as Stage};
    let mut panel = crate::pane::progress::Panel::default();
    panel.area = [0., -240., 432., 336.];
    let mut rows = Vec::new();
    let mut add = |phase, name: &str, total| {
        rows.push(Row {
            id: rows.len() as u64 + 1,
            name: name.into(),
            phase,
            form: false,
            pending_copy: false,
            bytes: 312 * 1_048_576,
            total,
            speed: 8.4 * 1_048_576.,
            folder: r"D:\Inbox".into(),
            backend: "OrielFolder".into(),
            capabilities: oriel_downloader::Backend::capabilities(
                &oriel_downloader::BuiltIn::default(),
            ),
            backend_wait: None,
            handoff_receipt: false,
            action_pending: false,
            file_not_found: false,
            from_last_run: false,
            adopted: None,
            browser_file: None,
        });
    };
    let size = Some(496 * 1_048_576);
    if state == "copy" {
        add(Stage::Complete, "Atlas.pdf", size);
        let mut feed = downloads::Feed {
            tasks: vec![sample(Phase::Copying)],
            ..Default::default()
        };
        feed.index();
        panel.update_downloads(Arc::new(feed), true);
    } else {
        if state != "expanded" {
            add(Stage::Downloading, "Atlas.pdf", size);
            add(Stage::Downloading, "Archive.zip", None);
            add(Stage::Paused, "Map.png", size);
            add(Stage::Failed(Failure::Expired), "Sample.mp4", size);
        }
        if state != "active" {
            add(Stage::Failed(Failure::DiskFull), "Photos.zip", size);
            for n in 1..=6 {
                add(Stage::Queued, &format!("Sample-{n}.pdf"), None);
            }
        }
    }
    panel.transfers(Arc::new(rows), true);
    if state == "expanded" {
        panel.toggle_queue();
    } else if state == "queue" {
        panel.wheel(-500.);
    }
    panel.prepare(engine, language::strings()).unwrap();
    panel.draw(frame, 0.53);
}

/// As if the mouse had been on the last folder icon for a while.
fn show_folder_tip(panel: &mut crate::pane::progress::Panel) {
    let name = language::strings().t(Key::Label_OpenContainingFolder);
    let icon = panel
        .download_parts()
        .iter()
        .rfind(|part| part.name == name);
    let hit = icon.and_then(|part| part.hit);
    panel.point_at(hit);
    panel.show_tip();
}

fn external_transfers(engine: &TextEngine, waiting: bool, frame: &Frame<'_>) {
    use crate::{pane::progress::Panel, window::downloads::direct::Row};
    use oriel_downloader::{Backend, BuiltIn, Failure, Idm, Phase};

    let row = |id, name: &str, backend: &str, phase| Row {
        id,
        name: name.into(),
        folder: r"D:\Inbox".into(),
        phase,
        form: false,
        pending_copy: false,
        bytes: 312 * 1_048_576,
        total: Some(496 * 1_048_576),
        speed: 8.4 * 1_048_576.,
        backend: backend.into(),
        capabilities: if backend == "IDM" {
            Idm::new(r"D:\Apps\Manager.exe".into(), false)
                .unwrap()
                .capabilities()
        } else {
            BuiltIn::default().capabilities()
        },
        backend_wait: None,
        handoff_receipt: false,
        action_pending: false,
        file_not_found: false,
        from_last_run: false,
        adopted: None,
        browser_file: None,
    };
    let handed_off = Phase::HandedOff {
        likely_complete: false,
    };
    let rows = if waiting {
        let mut failed = row(1, "Sample.pdf", "Mister DM", Phase::RetryAt(30));
        failed.backend_wait = Some(Failure::ExternalUnavailable);
        let mut missing = row(2, "Map.zip", "IDM", handed_off);
        missing.file_not_found = true;
        vec![
            failed,
            missing,
            row(
                3,
                "Photo.jpg",
                "IDM",
                Phase::Failed(Failure::ExternalUncertain),
            ),
        ]
    } else {
        let mut receipt = row(2, "Map.zip", "IDM", handed_off);
        receipt.handoff_receipt = true;
        vec![
            row(1, "Sample.pdf", "Mister DM", Phase::Downloading),
            receipt,
            row(
                3,
                "Photo.jpg",
                "IDM",
                Phase::HandedOff {
                    likely_complete: true,
                },
            ),
        ]
    };
    let mut panel = Panel::default();
    panel.area = [0., -140., 324., 310.];
    panel.update_downloads(Default::default(), true);
    panel.transfers(Arc::new(rows), true);
    panel.prepare(engine, language::strings()).unwrap();
    if !waiting {
        show_folder_tip(&mut panel);
        panel.prepare(engine, language::strings()).unwrap();
    }
    panel.draw(frame, 0.53);
}

fn sample(phase: Phase) -> Snapshot {
    let dest = |folder: &str, phase| Destination {
        folder: folder.into(),
        phase,
        issue: (phase == Phase::Failed).then_some(oriel_downloads::Issue::NoSpace),
        path: None,
        marked: Some(true),
        bytes: 63,
        sampled: Instant::now(),
    };
    let undo = phase == Phase::Returned;
    Snapshot {
        id: FileId {
            volume: 1,
            number: [1; 16],
        },
        name: "Atlas.pdf".into(),
        original: r"D:\Inbox\Atlas.pdf".into(),
        size: 100,
        targets: vec![
            dest(
                r"D:\Atlas",
                if undo { Phase::Returned } else { Phase::Done },
            ),
            oriel_downloads::Destination {
                marked: if phase == Phase::Done {
                    Some(false)
                } else {
                    None
                },
                ..dest(r"E:\Backup", if undo { Phase::Recycled } else { phase })
            },
        ],
        moved: true,
        retained: None,
        restore: undo.then(|| dest(r"D:\Inbox", Phase::Done)),
        finished: undo || phase == Phase::Done,
    }
}

fn page(engine: &TextEngine, width: f32, state: &str, frame: &Frame<'_>) {
    let palette = crate::theme::palette();
    let s = language::strings();
    let mut settings = Settings::default();
    let mut model = Model::default();
    if let Some(sample) = state.strip_prefix("external-") {
        model.program = program::Model::review_sample(sample);
        settings.set_bool(KEY_DOWNLOAD_TAKEOVER, true);
    } else if let Some(sample) = state.strip_prefix("browser-") {
        match sample {
            "takeover-off" => model.browsers.sample("collapsed"),
            "takeover-on" => {
                model.browsers.sample("connected");
                settings.set_bool(KEY_DOWNLOAD_TAKEOVER, true);
            }
            "takeover-setup" => {
                model.browsers.sample("expanded");
                settings.set_bool(KEY_DOWNLOAD_TAKEOVER, true);
            }
            "excluded" => {
                model.browsers.sample("connected");
                settings.set_bool(KEY_DOWNLOAD_TAKEOVER, true);
                settings.set_string(
                    "DownloadTakeoverExcludedJson",
                    r#"["portal.test","files.images.test"]"#,
                );
            }
            _ => model.browsers.sample(sample),
        }
    } else if state != "empty" {
        let mut rules = Rules::default();
        rules
            .add(
                Rule::new(
                    "portal.test",
                    vec![r"D:\Atlas".into(), r"E:\Backup".into()],
                    true,
                )
                .unwrap(),
            )
            .unwrap();
        rules
            .add(Rule::new("images.test", vec![r"D:\Photos".into()], true).unwrap())
            .unwrap();
        settings.set_string(RULES, &rules.to_json());
        settings.set_bool(ENABLED, state != "off");
        model.expanded = Some("portal.test".into());
    }
    if state == "preview" {
        model.expanded = None;
        let rule = settings.download_rules().entries()[0].clone();
        model.preview = Some(
            ["Atlas.pdf", "Map.pdf"]
                .into_iter()
                .enumerate()
                .map(|(i, name)| Choice {
                    item: Download {
                        path: PathBuf::from(r"D:\Inbox").join(name),
                        id: FileId {
                            volume: 1,
                            number: [i as u8; 16],
                        },
                        size: 100,
                        modified: 0,
                        site: rule.host().into(),
                        rule: rule.clone(),
                        marked: true,
                    },
                    checked: i == 0,
                    submitted: false,
                    failed: i == 1,
                })
                .collect(),
        );
    }
    if state == "error" {
        model.status = Some(Key::Downloads_Missing);
    }
    if matches!(state, "editing" | "invalid") {
        model.start(&settings.download_rules().entries()[0], Some(0));
        if state == "invalid" {
            model.inline_text(r"D:\Missing");
            model.failed(Key::Downloads_Absent);
        }
    }
    let mut controls = model.build(&settings);
    Binding::default().load(&mut controls, &settings);
    let w = width - 244.;
    let make = |c: &Control, w| advanced_page::prepare_text(engine, c, w, 0.).unwrap();
    let mut text: Vec<_> = controls.iter().map(|c| make(c, w)).collect();
    let widths: Vec<_> = text
        .iter()
        .map(|t| controls::button_width(t.value.width(), f32::MAX))
        .collect();
    let mut layout = layout(&controls, &text, &widths, w, 0., 0.);
    for (i, slot) in layout.slots.iter().enumerate() {
        text[i] = make(&controls[i], slot.rect[2] - slot.rect[0]);
    }
    layout = super::layout(&controls, &text, &widths, w, 0., 0.);
    if let Some(sample) = state.strip_prefix("browser-takeover-") {
        let toggle = controls.iter().position(|c| c.id == "dl.takeover").unwrap();
        assert!(matches!(controls[toggle].kind, Kind::Toggle(on) if on == (sample != "off")));
        assert_eq!(controls[toggle - 1].id, "dl.browsers");
        assert!(text[toggle].name.width() <= text[toggle].name.max_width());
        let instruction = controls.iter().position(|c| c.id == "dl.browserAccess");
        assert_eq!(instruction.is_some(), sample == "setup");
        if let Some(i) = instruction {
            let name = &text[i].name;
            // DirectWrite's total width includes the invisible spaces at wrapped line ends.
            assert!(name.bounds()[2] <= name.max_width() + 0.5);
            let last = controls[i].name.encode_utf16().count() - 1;
            assert!(!name.selection_rects(last, 1).is_empty());
            assert!(text[i].name.height() <= layout.slots[i].rect[3] - layout.slots[i].rect[1]);
            assert!(layout.slots[i].rect[3] + 126. <= 1450.);
        }
    }
    if state == "preview" {
        let first = controls.iter().position(|c| c.id == "dl.all").unwrap();
        for i in first..first + 3 {
            assert!(
                text[i].value.width() <= text[i].value.max_width(),
                "{}: {:?}",
                controls[i].id,
                &widths[first..first + 3]
            );
        }
    }
    let title = engine
        .layout_sized(
            &s.t(Key::KnownFolder_Downloads)
                .encode_utf16()
                .collect::<Vec<_>>(),
            w,
            46.,
            TextStyle::Strong,
            false,
            Some(22.),
        )
        .unwrap();
    frame.text_layout(
        &title,
        [220., 58., width - 24., 106.],
        palette.text_primary.rgb,
        1.,
    );
    let height = if state.starts_with("browser-takeover-") {
        1450.
    } else if state.starts_with("browser-") {
        1300.
    } else {
        860.
    };
    frame.line([200., 0.], [200., height], palette.border_subtle);
    let mut y = 58.;
    for row in NAV_ROWS {
        let (key, glyph, selected) = match row {
            NavRow::Page(id) => (id.title(), Some(id.glyph()), id == Page::Downloads),
            NavRow::Header(k) => (k, None, false),
            NavRow::Separator => {
                y += row.height(0.);
                continue;
            }
        };
        let (bg, fg) = controls::nav_colors(palette, selected, false);
        if selected {
            frame.rounded_fill([8., y, 192., y + 32.], 4., bg);
        }
        if let Some(icon) = glyph {
            let icon = engine
                .layout(&[icon], 24., 32., TextStyle::Icon, false)
                .unwrap();
            frame.text_layout(
                &icon,
                controls::nav_text_rect([18., y, 42., y + 32.], icon.bounds()),
                fg,
                1.,
            );
        }
        let label = engine
            .layout(
                &s.t(key).encode_utf16().collect::<Vec<_>>(),
                148.,
                32.,
                TextStyle::Name,
                false,
            )
            .unwrap();
        frame.text_layout(
            &label,
            controls::nav_text_rect(
                [if glyph.is_some() { 50. } else { 16. }, y, 192., y + 32.],
                label.bounds(),
            ),
            fg,
            1.,
        );
        y += row.height(0.);
    }
    let shift = |[l, t, r, b]: [f32; 4]| [l + 220., t + 126., r + 220., b + 126.];
    for card in layout.cards.iter().filter(|c| c.grouped) {
        frame.rounded_fill(
            shift(card.rect),
            crate::theme::metrics::CARD_RADIUS,
            palette.card,
        );
        frame.rounded_outline(
            shift(card.rect),
            crate::theme::metrics::CARD_RADIUS,
            1.,
            palette.border_subtle,
        );
    }
    for line in &layout.dividers {
        frame.fill(shift(*line), palette.border_subtle);
    }
    for (i, slot) in layout
        .slots
        .iter()
        .enumerate()
        .filter(|(_, slot)| slot.visible)
    {
        text[i].draw_row(
            frame,
            &controls[i],
            shift(slot.rect),
            &palette,
            Visual {
                focused: editable(&controls[i].id),
                ..Default::default()
            },
            slot.style,
            [0., height],
        );
        // Native child EDIT pixels aren't part of the in-memory D2D surface.
        if let Kind::TextBox(edit) = &controls[i].kind {
            assert!(slot.hit[2] - slot.hit[0] >= 60.);
            let editing = editable(&controls[i].id);
            if editing {
                for pair in layout.slots[i..i + 5].windows(2) {
                    assert!(pair[0].hit[2] < pair[1].hit[0]);
                }
            }
            let outer = controls::control_box_rect(&controls[i], shift(slot.rect));
            let r = controls::edit_content_rect(outer, 20.);
            let value = engine
                .layout(
                    &edit.text.encode_utf16().collect::<Vec<_>>(),
                    r[2] - r[0],
                    20.,
                    TextStyle::Name,
                    false,
                )
                .unwrap();
            let ink = if edit.invalid || !editing {
                palette.text_primary
            } else {
                frame.fill([r[0], r[1], r[0] + value.width(), r[3]], palette.accent);
                palette.on_accent
            };
            frame.text_layout(
                &value,
                controls::nav_text_rect(r, value.bounds()),
                ink.rgb,
                1.,
            );
        }
    }
}

#[test]
#[ignore = "Writes the requested offscreen review set to the specified output directory"]
fn download_review_images() {
    let dir = PathBuf::from(std::env::var_os("ORIEL_DOWNLOAD_SHOTS").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let engine = TextEngine::new().unwrap();
    let preview_only = std::env::var_os("ORIEL_DOWNLOAD_PREVIEW_ONLY").is_some();
    let takeover_only = std::env::var_os("ORIEL_TAKEOVER_SHOTS").is_some();
    let external_only = std::env::var_os("ORIEL_EXTERNAL_DOWNLOADER_SHOTS").is_some();
    for dpi in [96u32, 144] {
        if (preview_only && dpi != 144) || (takeover_only && dpi != 96) {
            continue;
        }
        // SAFETY: only draw_in_memory binds this software target. There is no HWND.
        let gfx = unsafe { Gfx::new_quick_look(HWND::default(), dpi) }.unwrap();
        for lang in ["zh-Hans", "de"] {
            let mut settings = Settings::default();
            settings.set_string("Language", lang);
            language::initialize(&settings);
            let themes: &[_] = if takeover_only {
                &["light", "dark"]
            } else if dpi == 144 {
                &["light"]
            } else {
                &["dark"]
            };
            for &theme in themes {
                let palette = if theme == "dark" {
                    crate::theme::Palette::dark(None)
                } else {
                    crate::theme::Palette::light(None)
                };
                crate::theme::apply(palette, 1);
                let render = |label: &str, w, h, draw: &dyn Fn(&Frame<'_>)| {
                    let (w, h) = (w * dpi / 96, h * dpi / 96);
                    let pixels = gfx
                        .draw_in_memory([w, h], |frame| {
                            frame.fill([0., 0., 1200., 1450.], palette.bg_mica);
                            draw(frame);
                        })
                        .unwrap();
                    let path = dir.join(format!("{lang}-{theme}-{dpi}-{label}-{w}x{h}.bgra"));
                    std::fs::write(path, pixels).unwrap();
                };
                if external_only {
                    for state in [
                        "built-in",
                        "command",
                        "connected",
                        "wrong-secret",
                        "missing",
                    ] {
                        render(state, 640, 860, &|f| {
                            page(&engine, 640., &format!("external-{state}"), f)
                        });
                    }
                    render("panel-handoff", 324, 310, &|f| {
                        external_transfers(&engine, false, f)
                    });
                    render("panel-waiting", 324, 310, &|f| {
                        external_transfers(&engine, true, f)
                    });
                    continue;
                }
                if takeover_only {
                    for state in ["takeover-off", "takeover-on", "takeover-setup"] {
                        render(state, 640, 1450, &|f| {
                            page(&engine, 640., &format!("browser-{state}"), f);
                        });
                    }
                    continue;
                }
                if std::env::var_os("ORIEL_DOWNLOADER_SHOTS").is_some() {
                    for state in ["active", "queue", "expanded", "copy"] {
                        render(state, 432, 336, &|f| transfers(&engine, state, f));
                    }
                    render("settings", 640, 860, &|f| page(&engine, 640., "empty", f));
                    continue;
                }
                if std::env::var_os("ORIEL_INLINE_SHOTS").is_some() {
                    for state in ["editing", "invalid"] {
                        render(state, 640, 860, &|f| page(&engine, 640., state, f));
                    }
                    continue;
                }
                if std::env::var_os("ORIEL_BROWSER_SHOTS").is_some() {
                    render("off", 640, 860, &|f| page(&engine, 640., "off", f));
                    for state in [
                        "collapsed",
                        "expanded",
                        "connected",
                        "excluded",
                        "failure",
                        "removed",
                    ] {
                        render(state, 640, 1300, &|f| {
                            page(&engine, 640., &format!("browser-{state}"), f)
                        });
                    }
                    continue;
                }
                if preview_only {
                    render("preview", 640, 860, &|f| page(&engine, 640., "preview", f));
                    continue;
                }
                for state in ["empty", "rules", "error", "preview"] {
                    render(state, 640, 860, &|f| page(&engine, 640., state, f));
                }
                for phase in [
                    Phase::Copying,
                    Phase::Offline,
                    Phase::Failed,
                    Phase::Done,
                    Phase::Returned,
                    Phase::Waiting,
                ] {
                    let mut panel = crate::pane::progress::Panel::default();
                    panel.area = [0., 0., 432., 362.];
                    let mut feed = downloads::Feed {
                        tasks: vec![sample(phase)],
                        ..Default::default()
                    };
                    let mixed = phase == Phase::Waiting;
                    if mixed {
                        panel.area = [0., -340., 432., 492.];
                        feed.tasks = vec![
                            sample(Phase::Done),
                            sample(Phase::Offline),
                            sample(Phase::Copying),
                        ];
                        for (i, task) in feed.tasks.iter_mut().enumerate() {
                            task.id.number = [i as u8; 16];
                            task.name = ["Map.pdf", "Photo.jpg", "Atlas.pdf"][i].into();
                            if i == 2 {
                                let mut third = task.targets[1].clone();
                                third.folder = r"F:\Archive".into();
                                third.phase = Phase::Waiting;
                                task.targets.push(third);
                            } else {
                                task.targets.remove(0);
                            }
                        }
                    }
                    feed.index();
                    panel.update_downloads(Arc::new(feed), true);
                    panel.prepare(&engine, language::strings()).unwrap();
                    if mixed {
                        render("mixed", 432, 500, &|f| panel.draw(f, 0.));
                    } else {
                        render(&format!("{phase:?}"), 432, 378, &|f| panel.draw(f, 0.));
                    }
                }
            }
        }
        gfx.shutdown();
    }
}

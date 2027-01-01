use super::*;

static PROCESS_MODEL_TEST: Mutex<()> = Mutex::new(());

#[test]
fn busy_lease_release_never_clears_a_later_job() {
    let mut m = Model::default();
    let first = m.begin().unwrap();
    assert!(m.begin().is_none());
    m.release(first);
    let second = m.begin().unwrap();
    m.release(first);
    assert_eq!(m.current, Some(second));
    m.release(second);
    assert!(m.current.is_none());
}
#[test]
fn backup_controls_follow_busy_state_and_localized_results() {
    let _serial = PROCESS_MODEL_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let mut controls = vec![
        crate::controls::Control::new(
            "general.backupExport",
            "Export",
            crate::controls::Kind::Button(crate::controls::ButtonStyle::Normal),
        ),
        crate::controls::Control::new(
            "general.backupImport",
            "Import",
            crate::controls::Kind::Button(crate::controls::ButtonStyle::Normal),
        ),
    ];
    // Exercise decoration using the real process model, then release this lease.
    let root = oriel_core::test_root::TestDir::new("imp051", "cancel");
    let store = SettingsStore::new(&Settings::default(), root.path().join("settings.json"));
    let job = Job::begin(1, store.clone(), Op::Import, false).unwrap();
    decorate(&mut controls);
    assert!(controls.iter().all(|c| !c.enabled));
    let plan = sample_plan();
    let preview = store.preview_import(&plan).unwrap();
    after_confirmation(job, PendingImport { plan, preview }, Ok(false));
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    assert_eq!(store.snapshot().get("Theme"), Some(json!("system")));
    store.close().unwrap();
    decorate(&mut controls);
    assert!(controls.iter().all(|c| c.enabled));
}

fn sample_plan() -> core::ImportPlan {
    let workspaces: Vec<_> = ["one", "two", "three"]
        .into_iter()
        .map(|id| {
            json!({"id":id, "name":id, "activeTabIndex":0,
                "tabs":[{"id":"tab","kind":"home","path":"","header":"example",
                    "viewMode":0,"iconSize":3}]})
        })
        .collect();
    let doc = json!({
        "format": "OrielFolder Configuration", "version": 1,
        "preferences": {
            "Theme": "dark", "Language": "system", "Tab1StartupPath": "D:\\private-example",
            "ListColumnWidth": 900, "ShowDeveloperMenu": true,
            "ShowHiddenFiles": true, "ConfirmDelete": false
        },
        "workspaces": workspaces
    });
    core::parse(doc.to_string().as_bytes()).unwrap()
}

#[test]
fn import_text_in_every_language_shows_only_changes_and_keeps_details() {
    let root = oriel_core::test_root::TestDir::new("imp051", "text");
    let store = SettingsStore::new(&Settings::default(), root.path().join("settings.json"));
    let plan = sample_plan();
    let mut old = plan.workspaces[0].clone();
    old.name = "Previous".into();
    store.named_workspaces().merge_imported(&[old]).unwrap();
    let preview = store.preview_import(&plan).unwrap();
    assert_eq!(preview.keys.len(), 5);
    assert_eq!((preview.added(), preview.updated()), (2, 1));
    let ImportAttempt::Applied(outcome) = store.import_confirmed(&plan, &preview).unwrap() else {
        panic!("unchanged preview");
    };
    let mut summary = Summary::new(Op::Import);
    summary.set_import_counts(&outcome.diff);
    summary.safety = Some("copy.json".into());
    assert_eq!(summary.workspaces, 3);
    let saved = oriel_core::named_workspaces::NamedWorkspaceStore::new(root.path());
    assert_eq!(saved.list().len(), 3);
    assert_eq!(saved.find_id("one").unwrap().name, "one");
    let repeat = store.preview_import(&plan).unwrap();
    let engine = oriel_render::TextEngine::new().unwrap();
    // SAFETY: pure software D2D DC render target in memory; no HWND or GPU device used.
    let gfx = unsafe { oriel_render::Gfx::new_quick_look(HWND::default(), 96) }.unwrap();
    let palette = crate::theme::palette();
    for lang in oriel_core::language::Lang::ALL {
        let s = crate::strings::for_language(lang);
        let (body, details) = dialogs::confirmation(s, &plan, &preview);
        assert_eq!(body, s.fmt(TextKey::Backup_ConfirmBody, &[&5, &2, &1]));
        assert!(!body.contains(s.t(TextKey::Settings_Theme)));
        assert!(details.contains(s.t(TextKey::Settings_Theme)));
        assert!(details.contains(s.t(TextKey::Settings_ShowHiddenFiles)));
        assert!(!details.contains(s.t(TextKey::Settings_Language)));
        assert!(details.contains("ShowDeveloperMenu") && details.contains("listColumnWidth"));
        for sensitive in ["private-example", "900", "500", "Tab1StartupPath", "dark"] {
            assert!(!body.contains(sensitive) && !details.contains(sensitive));
        }
        let (empty, empty_details) = dialogs::confirmation(s, &plan, &repeat);
        assert!(empty.contains(s.t(TextKey::Backup_NoChanges)));
        assert!(!empty.contains('{') && !empty_details.contains('{'));
        let mut short_preview = ImportPreview::default();
        short_preview.keys = vec!["Theme".into(), "UnlabelledSetting".into()];
        let (short_body, _) = dialogs::confirmation(s, &plan, &short_preview);
        assert!(
            short_body.contains(s.t(TextKey::Settings_Theme))
                && short_body.contains("UnlabelledSetting")
        );
        let done = summary.text_for(s);
        assert_eq!(
            done,
            s.fmt(TextKey::Backup_Imported, &[&5, &2, &1, &"copy.json"])
        );
        for field in ["5", "2", "1"] {
            assert!(body.contains(field));
            assert!(done.contains(field));
        }
        assert!(done.contains("copy.json") && !done.contains('{'));

        // Offscreen layout and pixel verification for confirmation text, settings status row, and toast.
        let controls = [
            crate::controls::Control::new(
                "general.backup",
                s.t(TextKey::Settings_Backup),
                crate::controls::Kind::Group,
            ),
            crate::controls::Control::new(
                "general.backupStatus",
                &done,
                crate::controls::Kind::Info {
                    warning: false,
                    closable: false,
                    closed: false,
                },
            ),
        ];
        let groups = [crate::controls::Card::new(0).row(crate::controls::CardRow::new(vec![1]))];
        let texts = controls
            .each_ref()
            .map(|c| crate::controls::ControlText::new(&engine, c, 520., 0.).unwrap());
        let layout =
            crate::controls::PageLayout::with_text(&controls, &groups, &[], &texts, 520., 0., 0.);
        assert!(layout.slots[1].rect[3] - layout.slots[1].rect[1] >= texts[1].name.height());

        let dialog_text = format!("{body}\n\n{details}\n\n{empty}");
        let dialog_wide: Vec<u16> = dialog_text.encode_utf16().collect();
        let dialog_layout = engine
            .layout_wrapped(&dialog_wide, 480., 360., 13., 16, false)
            .unwrap();
        assert!(dialog_layout.width() > 0. && dialog_layout.height() > 0.);

        let now = Instant::now();
        let mut toast = crate::pane::toast::Toast::default();
        toast.area = [0., 0., 640., 220.];
        toast.show(
            done.clone(),
            crate::pane::toast::ToastKind::Info,
            std::time::Duration::from_secs(3),
            now,
        );
        toast.finish_animation();
        toast.prepare(&engine).unwrap();

        let pixels = gfx
            .draw_in_memory([640, 260], |frame| {
                frame.rounded_fill([0., 0., 640., 260.], 0., palette.bg_mica);
                texts[1].draw_row(
                    frame,
                    &controls[1],
                    layout.slots[1].rect,
                    &palette,
                    crate::controls::Visual::default(),
                    layout.slots[1].style,
                    [0., 260.],
                );
                frame.text_layout(
                    &dialog_layout,
                    [16., 110., 496., 210.],
                    palette.text_primary.rgb,
                    1.,
                );
                toast.draw(frame, now);
            })
            .unwrap();
        let bg = [pixels[0], pixels[1], pixels[2]];
        let painted = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| [px[0], px[1], px[2]] != bg)
            .count();
        assert!(painted > 200, "offscreen render empty for {lang:?}");
    }
    gfx.shutdown();
    store.close().unwrap();
}

#[test]
fn apply_reconfirm_removes_unused_safety_copy_and_uses_write_time_counts() {
    let _serial = PROCESS_MODEL_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let root = oriel_core::test_root::TestDir::new("imp051", "apply-reconfirm");
    let import_path = root.path().join("incoming.json");
    let plan = sample_plan();
    let safety_doc = core::export_document(&Settings::default(), &[]);
    std::fs::write(&import_path, safety_doc.to_string()).unwrap();

    let store = SettingsStore::new(&Settings::default(), root.path().join("settings.json"));
    let stale_preview = store.preview_import(&plan).unwrap();
    assert_eq!(stale_preview.keys.len(), 5);

    // Simulate another window changing one of the target settings right before write.
    store.set("Theme", json!("dark")).unwrap();
    store.flush_current().unwrap();

    let safety_copies = || {
        std::fs::read_dir(root.path())
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("OrielFolder-before-import-")
            })
            .count()
    };

    let mut job = Job::begin(9999, store.clone(), Op::Import, false).unwrap();
    job.info.summary.path = import_path.clone();
    jobs::apply_now(
        job,
        &safety_doc,
        PendingImport {
            plan: plan.clone(),
            preview: stale_preview,
        },
    );
    assert_eq!(safety_copies(), 0);
    assert_eq!(store.named_workspaces().list().len(), 0);

    let fresh_preview = store.preview_import(&plan).unwrap();
    assert_eq!(fresh_preview.keys.len(), 4);
    let mut job = Job::begin(9999, store.clone(), Op::Import, false).unwrap();
    job.info.summary.path = import_path;
    jobs::apply_now(
        job,
        &safety_doc,
        PendingImport {
            plan,
            preview: fresh_preview,
        },
    );
    assert_eq!(safety_copies(), 1);
    let last = model().last.clone().unwrap();
    assert_eq!((last.prefs, last.added, last.updated), (4, 3, 0));
    store.close().unwrap();
}

use super::*;

fn sites() -> Rules {
    let mut rules = Rules::default();
    rules
        .add(
            Rule::new(
                "portal.test",
                vec![r"D:\Atlas".into(), r"D:\Backup".into()],
                false,
            )
            .unwrap(),
        )
        .unwrap();
    rules
        .add(Rule::new("images.test", vec![r"D:\Photos".into()], true).unwrap())
        .unwrap();
    rules
}

#[test]
fn replace_only_selected_folder_after_reordering_keeps_inflight_snapshot() {
    let rules = sites();
    let running = rules.entries()[0].clone();
    let replace =
        |input: &Rules, slot| edit(input, 0, Edit::Replace(r"D:\New".into()), slot).unwrap();
    let first = replace(&rules, 0);
    let second = replace(&rules, 1);
    let swapped = edit(&rules, 0, Edit::Down, 0).unwrap();
    let reordered = replace(&swapped, 1);
    for (result, a, b) in [
        (first, r"D:\New", r"D:\Backup"),
        (second, r"D:\Atlas", r"D:\New"),
        (reordered, r"D:\Backup", r"D:\New"),
    ] {
        assert_eq!(
            result.entries()[0].folders(),
            [PathBuf::from(a), PathBuf::from(b)]
        );
        assert!(!result.entries()[0].enabled());
        assert_eq!(result.entries()[1], rules.entries()[1]);
    }
    assert_eq!(
        running.folders(),
        [PathBuf::from(r"D:\Atlas"), PathBuf::from(r"D:\Backup")]
    );
    assert_eq!(Draft::new(&running, Some(0)).unwrap().index(&swapped), None);
}

#[test]
fn duplicate_cannot_collapse_targets_or_merge_websites() {
    let rules = sites();
    assert!(edit(&rules, 0, Edit::Replace(r"d:\BACKUP\".into()), 0).is_none());
    assert!(edit(&rules, 0, Edit::Replace(r"D:\Atlas".into()), 1).is_none());
    let existing = normalize_host(" www.IMAGES.test ").unwrap();
    assert_eq!(other_site(&rules, &existing, Some(0)), Some(1));
    assert_eq!(other_site(&rules, &existing, None), Some(1));
    assert_eq!(other_site(&rules, &existing, Some(1)), None);
    assert!(edit(&rules, 0, Edit::Rename(existing), 0).is_none());
    assert!(edit(&rules, 0, Edit::Rename("invalid".into()), 0).is_none());
    let renamed = edit(&rules, 0, Edit::Rename("www.NEW.test".into()), 0).unwrap();
    assert_eq!(renamed.entries()[0].host(), "new.test");
    assert!(!renamed.entries()[0].enabled());
    assert_eq!(renamed.entries()[0].folders(), rules.entries()[0].folders());
    assert_eq!(renamed.entries()[1], rules.entries()[1]);
}

#[test]
fn pasted_folder_is_normalized_and_checked_without_creating_it() {
    let root = oriel_core::test_root::TestDir::new("downloads", "inline");
    let input = format!("  \" {}\\\\ \"  ", root.path().display());
    assert_eq!(
        check_folder(&input).unwrap(),
        oriel_downloads::resolve_folder(root.path()).unwrap()
    );
    assert!(folder_path(r"%USERPROFILE%\\").is_ok_and(|p| p.is_absolute()));
    assert_eq!(folder_path(r"D:\\").unwrap(), PathBuf::from(r"D:\"));
    let missing = root.path().join("missing");
    assert!(matches!(
        check_folder(missing.to_str().unwrap()),
        Err(FolderError::Missing)
    ));
    assert!(!missing.exists());
    let file = root.path().join("sample");
    std::fs::write(&file, b"test").unwrap();
    assert!(matches!(
        check_folder(file.to_str().unwrap()),
        Err(FolderError::NotDirectory)
    ));
    assert!(matches!(
        check_folder(r"\\server.test\share"),
        Err(FolderError::Network)
    ));
    assert!(check_folder("").is_err());
    assert!(check_folder("relative").is_err());
    assert_eq!(folder_error(FolderError::Missing), Key::Downloads_Absent);
    assert_eq!(folder_error(FolderError::Network), Key::Downloads_Network);
    assert_eq!(
        folder_error(FolderError::NotDirectory),
        Key::Downloads_Folder
    );
    assert_eq!(
        folder_error(FolderError::Inaccessible),
        Key::Downloads_Folder
    );
}

#[test]
fn late_check_after_typing_escape_or_switch_is_ignored() {
    let rules = sites();
    let rule = &rules.entries()[0];
    let mut model = Model::default();
    model.start(rule, Some(0));
    let checking = model.revision;
    assert!(model.accepts(checking));
    model.inline_text(r"D:\Other");
    assert!(!model.accepts(checking));
    let next = model.revision;
    model.cancel();
    assert!(!model.accepts(next));
    assert!(matches!(
        model.value_control(0, rule, Some(0)).kind,
        Kind::Button(_)
    ));
    model.start(rule, Some(0));
    let again = model.revision;
    model.start(rule, Some(1));
    assert!(!model.accepts(again));
}

#[test]
fn blur_can_finish_in_another_row_but_reopening_supersedes_it() {
    let rule = sites().entries()[0].clone();
    let mut model = Model::default();
    model.start(&rule, Some(0));
    model.inline_text(r"D:\New");
    model.inline.as_mut().unwrap().blur = true;
    let first = model.revision;
    model.start(&rule, Some(1));
    let queued = &model.submitted[&first];
    let updated = queued
        .replace_in(&sites(), Edit::Replace(r"D:\New".into()))
        .unwrap();
    assert_eq!(updated.entries()[0].folders()[0], PathBuf::from(r"D:\New"));
    assert_eq!(model.inline.as_ref().unwrap().slot, Some(1));
    model.start(&rule, Some(0));
    assert!(!model.submitted.contains_key(&first));
}

#[test]
fn enter_keeps_invalid_text_blur_reverts_and_refresh_preserves_selection() {
    let rules = sites();
    let rule = &rules.entries()[0];
    let mut settings = Settings::default();
    settings.set_string(RULES, &rules.to_json());
    for slot in [Some(0), Some(1), None] {
        let mut model = Model {
            expanded: Some(rule.host().into()),
            ..Default::default()
        };
        model.start(rule, slot);
        assert!(model.select_inline());
        let mut controls = model.build(&settings);
        let id = value_id(0, slot);
        let index = controls.iter().position(|c| c.id == id).unwrap();
        let mut focus = Focus::Control(index);
        model.inline_text("invalid");
        model.history += 1;
        model.wrong.push(rule.folders()[0].clone());
        settings.set_bool(ENABLED, true);
        let mut reordered = Rules::default();
        reordered.add(rules.entries()[1].clone()).unwrap();
        reordered.add(rule.clone()).unwrap();
        settings.set_string(RULES, &reordered.to_json());
        model.failed(Key::Downloads_Absent);
        model.rebuild(&mut controls, &settings, Some((&mut focus, &mut None)));
        let Focus::Control(i) = focus else {
            panic!("editor lost focus")
        };
        assert_eq!(controls[i].id, value_id(1, slot));
        assert!(
            matches!(&controls[i].kind, Kind::TextBox(t) if t.text == "invalid" && t.invalid && t.fill_slot)
        );
        assert_eq!(
            controls[i + if slot.is_some() { 5 } else { 4 }].id,
            "dl.inlineError"
        );
        assert!(!model.select_inline());
        model.inline.as_mut().unwrap().blur = true;
        model.failed(Key::Downloads_Absent);
        assert!(model.inline.is_none());
        assert_eq!(settings.download_rules(), reordered);
        settings.set_string(RULES, &rules.to_json());
    }
}

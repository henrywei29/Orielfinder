use super::*;
#[test]
fn downloader_palette_entry_is_localized_and_enabled() {
    let catalog = build_catalog(&EN, &Bindings::default(), &Settings::default(), &[]);
    let id = "span.window.downloadLink";
    assert_eq!(entry(id).unwrap().command, Command::DownloadLink);
    assert!(catalog.iter().any(|i| i.command_id == id && i.is_enabled));
    assert_eq!(EN.shortcut_name(id), Some("Download link"));
}

#[test]
fn settings_commands_and_palette_sections_are_enabled_without_changing_defaults() {
    use crate::controls::Page;
    let settings = entry("span.window.settings").unwrap();
    assert_eq!(settings.command, Command::OpenSettings(None));
    assert_eq!(settings.default_keys, &["Ctrl+,"]);
    assert_eq!(
        index(&Bindings::default())
            .resolve(key("Ctrl+Q"), 51)
            .unwrap()
            .id,
        settings.id
    );
    assert_eq!(
        EN.shortcut_name("span.settings.open.search"),
        Some("Search settings")
    );
    let sections = &Page::ALL[..Page::About as usize];
    for &page in sections {
        assert_eq!(
            entry(&format!("span.settings.open.{}", page.id()))
                .unwrap()
                .command,
            Command::OpenSettings(Some(page))
        );
    }
    let catalog = build_catalog(&EN, &Bindings::default(), &Settings::default(), &[]);
    let jumps: Vec<_> = catalog
        .iter()
        .filter(|i| i.kind == ItemKind::SettingsSection)
        .map(|i| i.command_id.as_str())
        .collect();
    assert_eq!(jumps.len(), sections.len());
    for (id, page) in jumps.iter().zip(sections) {
        assert_eq!(*id, format!("span.settings.open.{}", page.id()));
    }
    assert_eq!(jumps[1], "span.settings.open.recommended");
    assert!(catalog
        .iter()
        .filter(|i| i.kind == ItemKind::SettingsSection)
        .all(|i| i.is_enabled));
}
#[test]
fn sidebar_command_is_rebindable_without_stealing_shelf_or_editor_keys() {
    let button = entry("span.view.sidebar").unwrap();
    assert_eq!(button.command, Command::ToggleSidebar);
    assert!(button.default_keys.is_empty());
    assert_eq!(
        index(&Bindings::default())
            .resolve(key("Ctrl+B"), 0)
            .unwrap()
            .id,
        "span.shelf.toggle"
    );
    assert!(protected_in_edit(key("Ctrl+J"), Some(&button.command)));
    assert!(
        palette::build_catalog(&EN, &Bindings::default(), &Settings::default(), &[])
            .iter()
            .any(|item| item.command_id == button.id && item.is_enabled)
    );
}
#[test]
fn shelf_commands_dispatch_with_the_registered_defaults() {
    for (verb, action) in [
        ("add", ShelfAction::Add),
        ("toggle", ShelfAction::Toggle),
        ("clear", ShelfAction::Clear),
        ("moveHere", ShelfAction::MoveHere),
        ("copyHere", ShelfAction::CopyHere),
    ] {
        assert_eq!(
            entry(&format!("span.shelf.{verb}")).unwrap().command,
            Command::Shelf(action)
        );
    }
    for verb in ["shelf", "shelfSave"] {
        assert!(matches!(
            entry(&format!("span.settings.toggle.{verb}"))
                .unwrap()
                .command,
            Command::Setting(SettingAction::Toggle(_, true))
        ));
    }
}
use crate::strings::{EN, ZH};
use oriel_core::settings::{Settings, KEY_BINDINGS_JSON};

fn key(s: &str) -> KeyChord {
    s.parse().unwrap()
}

fn index(bindings: &Bindings) -> ShortcutIndex {
    ShortcutIndex::new(bindings, |key, first, second| {
        panic!("{key}: {first} vs {second}")
    })
}

#[test]
fn registry_defaults_resolve_to_declared_commands() {
    let bindings = Bindings::default();
    let index = index(&bindings);
    let mut ids = std::collections::HashSet::new();
    for entry in REGISTRY {
        assert_ne!(entry.command, Command::Unavailable, "{}", entry.id);
        assert!(ids.insert(entry.id), "{}", entry.id);
        assert!(EN.shortcut_name(entry.display_name_key).is_some());
        assert!(ZH.shortcut_name(entry.display_name_key).is_some());
        for chord in entry.default_keys {
            assert_eq!(
                index.resolve(key(chord), 0).unwrap().id,
                entry.id,
                "{chord}"
            );
        }
    }
    for (chord, id) in [
        ("Ctrl+\u{60}", "span.window.terminal"),
        ("Ctrl+'", "span.window.terminal"),
        ("Ctrl+Shift+=", "span.view.equalizeColumns"),
        ("Ctrl+Shift+-", "span.view.autoFitColumns"),
        ("Shift+/", "span.window.help"),
        ("F1", "span.help.open"),
        (PALETTE_DEFAULT_KEY, "span.commandPalette.open"),
    ] {
        assert_eq!(index.resolve(key(chord), 0).unwrap().id, id);
    }
}

#[test]
fn canonical_key_strings_round_trip() {
    for vk in (b'A'..=b'Z')
        .map(u16::from)
        .chain(48..=57)
        .chain(96..=111)
        .chain(112..=135)
        .chain(186..=192)
        .chain(219..=222)
        .chain([8, 9, 13, 27, 32, 33, 34, 35, 36, 37, 38, 39, 40, 44, 45, 46])
    {
        let chord = KeyChord {
            vk,
            ctrl: true,
            shift: true,
            alt: true,
        };
        let text = chord.to_string();
        assert!(text.starts_with("Ctrl+Shift+Alt+"), "{text}");
        assert_eq!(key(&text.to_ascii_lowercase()), chord);
    }
    for (alias, canonical) in [
        ("aLt+control+SHIFT+return", "Ctrl+Shift+Alt+Enter"),
        ("Esc", "Escape"),
        ("Backspace", "Back"),
        ("del", "Delete"),
        ("Ins", "Insert"),
        ("CTRL+SHIFT+Plus", "Ctrl+Shift+="),
        ("minus", "-"),
        ("NumPad5", "NumberPad5"),
    ] {
        assert_eq!(key(alias).to_string(), canonical);
    }
    assert!("Win+R".parse::<KeyChord>().is_err());
    assert!("Control+Ctrl+R".parse::<KeyChord>().is_err());
    assert!("F65535".parse::<KeyChord>().is_err());
}

#[test]
fn merge_releases_claimed_defaults_and_round_trips_no_default_commands() {
    let bindings = Bindings::from_json(
        r#"{"version":1,"overrides":[
        {"command":"span.edit.rename","keys":["ctrl+shift+c","Ctrl+R"]},
        {"command":"span.view.refresh","keys":[]},
        {"command":"span.navigate.addressBar","keys":null},
        {"command":"span.unknown.action","keys":["Alt+Right"]},
        {"command":"span.shelf.clear","keys":["Ctrl+Shift+K"]}]}"#,
    )
    .unwrap();
    let index = index(&bindings);
    assert_eq!(
        index.resolve(key("Ctrl+Shift+C"), 0).unwrap().id,
        "span.edit.rename"
    );
    assert_eq!(
        index.resolve(key("Ctrl+R"), 0).unwrap().id,
        "span.edit.rename"
    );
    for dead in ["F2", "F5", "Ctrl+L"] {
        assert!(index.resolve(key(dead), 0).is_none());
    }
    assert_eq!(
        index.resolve(key("Alt+Right"), 0).unwrap().id,
        "span.navigate.forward"
    );
    assert_eq!(
        index.resolve(key("Ctrl+Shift+K"), 0).unwrap().id,
        "span.shelf.clear"
    );
    let json = bindings.to_json();
    assert_eq!(Bindings::from_json(&json).unwrap(), bindings);
    assert!(json.starts_with(r#"{"version":1,"overrides":[{"command":"#));
    assert!(!json.contains("span.unknown.action"));

    let mut bindings = Bindings::default();
    assert!(bindings.set(
        "span.navigate.addressBar",
        ["control+l", "alt+d", "f4"].map(key).into()
    ));
    assert!(bindings.to_json().is_empty());
    assert!(bindings.set(
        "span.navigate.addressBar",
        ["Alt+D", "Ctrl+L", "F4"].map(key).into()
    ));
    assert!(!bindings.to_json().is_empty());
}

#[test]
fn malformed_setting_clears_and_fullscreen_is_fixed() {
    let mut settings = Settings::default();
    settings.set_string(KEY_BINDINGS_JSON, "{");
    assert_eq!(Bindings::load(&mut settings), (Bindings::default(), true));
    assert_eq!(settings.string_value(KEY_BINDINGS_JSON), Some(""));
    let mut bindings = Bindings::from_json(
        r#"{"version":1,"overrides":[
        {"command":"span.view.fullscreen","keys":["Ctrl+R"]},
        {"command":"span.edit.rename","keys":["F11","Ctrl+R"]}]}"#,
    )
    .unwrap();
    assert!(!entry("span.view.fullscreen").unwrap().remappable);
    assert!(!bindings.set("span.view.fullscreen", vec![]));
    assert_eq!(
        index(&bindings).resolve(key("F11"), 0).unwrap().id,
        "span.view.fullscreen"
    );
    assert_eq!(bindings.keys("span.edit.rename"), vec![key("Ctrl+R")]);
}

#[test]
fn duplicate_commands_keep_first_registered() {
    let bindings = Bindings::from_json(
        r#"{"version":1,"overrides":[
        {"command":"span.edit.rename","keys":["Ctrl+R"]},
        {"command":"span.edit.copy","keys":["CTRL+R"]}]}"#,
    )
    .unwrap();
    let mut duplicates = Vec::new();
    let index = ShortcutIndex::new(&bindings, |chord, first, second| {
        duplicates.push((chord, first.to_owned(), second.to_owned()));
    });
    assert_eq!(
        duplicates,
        vec![(
            key("Ctrl+R"),
            "span.edit.copy".into(),
            "span.edit.rename".into()
        )]
    );
    assert_eq!(
        index.resolve(key("Ctrl+R"), 0).unwrap().id,
        "span.edit.copy"
    );
}

#[test]
fn conflict_and_recording_use_the_editing_copy_and_display_names() {
    let rename = "span.edit.rename";
    let mut editor = BindingEditor::new(Bindings::default());
    for reserved in [
        "WIN+R",
        "Ctrl+Alt+Del",
        "Alt+F4",
        "Alt+Tab",
        "Alt+Space",
        "Ctrl+Shift+Esc",
        "Ctrl+Esc",
        "PrintScreen",
    ] {
        assert_eq!(
            check_conflict(reserved, rename, &editor.editing, &EN),
            Conflict::SystemReserved
        );
    }
    for structural in ["Backspace", "Home", "Right", "Escape", "F11"] {
        assert_eq!(
            check_conflict(structural, rename, &editor.editing, &EN),
            Conflict::Structural
        );
    }
    assert_eq!(
        check_conflict("", rename, &editor.editing, &EN),
        Conflict::None
    );
    let copy = Conflict::AlreadyAssigned {
        command: "span.edit.copy",
        display_name: "复制",
    };
    assert_eq!(check_conflict("ctrl+c", rename, &editor.editing, &ZH), copy);
    assert_eq!(
        check_conflict("F2", rename, &editor.editing, &EN),
        Conflict::None
    );
    let mut recorder = Recorder::default();
    assert!(!recorder.start("span.view.fullscreen"));
    assert!(recorder.start(rename));
    let modifier = KeyChord {
        vk: 16,
        ..key("F2")
    };
    assert_eq!(
        recorder.key(modifier, &mut editor, &ZH),
        RecordOutcome::Ignored
    );
    assert_eq!(
        recorder.key(key("Alt+F4"), &mut editor, &ZH),
        RecordOutcome::Warning(Conflict::SystemReserved)
    );
    assert_eq!(
        recorder.key(key("Left"), &mut editor, &ZH),
        RecordOutcome::Warning(Conflict::Structural)
    );
    assert!(recorder.active());
    assert_eq!(
        recorder.key(key("Ctrl+R"), &mut editor, &ZH),
        RecordOutcome::Set
    );
    assert_eq!(editor.editing.keys(rename), ["F2", "Ctrl+R"].map(key));
    assert!(editor.changed());
    assert!(editor.remove(rename, key("F2")));
    assert!(recorder.start(rename));
    assert_eq!(
        recorder.key(key("Ctrl+C"), &mut editor, &ZH),
        RecordOutcome::OfferReplace(copy)
    );
    assert_eq!(recorder.replace(&mut editor), RecordOutcome::Set);
    assert!(editor.editing.keys("span.edit.copy").is_empty());
    assert_eq!(editor.editing.keys(rename), ["Ctrl+R", "Ctrl+C"].map(key));
    assert!(editor.unbind(rename));
    assert!(editor.editing.keys(rename).is_empty());
    assert!(recorder.start(rename));
    assert_eq!(
        recorder.key(key("Escape"), &mut editor, &ZH),
        RecordOutcome::Cancelled
    );
    assert!(!recorder.active());
    assert!(editor.reset(rename));
    assert_eq!(editor.editing.keys(rename), [key("F2")]);
    editor.reset_all();
    assert!(!editor.changed());
}

#[test]
fn edit_protection_covers_remapped_commands_and_raw_editor_keys() {
    let mut bindings = Bindings::default();
    bindings.set("span.edit.rename", vec![key("Ctrl+R")]);
    let index = index(&bindings);
    for (chord, protected) in [
        ("Ctrl+C", true),
        ("Ctrl+X", true),
        ("Ctrl+V", true),
        ("Ctrl+Shift+V", true),
        ("Ctrl+Shift+C", true),
        ("Ctrl+Z", true),
        ("Ctrl+Y", true),
        ("Delete", true),
        ("Shift+Delete", true),
        ("Ctrl+A", true),
        ("Ctrl+Shift+A", true),
        ("Ctrl+I", true),
        ("Ctrl+R", true),
        ("F2", false),
        ("F1", true),
        ("Shift+/", true),
        ("Ctrl+T", false),
        ("Ctrl+W", false),
        ("Ctrl+N", false),
        ("Ctrl+Tab", false),
        ("Ctrl+Shift+F", false),
        ("F11", false),
    ] {
        let chord = key(chord);
        assert_eq!(
            protected_in_edit(chord, index.resolve(chord, 0).map(|entry| &entry.command)),
            protected,
            "{chord}"
        );
    }
}

#[test]
fn scan_codes_retry_only_after_vk_miss() {
    let index = index(&Bindings::default());
    for (scan, id) in [
        (41, "span.window.terminal"),
        (40, "span.window.terminal"),
        (51, "span.window.settings"),
    ] {
        assert_eq!(index.resolve(key("Ctrl+Q"), scan).unwrap().id, id);
        assert_eq!(
            index.resolve(key("Ctrl+C"), scan).unwrap().id,
            "span.edit.copy"
        );
    }
    assert!(index.resolve(key("Ctrl+Q"), 52).is_none());
}

#[test]
fn available_toggles_flip_the_settings_the_app_reads() {
    let mut settings = Settings::default();
    let mut count = 0;
    for entry in REGISTRY {
        if let Command::Setting(action @ SettingAction::Toggle(key, default)) = entry.command {
            count += 1;
            assert_eq!(action.apply(&mut settings), Some(!default), "{key}");
            assert_eq!(settings.bool_value(key), Some(!default));
            assert_eq!(action.apply(&mut settings), Some(default));
            assert_eq!(settings.bool_value(key), Some(default));
        }
    }
    assert!(count >= 14);
    let Command::Setting(action) = entry("span.settings.density.compact").unwrap().command else {
        panic!()
    };
    action.apply(&mut settings);
    assert_eq!(
        settings.string_value(oriel_core::view_mode::KEY_DENSITY),
        Some("compact")
    );
}
/// With the setting unset, the first use of a toggle must change what the user sees.
#[test]
fn toggle_commands_start_from_the_default_of_the_setting() {
    for entry in REGISTRY {
        if let Command::Setting(SettingAction::Toggle(key, default)) = entry.command {
            if let Some(spec) = oriel_core::settings::schema::find(key) {
                assert_eq!(spec.default_value().as_bool(), Some(default), "{key}");
            }
        }
    }
}
#[test]
fn m97_page_toggle_commands_are_bound_settings_actions() {
    for (id, key, default) in [
        ("span.settings.toggle.checkboxes", "ShowCheckboxes", false),
        (
            "span.settings.toggle.windowPosition",
            "RememberWindowPosition",
            true,
        ),
        ("span.settings.toggle.copilot", "ShowCopilotMenu", false),
    ] {
        assert!(matches!(super::entry(id).unwrap().command,
            super::Command::Setting(super::SettingAction::Toggle(k, d)) if k == key && d == default));
    }
}

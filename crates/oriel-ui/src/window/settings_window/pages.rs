//! M9.7 page definitions; existing controls/binding own input and persistence.
use super::*;
use crate::controls::{ButtonStyle, Card, CardRow, Combo, TextBox};
use oriel_core::{
    autostart, catalogue::Key as TextKey, custom_action::CustomAction,
    custom_command::CustomCommand, json::Value, search_filter::SearchFilter,
};

fn text(id: &str, name: TextKey, description: TextKey, kind: Kind) -> Control {
    let s = language::strings();
    let mut c = Control::new(id, s.t(name), kind);
    c.description = s.t(description).into();
    c
}
fn toggle(id: &str, key: &'static str, name: TextKey, description: TextKey) -> Control {
    let mut c = text(id, name, description, Kind::Toggle(false));
    c.binding = Some(key);
    c
}
fn combo(
    id: &str,
    key: &'static str,
    name: TextKey,
    description: TextKey,
    items: &[(TextKey, Value)],
) -> Control {
    let s = language::strings();
    let mut c = text(
        id,
        name,
        description,
        Kind::Combo(Combo::with_values(
            items.iter().map(|(t, _)| s.t(*t).into()).collect(),
            items.iter().map(|(_, v)| v.clone()).collect(),
        )),
    );
    c.binding = Some(key);
    c
}
fn button(id: &str, name: TextKey, description: TextKey) -> Control {
    text(id, name, description, Kind::Button(ButtonStyle::Normal))
}
fn views() -> [(TextKey, Value); 4] {
    [
        (TextKey::Text_MillerColumns, 0.into()),
        (TextKey::Text_DetailsView, 1.into()),
        (TextKey::Text_ListView, 8.into()),
        (TextKey::Settings_ViewIcon, 3.into()),
    ]
}
pub(super) fn build(page: Page, settings: &Settings) -> Vec<Control> {
    match page {
        Page::General => general(),
        Page::Browsing => browsing(),
        Page::Search => search(settings),
        Page::Tools => tools(),
        _ => Vec::new(),
    }
}
/// Cards refer to the existing flat controls, so binding, ids and focus order stay
/// independent of visual grouping. Missing optional information rows are omitted.
pub(super) fn cards(page: Page, controls: &[Control]) -> Vec<Card> {
    let index = |id: &str| controls.iter().position(|c| c.id == id);
    let mut cards = Vec::new();
    if page == Page::General {
        for (header, path, pick, view) in [
            (
                "general.tab1Behavior",
                "general.tab1Path",
                "general.tab1Pick",
                "general.tab1View",
            ),
            (
                "general.tab2Behavior",
                "general.tab2Path",
                "general.tab2Pick",
                "general.tab2View",
            ),
        ] {
            if let (Some(header), Some(path), Some(pick), Some(view)) =
                (index(header), index(path), index(pick), index(view))
            {
                let mut card = Card::new(header).row(CardRow::new(vec![path, pick]));
                if controls
                    .get(path + 1)
                    .is_some_and(|c| c.id == "general.pathError")
                {
                    card = card.row(CardRow::new(vec![path + 1]));
                }
                cards.push(card.row(CardRow::new(vec![view])));
            }
        }
        if let (Some(header), Some(export), Some(import)) = (
            index("general.backup"),
            index("general.backupExport"),
            index("general.backupImport"),
        ) {
            let mut card = Card::new(header).row(CardRow::buttons(vec![export, import]));
            if let Some(status) = index("general.backupStatus") {
                card = card.row(CardRow::new(vec![status]));
            }
            cards.push(card);
        }
    }
    if page == Page::Search {
        if let (Some(header), Some(title), Some(status)) = (
            index("search.indexEnabled"),
            index("search.index"),
            index("search.indexStatus"),
        ) {
            let mut card = Card::new(header).hide(title).hide(status);
            for (i, control) in controls
                .iter()
                .enumerate()
                .filter(|(i, c)| *i > header && c.id.starts_with("search.index") && *i != status)
            {
                let row = if control.id == "search.indexRebuild" {
                    CardRow::buttons(vec![i]).description()
                } else if control.id.ends_with(".add") {
                    CardRow::buttons(vec![i])
                } else {
                    CardRow::new(vec![i])
                };
                card = card.row(row);
            }
            cards.push(card);
        }
        cards.extend(search_window_card::card(controls));
    }
    cards
}
pub(super) fn layout_combo(id: &str, description: TextKey) -> Control {
    combo(
        id,
        "MultiPaneLayoutMode",
        TextKey::Settings_Layout,
        description,
        &[
            (TextKey::Settings_LayoutClassic, 0.into()),
            (TextKey::Settings_LayoutTiled, 1.into()),
            (TextKey::Settings_LayoutFloating, 2.into()),
        ],
    )
}
fn general() -> Vec<Control> {
    let mut default_views = views().to_vec();
    default_views[2].1 = 2.into();
    default_views.push((TextKey::Settings_FollowLastView, 4.into()));
    let mut c = vec![
        combo(
            "general.language",
            "Language",
            TextKey::Settings_Language,
            TextKey::Settings_SystemLanguageNote,
            &[
                (TextKey::Language_System, "system".into()),
                (TextKey::Language_English, "en".into()),
                (TextKey::Language_Korean, "ko".into()),
                (TextKey::Language_Japanese, "ja".into()),
                (TextKey::Language_ChineseSimplified, "zh-Hans".into()),
                (TextKey::Language_ChineseTraditional, "zh-Hant".into()),
                (TextKey::Language_German, "de".into()),
                (TextKey::Language_Spanish, "es".into()),
                (TextKey::Language_French, "fr".into()),
                (TextKey::Language_Portuguese, "pt-BR".into()),
                (TextKey::Language_Polish, "pl".into()),
            ],
        ),
        combo(
            "general.defaultView",
            "DefaultViewMode",
            TextKey::Settings_DefaultView,
            TextKey::Settings_DefaultViewNote,
            &default_views,
        ),
        toggle(
            "general.autoFit",
            "autoFitColumnWidth",
            TextKey::Settings_AutoFit,
            TextKey::Settings_NextColumn,
        ),
        combo(
            "general.folderAlignment",
            "millerFolderOpenAlignment",
            TextKey::Settings_FolderAlignment,
            TextKey::Settings_NextOpen,
            &[
                (TextKey::Settings_AlignmentNone, 0.into()),
                (TextKey::Settings_AlignmentContent, 1.into()),
                (TextKey::Settings_AlignmentParent, 2.into()),
            ],
        ),
        layout_combo("general.layout", TextKey::Settings_LiveAllWindows),
    ];
    for (behavior, path, pick, view, keys, title) in [
        (
            "general.tab1Behavior",
            "general.tab1Path",
            "general.tab1Pick",
            "general.tab1View",
            [
                "Tab1StartupBehavior",
                "Tab1StartupPath",
                "Tab1StartupViewMode",
            ],
            TextKey::Settings_LeftStartup,
        ),
        (
            "general.tab2Behavior",
            "general.tab2Path",
            "general.tab2Pick",
            "general.tab2View",
            [
                "Tab2StartupBehavior",
                "Tab2StartupPath",
                "Tab2StartupViewMode",
            ],
            TextKey::Settings_RightStartup,
        ),
    ] {
        let (description, home, restore) = if keys[0] == "Tab1StartupBehavior" {
            (
                TextKey::Settings_NextCloseStart,
                TextKey::Settings_ClearTabsHome,
                TextKey::Settings_KeepTabsHome,
            )
        } else {
            (
                TextKey::Settings_Restart,
                TextKey::Settings_StartupHome,
                TextKey::Settings_StartupRestore,
            )
        };
        c.push(combo(
            behavior,
            keys[0],
            title,
            description,
            &[
                (home, 0.into()),
                (restore, 1.into()),
                (TextKey::Settings_StartupPath, 2.into()),
            ],
        ));
        let mut edit = text(
            path,
            TextKey::Settings_StartupPathLabel,
            TextKey::Settings_StartupPathNote,
            Kind::TextBox(TextBox::new("")),
        );
        edit.binding = Some(keys[1]);
        c.push(edit);
        c.push(button(
            pick,
            TextKey::Settings_PickStartupFolder,
            TextKey::Settings_Restart,
        ));
        c.push(combo(
            view,
            keys[2],
            TextKey::Settings_StartupView,
            TextKey::Settings_Restart,
            &views(),
        ));
    }
    c.extend([
        toggle(
            "general.preview",
            "DefaultPreviewEnabled",
            TextKey::Settings_DefaultPreview,
            TextKey::Settings_Restart,
        ),
        combo(
            "general.previewZoom",
            "PreviewZoomModifier",
            TextKey::Settings_PreviewZoom,
            TextKey::Settings_Live,
            &[
                (TextKey::Settings_ModifierCtrl, 0.into()),
                (TextKey::Settings_ModifierAlt, 1.into()),
                (TextKey::Settings_ModifierShift, 2.into()),
            ],
        ),
        toggle(
            "general.shelfSave",
            "ShelfSaveEnabled",
            TextKey::Settings_ShelfSave,
            TextKey::Settings_NextExit,
        ),
        toggle(
            "general.skipOfficeTemporary",
            "SkipOfficeTemporaryFilesDuringCopy",
            TextKey::Settings_SkipOfficeTemporary,
            TextKey::Settings_NextCopy,
        ),
        toggle(
            "general.verifyAfterCopy",
            "VerifyAfterCopy",
            TextKey::Settings_VerifyAfterCopy,
            TextKey::Settings_NextCopy,
        ),
        {
            let strings = language::strings();
            let modes = [
                (autostart::Mode::Off, TextKey::Settings_AutostartModeOff),
                (
                    autostart::Mode::Registry,
                    TextKey::Settings_AutostartModeRegistry,
                ),
                (autostart::Mode::Task, TextKey::Settings_AutostartModeTask),
            ];
            let mut control = Control::new(
                "general.autostart",
                strings.t(TextKey::Settings_Autostart),
                Kind::Combo(Combo::with_values(
                    modes.iter().map(|(_, t)| strings.t(*t).into()).collect(),
                    modes.iter().map(|(m, _)| m.id().into()).collect(),
                )),
            );
            control.description = autostart_base_description(strings);
            control
        },
        combo(
            "general.startupShow",
            "StartupShowWindow",
            TextKey::Settings_AutostartShow,
            TextKey::Settings_AutostartShowDescription,
            &[
                (TextKey::Settings_AutostartShowTray, false.into()),
                (TextKey::Settings_AutostartShowWindow, true.into()),
            ],
        ),
        toggle(
            "general.tray",
            "MinimizeToTray",
            TextKey::Text_MinimizeToTray,
            TextKey::Settings_Live,
        ),
        toggle(
            "general.windowPosition",
            "RememberWindowPosition",
            TextKey::Settings_WindowPosition,
            TextKey::Settings_NextCloseStart,
        ),
        text(
            "general.backup",
            TextKey::Settings_Backup,
            TextKey::Settings_BackupLater,
            Kind::Group,
        ),
        button(
            "general.backupExport",
            TextKey::Settings_BackupExport,
            TextKey::Settings_BackupLater,
        ),
        button(
            "general.backupImport",
            TextKey::Settings_BackupImport,
            TextKey::Settings_BackupLater,
        ),
        Control::new(
            "general.backupStatus",
            language::strings().t(TextKey::Backup_Ready),
            Kind::Info {
                warning: false,
                closable: false,
                closed: false,
            },
        ),
    ]);
    config_backup::decorate(&mut c);
    c
}
fn browsing() -> Vec<Control> {
    vec![
        toggle(
            "browsing.hidden",
            "showHiddenFiles",
            TextKey::Settings_ShowHiddenFiles,
            TextKey::Settings_Live,
        ),
        toggle(
            "browsing.extensions",
            "showFileExtensions",
            TextKey::Settings_ShowExtensions,
            TextKey::Settings_Live,
        ),
        toggle(
            "browsing.checkboxes",
            "ShowCheckboxes",
            TextKey::Settings_Checkboxes,
            TextKey::Settings_Live,
        ),
        combo(
            "browsing.millerClick",
            "millerClickBehavior",
            TextKey::Settings_MillerClick,
            TextKey::Settings_Live,
            &[
                (TextKey::Settings_ClickSingle, "single".into()),
                (TextKey::Settings_ClickDouble, "double".into()),
            ],
        ),
        combo(
            "browsing.zipEncoding",
            "ZipLegacyCodePage",
            TextKey::Settings_ZipEncoding,
            TextKey::Settings_ZipEncodingNote,
            &[
                (TextKey::Settings_ZipAutomatic, 0.into()),
                (TextKey::Settings_ZipKorean, 949.into()),
                (TextKey::Settings_ZipSimplified, 936.into()),
                (TextKey::Settings_ZipTraditional, 950.into()),
                (TextKey::Settings_ZipJapanese, 932.into()),
                (TextKey::Settings_ZipWestern, 1252.into()),
            ],
        ),
        toggle(
            "browsing.thumbnails",
            "showThumbnails",
            TextKey::Settings_ShowThumbnails,
            TextKey::Settings_Live,
        ),
        toggle(
            "browsing.quickLook",
            "EnableQuickLook",
            TextKey::Settings_QuickLook,
            TextKey::Settings_NextKey,
        ),
        toggle(
            "browsing.confirmDelete",
            "ConfirmDelete",
            TextKey::Settings_ConfirmDelete,
            TextKey::Settings_NextDelete,
        ),
        combo(
            "browsing.undoHistory",
            "UndoHistorySize",
            TextKey::Settings_UndoHistory,
            TextKey::Settings_Live,
            &[
                (TextKey::Settings_Undo10, 10.into()),
                (TextKey::Settings_Undo20, 20.into()),
                (TextKey::Settings_Undo50, 50.into()),
                (TextKey::Settings_Undo100, 100.into()),
            ],
        ),
    ]
}
fn tools() -> Vec<Control> {
    vec![
        toggle(
            "tools.shelf",
            "ShelfEnabled",
            TextKey::Settings_Shelf,
            TextKey::Settings_LiveAllWindows,
        ),
        toggle(
            "tools.copilot",
            "ShowCopilotMenu",
            TextKey::Settings_CopilotMenu,
            TextKey::Settings_NextContextMenu,
        ),
        toggle(
            "tools.contextMenu",
            "ShowContextMenu",
            TextKey::Settings_AppContextMenus,
            TextKey::Settings_AppContextMenusNote,
        ),
    ]
}
fn search(settings: &Settings) -> Vec<Control> {
    let mut c = vec![
        text(
            "search.index",
            TextKey::Settings_Index,
            TextKey::Settings_Live,
            Kind::Group,
        ),
        toggle(
            "search.indexEnabled",
            "PersistentIndexEnabled",
            TextKey::Settings_IndexEnabled,
            TextKey::Settings_Live,
        ),
    ];
    if oriel_core::settings::uses_default_index_scope(settings) {
        let mut external = toggle(
            "search.indexExternalDrives",
            "IndexExternalDrivesEnabled",
            TextKey::Settings_IndexExternalDrives,
            TextKey::Settings_Live,
        );
        external.description.clear();
        c.push(external);
    }
    for (key, id, add, title) in [
        (
            "IndexRootsJson",
            "search.indexRoots",
            "search.indexRoots.add",
            TextKey::Settings_IndexRoots,
        ),
        (
            "IndexExcludedPathsJson",
            "search.indexExcluded",
            "search.indexExcluded.add",
            TextKey::Settings_IndexExcluded,
        ),
    ] {
        let overridden = key == "IndexRootsJson" && env_roots_active();
        let paths = if key == "IndexRootsJson" {
            settings.index_roots().unwrap_or_default()
        } else {
            settings.index_excluded_paths()
        };
        let mut section = text(
            id,
            title,
            if overridden {
                TextKey::Settings_IndexEnvOverride
            } else {
                TextKey::Settings_IndexPathsNote
            },
            Kind::Group,
        );
        if !overridden {
            section.description.clear();
        }
        c.push(section);
        if overridden {
            for (i, path) in oriel_core::settings::effective_index_roots(settings)
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                let mut effective = Control::new(
                    &format!("{id}.effective.{i}"),
                    &path.to_string_lossy(),
                    Kind::Text,
                );
                effective.tooltip = path.to_string_lossy().into_owned();
                c.push(effective);
            }
        }
        for (i, path) in paths.iter().enumerate() {
            let mut remove = button(
                &format!("{id}.remove.{i}"),
                TextKey::Settings_RemoveFolder,
                TextKey::Settings_IndexPathsNote,
            );
            remove.row_label = Some(path.to_string_lossy().into_owned());
            remove.tooltip = path.to_string_lossy().into_owned();
            remove.description.clear();
            c.push(remove);
        }
        c.push(button(
            add,
            TextKey::Settings_AddFolder,
            TextKey::Settings_IndexPathsNote,
        ));
    }
    c.push(button(
        "search.indexRebuild",
        TextKey::Settings_IndexRebuild,
        TextKey::Settings_IndexRebuildNote,
    ));
    c.push(text(
        "search.indexStatus",
        TextKey::Settings_IndexIdle,
        TextKey::Settings_Live,
        Kind::Text,
    ));
    if let Some(header) = c.iter_mut().find(|c| c.id == "search.indexEnabled") {
        header.row_label = Some(language::strings().t(TextKey::Settings_Index).into());
    }
    c.extend(search_window_card::build(settings));
    c.extend(web_search_rows::build(settings));
    c.extend(pair_list::build::<CustomCommand>(settings));
    c.extend(pair_list::build::<CustomAction>(settings));
    c.extend(pair_list::build::<SearchFilter>(settings));
    c
}
pub(super) fn env_roots_active() -> bool {
    #[cfg(not(feature = "release"))]
    return std::env::var_os("ORIEL_INDEX_ROOTS").is_some();
    #[cfg(feature = "release")]
    false
}
pub(super) fn dependencies(controls: &mut [Control], settings: &Settings) {
    for (key, ids) in [
        (
            "Tab1StartupBehavior",
            ["general.tab1Path", "general.tab1Pick", "general.tab1View"],
        ),
        (
            "Tab2StartupBehavior",
            ["general.tab2Path", "general.tab2Pick", "general.tab2View"],
        ),
    ] {
        for c in controls.iter_mut().filter(|c| ids.contains(&c.id.as_str())) {
            c.enabled = settings.get_i64(key) == Some(2);
        }
    }
    for c in controls.iter_mut().filter(|c| {
        matches!(
            c.id.as_str(),
            "search.indexExternalDrives" | "search.indexRebuild"
        )
    }) {
        c.enabled = settings.persistent_index_enabled();
    }
}
pub(super) fn autostart_presentation(state: autostart::State) -> (bool, bool, TextKey) {
    use autostart::State::*;
    (
        state.on(),
        state.changeable(),
        match state {
            Enabled => TextKey::Settings_AutostartOn,
            Disabled => TextKey::Settings_AutostartOff,
            DisabledByUser => TextKey::Settings_AutostartUser,
            TaskDisabled => TextKey::Settings_AutostartTaskOff,
            DisabledByPolicy => TextKey::Settings_AutostartPolicyOff,
            EnabledByPolicy => TextKey::Settings_AutostartPolicyOn,
            Unavailable => TextKey::Settings_AutostartUnavailable,
        },
    )
}
fn autostart_base_description_for(strings: &crate::strings::Strings, display_name: &str) -> String {
    strings.fmt(TextKey::Settings_AutostartDescription, &[&display_name])
}
pub(super) fn autostart_base_description(strings: &crate::strings::Strings) -> String {
    autostart_base_description_for(strings, oriel_core::identity::CURRENT.display_name)
}
pub(super) fn autostart_description(
    strings: &crate::strings::Strings,
    state: autostart::State,
) -> String {
    let mut description = autostart_base_description(strings);
    if !state.changeable() || state == autostart::State::TaskDisabled {
        description.push('\n');
        description.push_str(strings.t(autostart_presentation(state).2));
    }
    description
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn automatic_drive_toggle_is_before_roots_only_in_default_scope() {
        let mut settings = Settings::default();
        let id = "search.indexExternalDrives";
        for enabled in [true, false] {
            settings.set_json("PersistentIndexEnabled", enabled.into());
            let mut controls = build(Page::Search, &settings);
            dependencies(&mut controls, &settings);
            let roots = controls
                .iter()
                .position(|c| c.id == "search.indexRoots")
                .unwrap();
            let toggle = &controls[roots - 1];
            assert_eq!(toggle.id, id);
            assert_eq!(toggle.binding, Some("IndexExternalDrivesEnabled"));
            assert_eq!(toggle.enabled, enabled);
            assert!(toggle.description.is_empty());
            assert!(cards(Page::Search, &controls)[0]
                .rows
                .iter()
                .any(|r| r.controls.contains(&(roots - 1))));
        }
        settings.set_json(
            "IndexRootsJson",
            oriel_core::json::json!([r"\\localhost\D$"]),
        );
        assert!(build(Page::Search, &settings).iter().any(|c| c.id == id));
        settings.set_json("IndexRootsJson", oriel_core::json::json!(["C:/data"]));
        assert!(!build(Page::Search, &settings).iter().any(|c| c.id == id));
    }

    #[test]
    fn general_and_index_groups_keep_ids_rows_and_disabled_path_controls() {
        let mut settings = Settings::default();
        settings.set_json("IndexRootsJson", Value::String(r#"["C:\\root"]"#.into()));
        settings.set_json(
            "IndexExcludedPathsJson",
            Value::String(r#"["C:\\root\\skip"]"#.into()),
        );
        for page in [Page::General, Page::Browsing, Page::Search, Page::Tools] {
            let mut controls = build(page, &settings);
            dependencies(&mut controls, &settings);
            let groups = cards(page, &controls);
            assert_eq!(
                groups.len(),
                if page == Page::General {
                    3
                } else if page == Page::Search {
                    2
                } else {
                    0
                }
            );
            let layout = crate::controls::PageLayout::new(&controls, &groups, &[], 700., 3., 2.);
            for card in groups {
                for row in card.rows {
                    for i in row.controls {
                        assert_eq!(layout.slots[i].group, card.header);
                        assert!(!layout.slots[i].style.card);
                    }
                }
            }
            if page == Page::General {
                let i = |id| controls.iter().position(|c| c.id == id).unwrap();
                let path = i("general.tab1Path");
                let pick = i("general.tab1Pick");
                assert_eq!(layout.slots[path].rect[1], layout.slots[pick].rect[1]);
                let outer = controls::edit_box_rect(layout.slots[path].rect);
                for dpi in [96., 144., 192.] {
                    for scroll in [0., 17.5, 260.] {
                        let shifted = [outer[0], outer[1] - scroll, outer[2], outer[3] - scroll];
                        let child = controls::edit_content_rect(shifted, 17.);
                        let pixels = |r: [f32; 4]| r.map(|v| (v * dpi / 96.).round() as i32);
                        let box_px = pixels(shifted);
                        let edit_px = pixels(child);
                        assert!(edit_px[0] > box_px[0] && edit_px[2] < box_px[2]);
                        assert!(edit_px[1] > box_px[1] && edit_px[3] < box_px[3]);
                    }
                }
                assert!(!controls[path].enabled && !controls[pick].enabled);
                assert_eq!(
                    layout.slots[i("general.backupExport")].rect[1],
                    layout.slots[i("general.backupImport")].rect[1]
                );
            }
            if page == Page::Search {
                for control in controls.iter().filter(|c| c.id.contains(".remove.")) {
                    assert!(control.row_label.is_some());
                    assert!(control.description.is_empty());
                }
                let status = controls
                    .iter()
                    .position(|c| c.id == "search.indexStatus")
                    .unwrap();
                assert!(!layout.slots[status].visible);
            }
        }
    }
    #[test]
    fn autostart_uses_the_product_identity_in_every_language() {
        use oriel_core::identity::{DEV, RELEASE};
        for lang in oriel_core::language::Lang::ALL {
            let strings = crate::strings::for_language(lang);
            let dev = autostart_base_description_for(strings, DEV.display_name);
            let release = autostart_base_description_for(strings, RELEASE.display_name);
            assert!(
                dev.contains("OrielFolder Dev") && !dev.contains("{0}"),
                "{lang:?}"
            );
            assert!(
                release.contains("OrielFolder")
                    && !release.contains("Dev")
                    && !release.contains("{0}"),
                "{lang:?}"
            );
        }
    }
    #[test]
    fn autostart_description_only_nonchangeable_states_have_a_second_line() {
        use autostart::State::*;
        for lang in oriel_core::language::Lang::ALL {
            let strings = crate::strings::for_language(lang);
            for state in [
                Enabled,
                Disabled,
                DisabledByUser,
                DisabledByPolicy,
                EnabledByPolicy,
                Unavailable,
            ] {
                let description = autostart_description(strings, state);
                let lines: Vec<_> = description.lines().collect();
                assert!(lines[0].contains(oriel_core::identity::CURRENT.display_name));
                assert_eq!(lines[0], autostart_base_description(strings));
                assert!(!description.contains("{0}"));
                assert_eq!(lines.len(), if state.changeable() { 1 } else { 2 });
                assert_eq!(
                    autostart_description(strings, TaskDisabled).lines().count(),
                    2
                );
                if !state.changeable() {
                    assert_eq!(lines[1], strings.t(autostart_presentation(state).2));
                }
            }
        }
    }
    #[test]
    fn autostart_reason_shapes_as_a_second_line_inside_the_row_at_each_font_scale() {
        let engine = TextEngine::new().unwrap();
        for level in [0., 3., 5.] {
            let mut c = Control::new("autostart", "Startup", Kind::Toggle(false));
            c.description =
                autostart_description(&crate::strings::EN, autostart::State::Unavailable);
            let text = ControlText::new(&engine, &c, 700., level).unwrap();
            let bounds = text.description.bounds();
            let label = controls::card_label_rect(
                [0., 0., 700., c.height(700., level, 0.)],
                text.name.bounds(),
                true,
            );
            let top = label[1] + text.name.bounds()[3] + 4.;
            assert!(bounds[3] - bounds[1] > 12. + level);
            assert!(top + bounds[3] - bounds[1] < c.height(700., level, 0.));
        }
    }
    #[test]
    fn search_owns_both_cards_and_tools_keeps_its_other_controls() {
        let settings = Settings::default();
        let tools = build(Page::Tools, &settings);
        let ids: Vec<_> = tools.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["tools.shelf", "tools.copilot", "tools.contextMenu"]);
        let search = build(Page::parse("search").unwrap(), &settings);
        for id in [
            "index",
            "indexEnabled",
            "indexRoots",
            "indexRoots.add",
            "indexExcluded",
            "indexExcluded.add",
            "indexRebuild",
            "indexStatus",
            "windowEnabled",
            "windowShortcut",
            "windowShortcutReset",
            "windowShortcutWarning",
            "windowIgnoreFullscreen",
            "windowWeb",
            "windowWebEdit",
            "windowWebReset",
            "windowWeb.0.left",
            "windowWeb.0.right",
            "windowCommandsEdit",
            "windowCommandsReset",
            "windowActionsEdit",
            "windowActionsReset",
            "windowActions.0.left",
            "windowActions.0.right",
            "filtersEdit",
            "filtersReset",
            "filters.0.left",
            "filters.0.right",
        ] {
            assert!(
                search.iter().any(|c| c.id == format!("search.{id}")),
                "{id}"
            );
        }
        assert!(search.iter().all(|c| c.id.starts_with("search.")));
        assert_eq!(cards(Page::Tools, &tools).len(), 0);
    }
    #[test]
    fn every_page_control_loads_the_schema_default_with_a_unique_stable_id() {
        let settings = Settings::default();
        let mut binding = Binding::default();
        let mut ids = std::collections::HashSet::new();
        for page in [Page::General, Page::Browsing, Page::Search, Page::Tools] {
            let mut controls = build(page, &settings);
            binding.load(&mut controls, &settings);
            dependencies(&mut controls, &settings);
            for control in &controls {
                assert!(ids.insert(control.id.clone()), "{}", control.id);
                if let Some(key) = control.binding {
                    let spec = oriel_core::settings::schema::find(key).unwrap();
                    assert_eq!(spec.key, key);
                    assert_eq!(control.value(), spec.default_value(), "{key}");
                }
                assert!(!matches!(
                    control.binding,
                    Some("PreviewShowFolderInfo" | "FolderTagsEnabled")
                ));
            }
        }
    }
    #[test]
    fn startup_paths_depend_on_custom_paths_and_backup_actions_are_available() {
        let mut settings = Settings::default();
        let mut controls = general();
        dependencies(&mut controls, &settings);
        for id in [
            "general.tab1Path",
            "general.tab1Pick",
            "general.tab1View",
            "general.tab2Path",
            "general.tab2View",
        ] {
            assert!(!controls.iter().find(|c| c.id == id).unwrap().enabled);
        }
        for id in ["general.backupExport", "general.backupImport"] {
            assert!(controls.iter().find(|c| c.id == id).unwrap().enabled);
        }
        settings.set_json("Tab1StartupBehavior", 2.into());
        dependencies(&mut controls, &settings);
        assert!(
            controls
                .iter()
                .find(|c| c.id == "general.tab1View")
                .unwrap()
                .enabled
        );
        assert!(
            !controls
                .iter()
                .find(|c| c.id == "general.tab2View")
                .unwrap()
                .enabled
        );
        assert_eq!(
            native_edit::control_id(Page::General, 6, "general.tab1Path"),
            310
        );
        assert_eq!(
            native_edit::control_id(Page::General, 10, "general.tab2Path"),
            311
        );
    }
    #[test]
    fn unknown_undo_and_zip_values_display_the_schema_fallbacks() {
        let mut settings = Settings::default();
        settings.set_json("UndoHistorySize", 12.into());
        settings.set_json("ZipLegacyCodePage", 123.into());
        let mut controls = browsing();
        Binding::default().load(&mut controls, &settings);
        assert_eq!(
            controls
                .iter()
                .find(|c| c.id == "browsing.undoHistory")
                .unwrap()
                .value(),
            Value::from(50)
        );
        assert_eq!(
            controls
                .iter()
                .find(|c| c.id == "browsing.zipEncoding")
                .unwrap()
                .value(),
            Value::from(0)
        );
    }
    #[test]
    fn verify_after_copy_sits_next_to_skip_office_temporary_and_defaults_off() {
        let settings = Settings::default();
        let mut controls = general();
        Binding::default().load(&mut controls, &settings);
        let skip_idx = controls
            .iter()
            .position(|c| c.id == "general.skipOfficeTemporary")
            .unwrap();
        let verify = &controls[skip_idx + 1];
        assert_eq!(verify.id, "general.verifyAfterCopy");
        assert_eq!(verify.binding, Some("VerifyAfterCopy"));
        assert_eq!(verify.value(), Value::Bool(false));
    }
}

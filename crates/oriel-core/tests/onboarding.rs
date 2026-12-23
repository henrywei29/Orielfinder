use oriel_core::{
    catalogue::{raw, Key},
    language::Lang,
};

#[test]
fn onboarding_catalogue_is_complete_in_all_ten_languages() {
    let reused = [
        "KnownFolder_Documents",
        "KnownFolder_Downloads",
        "KnownFolder_Desktop",
        "Settings_ThemeSystem",
        "Settings_ThemeLight",
        "Settings_ThemeDark",
        "Settings_KeysShelf",
        "Settings_ExplorerTakeover",
        "Settings_DefaultFMDevDisabled",
        "Settings_ShortcutsNone",
        "Settings_OnboardingTitle",
        "Settings_OnboardingReplay",
        "Shortcuts_QuickLook",
        "Text_OpenSettings",
        "Help_NewTab",
        "Text_ToggleSplitView",
        "Rename",
        "Shortcut_Search",
        "Text_KeyboardShortcuts",
    ];
    let keys: Vec<_> = Key::ALL
        .into_iter()
        .filter(|k| k.name().starts_with("Onboarding_") || reused.contains(&k.name()))
        .collect();
    assert!(!keys.is_empty(), "native onboarding copy is not present");
    for lang in Lang::ALL {
        let missing: Vec<_> = keys.iter().filter(|&&k| raw(lang, k).is_empty()).collect();
        eprintln!(
            "onboarding catalogue {}: {} keys, {} missing",
            lang.code(),
            keys.len(),
            missing.len()
        );
        assert!(missing.is_empty(), "{}: {missing:?}", lang.code());
    }
}

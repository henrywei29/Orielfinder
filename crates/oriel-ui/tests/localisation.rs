use oriel_core::{language::Lang, view_mode::ViewMode};
use oriel_ui::strings::for_language;

#[test]
fn korean_palette_keeps_english_chinese_and_current_names_searchable() {
    use oriel_ui::command::{build_catalog, filter_catalog, Bindings, PaletteContext};
    let settings = oriel_core::settings::Settings::default();
    for query in ["Copy", "复制", "복사"] {
        let mut catalog =
            build_catalog(for_language(Lang::Ko), &Bindings::default(), &settings, &[]);
        let hits = filter_catalog(&mut catalog, &PaletteContext::default(), &[], query);
        assert!(
            hits.iter()
                .any(|hit| catalog[hit.index].command_id == "span.edit.copy"),
            "{query}"
        );
    }
}

#[test]
fn all_language_commands_are_real_settings_actions() {
    use oriel_ui::command::{entry, Command, SettingAction};
    for code in std::iter::once("system").chain(Lang::ALL.map(Lang::code)) {
        assert_eq!(
            entry(&format!("span.settings.language.{code}"))
                .unwrap()
                .command,
            Command::Setting(SettingAction::Language(code))
        );
    }
}

#[test]
fn all_ten_string_views_use_the_catalogue_language() {
    for lang in Lang::ALL {
        let strings = for_language(lang);
        assert_eq!(strings.lang(), lang);
        assert!(!strings.loading.is_empty());
        assert!(!strings.headers[0].is_empty());
    }
    assert_eq!(for_language(Lang::En).view_name(ViewMode::Home), "Home");
    assert_eq!(for_language(Lang::ZhHans).view_name(ViewMode::Home), "主页");
    assert_eq!(for_language(Lang::Ko).view_name(ViewMode::Home), "홈");
}

#[test]
fn translated_counts_preserve_the_callers_system_formatted_number() {
    assert_eq!(for_language(Lang::En).items(1, "1"), "1 item");
    assert_eq!(for_language(Lang::En).items(2, "2"), "2 items");
    assert_eq!(for_language(Lang::ZhHans).items(1, "一"), "一 个项目");
    assert_eq!(for_language(Lang::ZhHans).items(2, "二"), "二 个项目");
}

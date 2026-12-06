use oriel_core::language::{resolve, Lang, LangSetting};

#[test]
fn language_setting_preserves_chinese_shorthand_and_normalizes_explicit_unknown() {
    use oriel_core::settings::schema::find;
    use serde_json::json;
    let spec = find("Language").unwrap();
    for (value, expected) in [
        ("zh", "zh"),
        ("pt", "pt-BR"),
        ("xx", "en"),
        ("system", "system"),
    ] {
        assert_eq!(spec.normalize(json!(value)), json!(expected));
    }
    assert_eq!(spec.normalize(json!(false)), json!("system"));
}

#[test]
fn system_language_resolution_matches_the_ten_language_contract() {
    for (locale, expected) in [
        ("en-US", Lang::En),
        ("ko-KR", Lang::Ko),
        ("ja-JP", Lang::Ja),
        ("zh-CN", Lang::ZhHans),
        ("zh-SG", Lang::ZhHans),
        ("zh-TW", Lang::ZhHant),
        ("zh-HK", Lang::ZhHant),
        ("zh-MO", Lang::ZhHant),
        ("zh-Hant-HK", Lang::ZhHant),
        ("de-DE", Lang::De),
        ("es-MX", Lang::Es),
        ("fr-CA", Lang::Fr),
        ("pt-PT", Lang::PtBr),
        ("pt-BR", Lang::PtBr),
        ("pl-PL", Lang::Pl),
        ("ar-SA", Lang::En),
        ("", Lang::En),
    ] {
        assert_eq!(resolve(LangSetting::System, locale), expected, "{locale}");
    }
}

#[test]
fn fixed_languages_ignore_system_locale_and_shorthands_follow_spec() {
    assert_eq!(Lang::ALL.len(), 10);
    for lang in Lang::ALL {
        let setting = LangSetting::parse(lang.code(), "ja-JP");
        assert_eq!(setting, LangSetting::Fixed(lang));
        assert_eq!(resolve(setting, "zh-TW"), lang);
    }
    for (value, system, expected) in [
        ("zh", "zh-HK", Lang::ZhHant),
        ("zh", "en-US", Lang::ZhHans),
        ("pt", "en-US", Lang::PtBr),
        ("unsupported", "ko-KR", Lang::En),
        ("", "ko-KR", Lang::En),
        ("system", "ko-KR", Lang::Ko),
    ] {
        assert_eq!(resolve(LangSetting::parse(value, system), system), expected);
    }
    assert_eq!(LangSetting::default(), LangSetting::System);
}

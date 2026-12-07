use oriel_core::{
    catalogue::{fallback, format_pattern, lookup, missing_count, raw, t, Key},
    language::Lang,
};

#[test]
fn every_key_is_used_by_production_source() {
    fn collect(directory: &std::path::Path, source: &mut String) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect(&path, source);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let text = std::fs::read_to_string(path).unwrap();
                source.push_str(text.split("#[cfg(test)]").next().unwrap());
            }
        }
    }
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let mut source = String::new();
    for name in [
        "oriel-core",
        "oriel-ui",
        "oriel-fs",
        "oriel-ops",
        "oriel-shell",
        "oriel-preview",
    ] {
        collect(&crates.join(name).join("src"), &mut source);
    }
    for key in Key::ALL {
        let token = format!("Key::{}", key.name());
        assert!(
            source
                .match_indices(&token)
                .any(|(index, _)| source[index + token.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| !c.is_alphanumeric() && c != '_')),
            "unused key {}",
            key.name()
        );
    }
}

#[test]
fn feature_errors_use_the_process_language_without_changing_explicit_lookups() {
    use oriel_core::catalogue::{current, set_language};
    set_language(Lang::En, false);
    assert_eq!(
        oriel_core::connections::ConnectionInfo::default().validate(),
        Err("Host is required")
    );
    set_language(Lang::ZhHans, false);
    assert_eq!(
        oriel_core::connections::ConnectionInfo::default().validate(),
        Err("主机不能为空")
    );
    assert_eq!(current(Key::Home), "主页");
    assert_eq!(t(Lang::En, Key::Home), "Home");
    set_language(Lang::En, false);
}

#[test]
fn catalogue_uses_key_ids_and_safe_legacy_translations() {
    assert_eq!(t(Lang::En, Key::Home), "Home");
    assert_eq!(t(Lang::ZhHans, Key::Home), "主页");
    assert_eq!(t(Lang::Ko, Key::Home), "홈");
    assert_eq!(t(Lang::En, Key::Open), "Open");
    assert_eq!(t(Lang::ZhHans, Key::Open), "打开");
    for lang in Lang::ALL {
        assert_eq!(
            missing_count(lang),
            Key::ALL
                .iter()
                .filter(|&&k| raw(lang, k).is_empty())
                .count()
        );
        for key in Key::ALL {
            assert!(!t(lang, key).is_empty(), "{} {key:?}", lang.code());
        }
    }
}

#[test]
fn english_and_simplified_chinese_have_every_unique_key() {
    let mut names = std::collections::HashSet::new();
    for key in Key::ALL {
        assert!(names.insert(key.name()));
        assert!(!raw(Lang::En, key).is_empty(), "{key:?}");
        assert!(!raw(Lang::ZhHans, key).is_empty(), "{key:?}");
    }
    assert_eq!(fallback("本地", "English", "Key"), "本地");
    assert_eq!(fallback("", "English", "Key"), "English");
    assert_eq!(fallback("", "", "Key"), "Key");
}

#[test]
fn settings_copy_does_not_expose_internal_milestone_names() {
    for lang in Lang::ALL {
        for key in Key::ALL
            .into_iter()
            .filter(|key| key.name().starts_with("Settings_"))
        {
            let text = t(lang, key);
            assert!(
                !text.contains("M9.") && !text.contains("M10"),
                "{} {}: {text}",
                lang.code(),
                key.name()
            );
        }
    }
}

#[test]
fn placeholders_are_formatted_once_and_preserve_argument_braces() {
    let args: [&dyn std::fmt::Display; 2] = [&"a{1}", &7];
    assert_eq!(
        format_pattern("{{{0}}} / {1} / {0}", &args),
        "{a{1}} / 7 / a{1}"
    );
    assert_eq!(format_pattern("项目 {0}", &[&"中文 😀"]), "项目 中文 😀");
    assert_eq!(format_pattern("{2} tail {", &[&"unused"]), "{2} tail {");
}

#[test]
fn pseudo_strings_are_static_wrapped_and_expanded() {
    let normal = lookup(Lang::En, Key::Home, false);
    let pseudo = lookup(Lang::En, Key::Home, true);
    assert!(pseudo.starts_with("[!! ") && pseudo.ends_with(" !!]"));
    let body = pseudo
        .strip_prefix("[!! ")
        .unwrap()
        .strip_suffix(" !!]")
        .unwrap();
    assert!(body.chars().count() * 10 >= normal.chars().count() * 14);
}

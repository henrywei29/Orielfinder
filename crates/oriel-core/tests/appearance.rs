use oriel_core::{
    fonts::*,
    iconpack::*,
    product_icon::ProductIconId,
    settings::{schema, Settings},
    view_mode::*,
};

#[test]
fn font_catalogue_fallbacks_and_protected_sources() {
    assert_eq!(FONT_CATALOG.len(), 14);
    for language in ["zh-Hans", "zh-Hant", "ja", "en", "ko"] {
        for key in ["Inter", "Geist", "Segoe UI Variable"] {
            let plan = resolve_font_spec(Some(key), language);
            assert_eq!(plan.key, key);
            assert_eq!(
                plan.extra_cjk.is_some(),
                language == "zh-Hans" && key != "Segoe UI Variable"
            );
            assert!(plan.spec.contains(cjk_fallback_order(language)[0]));
            assert!(should_replace_font(&plan.spec));
        }
    }
    assert_eq!(
        resolve_font_spec(Some("unknown"), "en").key,
        "Segoe UI Variable"
    );
    assert_eq!(resolve_font_spec(Some(" "), "en").key, "Segoe UI Variable");
    assert_eq!(cjk_fallback_order("zh-TW")[0], "Microsoft JhengHei UI");
    assert_eq!(cjk_fallback_order("zh-HK")[0], "Microsoft JhengHei UI");
    assert_eq!(cjk_fallback_order("en")[0], "Microsoft YaHei UI");
    assert_eq!(cjk_fallback_order("ko")[0], "Malgun Gothic");
    assert_eq!(cjk_fallback_order("ja-JP")[0], "Yu Gothic UI");
    for source in [
        "Segoe Fluent Icons",
        "Segoe MDL2 Assets",
        "Cascadia protected",
        "Consolas protected",
        "remixicon",
        "Phosphor",
        "tabler-icons",
        "/Assets/Fonts/a.ttf",
        "ms-appx:font",
    ] {
        assert!(!should_replace_font(source), "{source}");
    }
    for key in ["Consolas", "Cascadia Code", "Courier New"] {
        let plan = resolve_font_spec(Some(key), "en");
        assert!(should_replace_font(&plan.spec));
        assert!(should_replace_font(key));
    }
    assert!(should_replace_font(""));
}

#[test]
fn scale_density_width_and_product_icon_contract() {
    let m = Metrics::new(3.5, 2.5);
    assert_eq!(
        (
            m.level(),
            m.item_font_xl(),
            m.address_font(),
            m.address_icon_font()
        ),
        (3, 16.5, 13.5, 15.5)
    );
    assert_eq!(
        (
            m.miller_column_width(),
            m.sidebar_default_width(),
            m.chrome_font(11.)
        ),
        (235., 218., 14.)
    );
    assert_eq!(m.chrome_font(0.), 7.);
    assert_eq!(list_column_width(Some(900.)), 500.);
    let spec = schema::find("Density").unwrap();
    for (raw, expected) in [
        (serde_json::json!("compact"), "0"),
        (serde_json::json!("comfortable"), "2"),
        (serde_json::json!("spacious"), "4"),
        (serde_json::json!(3.5), "3.5"),
        (serde_json::json!("3.5"), "3.5"),
        (serde_json::json!(-1), "0"),
        (serde_json::json!(15), "12"),
    ] {
        assert_eq!(spec.normalize(raw), expected);
    }
    let mut settings = Settings::default();
    settings.set_number("CustomSidebarWidth", 320.);
    assert!(settings.remove("CustomSidebarWidth").is_some());
    assert!(settings.json("CustomSidebarWidth").is_none());
    assert_eq!(settings.get_string("IconPack").as_deref(), Some("system"));
    assert_eq!(ProductIconId::parse("classic"), ProductIconId::Classic);
    assert_eq!(
        ProductIconId::parse("bad").relative_path(),
        "product-icons/blue.ico"
    );
}

#[test]
fn real_icon_pack_json_and_glyph_tables() {
    for (id, count, name, glyph) in [
        (IconPackId::Remix, 82, "ri-FOLDER-fill", 0xED61),
        (IconPackId::Phosphor, 89, "FILE", 0xE230),
        (IconPackId::Tabler, 100, "FILE", 0xEAA4),
    ] {
        assert_eq!(id.glyph_names().len(), count);
        assert_eq!(id.glyph(name), glyph);
        assert_eq!(id.glyph("\\uEABC"), 0xEABC);
        assert_eq!(id.glyph("&#xEABC;"), 0xEABC);
        let (dir, json) = id.asset_dir_and_json().unwrap();
        let source = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets/iconpacks")
                .join(dir)
                .join(json),
        )
        .unwrap();
        let pack = IconPack::parse(id, &source).unwrap();
        assert_eq!(
            pack.lookup_extension(".CS", false),
            pack.lookup_extension("cs", false)
        );
        assert_eq!(
            pack.lookup_extension("unknown-extension", false),
            pack.default_style(false)
        );
        assert!(pack.codepoints().contains(&id.structural().folder_open));
        assert_ne!(pack.folder_style(false, false).0, 0);
    }
    let pack = IconPack::parse(IconPackId::Remix, r##"{/* comment */ "defaultIcon":"file-fill", "defaultColor":"#4285C9", "mappings":[{"extensions":["cs",],"icon":"folder-fill","color":"#FFD54F",},],}// end"##).unwrap();
    assert_eq!(pack.lookup_extension(".Cs", false), (0xED61, 0xFFD54F));
    // Legacy IconService truncates channels rather than rounding them.
    assert_eq!(darken_for_light_theme(0), 0x262626);
    assert_eq!(darken_for_light_theme(0xFFFFFF), 0xBFBFBF);
    assert_eq!(darken_for_light_theme(0xFF0000), 0xBF0000);
    assert_eq!(darken_for_light_theme(0xFFD54F), 0xFABE00);
}

#[test]
fn scale_clears_persisted_sidebar_width_and_broadcasts_removal() {
    use oriel_core::settings::SettingsStore;
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "appearance-settings-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let mut initial = Settings::default();
    initial.set_number("CustomSidebarWidth", 333.);
    let store = SettingsStore::new(&initial, root.join("settings.json"));
    let mut window = store.snapshot();
    let change = store
        .set("iconFontScale", serde_json::json!(2.5))
        .unwrap()
        .unwrap();
    assert!(change.keys.iter().any(|k| k == "CustomSidebarWidth"));
    store.apply_change(&mut window, &change);
    assert!(window.json("CustomSidebarWidth").is_none());
    store.flush_current().unwrap();
    let (loaded, _) = Settings::load(store.path()).unwrap();
    assert!(loaded.json("CustomSidebarWidth").is_none());
    store
        .set("CustomSidebarWidth", serde_json::json!(310.))
        .unwrap();
    let removed = store.remove("CustomSidebarWidth").unwrap().unwrap();
    assert!(removed.keys.iter().any(|k| k == "CustomSidebarWidth"));
    store.close().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn s2_pack_semantics() {
    assert_eq!(IconPackId::Remix.glyph("ri-table-fill"), 0xF1DD);
    assert_eq!(IconPackId::Remix.structural().cd_rom, 0xEC35);
    let phosphor = IconPackId::Phosphor.structural();
    assert_eq!(phosphor.split_view, 0xE462);
    assert_eq!(phosphor.cloud, 0xE1AA);
    assert_eq!(phosphor.cd_rom, IconPackId::Phosphor.glyph("disc"));
    assert_eq!(phosphor.recycle_bin_full, 0xE4A6);
    let tabler = IconPackId::Tabler.structural();
    assert_eq!(tabler.split_view, 0xEAD4);
    assert_eq!(tabler.chevron_right, 0xEA61);
    assert_eq!(IconPackId::Tabler.glyph("hash"), 0xEABC);
}

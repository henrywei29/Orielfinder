use super::*;

#[test]
fn website_spellings_and_errors() {
    for (input, expected) in [
        ("Example.COM.", "example.com"),
        ("www.example.com:8042", "example.com"),
        ("例子.测试", "xn--fsqu00a.xn--0zwm56d"),
        ("xn--fsqu00a.xn--0zwm56d", "xn--fsqu00a.xn--0zwm56d"),
        ("127.0.0.1:80", "127.0.0.1"),
        ("[2001:db8::1]:443", "2001:db8::1"),
        ("[2001:db8::1]", "2001:db8::1"),
        ("2001:db8::1", "2001:db8::1"),
    ] {
        assert_eq!(normalize_host(input).as_deref(), Ok(expected));
    }
    let address = [
        "HTTPS:",
        "//",
        "user@",
        "www.Example.COM.:80",
        "/a",
        "?",
        "x",
        "#f",
    ]
    .concat();
    assert_eq!(normalize_host(&address).as_deref(), Ok("example.com"));
    for (input, error) in [
        (" ", RuleError::Empty),
        ("*.test", RuleError::Wildcard),
        ("com", RuleError::SingleLabel),
        ("www.com", RuleError::SingleLabel),
        ("a..test", RuleError::InvalidHost),
        ("a.test:65536", RuleError::InvalidHost),
        ("a.test\\@b.test", RuleError::InvalidHost),
    ] {
        assert_eq!(normalize_host(input), Err(error));
    }
}

fn rule(host: &str, enabled: bool) -> Rule {
    Rule::new(host, vec![r"D:\one".into()], enabled).unwrap()
}

#[test]
fn disabled_child_falls_back_to_closest_parent_in_either_order() {
    let mut rules = Rules::default();
    rules.add(rule("b.a.portal.test", false)).unwrap();
    rules.add(rule("a.portal.test", true)).unwrap();
    rules.add(rule("portal.test", true)).unwrap();
    assert_eq!(
        rules.matching("x.b.a.portal.test").map(Rule::host),
        Some("a.portal.test")
    );
}

#[test]
fn unicode_rule_matches_ascii_subdomains() {
    let mut rules = Rules::default();
    rules.add(rule("例子.测试", true)).unwrap();
    assert!(rules.matching("www.x.xn--fsqu00a.xn--0zwm56d").is_some());
    assert_eq!(
        rules.add(rule("xn--fsqu00a.xn--0zwm56d", true)),
        Err(RuleError::Duplicate)
    );
}

#[test]
fn importing_rows_discards_address_details_and_invalid_entries() {
    let site = ["https:", "//user@", "www.Portal.test:80", "/a"].concat();
    let rows = serde_json::json!([[site, ["D:/one"], true], ["bad", [], false]]);
    let spec = crate::settings::schema::find("DownloadRulesJson").unwrap();
    assert_eq!(spec.normalize(rows), r#"[["portal.test",["D:/one"],true]]"#);
}

#[test]
fn closest_enabled_site_requires_a_label_boundary() {
    let mut rules = Rules::default();
    rules.add(rule("example.com", true)).unwrap();
    rules.add(rule("a.example.com", true)).unwrap();
    rules.add(rule("b.a.example.com", false)).unwrap();
    rules.add(rule("127.0.0.1", true)).unwrap();
    assert_eq!(
        rules.add(rule("WWW.EXAMPLE.COM", false)),
        Err(RuleError::Duplicate)
    );
    for (host, expected) in [
        ("www.example.com", Some("example.com")),
        ("notexample.com", None),
        ("b.a.example.com", Some("a.example.com")),
        ("x.b.a.example.com", Some("a.example.com")),
        ("a.example.com.test", None),
        ("x.127.0.0.1", None),
        ("127.0.0.1", Some("127.0.0.1")),
    ] {
        assert_eq!(rules.matching(host).map(Rule::host), expected);
    }
}

#[test]
fn bad_rows_do_not_replace_the_primary_destination_or_discard_neighbors() {
    assert_eq!(Rule::new("a.test", vec![], false), Err(RuleError::NoFolder));
    assert_eq!(
        Rule::new("a.test", vec!["D:relative".into()], true),
        Err(RuleError::InvalidFolder)
    );
    let input = serde_json::json!([
        ["www.a.test", ["D:/One", "d:\\one\\", "D:/two"], true],
        ["a.test", ["D:/other"], true],
        ["bad.test", ["relative", "D:/two"], true],
        null,
        ["b.test", ["D:/three"], false]
    ]);
    let rules = Rules::from_json(&input.to_string());
    assert_eq!(rules.entries().len(), 2);
    assert_eq!(
        rules.entries()[0].folders(),
        &[PathBuf::from("D:/One"), PathBuf::from("D:/two")]
    );
    assert!(!rules.entries()[1].enabled());
    assert_eq!(Rules::from_json(&rules.to_json()), rules);
}

#[test]
fn excluded_sites_cover_their_subdomains_and_store_only_names() {
    let mut sites = ExcludedSites::default();
    sites.set("portal.test", true);
    sites.set("files.portal.test", true);
    assert_eq!(sites.entries(), ["portal.test"], "already covered");
    for (host, expected) in [
        ("portal.test", true),
        ("files.portal.test", true),
        ("myportal.test", false),
        ("test", false),
        ("", false),
    ] {
        assert_eq!(sites.contains(host), expected, "{host}");
    }
    assert_eq!(sites.to_json(), r#"["portal.test"]"#);

    sites.set("10.0.0.1", true);
    assert!(!sites.contains("9.10.0.0.1"));
    // The popup knows only the subdomain that the user is on.
    sites.set("files.portal.test", false);
    assert_eq!(sites.entries(), ["10.0.0.1"]);

    let imported = serde_json::json!(["https://user@www.Portal.test/a?b", 5, "portal.test", "*"]);
    let sites = ExcludedSites::from_value(&imported);
    assert_eq!(sites.entries(), ["portal.test"]);
    let text = Value::String(sites.to_json());
    assert_eq!(ExcludedSites::from_value(&text), sites);
    assert_eq!(ExcludedSites::from_value(&"{".into()), Default::default());
}

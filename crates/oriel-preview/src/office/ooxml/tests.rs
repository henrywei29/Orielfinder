use super::*;

fn relationship(kind: &str, id: &str) -> String {
    format!(
        r#"<Relationship Id="{id}" Type="{kind}" Target="https://invalid.example/" TargetMode="Ext&#101;rnal"/>"#
    )
}

fn rels(body: &str) -> String {
    format!(r#"<Relationships xmlns="{PACKAGE_REL}">{body}</Relationships>"#)
}

#[test]
fn compound_file_header_is_distinct_from_garbage() {
    let header = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
    assert_eq!(check_package(&header), Package::Protected);
    assert_eq!(check_package(b"not a ZIP"), Package::Unsafe);
}

#[test]
fn strips_word_excel_and_drawing_hyperlinks() {
    for (ns, name, keep, links) in [
        (
            "http://purl.oclc.org/ooxml/wordprocessingml/main",
            "hyperlink",
            "<z:r><z:t>keep</z:t></z:r>",
            STRICT_REL,
        ),
        (
            "http://schemas.openxmlformats.org/spreadsheetml/2006/main",
            "hyperlink",
            "",
            REL,
        ),
        (
            "http://schemas.openxmlformats.org/drawingml/2006/main",
            "hlinkClick",
            "",
            REL,
        ),
        (
            "http://schemas.openxmlformats.org/drawingml/2006/main",
            "hlinkMouseOver",
            "",
            REL,
        ),
    ] {
        let owner = format!(
            r#"<z:root xmlns:z="{ns}" xmlns:y="{links}"><z:{name} y:id="rId1">{keep}</z:{name}><z:other/></z:root>"#
        );
        let rel = rels(&relationship(&format!("{links}/hyperlink"), "rId1"));
        let package = zip::fixture(&[("p/file.xml", &owner), ("p/_rels/file.xml.rels", &rel)]);
        let Package::Rewritten(bytes) = check_package(&package) else {
            panic!("expected rewrite for {ns}");
        };
        let entries = zip::read(&bytes).unwrap();
        let owner = entries[0].inflate().unwrap();
        let rel = entries[1].inflate().unwrap();
        assert!(!std::str::from_utf8(&owner).unwrap().contains(name));
        assert!(std::str::from_utf8(&owner)
            .unwrap()
            .contains(&format!("{keep}<z:other/>")));
        assert!(!std::str::from_utf8(&rel).unwrap().contains("rId1"));
        assert_eq!(check_package(&bytes), Package::Clean);
    }
}

#[test]
fn rejects_external_resources_duplicate_ids_wrong_references_and_dtd() {
    let hyperlink = relationship(&format!("{REL}/hyperlink"), "x");
    let wrong_ref = format!(r#"<foo xmlns:r="{REL}" r:id="x"/>"#);
    for (part, relationships) in [
        ("<foo/>", rels(&relationship(&format!("{REL}/image"), "x"))),
        ("<foo/>", rels(&format!("{hyperlink}{hyperlink}"))),
        (wrong_ref.as_str(), rels(&hyperlink)),
        (
            "<!DOCTYPE foo [<!ENTITY x SYSTEM 'file:///x'>]><foo/>",
            rels(""),
        ),
    ] {
        assert_eq!(
            check_package(&zip::fixture(&[
                ("p/a.xml", part),
                ("p/_rels/a.xml.rels", &relationships)
            ])),
            Package::Unsafe
        );
    }
}

#[test]
fn caps_parts_counts_and_checks_zip_headers() {
    let big = format!("<a>{}</a>", "a".repeat(XML_LIMIT));
    assert_eq!(
        check_package(&zip::fixture(&[("a.xml", &big)])),
        Package::Unsafe
    );
    let names = (0..=10_000).map(|i| format!("{i}.bin")).collect::<Vec<_>>();
    let parts = names.iter().map(|s| (s.as_str(), "")).collect::<Vec<_>>();
    assert_eq!(check_package(&zip::fixture(&parts)), Package::Unsafe);
    let mut encrypted = zip::fixture(&[("a.xml", "<a/>")]);
    encrypted[6] = 1;
    assert_eq!(check_package(&encrypted), Package::Unsafe);
}

#[test]
fn retains_namespace_bindings_from_unwrapped_word_element() {
    let word = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let owner = format!(
        r#"<p:b xmlns:p="{word}" xmlns:r="{REL}"><q:hyperlink xmlns:q="{word}" r:id="x"><q:r/></q:hyperlink></p:b>"#
    );
    let rel = rels(&relationship(&format!("{REL}/hyperlink"), "x"));
    let bytes = zip::fixture(&[("a.xml", &owner), ("_rels/a.xml.rels", &rel)]);
    let Package::Rewritten(bytes) = check_package(&bytes) else {
        panic!("expected rewrite");
    };
    let entries = zip::read(&bytes).unwrap();
    let text = entries[0].inflate().unwrap();
    assert!(std::str::from_utf8(&text)
        .unwrap()
        .contains(&format!("<q:r xmlns:q=\"{word}\"/>")));
}

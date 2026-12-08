use oriel_core::tags::{editor_name, label_uri, parse_label_uri, FolderTagColor};

#[test]
fn editor_names_trim_truncate_unicode_scalars_and_empty_restores_default() {
    assert_eq!(editor_name("  Red name  ").unwrap(), "Red name");
    assert_eq!(editor_name(" \u{3000} ").unwrap(), "");
    for ch in ["a", "中", "😀"] {
        assert_eq!(
            editor_name(&format!(" {} ", ch.repeat(40))).unwrap(),
            ch.repeat(40)
        );
        assert_eq!(editor_name(&ch.repeat(41)).unwrap(), ch.repeat(40));
    }
    assert!(editor_name("bad\nname").is_err());
}

#[test]
fn labels_root_is_canonical_and_does_not_accept_the_no_tag_category() {
    assert_eq!(parse_label_uri("labels://"), Some(FolderTagColor::None));
    assert_eq!(label_uri(FolderTagColor::None), "labels://");
    assert_eq!(parse_label_uri("labels://None"), None);
    assert_eq!(parse_label_uri("labels://Red"), Some(FolderTagColor::Red));
}

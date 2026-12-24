use super::*;

fn types() -> Vec<FileTypeFilter> {
    ["*.docx;*.doc", "*.pdf", "*.*", "a*;*.tar.gz;*.gz"]
        .map(|spec| FileTypeFilter {
            label: "文字 \"📄\"".into(),
            spec: spec.into(),
        })
        .into()
}

#[test]
fn wire_preserves_modes_unicode_native_paths_and_integers() {
    let path = PathBuf::from(OsString::from_wide(&[68, 58, 92, 0xd800]));
    for mode in [
        PickerMode::Save,
        PickerMode::OpenSingle,
        PickerMode::OpenMulti,
        PickerMode::PickFolders,
    ] {
        let req = PickerRequest {
            mode,
            options: u32::MAX,
            title: Some("\n\\🗁".into()),
            ok_label: None,
            file_name_label: Some(String::new()),
            initial_folder: Some(path.clone()),
            initial_file_name: "资料".into(),
            default_ext: Some(".pdf".into()),
            file_types: types(),
            file_type_index: 4,
            owner_hwnd: isize::MIN,
        };
        assert_eq!(
            PickerRequest::from_json_str(&req.to_json_string()).unwrap(),
            req
        );
    }
    for res in [
        PickerResponse::Cancelled,
        PickerResponse::Accepted {
            paths: vec!["D:\\é".into(), path.clone()],
            file_type_index: 2,
        },
        PickerResponse::FallbackToNative {
            folder: Some(path),
            file_name: "原名".into(),
            file_type_index: 0,
        },
        PickerResponse::FallbackToNative {
            folder: None,
            file_name: String::new(),
            file_type_index: u32::MAX,
        },
    ] {
        assert_eq!(
            PickerResponse::from_json_str(&res.to_json_string()).unwrap(),
            res
        );
    }
    for bad in [
        "null",
        "{}",
        r#"{"kind":"Accepted","paths":[42],"file_type_index":1}"#,
        r#"{"kind":"Accepted","paths":[],"file_type_index":4294967296}"#,
    ] {
        assert!(PickerResponse::from_json_str(bad).is_err());
        assert!(PickerRequest::from_json_str(bad).is_err());
    }
}

#[test]
fn masks() {
    assert_eq!(
        parse_filter_patterns(" ; *.doc ;*.DOCX; "),
        ["*.doc", "*.DOCX"]
    );
    for (name, mask) in [
        ("README", "*.*"),
        ("README", "*"),
        ("offer.DOC", "*.docx;*.doc"),
        ("archive.tar.gz", "*.tar.gz"),
        ("Ä文.PdF", "ä?.pdf"),
        ("Straße", "STRASSE"),
        ("foo.bar.txt", "f*o.*.t?t"),
    ] {
        assert!(matches_filter_spec(name, mask), "{name} {mask}");
    }
    for (name, mask) in [
        ("a.docx.exe", "*.docx;*.doc"),
        ("foo", "?o"),
        ("a.gz", "*.tar.gz"),
    ] {
        assert!(!matches_filter_spec(name, mask));
    }
}

#[test]
fn save_and_switch_extensions() {
    for (name, index, ext, expected) in [
        (" file ", 1, None, "file.docx"),
        ("file.DoC", 1, Some("pdf"), "file.DoC"),
        ("file.txt", 2, None, "file.txt.pdf"),
        (" \"file\" ", 1, None, "file"),
        ("a.zip", 3, None, "a.zip"),
        ("a", 3, Some(" .txt "), "a.txt"),
        ("a", 4, None, "a.tar.gz"),
        ("a", 0, Some("pdf"), "a.pdf"),
        ("a.PDF", 99, Some(".pdf"), "a.PDF"),
    ] {
        assert_eq!(
            resolve_save_file_name(name, ext, &types(), index).unwrap(),
            expected
        );
    }
    for (name, old, new, expected) in [
        ("letter.DOCX", 1, 2, "letter.pdf"),
        ("a.tar.gz", 4, 1, "a.docx"),
        ("file", 1, 2, "file.pdf"),
        ("hi.doc", 1, 3, "hi.doc"),
        ("\"a.doc\"", 1, 2, "\"a.doc\""),
        ("", 1, 2, ""),
    ] {
        assert_eq!(
            switch_filter_file_name(name, old, new, None, &types()),
            expected
        );
    }
}

#[test]
fn invalid_components_even_when_quoted() {
    for name in [
        "", " ", ".", "..", "\"\"", "a/", "a\\b", ":", "<", ">", "\"", "|", "?", "*", "a\0",
        "a\tb", "a.", "\"a \"", "CON", "PRN.txt", "aux.a", "nUl", "com1", "LPT9.zip", "con .txt",
    ] {
        assert!(
            resolve_save_file_name(name, None, &types(), 1).is_err(),
            "{name:?}"
        );
    }
    for name in ["com0", "lpt10", "concept", "a.b.c"] {
        assert!(resolve_save_file_name(name, None, &[], 0).is_ok());
    }
}

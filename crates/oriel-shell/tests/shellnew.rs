use oriel_shell::shellnew::*;
use std::{collections::BTreeMap, path::Path};
#[derive(Default)]
struct Registry {
    values: BTreeMap<(String, String), Value>,
    keys: BTreeMap<String, Vec<String>>,
}
impl RegistryView for Registry {
    fn value(&self, k: &str, n: &str) -> Option<Value> {
        self.values.get(&(k.into(), n.into())).cloned()
    }
    fn indirect(&self, text: &str) -> Option<String> {
        (text == "@shell32.dll,-1").then(|| "本地化名称".to_string())
    }
    fn subkeys(&self, k: &str) -> Vec<String> {
        self.keys.get(k).cloned().unwrap_or_default()
    }
}
#[test]
fn fake_registry_priorities_nested_progid_fallback_and_sort() {
    let mut r = Registry::default();
    r.keys.insert(
        "".into(),
        vec![".z".into(), ".a".into(), ".bin".into(), ".cmd".into()],
    );
    r.values.insert(
        (".z\\ShellNew".into(), "NullFile".into()),
        Value::Bytes(vec![]),
    );
    r.values.insert(
        (".z\\ShellNew".into(), "Data".into()),
        Value::Bytes(vec![9]),
    );
    r.values
        .insert((".z".into(), "".into()), Value::String("Z.Type".into()));
    r.values
        .insert(("Z.Type".into(), "".into()), Value::String("Zulu".into()));
    r.keys.insert(".a".into(), vec!["A.Type".into()]);
    r.values.insert(
        (".a\\A.Type\\ShellNew".into(), "FileName".into()),
        Value::String("template".into()),
    );
    r.values.insert(
        (".bin\\ShellNew".into(), "Data".into()),
        Value::Bytes(vec![0, 255]),
    );
    r.values.insert(
        (".cmd\\ShellNew".into(), "Command".into()),
        Value::String("maker %1".into()),
    );
    let entries = scan_view(&r, |_| Some("resolved".into()));
    assert_eq!(entries.len(), 5);
    assert_eq!(entries.last().unwrap().display_name, "Zulu");
    assert_eq!(entries.last().unwrap().template, Template::Empty);
    assert_eq!(
        entries.iter().find(|e| e.ext == ".a").unwrap().template,
        Template::Copy("resolved".into())
    );
    assert!(entries.iter().any(|e| e.ext == ".txt"));
    assert_eq!(
        entries.iter().find(|e| e.ext == ".bin").unwrap().template,
        Template::Data(vec![0, 255])
    );
    assert_eq!(
        entries.iter().find(|e| e.ext == ".cmd").unwrap().template,
        Template::Command("maker %1".into())
    );
}
#[test]
fn shellnew_numbering_and_command_quoting() {
    assert_eq!(
        unique_name("Text.txt", |s| s == "Text.txt" || s == "Text (2).txt"),
        "Text (3).txt"
    );
    for input in ["maker %1", "maker \"%1\""] {
        assert_eq!(
            command_line(input, Path::new(r"D:\codex\a b.txt")),
            r#"maker "D:\codex\a b.txt""#
        );
    }
}

#[test]
fn real_registry_scan_is_read_only_and_has_a_text_document() {
    let entries = oriel_shell::shellnew::scan();
    assert!(entries.iter().any(|e| e.ext.eq_ignore_ascii_case(".txt")));
    let mut sorted = entries.clone();
    sorted.sort_by_key(|e| e.display_name.to_lowercase());
    assert_eq!(
        entries.iter().map(|e| &e.display_name).collect::<Vec<_>>(),
        sorted.iter().map(|e| &e.display_name).collect::<Vec<_>>()
    );
}
#[test]
fn friendly_type_name_wins_and_indirect_strings_resolve() {
    let mut r = Registry::default();
    r.keys
        .insert("".into(), vec![".a".into(), ".b".into(), ".c".into()]);
    for ext in [".a", ".b", ".c"] {
        r.values.insert(
            (format!(r"{ext}\ShellNew"), "NullFile".into()),
            Value::Bytes(vec![]),
        );
        r.values
            .insert((ext.into(), "".into()), Value::String(format!("{ext}file")));
        r.values.insert(
            (format!("{ext}file"), "".into()),
            Value::String("English".into()),
        );
    }
    r.values.insert(
        (".afile".into(), "FriendlyTypeName".into()),
        Value::String("@shell32.dll,-1".into()),
    );
    r.values.insert(
        (".bfile".into(), "FriendlyTypeName".into()),
        Value::String("Plain".into()),
    );
    r.values.insert(
        (".cfile".into(), "FriendlyTypeName".into()),
        Value::String("@missing.dll,-9".into()),
    );
    let entries = scan_view(&r, |_| None);
    let name = |ext: &str| {
        entries
            .iter()
            .find(|e| e.ext == ext)
            .unwrap()
            .display_name
            .clone()
    };
    assert_eq!(name(".a"), "本地化名称");
    assert_eq!(name(".b"), "Plain");
    // An indirect string that does not resolve falls back to the ProgID default.
    assert_eq!(name(".c"), "English");
}

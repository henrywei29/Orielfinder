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

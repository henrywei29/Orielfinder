use std::{collections::BTreeMap, env, fs, path::PathBuf};
mod build_stamp;

const LANGS: [&str; 10] = [
    "en", "ko", "ja", "zh-Hans", "zh-Hant", "de", "es", "fr", "pt-BR", "pl",
];

fn read(path: &std::path::Path) -> BTreeMap<String, String> {
    println!("cargo:rerun-if-changed={}", path.display());
    let text = fs::read_to_string(path).expect("read locale catalogue");
    let mut result = BTreeMap::new();
    for (line, value) in text.lines().enumerate() {
        if value.is_empty() || value.starts_with('#') {
            continue;
        }
        let (key, value) = value
            .split_once('\t')
            .unwrap_or_else(|| panic!("{}:{}: expected key<TAB>text", path.display(), line + 1));
        assert!(
            !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "invalid catalogue key: {key}"
        );
        let mut decoded = String::new();
        let mut chars = value.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                decoded.push(c);
                continue;
            }
            decoded.push(match chars.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some('\\') => '\\',
                other => panic!("invalid catalogue escape in {key}: {other:?}"),
            });
        }
        assert!(
            result.insert(key.to_owned(), decoded).is_none(),
            "duplicate key: {key}"
        );
    }
    result
}

fn main() {
    build_stamp::emit();
    println!("cargo:rerun-if-changed=build.rs");
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("locales");
    let tables: Vec<_> = LANGS
        .iter()
        .map(|lang| read(&root.join(format!("{lang}.txt"))))
        .collect();
    let keys: Vec<_> = tables[0].keys().cloned().collect();
    for table in &tables {
        for key in table.keys() {
            assert!(tables[0].contains_key(key), "unknown locale key: {key}");
        }
    }
    let count = keys.len();
    let mut code = format!("#[allow(non_camel_case_types)]\n#[derive(Clone,Copy,Debug,PartialEq,Eq)]\n#[repr(usize)]\npub enum Key {{ {} }}\n", keys.join(","));
    code.push_str(&format!("impl Key {{ pub const ALL: [Self; {count}] = [{}]; pub const fn name(self) -> &'static str {{ KEY_NAMES[self as usize] }} }}\n",
        keys.iter().map(|key|format!("Self::{key}")).collect::<Vec<_>>().join(",")));
    code.push_str(&format!("static KEY_NAMES: [&str; {count}] = {keys:?};\n"));
    let rows: Vec<Vec<_>> = tables
        .iter()
        .map(|table| {
            keys.iter()
                .map(|key| table.get(key).cloned().unwrap_or_default())
                .collect()
        })
        .collect();
    code.push_str(&format!("static RAW: [[&str; {count}]; 10] = {rows:?};\n"));
    let missing: Vec<_> = rows
        .iter()
        .map(|row| row.iter().filter(|v| v.is_empty()).count())
        .collect();
    code.push_str(&format!("const MISSING: [usize; 10] = {missing:?};\n"));
    let pseudo: Vec<Vec<_>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|value| {
                    if value.is_empty() {
                        String::new()
                    } else {
                        let extra = (value.chars().count() * 2).div_ceil(5);
                        format!("[!! {value}{} !!]", "~".repeat(extra))
                    }
                })
                .collect()
        })
        .collect();
    code.push_str(&format!(
        "#[cfg(not(feature = \"release\"))]\nstatic PSEUDO: [[&str; {count}]; 10] = {pseudo:?};\n"
    ));
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("catalogue.rs"), code).expect("write compiled catalogue");
}

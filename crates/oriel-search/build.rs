use pinyin::ToPinyinMulti;
use std::{collections::HashMap, env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Only these two Han ranges participate in Oriel's name matching. Intern
    // ordered reading lists, keeping the pinned dictionary on the build host.
    let mut groups = HashMap::new();
    let mut chars = Vec::new();
    let mut offsets = vec![0, 0]; // group zero has no readings
    let mut spellings = String::new();
    for ch in '\u{3400}'..='\u{9fff}' {
        let readings = ch
            .to_pinyin_multi()
            .filter(|_| !('\u{4dc0}'..'\u{4e00}').contains(&ch));
        let id = readings.map_or(0, |readings| {
            let group = readings
                .into_iter()
                .map(|p| p.plain())
                .collect::<Vec<_>>()
                .join(" ");
            *groups.entry(group).or_insert_with_key(|group| {
                let id = u16::try_from(offsets.len() - 1).expect("pinyin group count");
                spellings.push_str(group);
                offsets.push(spellings.len());
                id
            })
        });
        chars.push(id);
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("pinyin.rs"), format!(
        "static CHARS: [u16; {}] = {chars:?};\nstatic OFFSETS: [u32; {}] = {offsets:?};\nstatic SPELLINGS: &str = {spellings:?};",
        chars.len(), offsets.len()
    )).unwrap();
}

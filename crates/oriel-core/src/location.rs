//! Shared special locations. Argument parsing deliberately excludes word aliases.

mod provider;
pub use oriel_archive::{
    is_archive_file_name, is_browsable_archive_name, mentions_browsable_archive,
    safe_relative_path, BROWSABLE_EXTENSIONS,
};
pub use provider::{try_build_archive, Crumb, LocationKind, VirtualLocation};

/// UNC share roots keep their separator for navigation, but omit it in labels.
pub fn path_label(path: &std::path::Path) -> String {
    use std::path::{Component, Prefix};

    let text = path.to_string_lossy();
    if matches!(
        path.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    ) {
        text.trim_end_matches(['\\', '/']).to_owned()
    } else {
        text.into_owned()
    }
}

pub fn archive_location(path: &std::path::Path) -> Option<VirtualLocation> {
    VirtualLocation::from_path(path).filter(|l| l.kind() == LocationKind::Archive)
}
/// Call with the row's known kind to avoid a filesystem probe on the UI thread.
pub fn local_zip_root(path: &std::path::Path, is_dir: bool) -> Option<std::path::PathBuf> {
    let name = path.file_name()?.to_str()?;
    if !is_browsable_archive_name(name, is_dir)
        || !path.is_absolute()
        || VirtualLocation::from_path(path).is_some()
    {
        return None;
    }
    Some(format!("archive://{}", path.to_str()?.replace('/', "\\")).into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecialLocation {
    Home,
    RecycleBin,
}

pub const HOME_ADDRESS: &str = "::home::";
pub const RECYCLE_BIN_ADDRESS: &str = "shell:RecycleBinFolder";

fn normalize(input: &str) -> String {
    let input = input.trim();
    let input = input
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(input);
    let input = input.strip_suffix(['\\', '/']).unwrap_or(input);
    // Only ASCII spaces are collapsed; tabs and other internal whitespace stay literal.
    let mut normalized = String::new();
    let mut space = false;
    for ch in input.chars() {
        if ch != ' ' || !space {
            normalized.push(ch);
        }
        space = ch == ' ';
    }
    normalized.to_lowercase()
}

fn canonical(input: &str) -> Option<SpecialLocation> {
    match input {
        "::home::" => Some(SpecialLocation::Home),
        "shell:recyclebinfolder"
        | "shell:::{645ff040-5081-101b-9f08-00aa002f954e}"
        | "::{645ff040-5081-101b-9f08-00aa002f954e}" => Some(SpecialLocation::RecycleBin),
        _ => None,
    }
}

/// Address bar: canonical forms and the complete multilingual alias tables.
pub fn parse_address(input: &str) -> Option<SpecialLocation> {
    let input = normalize(input);
    canonical(&input).or(match input.as_str() {
        "home" | "홈" | "ホーム" | "主页" | "首頁" | "start" | "inicio" | "accueil" | "início"
        | "this pc" | "내 pc" | "내pc" | "pc" | "dieser pc" | "este equipo" | "ce pc"
        | "este computador" => Some(SpecialLocation::Home),
        "recycle bin" | "recyclebin" | "휴지통" | "ごみ箱" | "回收站" | "資源回收筒"
        | "papierkorb" | "papelera" | "corbeille" | "lixeira" => Some(SpecialLocation::RecycleBin),
        _ => None,
    })
}

/// Startup / forwarded argument: canonical forms only, preserving relative folders.
pub fn parse_argument(input: &str) -> Option<SpecialLocation> {
    canonical(&normalize(input))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &[&str] = &[
        "home",
        "홈",
        "ホーム",
        "主页",
        "首頁",
        "start",
        "inicio",
        "accueil",
        "início",
        "this pc",
        "내 pc",
        "내pc",
        "pc",
        "dieser pc",
        "este equipo",
        "ce pc",
        "este computador",
    ];
    const BIN: &[&str] = &[
        "recycle bin",
        "recyclebin",
        "휴지통",
        "ごみ箱",
        "回收站",
        "資源回收筒",
        "papierkorb",
        "papelera",
        "corbeille",
        "lixeira",
    ];

    fn variants(text: &str) -> Vec<String> {
        vec![
            text.into(),
            text.to_uppercase(),
            text.chars()
                .enumerate()
                .flat_map(|(i, ch)| {
                    if i % 2 == 0 {
                        ch.to_uppercase().collect::<Vec<_>>()
                    } else {
                        ch.to_lowercase().collect()
                    }
                })
                .collect(),
            format!("  \"{}\\\"  ", text.to_uppercase()),
            format!(" \"{text}/\" "),
            text.replace(' ', "   "),
        ]
    }

    #[test]
    fn every_word_alias_is_address_only() {
        for (words, location) in [
            (HOME, SpecialLocation::Home),
            (BIN, SpecialLocation::RecycleBin),
        ] {
            for word in words {
                for text in variants(word) {
                    assert_eq!(parse_address(&text), Some(location), "{text}");
                    assert_eq!(parse_argument(&text), None, "{text}");
                }
            }
        }
    }

    #[test]
    fn canonical_forms_work_in_both_parsers() {
        for (text, location) in [
            (HOME_ADDRESS, SpecialLocation::Home),
            (RECYCLE_BIN_ADDRESS, SpecialLocation::RecycleBin),
            (
                "shell:::{645FF040-5081-101B-9F08-00AA002F954E}",
                SpecialLocation::RecycleBin,
            ),
            (
                "::{645FF040-5081-101B-9F08-00AA002F954E}",
                SpecialLocation::RecycleBin,
            ),
        ] {
            for text in variants(text) {
                assert_eq!(parse_address(&text), Some(location), "{text}");
                assert_eq!(parse_argument(&text), Some(location), "{text}");
            }
        }
    }

    #[test]
    fn other_locations_and_extra_syntax_are_rejected() {
        for text in [
            "",
            "shell:Downloads",
            "C:\\",
            "recycle",
            "shell:RecycleBinFolder\\sub",
            "::{00000000-0000-0000-0000-000000000000}",
            "\"::home::x\"",
            "::home:://",
            "::home:: /",
            "\"\"home\"\"",
            "this\tpc",
            "shell:::645FF040-5081-101B-9F08-00AA002F954E",
        ] {
            assert_eq!(parse_address(text), None, "{text}");
            assert_eq!(parse_argument(text), None, "{text}");
        }
    }
}

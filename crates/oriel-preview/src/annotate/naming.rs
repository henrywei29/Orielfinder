//! Export file names (08 §6.5): `{stem}_标记.pdf`, then `{stem}_标记 (2).pdf`, … The
//! caller creates each candidate with `CREATE_NEW` and moves on when it exists.
use oriel_core::{
    catalogue::{raw, Key},
    language::Lang,
};
pub const MAX_STEM_CHARS: usize = 120;
// Spec 08's stable filename suffix is independent of the display language.
pub const SUFFIX: &str = raw(Lang::ZhHans, Key::Text_naming_1);

/// Sanitised stem of the *original* file name (an Office preview uses the Office
/// file's name, never the converted `preview.pdf`).
pub fn output_stem(file_name: &str) -> String {
    // Same as .NET GetFileNameWithoutExtension: ".bashrc" has an empty stem.
    let stem = file_name
        .rfind('.')
        .map_or(file_name, |dot| &file_name[..dot]);
    let replaced: String = stem
        .chars()
        .map(|c| {
            if (c as u32) < 32 || matches!(c, '"' | '<' | '>' | '|' | ':' | '*' | '?' | '\\' | '/')
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = replaced.trim_end_matches([' ', '.']);
    if trimmed.trim().is_empty() {
        return "file".into();
    }
    trimmed.chars().take(MAX_STEM_CHARS).collect()
}

/// Candidate `n` (1-based) for a stem.
pub fn candidate(stem: &str, n: u32) -> String {
    if n <= 1 {
        format!("{stem}{SUFFIX}.pdf")
    } else {
        format!("{stem}{SUFFIX} ({n}).pdf")
    }
}

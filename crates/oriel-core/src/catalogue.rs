//! Compiled, indexed localisation data shared by the UI and feature crates.
use crate::language::Lang;
use std::fmt::{Display, Write};
use std::sync::atomic::{AtomicU8, Ordering};

// Display/error adapters on workers have no window context. They snapshot this
// process preference when producing an owned message; windows use explicit Lang.
static LANGUAGE: AtomicU8 = AtomicU8::new(0);
pub fn set_language(lang: Lang, pseudo: bool) {
    LANGUAGE.store(
        lang as u8 | if pseudo { 0x80 } else { 0 },
        Ordering::Relaxed,
    );
}
pub fn current(key: Key) -> &'static str {
    let selection = LANGUAGE.load(Ordering::Relaxed);
    lookup(
        Lang::ALL[(selection & 0x0f) as usize],
        key,
        selection & 0x80 != 0,
    )
}
pub fn format_current(key: Key, args: &[&dyn Display]) -> String {
    format_pattern(current(key), args)
}

include!(concat!(env!("OUT_DIR"), "/catalogue.rs"));

pub const fn fallback(
    selected: &'static str,
    english: &'static str,
    key: &'static str,
) -> &'static str {
    if !selected.is_empty() {
        selected
    } else if !english.is_empty() {
        english
    } else {
        key
    }
}

pub const fn raw(lang: Lang, key: Key) -> &'static str {
    RAW[lang.index()][key as usize]
}

pub const fn lookup(lang: Lang, key: Key, pseudo: bool) -> &'static str {
    let _ = pseudo;
    #[cfg(not(feature = "release"))]
    if pseudo {
        return fallback(
            PSEUDO[lang.index()][key as usize],
            PSEUDO[0][key as usize],
            key.name(),
        );
    }
    fallback(raw(lang, key), raw(Lang::En, key), key.name())
}

pub const fn t(lang: Lang, key: Key) -> &'static str {
    lookup(lang, key, false)
}

pub const fn missing_count(lang: Lang) -> usize {
    MISSING[lang.index()]
}

/// Numbered substitutions are one pass: braces in a filename or other argument
/// are data, never another placeholder. Missing or malformed placeholders stay
/// visible rather than panicking in a window callback.
pub fn format_pattern(pattern: &str, args: &[&dyn Display]) -> String {
    let mut output = String::with_capacity(pattern.len() + 16);
    let mut i = 0;
    while i < pattern.len() {
        let rest = &pattern[i..];
        if rest.starts_with("{{") || rest.starts_with("}}") {
            output.push(if rest.starts_with('{') { '{' } else { '}' });
            i += 2;
        } else if let Some(body) = rest.strip_prefix('{') {
            if let Some(end) = body.find('}') {
                if let Some(value) = body[..end].parse::<usize>().ok().and_then(|n| args.get(n)) {
                    let _ = write!(output, "{value}");
                } else {
                    output.push_str(&rest[..end + 2]);
                }
                i += end + 2;
            } else {
                output.push_str(rest);
                break;
            }
        } else if let Some(c) = rest.chars().next() {
            output.push(c);
            i += c.len_utf8();
        }
    }
    output
}

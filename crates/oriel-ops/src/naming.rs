//! Pure names; the caller supplies existence (including names reserved by this job).
use std::{
    ffi::{OsStr, OsString},
    path::Path,
};
#[derive(Clone, Copy, Debug)]
pub enum NameStyle<'a> {
    KeepBoth,
    NewFolder,
    ShellNew,
    Duplicate(&'a str),
    Shortcut(&'a str),
}
pub fn candidate(name: &OsStr, is_dir: bool, style: NameStyle<'_>, n: u32) -> OsString {
    let p = Path::new(name);
    let shortcut = matches!(style, NameStyle::Shortcut(_));
    let mut stem = if is_dir || matches!(style, NameStyle::NewFolder) {
        name.to_owned()
    } else {
        p.file_stem().unwrap_or(name).to_owned()
    };
    if let NameStyle::Duplicate(s) | NameStyle::Shortcut(s) = style {
        stem.push(s);
    }
    if n > 0 {
        stem.push(format!(
            " ({})",
            n + u32::from(matches!(
                style,
                NameStyle::ShellNew | NameStyle::Duplicate(_)
            ))
        ));
    }
    if shortcut {
        stem.push(".lnk");
    } else if !is_dir {
        if let Some(ext) = p.extension() {
            stem.push(".");
            stem.push(ext);
        }
    }
    stem
}
pub fn unique_name(
    name: &OsStr,
    is_dir: bool,
    style: NameStyle<'_>,
    mut exists: impl FnMut(&OsStr) -> bool,
) -> OsString {
    for n in 0..u32::MAX {
        let name = candidate(name, is_dir, style, n);
        if !exists(&name) {
            return name;
        }
    }
    // A Windows directory cannot contain u32::MAX entries with these names.
    candidate(name, is_dir, style, u32::MAX - 1)
}

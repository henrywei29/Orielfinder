//! Lexical navigation state; requests keep the last successful listing current.
use oriel_fs::FolderListing;
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
fn fold(units: &[u16]) -> Vec<u16> {
    let mut out = Vec::new();
    for c in char::decode_utf16(units.iter().copied()) {
        match c {
            Ok(c) => {
                for c in c.to_lowercase() {
                    let mut buf = [0; 2];
                    out.extend_from_slice(c.encode_utf16(&mut buf));
                }
            }
            Err(e) => out.push(e.unpaired_surrogate()),
        }
    }
    out
}
fn key(path: &Path) -> Vec<u16> {
    let mut units: Vec<_> = path
        .as_os_str()
        .encode_wide()
        .map(|c| if c == 47 { 92 } else { c })
        .collect();
    while units.last() == Some(&92) {
        units.pop();
    }
    fold(&units)
}
pub struct Navigation {
    pub current: PathBuf,
    pub loading: Option<PathBuf>,
    child: Option<Vec<u16>>,
}
impl Navigation {
    pub fn new(current: PathBuf) -> Self {
        Self {
            current,
            loading: None,
            child: None,
        }
    }
    pub fn begin(&mut self, path: PathBuf, child: Option<Vec<u16>>) -> bool {
        if key(&path) == key(&self.current)
            || self
                .loading
                .as_ref()
                .is_some_and(|old| key(&path) == key(old))
        {
            return false;
        }
        self.loading = Some(path);
        self.child = child;
        true
    }
    pub fn finish(&mut self, path: PathBuf) -> Option<Vec<u16>> {
        self.current = path;
        self.loading = None;
        self.child.take()
    }
    pub fn fail(&mut self) {
        self.loading = None;
        self.child = None;
    }
    pub fn parent_target(&self) -> Option<(PathBuf, Vec<u16>)> {
        let parent = oriel_fs::parent(&self.current)?;
        Some((parent, self.current.file_name()?.encode_wide().collect()))
    }
}
pub fn parent_focus_child(listing: &FolderListing, view: &[u32], child: &[u16]) -> Option<u32> {
    let folded = fold(child);
    view.iter().copied().find(|&id| {
        listing
            .entries
            .get(id as usize)
            .is_some_and(|e| e.is_dir() && (e.name() == child || fold(e.name()) == folded))
    })
}

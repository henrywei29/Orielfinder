//! Shell type names ("Text Document"), requested once per distinct extension of a
//! listing; the extension fallback ("TXT File") shows until a name arrives.
use crate::strings::Strings;
use oriel_fs::Entry;
use std::collections::{HashMap, HashSet};

pub const FOLDER_TYPE_KEY: u64 = u64::MAX;

#[derive(Default)]
pub struct TypeNames {
    names: HashMap<String, String>,
    folder: Option<String>,
    /// Requested or resolved (failures keep the fallback, never re-requested).
    known: HashSet<String>,
    folder_known: bool,
    keys: Vec<String>,
    pending: usize,
}
pub fn lower_extension(entry: &Entry) -> String {
    String::from_utf16_lossy(entry.extension()).to_lowercase()
}
impl TypeNames {
    /// Distinct, not yet requested extensions of `entries` (+ whether the folder
    /// name is needed). Marks them requested; the caller resolves or requests each.
    pub fn missing<'a>(
        &mut self,
        entries: impl IntoIterator<Item = &'a Entry>,
    ) -> (Vec<(u64, String)>, bool) {
        let mut raw: HashSet<&[u16]> = HashSet::new();
        let mut folders = false;
        for entry in entries {
            if entry.is_dir() {
                folders = true;
            } else if !entry.extension().is_empty() {
                raw.insert(entry.extension());
            }
        }
        let mut out = Vec::new();
        for ext in raw {
            let ext = String::from_utf16_lossy(ext).to_lowercase();
            if self.known.insert(ext.clone()) {
                out.push((self.keys.len() as u64, ext.clone()));
                self.keys.push(ext);
            }
        }
        let folder = folders && !self.folder_known;
        self.folder_known |= folder;
        self.pending += out.len() + usize::from(folder);
        (out, folder)
    }
    /// A synchronously cached name (no request was sent for it).
    pub fn resolved(&mut self, key: u64, name: String) {
        self.pending = self.pending.saturating_sub(1);
        self.store(key, Some(name));
    }
    /// An asynchronous result; returns true when a visible name changed.
    pub fn accept(&mut self, key: u64, name: windows::core::Result<String>) -> bool {
        self.pending = self.pending.saturating_sub(1);
        self.store(key, name.ok().filter(|n| !n.is_empty()))
    }
    fn store(&mut self, key: u64, name: Option<String>) -> bool {
        let Some(name) = name else {
            return false;
        };
        if key == FOLDER_TYPE_KEY {
            self.folder = Some(name);
        } else if let Some(ext) = self.keys.get(key as usize) {
            self.names.insert(ext.clone(), name);
        } else {
            return false;
        }
        true
    }
    pub fn pending(&self) -> usize {
        self.pending
    }
    pub fn name(&self, entry: &Entry, strings: &Strings) -> String {
        if entry.is_dir() {
            return self.folder.clone().unwrap_or_else(|| strings.folder.into());
        }
        self.names
            .get(&lower_extension(entry))
            .cloned()
            .unwrap_or_else(|| strings.file_type(entry.extension(), false))
    }
}

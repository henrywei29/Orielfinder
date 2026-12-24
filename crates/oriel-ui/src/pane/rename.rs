//! F2 target capture and editor state; all filesystem work lives in `worker`.
use super::{
    model::{same_folder, FolderModel},
    state::Page,
};
use crate::views::ViewMode;
use std::path::{Path, PathBuf};
mod runtime;
#[cfg(test)]
mod tests;
mod worker;
use crate::views::RenameBox;
use oriel_render::TextLayout;
use std::sync::Arc;
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

// +19..22 belong to filter/tree/sizes; rename uses +23..26. Timer 15.
pub(crate) const WM_RENAME_SYNC: u32 = WM_APP + 23;
pub(crate) const WM_RENAME_KEY: u32 = WM_APP + 24;
pub(crate) const WM_RENAME_DONE: u32 = WM_APP + 25;
pub(crate) const WM_ACTION_LOG: u32 = WM_APP + 26;
pub(crate) const TIMER_RENAME_QUIET: usize = 15;
pub(crate) const EDIT_ID: usize = 103;

pub(crate) struct Editor {
    pub serial: usize,
    pub target: RenameTarget,
    pub generation: u64,
    pub text: String,
    pub cycle: usize,
    pub box_: RenameBox,
    pub initial: bool,
    pub select: bool,
    pub keyboard_cues: bool,
}
pub(crate) struct Failure {
    pub target: RenameTarget,
    pub message: String,
    pub layout: Option<TextLayout>,
}
pub(crate) struct State {
    pub serial: usize,
    pub pending: usize,
    pub interaction: u64,
    pub input_selection: Option<(PathBuf, Option<usize>, super::selection::Selection)>,
    pub editor: Option<Editor>,
    /// A captured Shell/job follow-up waits while its tab is hidden.
    pub deferred: bool,
    pub failure: Option<Failure>,
    pub enter: EnterGuard,
    pub quiet: QuietWindow,
    pub restore_focus: Option<bool>,
    pub worker: worker::Worker,
    /// This pane's way back for rename-worker results (`WM_RENAME_DONE`).
    pub(crate) window: crate::workspace::Wake,
}
impl State {
    pub(crate) fn new(window: crate::workspace::Wake) -> Self {
        Self {
            serial: 0,
            pending: 0,
            interaction: 0,
            input_selection: None,
            editor: None,
            deferred: false,
            failure: None,
            enter: Default::default(),
            quiet: Default::default(),
            restore_focus: None,
            worker: Default::default(),
            window,
        }
    }
    /// Taking the editor is the commit-once transition, before native focus loss.
    pub fn take_editor(&mut self) -> Option<Editor> {
        self.editor.take()
    }
    pub(super) fn defer_watch(&mut self, now: u64) -> bool {
        if self.editor.is_some() || self.pending > 0 {
            self.quiet.mark_dirty();
            return true;
        }
        self.quiet.defer(now)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameTarget {
    pub mode: ViewMode,
    pub column: Option<usize>,
    /// Owning model's folder, distinct from a nested row's immediate parent.
    pub folder: PathBuf,
    pub id: u32,
    pub path: PathBuf,
    pub original: Vec<u16>,
    pub is_dir: bool,
}

/// Captures only the supplied relevant model. Invalid Miller columns never fall
/// back to another model. `up` is List's separately focused parent pseudo-item.
pub fn capture_target(
    mode: ViewMode,
    miller: Option<(usize, &[PathBuf])>,
    model: &FolderModel,
    up: bool,
) -> Option<RenameTarget> {
    if !mode.is_folder_view() || up || model.panel.page(model.indices.len()) != Page::Rows {
        return None;
    }
    let (column, folder) = if mode == ViewMode::MillerColumns {
        let (i, paths) = miller?;
        let p = paths.get(i)?;
        if !same_folder(p, &model.root) {
            return None;
        }
        (Some(i), p.clone())
    } else {
        (None, model.root.clone())
    };
    let id = if column.is_some() && model.selection.selected.is_empty() {
        model.indices.first().copied()?
    } else {
        model.selection.focus?
    };
    model.position(id)?;
    let entry = model.entry(id)?;
    if entry.name() == [46, 46] || entry.name() == [46] {
        return None;
    }
    Some(RenameTarget {
        mode,
        column,
        folder,
        id,
        path: model.path_of(id)?,
        original: entry.name().to_vec(),
        is_dir: entry.is_dir(),
    })
}

/// EM_SETSEL offsets are UTF-16 units, including surrogate pairs.
pub fn selection_range(name: &[u16], is_dir: bool, cycle: usize) -> (usize, usize) {
    let dot = (!is_dir)
        .then(|| name.iter().rposition(|&c| c == 46))
        .flatten()
        .filter(|&p| p > 0 && p + 1 < name.len());
    match (dot, cycle % 3) {
        (Some(p), 0) => (0, p),
        (Some(p), 2) => (p + 1, name.len()),
        _ => (0, name.len()),
    }
}

/// Keeps a committing Enter's character and held-key repeats out of the list.
#[derive(Default)]
pub struct EnterGuard {
    held: bool,
}
impl EnterGuard {
    pub fn committed(&mut self) {
        self.held = true;
    }
    pub fn key_down(&self, key: u16) -> bool {
        self.held && key == 13
    }
    pub fn character(&self, ch: usize) -> bool {
        self.held && ch == 13
    }
    pub fn key_up(&mut self, key: u16) {
        if key == 13 {
            self.held = false;
        }
    }
}

/// Monotonic milliseconds; dropped watcher events always cause one catch-up.
#[derive(Default)]
pub struct QuietWindow {
    until: u64,
    dirty: bool,
}
impl QuietWindow {
    pub fn remaining(&self, now: u64) -> u64 {
        self.until.saturating_sub(now)
    }
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }
    pub fn begin(&mut self, now: u64) {
        self.until = now.saturating_add(500);
    }
    pub fn defer(&mut self, now: u64) -> bool {
        if now < self.until {
            self.dirty = true;
            true
        } else {
            false
        }
    }
    pub fn finish(&mut self, now: u64) -> bool {
        now >= self.until && std::mem::take(&mut self.dirty)
    }
}

/// Component-aware, case-insensitive lexical relocation; no filesystem access.
pub fn relocate(path: &Path, old: &Path, new: &Path) -> Option<PathBuf> {
    let a: Vec<_> = path.components().collect();
    let b: Vec<_> = old.components().collect();
    if a.len() < b.len()
        || !a
            .iter()
            .zip(&b)
            .all(|(a, b)| same_folder(Path::new(a.as_os_str()), Path::new(b.as_os_str())))
    {
        return None;
    }
    let mut out = new.to_path_buf();
    for c in &a[b.len()..] {
        out.push(c.as_os_str());
    }
    Some(out)
}

pub(super) fn renamed_listing(
    listing: &oriel_fs::FolderListing,
    index: usize,
    name: &[u16],
) -> Option<std::sync::Arc<oriel_fs::FolderListing>> {
    let mut entries = listing.entries.clone();
    let e = entries.get(index)?;
    entries[index] = oriel_fs::Entry::new(name.to_vec(), e.attributes, e.size, e.modified).ok()?;
    Some(std::sync::Arc::new(oriel_fs::FolderListing {
        entries,
        directory_mtime: listing.directory_mtime,
        timings: Default::default(),
    }))
}

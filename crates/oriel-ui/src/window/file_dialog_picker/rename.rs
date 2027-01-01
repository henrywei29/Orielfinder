use super::*;
use crate::pane::rename::selection_range;
use oriel_ops::{
    naming::{candidate, NameStyle},
    rename::{rename, RenameOutcome},
};

fn create_folder(folder: &Path, base: &str) -> io::Result<PathBuf> {
    // Reserve the name by creating it. Another process can win between a lookup and creation.
    for n in 0..u32::MAX {
        let path = folder.join(candidate(base.as_ref(), true, NameStyle::NewFolder, n));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

impl Picker {
    pub(super) fn new_folder(&mut self) {
        if self.pending.is_some() || self.changing {
            return;
        }
        if self.mode == Address::Path {
            self.address(Address::Crumbs);
        }
        let folder = self.model.folder.clone();
        let base = self.labels.new_folder;
        self.change_item(true, move || {
            create_folder(&folder, base).map_err(|e| e.to_string())
        });
    }

    fn change_item(
        &mut self,
        created: bool,
        run: impl FnOnce() -> std::result::Result<PathBuf, String> + Send + 'static,
    ) {
        self.jobs.changed();
        self.changing = true;
        let id = self.jobs.generation;
        if self
            .jobs
            .spawn(move || Update::Changed(id, created, run()))
            .is_err()
        {
            self.changing = false;
            self.failure();
        }
    }

    pub(super) fn rename_rect(&self, row: usize) -> BoxDip {
        let g = &self.geo;
        let y = g.list[1] + row as f32 * g.row - self.list_axis.position;
        [
            g.list[0] + self.prefs.metrics.icon_font + 12.,
            y + 1.,
            g.columns[0].1[2] - 5.,
            y + g.row - 1.,
        ]
    }

    pub(super) fn position_rename(&mut self) -> Result<()> {
        if let Some(row) = self.renaming {
            self.scroll_to_row(row);
            let rect = self.rename_rect(row);
            native::position(&mut self.rename, rect, self.dpi)?;
        }
        Ok(())
    }

    pub(super) fn start_rename(&mut self) {
        if !self.can_rename() {
            return;
        }
        let Some(&row) = self.model.selected.first() else {
            return;
        };
        let Some(entry) = self.model.entry(row) else {
            return;
        };
        let (start, end) = selection_range(entry.name(), entry.is_dir(), 0);
        let Ok(name) = HSTRING::from_wide(entry.name()) else {
            return;
        };
        self.renaming = Some(row);
        self.jobs.changed();
        self.dirty = true;
        self.notice = None;
        let hwnd = self.rename.hwnd;
        // SAFETY: this STA owns the EDIT and the string lives through the synchronous copy.
        if self.position_rename().is_err() || unsafe { SetWindowTextW(hwnd, &name) }.is_err() {
            self.renaming = None;
            self.failure();
            return;
        }
        // SAFETY: only expose an editor in an already visible picker.
        if unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
            // SAFETY: child of this thread's visible picker.
            let _ = unsafe { ShowWindow(hwnd, SW_SHOWNA) };
            edit::focus(hwnd, false);
        }
        edit::select(hwnd, start as i32, end as i32);
    }

    pub(super) fn finish_rename(&mut self, save: bool) {
        let Some(row) = self.renaming.take() else {
            return;
        };
        self.dirty = true;
        let hwnd = self.rename.hwnd;
        let text = edit::text(hwnd);
        // SAFETY: never take focus from another editor or application on focus loss.
        unsafe {
            if GetFocus() == hwnd {
                edit::focus(self.hwnd, false);
            }
            if IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        RENAME_BLUR.set(false);
        if !save {
            return;
        }
        let Some(source) = self.model.entry_path(row) else {
            return;
        };
        if source.file_name() == Some(text.as_ref()) {
            return;
        }
        let strings = language::strings();
        self.change_item(false, move || match rename(&source, &text) {
            Ok(RenameOutcome::Renamed(record)) => Ok(record.new_path),
            Ok(RenameOutcome::Unchanged) => Ok(source),
            Err(error) => Err(strings.rename_error(&error, &text)),
        });
    }
}

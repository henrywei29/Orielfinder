use super::*;
use oriel_ops::jobs::{DeleteResult, ShellOps};

pub(super) fn recycle_selection(shell: &dyn ShellOps, paths: &[PathBuf]) -> usize {
    let Some(first) = paths.first() else {
        return 0;
    };
    // All entries are siblings. Never offer permanent deletion on unsupported volumes.
    if !shell.can_recycle(first) {
        return paths.len();
    }
    let results = shell.recycle_only(paths, &mut |_| {}, &|| false);
    let removed = results
        .iter()
        .filter(|result| matches!(result, DeleteResult::Deleted { .. } | DeleteResult::Missing))
        .count();
    paths.len().saturating_sub(removed)
}

pub(super) fn confirmed(settings: &Settings, ask: impl FnOnce() -> bool) -> bool {
    !settings.bool_value("ConfirmDelete").unwrap_or(true) || input::ask_unless_closing(ask)
}

impl Picker {
    pub(super) fn can_delete(&self) -> bool {
        !self.changing
            && self.renaming.is_none()
            && self.pending.is_none()
            && !self.model.selected.is_empty()
    }

    pub(super) fn can_rename(&self) -> bool {
        self.can_delete() && self.model.selected.len() == 1
    }

    pub(super) fn delete_selection(&mut self) {
        if !self.can_delete() {
            return;
        }
        let Some(&row) = self.model.selected.first() else {
            return;
        };
        let paths: Vec<_> = self
            .model
            .selected
            .iter()
            .filter_map(|&i| self.model.entry_path(i))
            .collect();
        let Some(first) = paths.first() else { return };
        if !confirmed(&self.settings, || {
            let name = first.file_name().unwrap_or_default().to_string_lossy();
            let texts = language::strings().delete_confirm(false, paths.len(), &name);
            recycle::confirm_dialog(self.hwnd, &texts)
        }) {
            return;
        }
        self.jobs.changed();
        self.changing = true;
        self.dirty = true;
        let folder = self.model.folder.clone();
        let shell_ops = self.shell_ops.clone();
        let start = self.jobs.spawn(move || {
            let failed = recycle_selection(shell_ops.as_ref(), &paths);
            Update::Deleted(folder, row, failed)
        });
        if start.is_err() {
            self.changing = false;
            self.failure();
        }
    }
}

//! Named layouts. Snapshot window state before entering a native modal loop.
use super::*;
use crate::{
    pane::toast::ToastKind,
    strings::{Strings, WorkspaceNotice},
};
use oriel_core::named_workspaces::{NamedWorkspace, NamedWorkspaceStore, RenameResult, SaveResult};
use std::{cell::Cell, time::Instant};

mod native;
#[cfg(not(feature = "release"))]
mod test_hook;
#[cfg(not(feature = "release"))]
pub(super) use self::{native::menu_char, test_hook::run_pending_test};

pub(super) const WM_WORKSPACES: u32 = WM_APP + 55;

#[derive(Clone, Copy)]
pub(super) enum Entry {
    Sidebar = 1,
    Keyboard = 2,
    Save = 3,
}

thread_local! { static MODAL: Cell<bool> = const { Cell::new(false) }; }

pub(super) fn modal_open() -> bool {
    MODAL.get()
}

pub(super) fn request(hwnd: HWND, entry: Entry) {
    if !MODAL.get() {
        let _ = platform::post_with(hwnd, WM_WORKSPACES, entry as usize);
    }
}

fn run(hwnd: HWND, f: impl FnOnce(WorkspaceUi)) {
    if MODAL.get() {
        return;
    }
    let Some(ui) = with_app(|a| {
        (a.hwnd == hwnd
            && a.first_frame
            && a.tool.is_none()
            && !a.strip_blocked()
            && !a.tabs.dragging
            && !popup::is_open())
        .then(|| WorkspaceUi {
            hwnd,
            diag: a.diag.clone(),
            strings: a.win.active().model.strings,
            store: a.store.named_workspaces(),
        })
    })
    .flatten() else {
        return;
    };
    MODAL.set(true);
    f(ui);
    MODAL.set(false);
}

pub(super) fn handle(hwnd: HWND, wp: WPARAM) {
    run(hwnd, |ui| {
        if wp.0 == Entry::Save as usize {
            rename::finish(false, false);
            ui.prompt_save();
            return;
        }
        let from_sidebar = wp.0 == Entry::Sidebar as usize;
        let anchor = with_app(|a| {
            if from_sidebar {
                a.workspace_anchor()
            } else {
                a.ui.rects.get(a.ui.content).map(|r| [r.left, r.top])
            }
        })
        .flatten();
        let Some(anchor) = anchor else { return };
        let menu = ui.menu_model();
        match menu.action(native::menu(hwnd, anchor, &menu, None)) {
            Some(MenuAction::Save) => {
                rename::finish(false, false);
                ui.prompt_save();
            }
            Some(action) => {
                rename::finish(false, false);
                ui.run_action(action);
            }
            None => {}
        }
    });
}

const SAVE_COMMAND: usize = 1;
const FIRST_ACTION: usize = 2;

struct MenuModel {
    title: &'static str,
    empty: Option<&'static str>,
    save: String,
    verbs: [&'static str; 3],
    rows: Vec<(String, String)>,
}

enum MenuAction<'a> {
    Save,
    Restore(&'a str),
    Rename(&'a str),
    Delete(&'a str),
}

impl MenuModel {
    fn new(strings: &Strings, ordered: Vec<NamedWorkspace>) -> Self {
        let empty = ordered.is_empty().then(|| strings.workspace_empty());
        let rows = ordered
            .into_iter()
            .map(|entry| {
                let name = entry.name.replace('&', "&&").replace('\t', " ");
                let count = strings.workspace_tab_count(entry.session.tabs.len());
                (format!("{name} ({count})"), entry.id)
            })
            .collect();
        Self {
            title: strings.sidebar_workspaces(),
            empty,
            save: hub::bindings().with_shortcut(
                strings.workspace_save_item(),
                "span.workspace.save",
                "\t",
            ),
            verbs: strings.workspace_menu_actions(),
            rows,
        }
    }

    fn action(&self, command: usize) -> Option<MenuAction<'_>> {
        if command == SAVE_COMMAND {
            return Some(MenuAction::Save);
        }
        let index = command.checked_sub(FIRST_ACTION)?;
        let (_, id) = self.rows.get(index / 3)?;
        Some(match index % 3 {
            0 => MenuAction::Restore(id),
            1 => MenuAction::Rename(id),
            _ => MenuAction::Delete(id),
        })
    }
}

struct WorkspaceUi {
    hwnd: HWND,
    diag: SharedDiagnostics,
    strings: &'static Strings,
    store: Arc<NamedWorkspaceStore>,
}

impl WorkspaceUi {
    fn menu_model(&self) -> MenuModel {
        MenuModel::new(self.strings, self.store.list())
    }

    fn prompt_save(&self) {
        if let Some(name) = self.name_dialog(false, "", None) {
            self.save(&name, |name| self.confirm(false, name, None));
        }
    }

    fn run_action(&self, action: MenuAction<'_>) {
        let id = match action {
            MenuAction::Restore(id) | MenuAction::Rename(id) | MenuAction::Delete(id) => id,
            MenuAction::Save => return,
        };
        let Some(entry) = self.store.find_id(id) else {
            self.missing();
            return;
        };
        match action {
            MenuAction::Restore(_) => self.restore(entry),
            MenuAction::Rename(_) => {
                if let Some(name) = self.name_dialog(true, &entry.name, None) {
                    self.rename(&entry, &name);
                }
            }
            MenuAction::Delete(_) => self.delete(&entry, self.confirm(true, &entry.name, None)),
            MenuAction::Save => {}
        }
    }

    fn name_dialog(
        &self,
        rename: bool,
        name: &str,
        preview: Option<native::Preview>,
    ) -> Option<String> {
        let [title, primary, cancel] = self.strings.workspace_name_dialog(rename);
        native::dialog(
            self.hwnd,
            title,
            primary,
            cancel,
            native::Prompt::Name(name),
            preview,
        )
    }

    fn confirm(&self, delete: bool, name: &str, preview: Option<native::Preview>) -> bool {
        let (title, body, primary, cancel) = self.strings.workspace_confirm(delete, name);
        native::dialog(
            self.hwnd,
            title,
            primary,
            cancel,
            native::Prompt::Confirm(&body),
            preview,
        )
        .is_some()
    }

    fn save(&self, name: &str, mut confirm: impl FnMut(&str) -> bool) {
        if name.trim().is_empty() {
            self.refused("empty");
            self.toast(WorkspaceNotice::NameRequired, "", ToastKind::Error);
            return;
        }
        let Some(session) = with_app(|a| (!a.closing).then(|| a.session_snapshot())).flatten()
        else {
            return;
        };
        let mut confirmed = None;
        loop {
            match self
                .store
                .save_confirmed(name, &session, confirmed.as_deref())
            {
                Ok(SaveResult::Confirm(entry)) => {
                    if !confirm(&entry.name) {
                        self.refused("cancelled");
                        return;
                    }
                    if with_app(|a| a.closing) != Some(false) {
                        return;
                    }
                    confirmed = Some(entry.id);
                }
                Ok(SaveResult::Saved { entry, overwrite }) => {
                    self.event(
                        "ws_saved",
                        &[
                            ("name", &entry.name),
                            ("tabs", &entry.session.tabs.len().to_string()),
                            ("overwrite", if overwrite { "true" } else { "false" }),
                        ],
                    );
                    self.toast(WorkspaceNotice::Saved, &entry.name, ToastKind::Success);
                    return;
                }
                Ok(SaveResult::Empty) => {
                    self.refused("no_tabs");
                    return;
                }
                Ok(SaveResult::Missing) => {
                    self.missing();
                    return;
                }
                Err(error) => {
                    self.write_failed(error);
                    return;
                }
            }
        }
    }

    fn restore(&self, entry: NamedWorkspace) {
        let start = Instant::now();
        let tabs = entry.session.tabs.len();
        if tabs == 0 {
            self.refused("no_tabs");
            self.toast(WorkspaceNotice::RestoreFailed, "", ToastKind::Error);
            return;
        }
        let result = with_app(|a| {
            let released = a.restore_session(entry.session)?;
            Some((a.win.panes.active_tab, released))
        })
        .flatten();
        let Some((active, released)) = result else {
            self.toast(WorkspaceNotice::RestoreFailed, "", ToastKind::Error);
            return;
        };
        if let Err(error) = self.store.touch(&entry.id) {
            self.write_failed(error);
        } else {
            self.toast(WorkspaceNotice::Restored, &entry.name, ToastKind::Success);
        }
        self.event(
            "ws_restored",
            &[
                ("name", &entry.name),
                ("tabs", &tabs.to_string()),
                ("active", &active.to_string()),
                ("released_panes", &released.to_string()),
                (
                    "ms",
                    &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.0),
                ),
            ],
        );
    }

    fn rename(&self, entry: &NamedWorkspace, name: &str) {
        match self.store.rename(&entry.id, name) {
            Ok(RenameResult::Ignored) => {}
            Ok(RenameResult::Conflict) => {
                self.refused("exists");
                self.toast(WorkspaceNotice::Exists, "", ToastKind::Error);
            }
            Ok(RenameResult::Renamed) => self.event(
                "ws_renamed",
                &[
                    ("old", &entry.name),
                    ("name", name.trim()),
                    ("id", &entry.id),
                ],
            ),
            Err(error) => self.write_failed(error),
        }
    }

    fn delete(&self, entry: &NamedWorkspace, confirmed: bool) {
        match delete_confirmed(&self.store, &entry.id, confirmed) {
            Ok(None) => self.refused("cancelled"),
            Ok(Some(false)) => self.missing(),
            Ok(Some(true)) => {
                self.event("ws_deleted", &[("name", &entry.name), ("id", &entry.id)]);
                self.toast(WorkspaceNotice::Deleted, &entry.name, ToastKind::Success);
            }
            Err(error) => self.write_failed(error),
        }
    }

    fn event(&self, event: &str, fields: &[(&str, &str)]) {
        record(&self.diag, event, fields);
    }

    fn refused(&self, reason: &str) {
        self.event("ws_refused", &[("reason", reason)]);
    }

    fn missing(&self) {
        self.refused("missing");
        self.toast(WorkspaceNotice::Missing, "", ToastKind::Error);
    }

    fn write_failed(&self, failure: std::io::Error) {
        error(&self.diag, &format!("named workspaces: {failure}"));
        self.toast(WorkspaceNotice::WriteFailed, "", ToastKind::Error);
    }

    fn toast(&self, notice: WorkspaceNotice, name: &str, kind: ToastKind) {
        with_app(|a| {
            if !a.closing {
                let text = self.strings.workspace_notice(notice, name);
                let active = a.win.panes.active_id();
                a.on_pane(active, |pane, ctx| pane.toast(ctx, text, kind, None));
            }
        });
    }
}

fn delete_confirmed(
    store: &NamedWorkspaceStore,
    id: &str,
    confirmed: bool,
) -> std::io::Result<Option<bool>> {
    confirmed.then(|| store.delete(id)).transpose()
}

#[cfg(test)]
mod tests;

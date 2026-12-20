use super::{Key, Strings};

#[derive(Clone, Copy)]
pub(crate) enum WorkspaceNotice {
    NameRequired,
    Exists,
    Missing,
    Saved,
    Restored,
    Deleted,
    RestoreFailed,
    WriteFailed,
}

impl Strings {
    pub(crate) fn workspace_empty(&self) -> &'static str {
        self.t(Key::Ui_workspaces_workspace_empty_1)
    }

    pub(crate) fn workspace_save_item(&self) -> &'static str {
        self.t(Key::Ui_workspaces_workspace_save_item_1)
    }

    pub(crate) fn workspace_tab_count(&self, count: usize) -> String {
        self.count(
            Key::Text_Tab,
            Key::Text_Tabs_Few,
            Key::Text_Tabs,
            count as u64,
            &count,
        )
    }

    pub(crate) fn workspace_menu_actions(&self) -> [&'static str; 3] {
        [
            self.t(Key::Workspace_Restore),
            self.t(Key::Ui_workspaces_workspace_menu_actions_1),
            self.t(Key::Ui_workspaces_workspace_menu_actions_2),
        ]
    }

    pub(crate) fn workspace_name_dialog(&self, rename: bool) -> [&'static str; 3] {
        let (title, primary) = if rename {
            (
                self.t(Key::Ui_workspaces_workspace_name_dialog_1),
                self.t(Key::Rename),
            )
        } else {
            (
                self.t(Key::Ui_workspaces_workspace_name_dialog_2),
                self.t(Key::Save),
            )
        };
        [title, primary, self.dialog_cancel()]
    }

    pub(crate) fn workspace_confirm(
        &self,
        delete: bool,
        name: &str,
    ) -> (&'static str, String, &'static str, &'static str) {
        let (title, body, primary) = if delete {
            (
                self.t(Key::Ui_workspaces_workspace_confirm_1),
                self.fmt(Key::Ui_workspaces_workspace_confirm_3, &[&(name)]),
                self.t(Key::Delete),
            )
        } else {
            (
                self.t(Key::Ui_workspaces_workspace_confirm_2),
                self.fmt(Key::Ui_workspaces_workspace_confirm_4, &[&(name)]),
                self.t(Key::Overwrite),
            )
        };
        (title, body, primary, self.dialog_cancel())
    }

    pub(crate) fn workspace_notice(&self, notice: WorkspaceNotice, name: &str) -> String {
        use WorkspaceNotice::*;
        match notice {
            NameRequired => self.t(Key::Text_EnterAWorkspaceName).into(),
            Exists => self.t(Key::Text_AWorkspaceWithThatNameAlreadyExists).into(),
            Missing => self.t(Key::Text_WorkspaceNoLongerExists).into(),
            RestoreFailed => self.t(Key::Text_CouldnTRestoreWorkspace).into(),
            WriteFailed => self.t(Key::Text_CouldnTWriteWorkspaces).into(),
            Saved | Restored | Deleted => {
                let verb = match notice {
                    Saved => self.t(Key::QuickLook_RotationSaved),
                    Restored => self.t(Key::Text_Restored),
                    _ => self.t(Key::Text_Deleted),
                };
                {
                    self.fmt(Key::Text_, &[&(verb), &(name)])
                }
            }
        }
    }
}

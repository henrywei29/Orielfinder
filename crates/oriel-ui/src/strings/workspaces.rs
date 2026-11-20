use super::Strings;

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
        self.pick("没有已保存的工作区", "No saved workspaces")
    }

    pub(crate) fn workspace_save_item(&self) -> &'static str {
        self.pick("保存标签布局…", "Save tab layout…")
    }

    pub(crate) fn workspace_tab_count(&self, count: usize) -> String {
        if self.zh() {
            format!("{count} 个标签")
        } else if count == 1 {
            "1 tab".into()
        } else {
            format!("{count} tabs")
        }
    }

    pub(crate) fn workspace_menu_actions(&self) -> [&'static str; 3] {
        [
            self.pick("恢复", "Restore"),
            self.pick("重命名…", "Rename…"),
            self.pick("删除…", "Delete…"),
        ]
    }

    pub(crate) fn workspace_name_dialog(&self, rename: bool) -> [&'static str; 3] {
        let (title, primary) = if rename {
            (
                self.pick("重命名工作区", "Rename workspace"),
                self.pick("重命名", "Rename"),
            )
        } else {
            (
                self.pick("保存标签布局", "Save tab layout"),
                self.pick("保存", "Save"),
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
                self.pick("删除工作区？", "Delete workspace?"),
                if self.zh() {
                    format!("将删除“{name}”。此操作无法撤销。")
                } else {
                    format!("\"{name}\" will be deleted. This can't be undone.")
                },
                self.pick("删除", "Delete"),
            )
        } else {
            (
                self.pick("覆盖工作区？", "Overwrite workspace?"),
                if self.zh() {
                    format!("已存在名为“{name}”的工作区，是否覆盖？")
                } else {
                    format!("A workspace named \"{name}\" already exists. Overwrite it?")
                },
                self.pick("覆盖", "Overwrite"),
            )
        };
        (title, body, primary, self.dialog_cancel())
    }

    pub(crate) fn workspace_notice(&self, notice: WorkspaceNotice, name: &str) -> String {
        use WorkspaceNotice::*;
        match notice {
            NameRequired => self
                .pick("请输入工作区名称", "Enter a workspace name")
                .into(),
            Exists => self
                .pick(
                    "已存在同名工作区",
                    "A workspace with that name already exists",
                )
                .into(),
            Missing => self
                .pick("工作区不存在", "Workspace no longer exists")
                .into(),
            RestoreFailed => self
                .pick("恢复工作区失败", "Couldn't restore workspace")
                .into(),
            WriteFailed => self
                .pick("无法写入工作区", "Couldn't write workspaces")
                .into(),
            Saved | Restored | Deleted => {
                let verb = match notice {
                    Saved => self.pick("已保存", "Saved"),
                    Restored => self.pick("已恢复", "Restored"),
                    _ => self.pick("已删除", "Deleted"),
                };
                if self.zh() {
                    format!("{verb}“{name}”")
                } else {
                    format!("{verb} \"{name}\"")
                }
            }
        }
    }
}

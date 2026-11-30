//! File-operation texts (M4): descriptions, toasts, progress panel, dialogs.
use super::Strings;

/// What a job does, for its description (progress row, toast, undo, log).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpKind {
    Copy,
    Move,
    Recycle,
    DeletePermanent,
    NewFolder,
    NewFile,
    Duplicate,
    Shortcut,
    Rename,
    BatchRename,
}

impl Strings {
    pub fn zh(&self) -> bool {
        self.zh
    }
    pub(crate) fn pick(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.zh {
            zh
        } else {
            en
        }
    }
    /// "复制 a.txt" / "复制 3 个项目"; `name` is used when `count == 1`.
    pub fn op_description(&self, kind: OpKind, count: usize, name: &str) -> String {
        let verb = match kind {
            OpKind::Copy => self.pick("复制", "Copy"),
            OpKind::Move => self.pick("移动", "Move"),
            OpKind::Recycle => self.pick("删除", "Delete"),
            OpKind::DeletePermanent => self.pick("永久删除", "Permanently delete"),
            OpKind::NewFolder => self.pick("新建文件夹", "New folder"),
            OpKind::NewFile => self.pick("新建", "New"),
            OpKind::Duplicate => self.pick("创建副本", "Duplicate"),
            OpKind::Shortcut => self.pick("创建快捷方式", "Create shortcut"),
            OpKind::Rename => self.pick("重命名", "Rename"),
            OpKind::BatchRename => self.pick("批量重命名", "Batch rename"),
        };
        if count == 1 && !name.is_empty() {
            if self.zh {
                format!("{verb} {name}")
            } else {
                format!("{verb} \"{name}\"")
            }
        } else if count <= 1 {
            verb.to_string()
        } else if self.zh {
            format!("{verb} {count} 个项目")
        } else {
            format!("{verb} {count} items")
        }
    }
    pub fn toast_completed(&self, description: &str, undoable: bool) -> String {
        match (self.zh, undoable) {
            (true, true) => format!("已完成：{description} — 按 Ctrl+Z 撤销"),
            (true, false) => format!("已完成：{description}"),
            (false, true) => format!("Completed: {description} — Press Ctrl+Z to undo"),
            (false, false) => format!("Completed: {description}"),
        }
    }
    pub fn toast_partial(&self, description: &str, summary: &str) -> String {
        if self.zh {
            format!("{description}：部分项目未完成\n{summary}")
        } else {
            format!("{description}: some items were not completed\n{summary}")
        }
    }
    pub fn toast_failed(&self, description: &str, summary: &str) -> String {
        if self.zh {
            format!("{description} 失败\n{summary}")
        } else {
            format!("{description} failed\n{summary}")
        }
    }
    pub fn toast_cancelled(&self) -> &'static str {
        self.pick("操作已取消", "Operation cancelled")
    }
    pub fn toast_undone(&self, description: &str) -> String {
        if self.zh {
            format!("已撤销：{description}")
        } else {
            format!("Undone: {description}")
        }
    }
    pub fn toast_redone(&self, description: &str) -> String {
        if self.zh {
            format!("已重做：{description}")
        } else {
            format!("Redone: {description}")
        }
    }
    pub fn nothing_to_undo(&self) -> &'static str {
        self.pick("没有可撤销的操作", "Nothing to undo")
    }
    pub fn nothing_to_redo(&self) -> &'static str {
        self.pick("没有可重做的操作", "Nothing to redo")
    }
    pub fn undoing(&self, description: &str) -> String {
        if self.zh {
            format!("正在撤销：{description}")
        } else {
            format!("Undoing: {description}")
        }
    }
    pub fn redoing(&self, description: &str) -> String {
        if self.zh {
            format!("正在重做：{description}")
        } else {
            format!("Redoing: {description}")
        }
    }
    pub fn columns_equalized(&self) -> &'static str {
        self.pick("列宽已均分", "Columns equalized")
    }
    pub fn columns_autofit(&self) -> &'static str {
        self.pick("列宽已自适应", "Columns auto-fitted")
    }
    /// Texts handed to `oriel-ops` (it has no localization of its own).
    pub fn op_texts(&self, description: String) -> oriel_ops::jobs::Texts {
        oriel_ops::jobs::Texts {
            description,
            partial_failure: self
                .pick("部分项目未完成", "Some items were not completed")
                .into(),
            self_target: self
                .pick(
                    "无法将文件夹复制到其自身中",
                    "Cannot copy a folder into itself",
                )
                .into(),
            modified: self
                .pick(
                    "项目在操作后已被修改，未撤销",
                    "The item changed since; not undone",
                )
                .into(),
            nonempty: self
                .pick(
                    "文件夹不是空的，未撤销",
                    "The folder is not empty; not undone",
                )
                .into(),
        }
    }
    // Edit commands (M4.3).
    /// "已复制：a.txt" / "已复制 3 个项目" / "已剪切…".
    pub fn clipboard_done(&self, cut: bool, count: usize, name: &str) -> String {
        match (self.zh, cut, count == 1) {
            (true, false, true) => format!("已复制：{name}"),
            (true, false, false) => format!("已复制 {count} 个项目"),
            (true, true, true) => format!("已剪切：{name}"),
            (true, true, false) => format!("已剪切 {count} 个项目"),
            (false, false, true) => format!("Copied: {name}"),
            (false, false, false) => format!("Copied {count} items"),
            (false, true, true) => format!("Cut: {name}"),
            (false, true, false) => format!("Cut {count} items"),
        }
    }
    pub fn clipboard_failed(&self) -> &'static str {
        self.pick("剪贴板操作失败", "Clipboard operation failed")
    }
    pub fn paste_failed(&self) -> &'static str {
        self.pick("粘贴失败", "Paste failed")
    }
    pub fn path_copied(&self) -> &'static str {
        self.pick("已复制路径", "Path copied to clipboard")
    }
    /// `DuplicateSuffix` / shortcut suffix / `NewFolderBaseName` (localized).
    pub fn duplicate_suffix(&self) -> &'static str {
        self.pick(" - 副本", " - Copy")
    }
    pub fn shortcut_suffix(&self) -> &'static str {
        self.pick(" - 快捷方式", " - Shortcut")
    }
    /// Drop descriptions (M4.6): `%1` = the target folder's name (drawn highlighted).
    pub fn drop_move(&self) -> &'static str {
        self.pick("移动到 %1", "Move to %1")
    }
    pub fn drop_copy(&self) -> &'static str {
        self.pick("复制到 %1", "Copy to %1")
    }
    pub fn drop_link(&self) -> &'static str {
        self.pick("在 %1 创建链接", "Create link in %1")
    }
    pub fn drop_invalid(&self) -> &'static str {
        self.pick("无法放置到此处", "Can't drop here")
    }
    /// `Error_DropIntoSelected` (description and error toast).
    pub fn drop_into_selected(&self) -> &'static str {
        self.pick(
            "无法将项目放入所选的项目中",
            "Can't put the items into one of the selected items",
        )
    }
    pub fn new_folder_name(&self) -> &'static str {
        self.pick("新建文件夹", "New folder")
    }
    /// Task dialog texts [title, instruction, content, primary, cancel] (06 §删除).
    pub fn delete_confirm(&self, permanent: bool, count: usize, name: &str) -> [String; 5] {
        let what = if count == 1 {
            if self.zh {
                format!("“{name}”")
            } else {
                format!("'{name}'")
            }
        } else if self.zh {
            format!("这 {count} 项")
        } else {
            format!("these {count} items")
        };
        if permanent {
            [
                self.pick("永久删除", "Permanently delete").into(),
                if self.zh {
                    format!("要永久删除{what}吗？")
                } else {
                    format!("Permanently delete {what}?")
                },
                self.pick("此操作无法撤销。", "This action cannot be undone.")
                    .into(),
                self.pick("永久删除", "Delete permanently").into(),
                self.pick("取消", "Cancel").into(),
            ]
        } else {
            [
                self.pick("删除", "Delete").into(),
                if self.zh {
                    format!("要将{what}移到回收站吗？")
                } else {
                    format!("Move {what} to the Recycle Bin?")
                },
                String::new(),
                self.pick("删除", "Delete").into(),
                self.pick("取消", "Cancel").into(),
            ]
        }
    }
    // Progress panel (06 §进度面板 UI).
    pub fn panel_title(&self) -> &'static str {
        self.pick("文件操作", "File operations")
    }
    pub fn cancel_all(&self) -> &'static str {
        self.pick("全部取消", "Cancel all")
    }
    pub fn panel_pause(&self) -> &'static str {
        self.pick("暂停", "Pause")
    }
    pub fn panel_resume(&self) -> &'static str {
        self.pick("继续", "Resume")
    }
    pub fn panel_cancel(&self) -> &'static str {
        self.pick("取消", "Cancel")
    }
    pub fn cancelling(&self) -> &'static str {
        self.pick("正在取消…", "Cancelling…")
    }
    pub fn waiting_answer(&self) -> &'static str {
        self.pick("等待确认冲突…", "Waiting for a conflict answer…")
    }
    /// `Progress_SecRemaining` / `MinRemaining` / `HoursRemaining`.
    pub fn remaining(&self, seconds: f64) -> String {
        if seconds <= 0.0 || !seconds.is_finite() {
            return String::new();
        }
        if seconds < 60.0 {
            let s = seconds.ceil() as u64;
            if self.zh {
                format!("剩余 {s} 秒")
            } else {
                format!("{s} s remaining")
            }
        } else if seconds < 3600.0 {
            let m = (seconds / 60.0).round() as u64;
            if self.zh {
                format!("剩余 {m} 分钟")
            } else {
                format!("{m} min remaining")
            }
        } else if self.zh {
            format!("剩余 {:.1} 小时", seconds / 3600.0)
        } else {
            format!("{:.1} h remaining", seconds / 3600.0)
        }
    }
    // Conflict dialog (06 §冲突预检与对话框).
    pub fn conflict_title(&self) -> &'static str {
        self.pick(
            "目标位置已存在同名项",
            "An item with this name already exists",
        )
    }
    pub fn conflict_message(&self) -> &'static str {
        self.pick(
            "此位置已有同名项目：",
            "An item with the same name already exists in this location:",
        )
    }
    pub fn conflict_counter(&self, number: usize, total: usize) -> String {
        if self.zh {
            format!("第 {number} 个冲突，共 {total} 个")
        } else {
            format!("Conflict {number} of {total}")
        }
    }
    pub fn conflict_source(&self) -> &'static str {
        self.pick("源项目", "Source")
    }
    pub fn conflict_existing(&self) -> &'static str {
        self.pick("现有项目", "Existing")
    }
    /// (label, description) of 替换 / 保留两者 / 跳过; a folder onto a folder merges.
    pub fn conflict_options(&self, merge: bool) -> [(&'static str, &'static str); 3] {
        [
            if merge {
                (
                    self.pick("合并", "Merge"),
                    self.pick(
                        "把两个文件夹的内容合并，同名文件再逐个询问",
                        "Combine both folders; files with the same name are asked one by one",
                    ),
                )
            } else {
                (
                    self.pick("替换", "Replace"),
                    self.pick(
                        "覆盖现有项目（原项目放入回收站）",
                        "Replace the existing item (it goes to the Recycle Bin)",
                    ),
                )
            },
            (
                self.pick("保留两者", "Keep both"),
                self.pick("新项目将自动改名", "The new item gets a numbered name"),
            ),
            (
                self.pick("跳过", "Skip"),
                self.pick("不做更改", "Leave this item unchanged"),
            ),
        ]
    }
    pub fn conflict_permanent(&self) -> &'static str {
        self.pick(
            "注意：该位置没有回收站，替换的项目将被永久删除。",
            "Note: this location has no Recycle Bin; a replaced item is deleted permanently.",
        )
    }
    pub fn conflict_apply_all(&self) -> &'static str {
        self.pick("对所有冲突应用此操作", "Do this for all conflicts")
    }
    pub fn dialog_ok(&self) -> &'static str {
        self.pick("确定", "OK")
    }
    pub fn dialog_cancel(&self) -> &'static str {
        self.pick("取消", "Cancel")
    }

    // Batch rename dialog (06 §批量重命名, M4.4).
    pub fn batch_title(&self) -> &'static str {
        self.pick("批量重命名", "Batch rename")
    }
    pub fn batch_count(&self, count: usize) -> String {
        if self.zh {
            format!("{count} 个项目")
        } else {
            format!("{count} items")
        }
    }
    pub fn batch_tabs(&self) -> [&'static str; 3] {
        [
            self.pick("查找替换", "Find & replace"),
            self.pick("前缀后缀", "Prefix & suffix"),
            self.pick("编号", "Numbering"),
        ]
    }
    /// Labels of the eight text fields in `batch::Field` order.
    pub fn batch_fields(&self) -> [&'static str; 8] {
        [
            self.pick("查找", "Find"),
            self.pick("替换为", "Replace with"),
            self.pick("前缀", "Prefix"),
            self.pick("后缀", "Suffix"),
            self.pick("模式", "Pattern"),
            self.pick("起始", "Start"),
            self.pick("增量", "Step"),
            self.pick("位数", "Digits"),
        ]
    }
    pub fn batch_case(&self) -> &'static str {
        self.pick("区分大小写", "Match case")
    }
    pub fn batch_regex(&self) -> &'static str {
        self.pick("使用正则表达式", "Use regular expressions")
    }
    /// Hints under the fields of each tab.
    pub fn batch_hints(&self) -> [&'static str; 3] {
        [
            self.pick(
                "作用于含扩展名的完整名称；正则替换中可用 $1、${name} 引用分组",
                "Works on the full name with extension; regex replacements may use $1, ${name}",
            ),
            self.pick(
                "文件：前缀 + 名称 + 后缀 + 扩展名；文件夹：前缀 + 名称 + 后缀",
                "Files: prefix + name + suffix + extension; folders: prefix + name + suffix",
            ),
            self.pick(
                "{name} 原名称（不含扩展名）  {n} 编号  {ext} 扩展名",
                "{name} original name (no extension)  {n} number  {ext} extension",
            ),
        ]
    }
    pub fn batch_preview(&self) -> &'static str {
        self.pick("预览", "Preview")
    }
    pub fn batch_rename(&self) -> &'static str {
        self.pick("重命名", "Rename")
    }
    pub fn batch_conflict(&self) -> &'static str {
        self.pick("有重名或无效名称", "Some names are duplicates or invalid")
    }
    pub fn batch_invalid_pattern(&self) -> &'static str {
        self.pick("正则表达式无效", "The regular expression is invalid")
    }
    pub fn batch_ready(&self, count: usize) -> String {
        if self.zh {
            format!("将重命名 {count} 个项目")
        } else {
            format!("{count} items will be renamed")
        }
    }
    pub fn batch_nothing(&self) -> &'static str {
        self.pick("没有需要更改的名称", "No names change")
    }
    pub fn batch_checking(&self) -> &'static str {
        self.pick("正在检查文件夹…", "Checking the folder…")
    }
    pub fn batch_duplicate(&self) -> &'static str {
        self.pick("与本批其他新名称重复", "Duplicate of another new name")
    }
    pub fn batch_exists(&self) -> &'static str {
        self.pick("文件夹中已有同名项目", "An item with this name exists")
    }
    pub fn batch_mixed_parents(&self) -> &'static str {
        self.pick(
            "只能批量重命名同一文件夹中的项目",
            "Only items of one folder can be renamed together",
        )
    }
}

/// `FormatFileSize` of the legacy dialogs: `N B`, `x.x KB`, `x.x MB`, `x.x GB`.
pub fn file_size(bytes: u64) -> String {
    const K: f64 = 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < K * K {
        format!("{:.1} KB", b / K)
    } else if b < K * K * K {
        format!("{:.1} MB", b / (K * K))
    } else {
        format!("{:.1} GB", b / (K * K * K))
    }
}
/// `SpeedText`: empty at 0, else `N B/s`, `x.x KB/s`, `x.x MB/s`, `x.x GB/s`.
pub fn speed(bytes_per_second: f64) -> String {
    if bytes_per_second <= 0.0 || !bytes_per_second.is_finite() {
        return String::new();
    }
    format!("{}/s", file_size(bytes_per_second as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::{EN, ZH};
    #[test]
    fn descriptions_sizes_speeds_and_remaining() {
        assert_eq!(ZH.op_description(OpKind::Copy, 1, "a.txt"), "复制 a.txt");
        assert_eq!(ZH.op_description(OpKind::Recycle, 3, ""), "删除 3 个项目");
        assert_eq!(EN.op_description(OpKind::Move, 2, "x"), "Move 2 items");
        assert_eq!(
            EN.op_description(OpKind::NewFolder, 1, "New folder"),
            "New folder \"New folder\""
        );
        assert_eq!(file_size(1023), "1023 B");
        assert_eq!(file_size(1536), "1.5 KB");
        assert_eq!(file_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(file_size(3 * 1024 * 1024 * 1024), "3.0 GB");
        assert_eq!(speed(0.0), "");
        assert_eq!(speed(2048.0), "2.0 KB/s");
        assert_eq!(ZH.remaining(0.0), "");
        assert_eq!(ZH.remaining(12.2), "剩余 13 秒");
        assert_eq!(ZH.remaining(150.0), "剩余 3 分钟");
        assert_eq!(EN.remaining(5400.0), "1.5 h remaining");
        assert_eq!(ZH.conflict_counter(2, 5), "第 2 个冲突，共 5 个");
        assert_eq!(
            ZH.toast_completed("复制 a", true),
            "已完成：复制 a — 按 Ctrl+Z 撤销"
        );
    }
}

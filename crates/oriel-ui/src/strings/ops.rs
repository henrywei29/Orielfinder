//! File-operation texts (M4): descriptions, toasts, progress panel, dialogs.
use super::{Key, Strings};
use oriel_core::catalogue::{current, format_current};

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
    /// "复制 a.txt" / "复制 3 个项目"; `name` is used when `count == 1`.
    pub fn op_description(&self, kind: OpKind, count: usize, name: &str) -> String {
        let verb = match kind {
            OpKind::Copy => self.t(Key::Copy),
            OpKind::Move => self.t(Key::Move),
            OpKind::Recycle => self.t(Key::Delete),
            OpKind::DeletePermanent => self.t(Key::Help_PermanentDelete),
            OpKind::NewFolder => self.t(Key::NewFolder),
            OpKind::NewFile => self.t(Key::New),
            OpKind::Duplicate => self.t(Key::Ui_ops_op_description_1),
            OpKind::Shortcut => self.t(Key::Ui_ops_op_description_2),
            OpKind::Rename => self.t(Key::Rename),
            OpKind::BatchRename => self.t(Key::Ui_ops_op_description_3),
        };
        if count == 1 && !name.is_empty() {
            self.fmt(Key::Ui_ops_op_description_4, &[&(verb), &(name)])
        } else if count <= 1 {
            verb.to_string()
        } else {
            self.fmt(Key::Ui_ops_op_description_5, &[&(verb), &(count)])
        }
    }
    pub fn toast_completed(&self, description: &str, undoable: bool) -> String {
        match undoable {
            true => self.fmt(Key::Ui_ops_toast_completed_1, &[&(description)]),
            false => self.fmt(Key::Ui_ops_toast_completed_2, &[&(description)]),
        }
    }
    pub fn toast_partial(&self, description: &str, summary: &str) -> String {
        self.fmt(Key::Ui_ops_toast_partial_1, &[&(description), &(summary)])
    }
    pub fn toast_failed(&self, description: &str, summary: &str) -> String {
        self.fmt(Key::Ui_ops_toast_failed_1, &[&(description), &(summary)])
    }
    pub fn toast_cancelled(&self) -> &'static str {
        self.t(Key::OperationCancelled)
    }
    pub fn toast_undone(&self, description: &str) -> String {
        self.fmt(Key::Ui_ops_toast_undone_1, &[&(description)])
    }
    pub fn toast_redone(&self, description: &str) -> String {
        self.fmt(Key::Ui_ops_toast_redone_1, &[&(description)])
    }
    pub fn nothing_to_undo(&self) -> &'static str {
        self.t(Key::Toast_NothingToUndo)
    }
    pub fn nothing_to_redo(&self) -> &'static str {
        self.t(Key::Toast_NothingToRedo)
    }
    pub fn undoing(&self, description: &str) -> String {
        self.fmt(Key::Ui_ops_undoing_1, &[&(description)])
    }
    pub fn redoing(&self, description: &str) -> String {
        self.fmt(Key::Ui_ops_redoing_1, &[&(description)])
    }
    pub fn columns_equalized(&self) -> &'static str {
        self.t(Key::Ui_ops_columns_equalized_1)
    }
    pub fn columns_autofit(&self) -> &'static str {
        self.t(Key::Ui_ops_columns_autofit_1)
    }
    /// Texts handed to `oriel-ops` (it has no localization of its own).
    pub fn op_texts(&self, description: String) -> oriel_ops::jobs::Texts {
        oriel_ops::jobs::Texts {
            description,
            partial_failure: self.t(Key::Ui_ops_op_texts_1).into(),
            self_target: self.t(Key::Ui_ops_op_texts_2).into(),
            modified: self.t(Key::Ui_ops_op_texts_3).into(),
            nonempty: self.t(Key::Ui_ops_op_texts_4).into(),
        }
    }
    // Edit commands (M4.3).
    /// "已复制：a.txt" / "已复制 3 个项目" / "已剪切…".
    pub fn clipboard_done(&self, cut: bool, count: usize, name: &str) -> String {
        match (cut, count == 1) {
            (false, true) => self.fmt(Key::Ui_ops_clipboard_done_1, &[&(name)]),
            (false, false) => self.fmt(Key::Ui_ops_clipboard_done_2, &[&(count)]),
            (true, true) => self.fmt(Key::Ui_ops_clipboard_done_3, &[&(name)]),
            (true, false) => self.fmt(Key::Ui_ops_clipboard_done_4, &[&(count)]),
        }
    }
    pub fn clipboard_failed(&self) -> &'static str {
        self.t(Key::Ui_ops_clipboard_failed_1)
    }
    pub fn paste_failed(&self) -> &'static str {
        self.t(Key::Ui_ops_paste_failed_1)
    }
    pub fn path_copied(&self) -> &'static str {
        self.t(Key::Ui_ops_path_copied_1)
    }
    /// `DuplicateSuffix` / shortcut suffix / `NewFolderBaseName` (localized).
    pub fn duplicate_suffix(&self) -> &'static str {
        self.t(Key::DuplicateSuffix)
    }
    pub fn shortcut_suffix(&self) -> &'static str {
        self.t(Key::Ui_ops_shortcut_suffix_1)
    }
    /// Drop descriptions (M4.6): `%1` = the target folder's name (drawn highlighted).
    pub fn drop_move(&self) -> &'static str {
        self.t(Key::Ui_ops_drop_move_1)
    }
    pub fn drop_copy(&self) -> &'static str {
        self.t(Key::Ui_ops_drop_copy_1)
    }
    pub fn drop_link(&self) -> &'static str {
        self.t(Key::Ui_ops_drop_link_1)
    }
    pub fn drop_invalid(&self) -> &'static str {
        self.t(Key::Ui_ops_drop_invalid_1)
    }
    /// `Error_DropIntoSelected` (description and error toast).
    pub fn drop_into_selected(&self) -> &'static str {
        self.t(Key::Ui_ops_drop_into_selected_1)
    }
    pub fn new_folder_name(&self) -> &'static str {
        self.t(Key::NewFolder)
    }
    /// Task dialog texts [title, instruction, content, primary, cancel] (06 §删除).
    pub fn delete_confirm(&self, permanent: bool, count: usize, name: &str) -> [String; 5] {
        self.delete_prompt(permanent, false, count, name)
    }
    pub(crate) fn delete_prompt(
        &self,
        permanent: bool,
        refused: bool,
        count: usize,
        name: &str,
    ) -> [String; 5] {
        let what = if count == 1 {
            self.fmt(Key::Ui_ops_delete_confirm_2, &[&(name)])
        } else {
            self.fmt(Key::Ui_ops_delete_confirm_3, &[&(count)])
        };
        if permanent {
            [
                self.t(Key::Help_PermanentDelete).into(),
                self.fmt(
                    if refused {
                        Key::Ui_ops_delete_confirm_6
                    } else {
                        Key::Ui_ops_delete_confirm_4
                    },
                    &[&(what)],
                ),
                self.t(Key::Ui_ops_delete_confirm_1).into(),
                self.t(Key::Ui_strings_bin_menu_1).into(),
                self.t(Key::Cancel).into(),
            ]
        } else {
            [
                self.t(Key::Delete).into(),
                self.fmt(Key::Ui_ops_delete_confirm_5, &[&(what)]),
                String::new(),
                self.t(Key::Delete).into(),
                self.t(Key::Cancel).into(),
            ]
        }
    }
    // Progress panel (06 §进度面板 UI).
    pub fn panel_title(&self) -> &'static str {
        self.t(Key::Ui_ops_panel_title_1)
    }
    pub fn cancel_all(&self) -> &'static str {
        self.t(Key::Ui_ops_cancel_all_1)
    }
    pub fn panel_pause(&self) -> &'static str {
        self.t(Key::Progress_Pause)
    }
    pub fn panel_resume(&self) -> &'static str {
        self.t(Key::Ui_ops_panel_resume_1)
    }
    pub fn panel_cancel(&self) -> &'static str {
        self.t(Key::Cancel)
    }
    pub fn cancelling(&self) -> &'static str {
        self.t(Key::Ui_ops_cancelling_1)
    }
    pub fn waiting_answer(&self) -> &'static str {
        self.t(Key::Ui_ops_waiting_answer_1)
    }
    /// `Progress_SecRemaining` / `MinRemaining` / `HoursRemaining`.
    pub fn remaining(&self, seconds: f64) -> String {
        if seconds <= 0.0 || !seconds.is_finite() {
            return String::new();
        }
        if seconds < 60.0 {
            let s = seconds.ceil() as u64;
            {
                self.fmt(Key::Ui_ops_remaining_1, &[&(s)])
            }
        } else if seconds < 3600.0 {
            let m = (seconds / 60.0).round() as u64;
            {
                self.fmt(Key::Ui_ops_remaining_2, &[&(m)])
            }
        } else {
            self.fmt(
                Key::Ui_ops_remaining_3,
                &[&(format_args!("{:.1}", seconds / 3600.0))],
            )
        }
    }
    // Conflict dialog (06 §冲突预检与对话框).
    pub fn conflict_title(&self) -> &'static str {
        self.t(Key::Ui_ops_conflict_title_1)
    }
    pub fn conflict_message(&self) -> &'static str {
        self.t(Key::Ui_ops_conflict_message_1)
    }
    pub fn conflict_counter(&self, number: usize, total: usize) -> String {
        self.fmt(Key::Ui_ops_conflict_counter_1, &[&(number), &(total)])
    }
    pub fn conflict_source(&self) -> &'static str {
        self.t(Key::Ui_ops_conflict_source_1)
    }
    pub fn conflict_existing(&self) -> &'static str {
        self.t(Key::Ui_ops_conflict_existing_1)
    }
    /// (label, description) of 替换 / 保留两者 / 跳过; a folder onto a folder merges.
    pub fn conflict_options(&self, merge: bool) -> [(&'static str, &'static str); 3] {
        [
            if merge {
                (
                    self.t(Key::Ui_ops_conflict_options_1),
                    self.t(Key::Ui_ops_conflict_options_2),
                )
            } else {
                (
                    self.t(Key::BatchRename_Replace),
                    self.t(Key::Ui_ops_conflict_options_3),
                )
            },
            (
                self.t(Key::Ui_ops_conflict_options_4),
                self.t(Key::Ui_ops_conflict_options_5),
            ),
            (
                self.t(Key::Ui_ops_conflict_options_6),
                self.t(Key::Ui_ops_conflict_options_7),
            ),
        ]
    }
    pub fn conflict_permanent(&self) -> &'static str {
        self.t(Key::Ui_ops_conflict_permanent_1)
    }
    pub fn conflict_apply_all(&self) -> &'static str {
        self.t(Key::Ui_ops_conflict_apply_all_1)
    }
    pub fn dialog_ok(&self) -> &'static str {
        self.t(Key::OK)
    }
    pub fn dialog_cancel(&self) -> &'static str {
        self.t(Key::Cancel)
    }

    // Batch rename dialog (06 §批量重命名, M4.4).
    pub fn batch_title(&self) -> &'static str {
        self.t(Key::Ui_ops_op_description_3)
    }
    pub fn batch_count(&self, count: usize) -> String {
        self.count(
            Key::Text_Item,
            Key::FolderItemCount_Few,
            Key::FolderItemCount,
            count as u64,
            &count,
        )
    }
    pub fn batch_tabs(&self) -> [&'static str; 3] {
        [
            self.t(Key::Ui_ops_batch_tabs_1),
            self.t(Key::Ui_ops_batch_tabs_2),
            self.t(Key::BatchRename_Numbering),
        ]
    }
    /// Labels of the eight text fields in `batch::Field` order.
    pub fn batch_fields(&self) -> [&'static str; 8] {
        [
            self.t(Key::BatchRename_Find),
            self.t(Key::BatchRename_ReplacePlaceholder),
            self.t(Key::BatchRename_Prefix),
            self.t(Key::BatchRename_Suffix),
            self.t(Key::BatchRename_Pattern),
            self.t(Key::Ui_ops_batch_fields_1),
            self.t(Key::Ui_ops_batch_fields_2),
            self.t(Key::BatchRename_Digits),
        ]
    }
    pub fn batch_case(&self) -> &'static str {
        self.t(Key::Ui_ops_batch_case_1)
    }
    pub fn batch_regex(&self) -> &'static str {
        self.t(Key::BatchRename_UseRegex)
    }
    /// Hints under the fields of each tab.
    pub fn batch_hints(&self) -> [&'static str; 3] {
        [
            self.t(Key::Ui_ops_batch_hints_1),
            self.t(Key::Ui_ops_batch_hints_2),
            self.t(Key::Ui_ops_batch_hints_3),
        ]
    }
    pub fn batch_preview(&self) -> &'static str {
        self.t(Key::BatchRename_Preview)
    }
    pub fn batch_rename(&self) -> &'static str {
        self.t(Key::Rename)
    }
    pub fn batch_conflict(&self) -> &'static str {
        self.t(Key::Ui_ops_batch_conflict_1)
    }
    pub fn batch_invalid_pattern(&self) -> &'static str {
        self.t(Key::Ui_ops_batch_invalid_pattern_1)
    }
    pub fn batch_ready(&self, count: usize) -> String {
        self.fmt(Key::Ui_ops_batch_ready_1, &[&(count)])
    }
    pub fn batch_nothing(&self) -> &'static str {
        self.t(Key::Ui_ops_batch_nothing_1)
    }
    pub fn batch_checking(&self) -> &'static str {
        self.t(Key::Ui_ops_batch_checking_1)
    }
    pub fn batch_duplicate(&self) -> &'static str {
        self.t(Key::Ui_ops_batch_duplicate_1)
    }
    pub fn batch_exists(&self) -> &'static str {
        self.t(Key::Ui_ops_batch_exists_1)
    }
    pub fn batch_mixed_parents(&self) -> &'static str {
        self.t(Key::Ui_ops_batch_mixed_parents_1)
    }
}

/// `FormatFileSize` of the legacy dialogs: `N B`, `x.x KB`, `x.x MB`, `x.x GB`.
pub fn file_size(bytes: u64) -> String {
    const K: f64 = 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} {}", current(Key::Unit_B))
    } else if b < K * K {
        format!("{:.1} {}", b / K, current(Key::Unit_KB))
    } else if b < K * K * K {
        format!("{:.1} {}", b / (K * K), current(Key::Unit_MB))
    } else {
        format!("{:.1} {}", b / (K * K * K), current(Key::Unit_GB))
    }
}
/// `SpeedText`: empty at 0, else `N B/s`, `x.x KB/s`, `x.x MB/s`, `x.x GB/s`.
pub fn speed(bytes_per_second: f64) -> String {
    if bytes_per_second <= 0.0 || !bytes_per_second.is_finite() {
        return String::new();
    }
    format_current(Key::Unit_PerSecond, &[&file_size(bytes_per_second as u64)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::{EN, ZH};
    #[test]
    fn descriptions_sizes_speeds_and_remaining() {
        let _language =
            crate::test_language::ProcessLanguage::set(oriel_core::language::Lang::En, false);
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

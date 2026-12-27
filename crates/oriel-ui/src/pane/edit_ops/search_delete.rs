//! Search owns the selection. The main window owns the job, retry and undo history.

use super::{Item, JobSpec, PathBuf, Target, ViewMode};
use oriel_ops::{jobs::OpError, manager::JobId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeleteAnswer {
    Deleted,
    /// By the user, who needs no message about it.
    Cancelled,
    Failed,
}

#[derive(Debug)]
pub(crate) struct SearchDelete {
    ticket: u64,
    path: PathBuf,
    is_dir: bool,
    recycle: bool,
    /// What the search window hears if nothing more happens to this request.
    answer: DeleteAnswer,
    reply: fn(u64, DeleteAnswer),
}

impl SearchDelete {
    pub(crate) fn new(
        ticket: u64,
        path: PathBuf,
        is_dir: bool,
        reply: fn(u64, DeleteAnswer),
    ) -> Self {
        Self {
            ticket,
            path,
            is_dir,
            recycle: true,
            answer: DeleteAnswer::Failed,
            reply,
        }
    }

    pub(super) fn start(
        mut self,
        run: impl FnOnce(JobSpec) -> Option<JobId>,
    ) -> Option<(JobId, Self)> {
        self.answer = DeleteAnswer::Failed;
        let job = run(JobSpec::Delete {
            paths: vec![self.path.clone()],
            recycle: self.recycle,
        })?;
        Some((job, self))
    }

    /// Only a verified refusal on the original path may reach the permanent prompt.
    pub(super) fn finish(
        mut self,
        pane: crate::workspace::PaneId,
        mode: ViewMode,
        success: bool,
        cancelled: bool,
        errors: &[OpError],
    ) -> Option<(Target, Self)> {
        if cancelled {
            self.answer = DeleteAnswer::Cancelled;
            return None;
        }
        if success && errors.is_empty() {
            self.answer = DeleteAnswer::Deleted;
            return None;
        }
        if !self.recycle {
            return None;
        }
        // The confirmation queue uses a Target. No model id or position is ever
        // looked up for a search result, even if the user switches panes meanwhile.
        let mut target = Target {
            pane,
            mode,
            column: None,
            folder: self.path.parent()?.to_owned(),
            items: vec![Item {
                id: 0,
                path: self.path.clone(),
                is_dir: self.is_dir,
            }],
            first_position: None,
        };
        let refused = target.take_refused(errors)?;
        self.recycle = false;
        // Until the job starts again, only the user can end this request.
        self.answer = DeleteAnswer::Cancelled;
        Some((refused, self))
    }
}

impl Drop for SearchDelete {
    fn drop(&mut self) {
        // Also for an abandoned inbox, a failed start and a cancelled retry, so the
        // search window never waits for a request that is gone.
        (self.reply)(self.ticket, self.answer);
    }
}

#[cfg(test)]
mod tests;

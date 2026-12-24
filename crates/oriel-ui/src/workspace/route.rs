//! Routing of pane work produced by window-level services (prd decision 12, 91 §05
//! #16): a follow-up goes to the pane captured at trigger time — never to "the
//! active pane at completion" — a refresh goes to every pane of the window (each
//! pane reloads only what it shows), and work for a closed pane is dropped.
use super::{HasId, PaneId, Workspace, Workspaces};
use std::path::PathBuf;

/// Pane work queued by a window-level service (`Services::outbox`).
#[derive(Clone)]
pub(crate) enum PaneTask {
    /// Smart selection / rename after a job, for the pane that issued it.
    Select(crate::pane::edit_ops::PendingSelect),
    /// The Shell's rename verb ran: open the F2 editor in this pane.
    Rename(PaneId),
    /// An operation touched these folders: every pane showing one refreshes.
    Refresh(Vec<PathBuf>),
    /// These items appeared or went away: open disk usage pages update their totals.
    Changed(Vec<PathBuf>),
}
/// Who a task is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Recipient {
    Pane(PaneId),
    AllPanes,
}
impl PaneTask {
    pub(crate) fn recipient(&self) -> Recipient {
        match self {
            Self::Select(p) => Recipient::Pane(p.pane),
            Self::Rename(pane) => Recipient::Pane(*pane),
            Self::Refresh(_) | Self::Changed(_) => Recipient::AllPanes,
        }
    }
}

/// Delivers `tasks` in order; returns how many were dropped (recipient gone).
pub(crate) fn deliver<P: HasId>(
    ws: &mut Workspaces<P>,
    tasks: Vec<PaneTask>,
    mut apply: impl FnMut(&mut P, PaneTask),
) -> usize {
    let mut dropped = 0;
    for task in tasks {
        match task.recipient() {
            Recipient::Pane(id) => match ws.get_mut(id) {
                Some(pane) => apply(pane, task),
                None => dropped += 1,
            },
            Recipient::AllPanes => {
                for pane in ws.iter_mut() {
                    apply(pane, task.clone());
                }
            }
        }
    }
    dropped
}

/// Bits of a service generation that carry the requesting pane (the rest is the
/// pane's own counter). Shared window-level services (icons, type names,
/// thumbnails) echo the generation back, so results find their pane exactly.
/// Shared with `oriel-shell`, whose icon / thumbnail queues are per owner
/// (`generation >> OWNER_SHIFT` = the pane, M5.7).
const TAG_SHIFT: u32 = oriel_shell::OWNER_SHIFT;
const GENERATION_MASK: u64 = (1 << TAG_SHIFT) - 1;
pub(crate) fn tag(pane: PaneId, generation: u64) -> u64 {
    (u64::from(pane.0) << TAG_SHIFT) | (generation & GENERATION_MASK)
}
pub(crate) fn untag(tagged: u64) -> (PaneId, u64) {
    (
        PaneId((tagged >> TAG_SHIFT) as u32),
        tagged & GENERATION_MASK,
    )
}

pub(crate) fn service_owners(workspace: &Workspace) -> Vec<u64> {
    workspace.pane_ids().map(|id| u64::from(id.0)).collect()
}

/// Results of a window-level service sorted by pane; `PaneId::WINDOW` items are
/// window-wide and go to whichever pane drains first.
pub(crate) struct Inbox<T> {
    items: Vec<(PaneId, T)>,
}
impl<T> Default for Inbox<T> {
    fn default() -> Self {
        Self { items: vec![] }
    }
}
impl<T> Inbox<T> {
    pub(crate) fn push(&mut self, pane: PaneId, item: T) {
        self.items.push((pane, item));
    }
    /// This pane's items plus the window-wide ones, in arrival order.
    pub(crate) fn take_for(&mut self, pane: PaneId) -> Vec<T> {
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.items)
            .into_iter()
            .partition(|(p, _)| *p == pane || *p == PaneId::WINDOW);
        self.items = rest;
        mine.into_iter().map(|(_, t)| t).collect()
    }
    /// Panes that still have items waiting (distinct, arrival order).
    pub(crate) fn waiting(&self) -> Vec<PaneId> {
        let mut out: Vec<PaneId> = vec![];
        for (p, _) in &self.items {
            if *p != PaneId::WINDOW && !out.contains(p) {
                out.push(*p);
            }
        }
        out
    }
    /// Drops the items of a closed pane.
    pub(crate) fn discard(&mut self, pane: PaneId) {
        self.items.retain(|(p, _)| *p != pane);
    }
}

/// A wake posted by a pane-owned worker (`WPARAM` = pane id): the pane it names,
/// or `None` when that pane was closed (the result is dropped).
pub(crate) fn wake_target<P: HasId>(ws: &Workspaces<P>, wparam: usize) -> Option<PaneId> {
    PaneId::from_wparam(wparam).filter(|&id| ws.contains(id))
}

#[cfg(test)]
mod tests;

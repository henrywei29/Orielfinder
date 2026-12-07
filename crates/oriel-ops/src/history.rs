//! Per-window undo records. UI undo/redo dispatch is added in M4.
use crate::rename::RenameRecord;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Rename(RenameRecord),
    Archive(crate::jobs::Record),
    Copy(crate::jobs::Record),
    Move(crate::jobs::Record),
    Delete(crate::jobs::Record),
    NewFolder(crate::jobs::Record),
    NewFile(crate::jobs::Record),
    Duplicate(crate::jobs::Record),
    Shortcut(crate::jobs::Record),
    BatchRename(Vec<RenameRecord>),
}
impl Op {
    pub fn record(&self) -> Option<crate::jobs::Record> {
        match self {
            Self::Rename(r) => Some(r.clone().into()),
            Self::Archive(r)
            | Self::Copy(r)
            | Self::Move(r)
            | Self::Delete(r)
            | Self::NewFolder(r)
            | Self::NewFile(r)
            | Self::Duplicate(r)
            | Self::Shortcut(r) => Some(r.clone()),
            Self::BatchRename(rows) => Some(crate::jobs::Record {
                spec: Box::new(crate::jobs::JobSpec::BatchRename {
                    items: rows
                        .iter()
                        .map(|r| crate::jobs::BatchItem {
                            source: r.old_path.clone(),
                            new_name: r.new_name().to_string_lossy().into_owned(),
                        })
                        .collect(),
                }),
                changes: vec![crate::jobs::Change::BatchRename(rows.clone())],
                answers: vec![],
            }),
        }
    }
    pub fn from_record(record: crate::jobs::Record) -> Option<Self> {
        Some(match record.spec.operation() {
            "Extract" | "Compress" => Self::Archive(record),
            "Copy" => Self::Copy(record),
            "Move" => Self::Move(record),
            "Delete" => Self::Delete(record),
            "NewFolder" => Self::NewFolder(record),
            "NewFile" => Self::NewFile(record),
            "Duplicate" => Self::Duplicate(record),
            "Shortcut" => Self::Shortcut(record),
            "Rename" => {
                let crate::jobs::Change::Rename(r) = record.changes.first()? else {
                    return None;
                };
                Self::Rename(r.clone())
            }
            "BatchRename" => {
                let rows = record.changes.iter().find_map(|c| match c {
                    crate::jobs::Change::BatchRename(rows) if !rows.is_empty() => {
                        Some(rows.clone())
                    }
                    _ => None,
                })?;
                Self::BatchRename(rows)
            }
            _ => return None,
        })
    }
}
pub struct History {
    undo: std::collections::VecDeque<Op>,
    redo: Vec<Op>,
    depth: usize,
}
impl Default for History {
    fn default() -> Self {
        Self::with_depth(50)
    }
}
impl History {
    /// UI completion of a worker undo. `remaining` keeps partial failures on the
    /// undo stack without retrying completed changes. A stale completion is ignored.
    pub fn finish_undo(&mut self, expected: &Op, remaining: Option<Op>) -> bool {
        if self.undo.back() != Some(expected) {
            return false;
        }
        if let Some(remaining) = remaining {
            if let Some(top) = self.undo.back_mut() {
                *top = remaining;
            }
        } else if let Some(done) = self.undo.pop_back() {
            self.redo.push(done);
        }
        true
    }
    /// A failed redo supplies None and stays on the redo stack. Success supplies
    /// the freshly executed record (new paths/stamps/Recycle Bin identities).
    pub fn finish_redo(&mut self, expected: &Op, completed: Option<Op>) -> bool {
        if self.redo.last() != Some(expected) {
            return false;
        }
        if let Some(done) = completed {
            self.redo.pop();
            self.undo.push_back(done);
            if self.undo.len() > self.depth {
                self.undo.pop_front();
            }
        }
        true
    }
    pub fn with_depth(setting: usize) -> Self {
        Self {
            undo: Default::default(),
            redo: vec![],
            depth: match setting {
                10 | 20 | 50 | 100 => setting,
                _ => 50,
            },
        }
    }
    pub fn set_depth(&mut self, setting: usize) {
        self.depth = match setting {
            10 | 20 | 50 | 100 => setting,
            _ => 50,
        };
        while self.undo.len() > self.depth {
            self.undo.pop_front();
        }
        if self.redo.len() > self.depth {
            self.redo.drain(..self.redo.len() - self.depth);
        }
    }
    pub fn depth(&self) -> usize {
        self.depth
    }
    pub fn peek_undo(&self) -> Option<&Op> {
        self.undo.back()
    }
    pub fn peek_redo(&self) -> Option<&Op> {
        self.redo.last()
    }
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }
    /// The closure returns the record to use for the opposite direction. Failure
    /// never removes the input record; the UI must not pop before worker success.
    pub fn undo_with<E>(&mut self, run: impl FnOnce(&Op) -> Result<Op, E>) -> Result<bool, E> {
        let Some(op) = self.undo.back() else {
            return Ok(false);
        };
        let next = run(op)?;
        self.undo.pop_back();
        self.redo.push(next);
        Ok(true)
    }
    pub fn redo_with<E>(&mut self, run: impl FnOnce(&Op) -> Result<Op, E>) -> Result<bool, E> {
        let Some(op) = self.redo.last() else {
            return Ok(false);
        };
        let next = run(op)?;
        self.redo.pop();
        self.undo.push_back(next);
        if self.undo.len() > self.depth {
            self.undo.pop_front();
        }
        Ok(true)
    }
    pub fn push(&mut self, op: Op) {
        self.redo.clear();
        self.undo.push_back(op);
        if self.undo.len() > self.depth {
            self.undo.pop_front();
        }
    }
    pub fn pop_undo(&mut self) -> Option<Op> {
        self.undo.pop_back()
    }
    pub fn len(&self) -> usize {
        self.undo.len()
    }
    pub fn is_empty(&self) -> bool {
        self.undo.is_empty()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn op(n: usize) -> Op {
        Op::Rename(RenameRecord {
            old_path: n.to_string().into(),
            new_path: "new".into(),
            is_dir: false,
        })
    }
    #[test]
    fn depth_fifty_drops_oldest_and_pops_newest() {
        let mut h = History::default();
        assert!(h.is_empty());
        for n in 0..55 {
            h.push(op(n));
        }
        assert_eq!(h.len(), 50);
        for n in (5..55).rev() {
            assert_eq!(h.pop_undo(), Some(op(n)));
        }
        assert_eq!(h.pop_undo(), None);
    }
    #[test]
    fn new_operation_clears_redo() {
        let mut h = History::default();
        h.redo.push(op(0));
        h.push(op(1));
        assert!(h.redo.is_empty());
    }
    #[test]
    fn live_resize_trims_oldest_undo_and_redo_then_accepts_growth() {
        let mut h = History::with_depth(100);
        for n in 0..80 {
            h.push(op(n));
        }
        for _ in 0..30 {
            h.undo_with::<()>(|o| Ok(o.clone())).unwrap();
        }
        h.set_depth(10);
        assert_eq!((h.len(), h.redo_len(), h.depth()), (10, 10, 10));
        assert_eq!(h.peek_undo(), Some(&op(49)));
        assert_eq!(h.peek_redo(), Some(&op(50)));
        h.set_depth(20);
        for n in 80..105 {
            h.push(op(n));
        }
        assert_eq!(h.len(), 20);
        assert_eq!(h.pop_undo(), Some(op(104)));
        h.set_depth(12);
        assert_eq!(h.depth(), 50);
    }
}

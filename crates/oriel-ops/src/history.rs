//! Per-window undo records. UI undo/redo dispatch is added in M4.
use crate::rename::RenameRecord;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Rename(RenameRecord),
}
#[derive(Default)]
pub struct History {
    undo: std::collections::VecDeque<Op>,
    redo: Vec<Op>,
}
impl History {
    pub fn push(&mut self, op: Op) {
        self.redo.clear();
        self.undo.push_back(op);
        if self.undo.len() > 50 {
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
}

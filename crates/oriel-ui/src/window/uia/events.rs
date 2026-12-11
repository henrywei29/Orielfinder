//! Pure event coalescing. At most 32 item changes per selection burst; larger
//! changes invalidate the container. Last focus wins, including across panes.
use super::node::Node;
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

pub(super) const BULK_THRESHOLD: usize = 32;
pub(super) const SELECTION_CAP: usize = 256;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SelectionEvent {
    Selected,
    Added,
    Removed,
    Invalidated,
}
#[derive(Default)]
pub(super) struct Events {
    pub focus: Option<(Node, Instant)>,
    pub selection: Vec<(Node, SelectionEvent)>,
    pub structure: HashSet<Node>,
    pub property: HashMap<Node, (String, String)>,
}
impl Events {
    pub fn focus(&mut self, listening: bool, node: Node, now: Instant) {
        if listening {
            self.focus = Some((node, now));
        }
    }
    pub fn selection(
        &mut self,
        listening: bool,
        container: Node,
        changes: &[(Node, SelectionEvent)],
    ) {
        if !listening {
            return;
        }
        if changes.len() > BULK_THRESHOLD || self.selection.len() + changes.len() > BULK_THRESHOLD {
            self.selection
                .retain(|(n, _)| n.pane != container.pane || n.column != container.column);
            self.selection
                .push((container, SelectionEvent::Invalidated));
        } else if !self
            .selection
            .iter()
            .any(|(n, e)| *n == container && *e == SelectionEvent::Invalidated)
        {
            self.selection.extend_from_slice(changes);
        }
    }
    pub fn structure(&mut self, listening: bool, node: Node) {
        if listening {
            self.structure.insert(node);
        }
    }
    pub fn property(&mut self, listening: bool, node: Node, old: String, new: String) {
        if listening {
            self.property
                .entry(node)
                .and_modify(|v| v.1.clone_from(&new))
                .or_insert((old, new));
        }
    }
    pub fn is_empty(&self) -> bool {
        self.focus.is_none()
            && self.selection.is_empty()
            && self.structure.is_empty()
            && self.property.is_empty()
    }
}

/// Only large selections are restricted to realized rows. Order is display
/// order; callers supply selected identities without COM providers.
pub(super) fn capped_selection<T: Copy>(selected: &[T], realized: impl Fn(&T) -> bool) -> Vec<T> {
    selected
        .iter()
        .filter(|item| selected.len() <= SELECTION_CAP || realized(item))
        .copied()
        .collect()
}

/// Pure start-after semantics: a stale/missing starting identity never restarts
/// from zero. `None` starts before the first row; the matched row is excluded.
pub(super) fn find_after<T: Copy + PartialEq>(
    rows: &[T],
    start: Option<T>,
    matches: impl Fn(T) -> bool,
) -> Option<T> {
    let from = match start {
        None => 0,
        Some(start) => rows.iter().position(|id| *id == start)? + 1,
    };
    rows.get(from..)?.iter().copied().find(|id| matches(*id))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uia_event_queue_last_focus_wins_and_bulk_invalidates() {
        let mut events = Events::default();
        let now = Instant::now();
        let other = Node {
            generation: 1,
            ..Node::ROOT
        };
        events.focus(true, Node::ROOT, now);
        events.focus(true, other, now);
        assert_eq!(events.focus.map(|v| v.0), Some(other));
        events.selection(
            true,
            Node::ROOT,
            &vec![(other, SelectionEvent::Added); BULK_THRESHOLD + 1],
        );
        assert_eq!(
            events.selection,
            vec![(Node::ROOT, SelectionEvent::Invalidated)]
        );
    }
    #[test]
    fn uia_event_queue_never_queues_without_listener() {
        let mut events = Events::default();
        events.focus(false, Node::ROOT, Instant::now());
        events.selection(false, Node::ROOT, &[(Node::ROOT, SelectionEvent::Selected)]);
        events.structure(false, Node::ROOT);
        events.property(false, Node::ROOT, "old".into(), "new".into());
        assert!(events.is_empty());
    }
    #[test]
    fn uia_find_item_start_after_is_exclusive_and_never_wraps() {
        let rows = [7, 2, 9, 4];
        assert_eq!(find_after(&rows, None, |_| true), Some(7));
        assert_eq!(find_after(&rows, Some(7), |i| i % 2 == 0), Some(2));
        assert_eq!(find_after(&rows, Some(4), |_| true), None);
        assert_eq!(find_after(&rows, Some(99), |_| true), None);
        assert_eq!(find_after(&rows, Some(2), |i| i == 2), None);
    }
    #[test]
    fn uia_selection_cap_preserves_small_selections_and_bounds_large_ones() {
        let small: Vec<_> = (0..SELECTION_CAP).collect();
        assert_eq!(capped_selection(&small, |_| false), small);
        let huge: Vec<_> = (0..25_000).collect();
        assert_eq!(
            capped_selection(&huge, |i| (100..105).contains(i)),
            vec![100, 101, 102, 103, 104]
        );
    }
}

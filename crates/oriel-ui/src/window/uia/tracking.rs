//! Pure change detection; no COM, HWND, strings, or application-state access.
use super::{
    events::{SelectionEvent, BULK_THRESHOLD},
    node::ViewKind,
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Realized {
    Rows(usize, usize),
    Page([u32; 5]),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Key {
    pub view: ViewKind,
    pub listing: u64,
    pub structure: u64,
    pub layout: u64,
    pub selection: u64,
    pub focus: Option<u32>,
    pub anchor: Option<u32>,
    pub names: u64,
    pub realized: Realized,
}
impl Key {
    pub fn same_identity(self, other: Self) -> bool {
        self.view == other.view
            && self.listing == other.listing
            && self.structure == other.structure
            && self.layout == other.layout
    }
}
#[derive(Default)]
pub(super) struct BoundedSelection {
    pub count: usize,
    pub ids: Vec<u32>,
}
impl BoundedSelection {
    pub fn capture(count: usize, items: impl Iterator<Item = u32>) -> Self {
        Self {
            count,
            ids: if count <= BULK_THRESHOLD {
                items.take(BULK_THRESHOLD).collect()
            } else {
                Vec::new()
            },
        }
    }
    fn changes(&self, next: &Self) -> SelectionChanges {
        if self.count > BULK_THRESHOLD || next.count > BULK_THRESHOLD {
            return SelectionChanges::Invalidated;
        }
        let mut changes = Vec::new();
        for id in &next.ids {
            if !self.ids.contains(id) {
                changes.push((
                    *id,
                    if next.count == 1 {
                        SelectionEvent::Selected
                    } else {
                        SelectionEvent::Added
                    },
                ));
            }
        }
        for id in &self.ids {
            if !next.ids.contains(id) {
                changes.push((*id, SelectionEvent::Removed));
            }
        }
        if changes.len() > BULK_THRESHOLD {
            SelectionChanges::Invalidated
        } else if changes.is_empty() {
            SelectionChanges::None
        } else {
            SelectionChanges::Items(changes)
        }
    }
}
#[derive(Default)]
pub(super) enum SelectionChanges {
    #[default]
    None,
    Invalidated,
    Items(Vec<(u32, SelectionEvent)>),
}
#[derive(Default)]
pub(super) struct Delta {
    pub changed: bool,
    pub identity: bool,
    pub names: bool,
    pub selection: SelectionChanges,
}
#[derive(Default)]
pub(super) struct Tracker {
    pub key: Option<Key>,
    selection: BoundedSelection,
}
impl Tracker {
    pub fn current_selection(&self) -> SelectionChanges {
        match self.selection.count {
            0 => SelectionChanges::None,
            1 => self
                .selection
                .ids
                .first()
                .map_or(SelectionChanges::None, |id| {
                    SelectionChanges::Items(vec![(*id, SelectionEvent::Selected)])
                }),
            _ => SelectionChanges::Invalidated,
        }
    }
    pub fn update(
        &mut self,
        next: Key,
        path_changed: bool,
        snapshot: impl FnOnce() -> BoundedSelection,
    ) -> Delta {
        let previous = self.key;
        if previous == Some(next) && !path_changed {
            return Delta::default();
        }
        let identity = path_changed || previous.is_none_or(|old| !old.same_identity(next));
        let names = identity
            || previous.is_none_or(|old| old.names != next.names || old.realized != next.realized);
        let mut selection = SelectionChanges::None;
        if previous.is_none_or(|old| old.selection != next.selection) {
            let captured = snapshot();
            if previous.is_some_and(|old| old.view == next.view && old.listing == next.listing)
                && !path_changed
            {
                selection = self.selection.changes(&captured);
            }
            self.selection = captured;
        }
        self.key = Some(next);
        Delta {
            changed: true,
            identity,
            names,
            selection,
        }
    }
}
pub(super) struct Listening {
    pub listening: bool,
    queried: Instant,
}
impl Listening {
    pub fn new(listening: bool, now: Instant) -> Self {
        Self {
            listening,
            queried: now,
        }
    }
    pub fn due(&self, now: Instant, has_event: bool) -> bool {
        has_event
            && (self.listening
                || now.saturating_duration_since(self.queried) >= Duration::from_millis(250))
    }
    pub fn queried(&mut self, listening: bool, now: Instant) {
        self.listening = listening;
        self.queried = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    fn key() -> Key {
        Key {
            view: ViewKind::Details,
            listing: 1,
            structure: 1,
            layout: 0,
            selection: 1,
            focus: None,
            anchor: None,
            names: 0,
            realized: Realized::Rows(0, 20),
        }
    }
    #[test]
    fn uia_observe_unchanged_key_does_not_snapshot_or_rebuild_names() {
        let calls = Cell::new(0);
        let mut tracker = Tracker::default();
        let snapshot = || {
            calls.set(calls.get() + 1);
            BoundedSelection::capture(1, std::iter::once(1))
        };
        assert!(tracker.update(key(), false, snapshot).changed);
        for _ in 0..100 {
            let delta = tracker.update(key(), false, snapshot);
            assert!(!delta.changed && !delta.names);
        }
        assert_eq!(calls.get(), 1);
        let delta = tracker.update(
            Key {
                focus: Some(1),
                ..key()
            },
            false,
            snapshot,
        );
        assert!(delta.changed && !delta.names);
        assert_eq!(calls.get(), 1);
        let delta = tracker.update(
            Key {
                selection: 2,
                focus: Some(1),
                ..key()
            },
            false,
            snapshot,
        );
        assert!(delta.changed && !delta.names);
        assert_eq!(calls.get(), 2);
        let delta = tracker.update(
            Key {
                selection: 2,
                focus: Some(1),
                names: 1,
                ..key()
            },
            false,
            snapshot,
        );
        assert!(delta.names);
        assert_eq!(calls.get(), 2);
    }
    #[test]
    fn uia_observe_large_selection_invalidates_without_iterating_or_copying_set() {
        let mut tracker = Tracker::default();
        tracker.update(key(), false, || {
            BoundedSelection::capture(0, std::iter::empty())
        });
        let visited = Cell::new(0);
        let delta = tracker.update(
            Key {
                selection: 2,
                ..key()
            },
            false,
            || {
                BoundedSelection::capture(
                    25_000,
                    (0..25_000).inspect(|_| visited.set(visited.get() + 1)),
                )
            },
        );
        assert!(matches!(delta.selection, SelectionChanges::Invalidated));
        assert_eq!(visited.get(), 0);
        assert!(tracker.selection.ids.len() <= BULK_THRESHOLD);
        let delta = tracker.update(
            Key {
                selection: 3,
                ..key()
            },
            false,
            || BoundedSelection::capture(1, std::iter::once(7)),
        );
        assert!(matches!(delta.selection, SelectionChanges::Invalidated));
        assert_eq!(tracker.selection.ids, vec![7]);
    }
    #[test]
    fn uia_observe_small_selection_over_threshold_invalidates_once() {
        let mut tracker = Tracker::default();
        tracker.update(key(), false, || BoundedSelection::capture(32, 0..32));
        let delta = tracker.update(
            Key {
                selection: 2,
                ..key()
            },
            false,
            || BoundedSelection::capture(32, 32..64),
        );
        assert!(matches!(delta.selection, SelectionChanges::Invalidated));
        assert_eq!(tracker.selection.ids.len(), 32);
    }
    #[test]
    fn uia_listening_queries_require_events_and_are_throttled_without_timer() {
        let now = Instant::now();
        let mut gate = Listening::new(false, now);
        assert!(!gate.due(now + Duration::from_millis(249), true));
        assert!(gate.due(now + Duration::from_millis(250), true));
        gate.queried(false, now + Duration::from_millis(250));
        assert!(!gate.due(now + Duration::from_millis(499), true));
        assert!(!gate.due(now + Duration::from_secs(5), false));
        gate.queried(true, now + Duration::from_secs(5));
        assert!(gate.due(now + Duration::from_secs(5), true));
        assert!(!gate.due(now + Duration::from_secs(6), false));
    }
}

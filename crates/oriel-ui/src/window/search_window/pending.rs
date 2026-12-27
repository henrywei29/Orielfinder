//! Keeps a key press from acting on results that belong to older text.
//!
//! Somebody who types a name and presses Enter at once is faster than the search.
//! The list still shows the answer to the text before, and its first row would open
//! the wrong file. The key press waits here for the answer to the current text.

use super::input::Action;

/// What is known about the results on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ShownResults {
    pub generation: u64,
    pub rows: usize,
    /// No better first row will come for this text.
    pub first_is_settled: bool,
    /// Nothing more will come for this text.
    pub complete: bool,
}

/// An action for one row of the results on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RowAction {
    pub action: Action,
    pub row: usize,
}

#[derive(Default)]
pub(super) struct PendingAction {
    waiting: Option<Action>,
}

impl PendingAction {
    /// A key was pressed. The result is what to do right now, if anything.
    /// `current` is the generation of the text in the text box.
    pub fn press(
        &mut self,
        action: Action,
        current: u64,
        shown: Option<ShownResults>,
        selected: usize,
    ) -> Option<RowAction> {
        self.waiting = None;
        let shown = shown.filter(|shown| shown.generation == current);
        match shown {
            Some(shown) if selected < shown.rows => Some(RowAction {
                action,
                row: selected,
            }),
            Some(shown) if shown.complete => None,
            _ => {
                self.waiting = Some(action);
                None
            }
        }
    }

    /// New results are on the screen. The result is what the waiting key press
    /// does now, if it can be done yet.
    pub fn results_shown(&mut self, current: u64, shown: ShownResults) -> Option<RowAction> {
        if shown.generation != current {
            return None;
        }
        let first_is_final = shown.first_is_settled || shown.complete;
        if shown.rows > 0 && first_is_final {
            let action = self.waiting.take()?;
            return Some(RowAction { action, row: 0 });
        }
        if shown.complete {
            self.waiting = None;
        }
        None
    }

    /// The user did something else in the meantime.
    pub fn cancel(&mut self) {
        self.waiting = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CURRENT: u64 = 7;

    fn results(generation: u64, rows: usize) -> ShownResults {
        ShownResults {
            generation,
            rows,
            first_is_settled: true,
            complete: true,
        }
    }

    fn building(rows: usize, first_is_settled: bool) -> ShownResults {
        ShownResults {
            first_is_settled,
            complete: false,
            ..results(CURRENT, rows)
        }
    }

    /// Enter was pressed while the list still showed the text before.
    fn waiting_enter() -> PendingAction {
        let mut pending = PendingAction::default();
        let shown = Some(results(CURRENT - 1, 5));
        assert_eq!(pending.press(Action::Open, CURRENT, shown, 0), None);
        pending
    }

    fn on_first_row(action: Action) -> Option<RowAction> {
        Some(RowAction { action, row: 0 })
    }

    #[test]
    fn current_results_are_used_at_once_with_the_selected_row() {
        let mut pending = PendingAction::default();
        assert_eq!(
            pending.press(Action::Reveal, CURRENT, Some(results(CURRENT, 5)), 3),
            Some(RowAction {
                action: Action::Reveal,
                row: 3
            })
        );
        assert_eq!(pending.results_shown(CURRENT, results(CURRENT, 5)), None);
    }

    #[test]
    fn a_visible_row_is_used_while_more_results_are_coming() {
        let mut pending = PendingAction::default();
        let shown = Some(building(5, false));
        assert_eq!(
            pending.press(Action::Open, CURRENT, shown, 0),
            on_first_row(Action::Open)
        );
    }

    #[test]
    fn older_results_are_not_touched() {
        let mut pending = waiting_enter();
        assert_eq!(
            pending.results_shown(CURRENT, results(CURRENT - 1, 9)),
            None
        );
        assert_eq!(
            pending.results_shown(CURRENT, results(CURRENT, 2)),
            on_first_row(Action::Open)
        );
        assert_eq!(pending.results_shown(CURRENT, results(CURRENT, 2)), None);
    }

    #[test]
    fn before_the_first_results_it_waits_too() {
        let mut pending = PendingAction::default();
        assert_eq!(pending.press(Action::Open, CURRENT, None, 0), None);
        assert_eq!(
            pending.results_shown(CURRENT, results(CURRENT, 1)),
            on_first_row(Action::Open)
        );
    }

    #[test]
    fn it_waits_until_the_first_row_is_settled() {
        let mut pending = waiting_enter();
        assert_eq!(pending.results_shown(CURRENT, building(0, false)), None);
        assert_eq!(pending.results_shown(CURRENT, building(4, false)), None);
        assert_eq!(
            pending.results_shown(CURRENT, building(4, true)),
            on_first_row(Action::Open)
        );
    }

    #[test]
    fn a_complete_answer_is_final_even_without_a_settled_row() {
        let mut pending = waiting_enter();
        let shown = ShownResults {
            complete: true,
            ..building(4, false)
        };
        assert_eq!(
            pending.results_shown(CURRENT, shown),
            on_first_row(Action::Open)
        );
    }

    #[test]
    fn no_results_end_the_wait() {
        let mut pending = waiting_enter();
        assert_eq!(pending.results_shown(CURRENT, results(CURRENT, 0)), None);
        assert_eq!(pending.results_shown(CURRENT, results(CURRENT, 3)), None);

        let nothing = Some(results(CURRENT, 0));
        assert_eq!(pending.press(Action::Open, CURRENT, nothing, 0), None);
        assert_eq!(pending.results_shown(CURRENT, results(CURRENT, 3)), None);
    }

    #[test]
    fn an_empty_list_that_is_still_growing_keeps_it_waiting() {
        let mut pending = PendingAction::default();
        let shown = Some(building(0, false));
        assert_eq!(pending.press(Action::Menu, CURRENT, shown, 0), None);
        assert_eq!(
            pending.results_shown(CURRENT, building(1, true)),
            on_first_row(Action::Menu)
        );
    }

    #[test]
    fn the_last_key_counts() {
        let mut pending = waiting_enter();
        assert_eq!(pending.press(Action::Menu, CURRENT, None, 0), None);
        assert_eq!(
            pending.results_shown(CURRENT, results(CURRENT, 2)),
            on_first_row(Action::Menu)
        );
    }

    #[test]
    fn something_else_in_the_meantime_ends_the_wait() {
        let mut pending = waiting_enter();
        pending.cancel();
        assert_eq!(pending.results_shown(CURRENT, results(CURRENT, 2)), None);
    }
}

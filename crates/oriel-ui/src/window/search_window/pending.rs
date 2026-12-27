//! Keeps a key press from acting on results that belong to older text.
//!
//! Somebody who types a name and presses Enter at once is faster than the search.
//! The list still shows the answer to the text before, and its first row would open
//! the wrong file. The key press waits here for the answer to the current text.

use super::input::Action;
use std::ops::Range;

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

/// Which row of the results that are still to come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    First,
    /// The one beside `Ctrl+1` .. `Ctrl+9`.
    Number(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Waiting {
    action: Action,
    target: Target,
}

#[derive(Default)]
pub(super) struct PendingAction {
    waiting: Option<Waiting>,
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
        let row = shown
            .is_some_and(|shown| selected < shown.rows)
            .then_some(selected);
        let target = Target::First;
        self.act_or_wait(Waiting { action, target }, current, shown, row)
    }

    /// `Ctrl+1` .. `Ctrl+9` was pressed. `row` is the one beside that number on the screen.
    pub fn press_number(
        &mut self,
        number: u8,
        current: u64,
        shown: Option<ShownResults>,
        row: Option<usize>,
    ) -> Option<RowAction> {
        let waiting = Waiting {
            action: Action::Open,
            target: Target::Number(number),
        };
        self.act_or_wait(waiting, current, shown, row)
    }

    /// `row` is what the user means if the results on the screen belong to `current`.
    fn act_or_wait(
        &mut self,
        wanted: Waiting,
        current: u64,
        shown: Option<ShownResults>,
        row: Option<usize>,
    ) -> Option<RowAction> {
        self.waiting = None;
        if let Some(shown) = shown.filter(|shown| shown.generation == current) {
            if let Some(row) = row {
                let action = wanted.action;
                return Some(RowAction { action, row });
            }
            if shown.complete {
                return None;
            }
        }
        self.waiting = Some(wanted);
        None
    }

    /// New results are on the screen, and `numbered_rows` have a number beside them. The
    /// result is what the waiting key press does now, if it can be done yet.
    pub fn results_shown(
        &mut self,
        current: u64,
        shown: ShownResults,
        mut numbered_rows: Range<usize>,
    ) -> Option<RowAction> {
        if shown.generation != current {
            return None;
        }
        let waiting = self.waiting?;
        let row = match waiting.target {
            Target::First => (shown.rows > 0).then_some(0),
            Target::Number(number) => numbered_rows.nth(usize::from(number - 1)),
        };
        // Below a settled first row, the others can still change their places.
        let is_final = shown.complete || (shown.first_is_settled && row == Some(0));
        if !is_final {
            return None;
        }
        self.waiting = None;
        row.map(|row| RowAction {
            action: waiting.action,
            row,
        })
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

    /// The first nine rows fit into the window.
    fn show(pending: &mut PendingAction, shown: ShownResults) -> Option<RowAction> {
        pending.results_shown(CURRENT, shown, 0..shown.rows.min(9))
    }

    #[test]
    fn cut_waits_for_the_new_first_file() {
        use super::super::{choosing::CutFile, rows::Row};
        let mut pending = PendingAction::default();
        let old = Some(results(CURRENT - 1, 2));
        assert_eq!(pending.press(Action::Cut, CURRENT, old, 1), None);
        assert_eq!(show(&mut pending, building(1, false)), None);
        let action = show(&mut pending, results(CURRENT, 2)).unwrap();
        let rows = [Row::at(r"D:\new", 0), Row::at(r"D:\other", 0)];
        let mut written = None;
        CutFile::default()
            .write(
                &rows[action.row],
                action.action == Action::Cut,
                |paths, cut| {
                    written = Some((paths[0].clone(), cut));
                    Ok(1)
                },
            )
            .unwrap();
        assert_eq!(written, Some((r"D:\new".into(), true)));
    }

    #[test]
    fn clipboard_keys_do_nothing_with_empty_results() {
        for action in [Action::Copy, Action::Cut] {
            let mut pending = PendingAction::default();
            assert_eq!(
                pending.press(action, CURRENT, Some(results(CURRENT, 0)), 0),
                None
            );
            assert_eq!(show(&mut pending, results(CURRENT, 1)), None);
        }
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
        assert_eq!(show(&mut pending, results(CURRENT, 5)), None);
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
        assert_eq!(show(&mut pending, results(CURRENT - 1, 9)), None);
        assert_eq!(
            show(&mut pending, results(CURRENT, 2)),
            on_first_row(Action::Open)
        );
        assert_eq!(show(&mut pending, results(CURRENT, 2)), None);
    }

    #[test]
    fn before_the_first_results_it_waits_too() {
        let mut pending = PendingAction::default();
        assert_eq!(pending.press(Action::Open, CURRENT, None, 0), None);
        assert_eq!(
            show(&mut pending, results(CURRENT, 1)),
            on_first_row(Action::Open)
        );
    }

    #[test]
    fn it_waits_until_the_first_row_is_settled() {
        let mut pending = waiting_enter();
        assert_eq!(show(&mut pending, building(0, false)), None);
        assert_eq!(show(&mut pending, building(4, false)), None);
        assert_eq!(
            show(&mut pending, building(4, true)),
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
        assert_eq!(show(&mut pending, shown), on_first_row(Action::Open));
    }

    #[test]
    fn no_results_end_the_wait() {
        let mut pending = waiting_enter();
        assert_eq!(show(&mut pending, results(CURRENT, 0)), None);
        assert_eq!(show(&mut pending, results(CURRENT, 3)), None);

        let nothing = Some(results(CURRENT, 0));
        assert_eq!(pending.press(Action::Open, CURRENT, nothing, 0), None);
        assert_eq!(show(&mut pending, results(CURRENT, 3)), None);
    }

    #[test]
    fn an_empty_list_that_is_still_growing_keeps_it_waiting() {
        let mut pending = PendingAction::default();
        let shown = Some(building(0, false));
        assert_eq!(pending.press(Action::Menu, CURRENT, shown, 0), None);
        assert_eq!(
            show(&mut pending, building(1, true)),
            on_first_row(Action::Menu)
        );
    }

    #[test]
    fn the_last_key_counts() {
        let mut pending = waiting_enter();
        assert_eq!(pending.press(Action::Menu, CURRENT, None, 0), None);
        assert_eq!(
            show(&mut pending, results(CURRENT, 2)),
            on_first_row(Action::Menu)
        );
    }

    #[test]
    fn something_else_in_the_meantime_ends_the_wait() {
        let mut pending = waiting_enter();
        pending.cancel();
        assert_eq!(show(&mut pending, results(CURRENT, 2)), None);
    }

    fn open(row: usize) -> Option<RowAction> {
        let action = Action::Open;
        Some(RowAction { action, row })
    }

    /// `Ctrl+<number>` was pressed while the list still showed the text before.
    fn waiting_number(number: u8) -> PendingAction {
        let mut pending = PendingAction::default();
        let shown = Some(results(CURRENT - 1, 9));
        let row = Some(usize::from(number - 1));
        assert_eq!(pending.press_number(number, CURRENT, shown, row), None);
        pending
    }

    #[test]
    fn a_number_on_the_screen_opens_its_row_at_once() {
        let mut pending = PendingAction::default();
        for shown in [results(CURRENT, 5), building(5, false)] {
            let after_scrolling = pending.press_number(1, CURRENT, Some(shown), Some(3));
            assert_eq!(after_scrolling, open(3));
        }
    }

    #[test]
    fn a_number_that_is_not_on_the_screen_does_nothing() {
        let mut pending = PendingAction::default();
        let shown = Some(results(CURRENT, 5));
        assert_eq!(pending.press_number(8, CURRENT, shown, None), None);
        assert_eq!(show(&mut pending, results(CURRENT, 9)), None);
    }

    #[test]
    fn ctrl_1_waits_for_the_first_row_only() {
        let mut pending = waiting_number(1);
        assert_eq!(show(&mut pending, building(4, false)), None);
        assert_eq!(show(&mut pending, building(4, true)), open(0));
    }

    #[test]
    fn the_other_numbers_wait_until_everything_is_there() {
        for number in 2..=9 {
            let mut pending = waiting_number(number);
            assert_eq!(show(&mut pending, results(CURRENT - 1, 9)), None);
            assert_eq!(show(&mut pending, building(9, true)), None);
            let row = usize::from(number - 1);
            assert_eq!(show(&mut pending, results(CURRENT, 9)), open(row));
            assert_eq!(show(&mut pending, results(CURRENT, 9)), None);
        }
    }

    #[test]
    fn a_number_without_a_row_ends_the_wait() {
        let mut pending = waiting_number(4);
        assert_eq!(show(&mut pending, results(CURRENT, 2)), None);
        assert_eq!(show(&mut pending, results(CURRENT, 9)), None);

        // Nine rows were found, but only five fit into the window.
        let mut pending = waiting_number(6);
        let shown = results(CURRENT, 9);
        assert_eq!(pending.results_shown(CURRENT, shown, 0..5), None);
        assert_eq!(show(&mut pending, shown), None);
    }

    #[test]
    fn typing_ends_the_wait_for_a_number() {
        let mut pending = waiting_number(2);
        pending.cancel();
        assert_eq!(show(&mut pending, results(CURRENT, 5)), None);
    }
}

//! How the window comes and goes, and which window is in front afterwards.

use super::{
    control,
    engine::Wanted,
    native,
    pointer::Pointer,
    recent::is_blank_query,
    report_failure,
    thread::{milliseconds_since, SearchWindow, MENU_TIMEOUT, SHOW_AT_LAST},
};
use crate::window::{
    hub::{self, hub_event},
    platform,
    startup::cloak,
};
use std::time::Instant;
use windows::{core::Result, Win32::Foundation::HWND};

/// The first results are there after a few milliseconds. If not, the window appears
/// without them after this time.
const LONGEST_WAIT_FOR_RESULTS_MS: u32 = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Hidden,
    /// In front and ready for the keyboard, but not visible yet: nobody should see it
    /// empty or with the text of the last time.
    Covered {
        asked_at: Instant,
        waited_long_enough: bool,
    },
    Visible(Instant),
}

impl Phase {
    pub fn was_visible_at(self, pressed: Instant) -> bool {
        matches!(self, Self::Visible(shown) if pressed >= shown)
    }
}

/// Why the window closes decides which window is in front next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Closing {
    /// The user is done with it: back to where they were.
    Dismissed,
    /// The user has already chosen another window.
    ClickedElsewhere,
    /// The program that opens the result will come to the front.
    ResultOpened,
}

fn finish_search(
    phase: Phase,
    from_dialog: bool,
    committed_text: impl FnOnce() -> String,
    submit: impl FnOnce(hub::Delivery),
) -> Closing {
    // Rapid extra presses before the first picture should only dismiss the window.
    if !matches!(phase, Phase::Visible(_)) || from_dialog {
        return Closing::Dismissed;
    }
    let text = committed_text();
    let forward = if is_blank_query(&text) {
        hub::Forward::Activate
    } else {
        hub::Forward::SearchComputer(text)
    };
    submit(hub::Delivery {
        forward,
        foreground: None,
        received: Instant::now(),
    });
    Closing::ResultOpened
}

impl SearchWindow {
    pub fn show_all_results(&mut self) {
        if self.actions.dismiss_menu() {
            control::wait_for_menu();
            self.check_menu_timeout();
            return;
        }
        self.continue_search();
    }

    pub fn check_menu_timeout(&mut self) {
        // A timer message can outlive the menu that armed it.
        let Some(left) = control::menu_wait_left() else {
            return;
        };
        let ms = left.as_micros().div_ceil(1000) as u32;
        if ms > 0 && platform::set_timer(self.hwnd, MENU_TIMEOUT, ms) != 0 {
            return;
        }
        if self.actions.cancel_unless_chosen() {
            self.continue_search();
        } else {
            platform::kill_timer(self.hwnd, MENU_TIMEOUT);
            control::stop_waiting_for_menu();
        }
    }

    pub fn continue_search(&mut self) {
        if hub::process_exiting() {
            self.close(Closing::Dismissed);
            return;
        }
        let reason = finish_search(
            self.phase,
            hub::is_file_dialog(self.front_before),
            || self.search_box.committed_text(),
            |delivery| {
                if self.is_in_front() {
                    native::let_others_come_to_front();
                }
                hub::submit(delivery);
            },
        );
        self.close(reason);
    }

    /// With an empty text box and the recent files.
    pub fn open(&mut self, asked_at: Instant) -> Result<()> {
        crate::window::index::search_opened();
        self.search_box.clear();
        self.forget_results();
        self.failure = None;
        self.query.text.clear();
        self.query.composing = false;
        self.start_searching(asked_at)?;
        self.show(asked_at)
    }

    /// Something that was opened from here does not work. The window comes back and
    /// says why, with the same text as before.
    pub fn show_failure(&mut self, text: String) {
        self.failure = Some(text);
        self.dirty = true;
        if self.phase != Phase::Hidden {
            return;
        }
        let now = Instant::now();
        let shown = self.start_searching(now).and_then(|()| {
            self.query.generation = self.engine.search_locally(&self.query.text, now);
            self.show(now)
        });
        if let Err(error) = shown {
            report_failure(&error.to_string());
        }
    }

    fn start_searching(&mut self, asked_at: Instant) -> Result<()> {
        self.front_before = native::foreground();
        let wanted = if hub::is_file_dialog(self.front_before) {
            Wanted::Files
        } else {
            Wanted::Everything
        };
        let generation = self.engine.opened_for(wanted, asked_at)?;
        self.query.generation = generation;
        self.query.first_generation = generation;
        self.query.asked_at = None;
        Ok(())
    }

    fn show(&mut self, asked_at: Instant) -> Result<()> {
        let pointer = native::pointer();
        self.pointer = Pointer::resting_at(pointer);
        self.follow_changes(native::screen_with(pointer))?;
        self.phase = Phase::Covered {
            asked_at,
            waited_long_enough: false,
        };
        control::set_open(true);
        cloak(self.hwnd, true);
        native::show(self.hwnd);
        platform::set_timer(self.hwnd, SHOW_AT_LAST, LONGEST_WAIT_FOR_RESULTS_MS);
        native::take_front(self.hwnd);
        self.search_box.focus();
        Ok(())
    }

    /// The first results have taken too long.
    pub fn show_at_last(&mut self) {
        platform::kill_timer(self.hwnd, SHOW_AT_LAST);
        if let Phase::Covered {
            waited_long_enough, ..
        } = &mut self.phase
        {
            *waited_long_enough = true;
            self.dirty = true;
        }
    }

    /// Call it right after painting.
    pub fn uncover_if_ready(&mut self) {
        let Phase::Covered {
            asked_at,
            waited_long_enough,
        } = self.phase
        else {
            return;
        };
        if !waited_long_enough && !self.has_results() && self.failure.is_none() {
            return;
        }
        platform::kill_timer(self.hwnd, SHOW_AT_LAST);
        native::paint_now(self.search_box.hwnd());
        cloak(self.hwnd, false);
        self.phase = Phase::Visible(Instant::now());
        let first = !std::mem::replace(&mut self.was_open_before, true);
        hub_event(
            "search_window_open",
            &[
                ("ms", &milliseconds_since(asked_at)),
                ("first", &first.to_string()),
            ],
        );
        self.start_graphics_card();
    }

    pub fn close(&mut self, reason: Closing) {
        if self.phase == Phase::Hidden {
            return;
        }
        self.phase = Phase::Hidden;
        platform::kill_timer(self.hwnd, MENU_TIMEOUT);
        self.actions.cancel_menu();
        control::set_open(false);
        self.engine.closed();
        self.deleted = Default::default();
        self.stop_scrolling();
        self.pending.cancel();
        platform::kill_timer(self.hwnd, SHOW_AT_LAST);
        if reason == Closing::Dismissed && self.is_in_front() {
            native::bring_to_front(self.front_before);
        }
        native::hide(self.hwnd);
        self.close_preview();
        self.front_before = HWND::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub::Forward;

    fn repeat(phase: Phase, from_dialog: bool, text: &str) -> Option<Forward> {
        let mut sent = None;
        let reason = finish_search(
            phase,
            from_dialog,
            || text.to_owned(),
            |delivery| {
                assert!(delivery.foreground.is_none());
                sent = Some(delivery.forward);
            },
        );
        if sent.is_some() {
            assert_eq!(reason, Closing::ResultOpened);
        } else {
            assert_eq!(reason, Closing::Dismissed);
        }
        sent
    }

    #[test]
    fn a_queued_shortcut_uses_the_time_of_the_press_even_after_uncovering() {
        let before = Instant::now();
        let shown = before + std::time::Duration::from_millis(1);
        let after = shown + std::time::Duration::from_millis(1);
        let phase = Phase::Visible(shown);
        assert!(!phase.was_visible_at(before));
        assert!(phase.was_visible_at(shown));
        assert!(phase.was_visible_at(after));
    }

    #[test]
    fn a_second_shortcut_sends_the_edit_verbatim_even_for_a_web_keyword() {
        let query = "  g 天气  ";
        let sent = repeat(Phase::Visible(Instant::now()), false, query);
        assert!(matches!(sent, Some(Forward::SearchComputer(text)) if text == query));
    }

    #[test]
    fn empty_or_blank_input_only_activates_the_main_window() {
        for text in ["", "   ", "\t\u{3000}"] {
            let sent = repeat(Phase::Visible(Instant::now()), false, text);
            assert!(matches!(sent, Some(Forward::Activate)));
        }
    }

    #[test]
    fn a_dialog_or_an_opening_still_under_cover_never_contacts_the_main_window() {
        let covered = Phase::Covered {
            asked_at: Instant::now(),
            waited_long_enough: false,
        };
        for text in ["", "notes"] {
            assert!(repeat(Phase::Visible(Instant::now()), true, text).is_none());
            assert!(repeat(covered, false, text).is_none());
        }
    }
}

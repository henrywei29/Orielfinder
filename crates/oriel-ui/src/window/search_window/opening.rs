//! How the window comes and goes, and which window is in front afterwards.

use super::{
    control,
    engine::Wanted,
    native,
    pointer::Pointer,
    report_failure,
    thread::{milliseconds_since, SearchWindow, SHOW_AT_LAST},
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
    Visible,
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

impl SearchWindow {
    /// With an empty text box and the recent files.
    pub fn open(&mut self, asked_at: Instant) -> Result<()> {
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
        self.phase = Phase::Visible;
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

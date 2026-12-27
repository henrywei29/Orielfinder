//! The search window that opens from any program. It has a thread of its own, which
//! starts when the window is opened for the first time.
//!
//! `trigger` waits for the shortcut, `control` takes the requests, `thread` owns the
//! window, `engine` and `worker` search in the background. The other files are the parts
//! of the window.

mod actions;
mod boosts;
mod catalog;
mod catalogs;
mod choosing;
mod commands;
mod control;
mod custom_actions;
mod deletion;
pub(super) mod double_ctrl;
mod engine;
mod footer;
mod found;
mod full_screen;
mod icons;
mod input;
mod layout;
mod list;
mod name_list;
mod native;
pub(super) mod notice;
mod opening;
mod paint;
mod paint_footer;
mod pending;
mod pointer;
mod preview;
mod preview_place;
mod raw_input;
mod recent;
mod rows;
mod search_box;
mod shell_menu;
pub(super) mod shortcut;
mod suggestions;
mod surface;
mod system_items;
mod thread;
pub(super) mod trigger;
mod website;
mod worker;

pub(super) use actions::show_in_folder;
pub(super) use control::visible_window;

use super::{hub::hub_event, preview::quicklook::Answer};
use control::Request;
use std::time::{Duration, Instant};
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

/// Coalesced payload-free wake message posted when new `Results` are ready to `take()`.
pub(super) const WM_SEARCH_WINDOW_RESULTS: u32 = WM_APP + 106;

/// The search window list only scrolls through at most 200 items.
pub(super) const SEARCH_RESULT_LIMIT: usize = 200;

/// Empty or whitespace queries display at most 30 recent files and folders.
pub(super) const RECENT_RESULT_LIMIT: usize = 30;

/// Time budget per corpus-building slice before checking the inbox for newer input.
pub(super) const INGEST_SLICE: Duration = Duration::from_millis(2);

/// Minimum interval between intermediate streaming results while building a corpus.
pub(super) const PUBLISH_INTERVAL: Duration = Duration::from_millis(100);

/// Keep corpora up to 64 MB across close/reopen cycles so frequent invocations avoid
/// rebuilding (measured: 100k items ≈ 15 MB, 0.34 s build; 1M items ≈ 148 MB, 3.35 s build).
pub(super) const RETAINED_CORPUS_MAX_BYTES: usize = 64 * 1024 * 1024;

/// Release corpora above `RETAINED_CORPUS_MAX_BYTES` after 10 minutes hidden
/// (measured: 1M items ≈ 148 MB, 3.35 s build, so short gaps reuse the built corpus).
pub(super) const LARGE_CORPUS_IDLE_RELEASE: Duration = Duration::from_secs(10 * 60);

/// How long the end of the program may wait for the window.
const LONGEST_EXIT: Duration = Duration::from_secs(2);

/// The search thread knows whether to open or continue in the main window.
fn shortcut_pressed() {
    control::submit(Request::ShortcutPressed(Instant::now()));
}

/// The file index has new content or another state.
pub(super) fn index_changed() {
    control::submit(Request::IndexChanged);
}

/// The main window that shows the preview tells what became of it.
pub(super) fn preview_answered(ticket: u32, answer: Answer) {
    control::submit(Request::Preview { ticket, answer });
}

/// Ends the thread of the window, if there is one. Nobody waits for it.
fn quit() {
    control::submit(Request::Quit);
}

/// The last main window is closing. The window goes with it.
pub(super) fn begin_exit() {
    control::begin_exit();
    trigger::settings_changed();
}

/// The thread must not use the graphics card any more when the process ends.
pub(super) fn finish_exit() {
    control::begin_exit();
    if !control::wait_until_stopped(LONGEST_EXIT) {
        report_failure("exit timed out");
    }
}

/// For the log. `error` must not contain what the user has typed or the name of a file.
fn report_failure(error: &str) {
    hub_event("search_window_failed", &[("error", error)]);
}

#[cfg(test)]
mod bench;
#[cfg(test)]
mod picture_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod window_tests;

//! The one search window of this process. Any thread can ask for it, and nobody waits
//! for it: requests are put in a list, and the thread of the window is woken.

use oriel_shell::context_menu::Outcome;
use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use windows::Win32::Foundation::HWND;

use super::{
    native::{CLOSE_MENU, WM_REQUEST},
    thread, trigger,
};
use crate::{
    pane::edit_ops::DeleteAnswer,
    window::{platform, preview::quicklook::Answer},
};

const MENU_WAIT: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Request {
    /// Opens search or continues in the main window. The time includes any startup delay.
    ShortcutPressed(Instant),
    IndexChanged,
    /// From the main window that deletes a file for this window.
    DeleteAnswered {
        ticket: u64,
        answer: DeleteAnswer,
    },
    /// From the main window that shows the preview.
    Preview {
        ticket: u32,
        answer: Answer,
    },
    /// Ends the thread.
    Quit,
}

impl Request {
    fn closes_menu(self) -> bool {
        matches!(self, Self::ShortcutPressed(_) | Self::Quit)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    NotStarted,
    Starting,
    Running {
        hwnd: isize,
        is_open: bool,
    },
}

/// What the caller of `submit` has to do now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Nothing,
    StartThread,
    Wake { hwnd: isize, closes_menu: bool },
}

#[derive(Debug)]
struct Control {
    phase: Phase,
    requests: VecDeque<Request>,
    // Suppress repeats here: by the time the window reads them it may be hidden again.
    menu_deadline: Option<Instant>,
    /// The program is ending, so the window must not come back.
    exiting: bool,
}

static CONTROL: Mutex<Control> = Mutex::new(Control::new());
static THREAD_ENDED: Condvar = Condvar::new();

fn control() -> MutexGuard<'static, Control> {
    CONTROL.lock().unwrap_or_else(|error| error.into_inner())
}

impl Control {
    const fn new() -> Self {
        Self {
            phase: Phase::NotStarted,
            requests: VecDeque::new(),
            menu_deadline: None,
            exiting: false,
        }
    }

    fn submit(&mut self, request: Request) -> Step {
        let shortcut = matches!(request, Request::ShortcutPressed(_));
        if shortcut && (self.exiting || self.menu_deadline.is_some()) {
            return Step::Nothing;
        }
        if request == Request::Quit {
            self.menu_deadline = None;
        }
        match self.phase {
            Phase::NotStarted if !shortcut => Step::Nothing,
            Phase::NotStarted => {
                self.phase = Phase::Starting;
                self.requests.push_back(request);
                Step::StartThread
            }
            Phase::Starting => {
                self.requests.push_back(request);
                Step::Nothing
            }
            // The next opening looks at the index anyway.
            Phase::Running { is_open: false, .. } if request == Request::IndexChanged => {
                Step::Nothing
            }
            Phase::Running { hwnd, .. } => {
                self.requests.push_back(request);
                Step::Wake {
                    hwnd,
                    closes_menu: request.closes_menu(),
                }
            }
        }
    }

    fn started(&mut self, hwnd: isize) {
        self.phase = Phase::Running {
            hwnd,
            is_open: false,
        };
    }

    fn set_open(&mut self, open: bool) {
        if !open {
            self.menu_deadline = None;
        }
        if let Phase::Running { is_open, .. } = &mut self.phase {
            *is_open = open;
        }
    }

    fn wait_for_menu(&mut self, now: Instant) {
        if self.exiting || self.requests.contains(&Request::Quit) {
            return;
        }
        self.requests
            .retain(|request| !matches!(request, Request::ShortcutPressed(_)));
        self.menu_deadline = Some(now + MENU_WAIT);
    }

    fn menu_closed(&mut self, outcome: &Outcome) -> bool {
        self.menu_deadline.take().is_some() && *outcome == Outcome::Cancelled
    }

    fn menu_wait_left(&self, now: Instant) -> Option<Duration> {
        self.menu_deadline
            .map(|deadline| deadline.saturating_duration_since(now))
    }

    fn is_open(&self) -> bool {
        matches!(self.phase, Phase::Running { is_open: true, .. })
    }

    fn closing(&self) -> bool {
        self.exiting || self.requests.iter().any(|request| request.closes_menu())
    }

    fn begin_exit(&mut self) -> Step {
        self.exiting = true;
        self.submit(Request::Quit)
    }

    fn stopped(&mut self) {
        self.phase = Phase::NotStarted;
        self.menu_deadline = None;
        self.requests.clear();
    }
}

pub(super) fn submit(request: Request) {
    let step = control().submit(request);
    take(step);
}

/// The window closes and stays closed.
pub(super) fn begin_exit() {
    let step = control().begin_exit();
    take(step);
}

fn take(step: Step) {
    match step {
        Step::Nothing => {}
        Step::StartThread => start_thread(),
        Step::Wake { hwnd, closes_menu } => {
            let menu = if closes_menu { CLOSE_MENU } else { 0 };
            let _ = platform::post_with(HWND(hwnd as *mut _), WM_REQUEST, menu);
        }
    }
}

fn start_thread() {
    let started = std::thread::Builder::new()
        .name("oriel-search-window-ui".into())
        .spawn(thread::run);
    if started.is_err() {
        stopped();
    }
}

/// The window can be woken from now on. Requests that came before are in the list.
pub(super) fn started(hwnd: HWND) {
    control().started(hwnd.0 as isize);
}

pub(super) fn set_open(open: bool) {
    control().set_open(open);
    if !open {
        // The foreground hook may have run while search was still open.
        trigger::settings_changed();
    }
}

pub(super) fn wait_for_menu() {
    control().wait_for_menu(Instant::now());
}

pub(super) fn menu_closed(outcome: &Outcome) -> bool {
    control().menu_closed(outcome)
}

pub(super) fn menu_wait_left() -> Option<Duration> {
    control().menu_wait_left(Instant::now())
}

pub(super) fn stop_waiting_for_menu() {
    control().menu_deadline = None;
}

pub(super) fn is_open() -> bool {
    control().is_open()
}

pub(super) fn closing() -> bool {
    control().closing()
}

pub(in crate::window) fn visible_window() -> Option<HWND> {
    match control().phase {
        Phase::Running {
            hwnd,
            is_open: true,
        } => Some(HWND(hwnd as *mut _)),
        _ => None,
    }
}

pub(super) fn next_request() -> Option<Request> {
    control().requests.pop_front()
}

/// The thread has ended. The next request to open starts a new one.
pub(super) fn stopped() {
    let mut state = control();
    let was_open = state.is_open();
    state.stopped();
    drop(state);
    if was_open {
        trigger::settings_changed();
    }
    THREAD_ENDED.notify_all();
}

/// False if the thread is still busy after `limit`.
pub(super) fn wait_until_stopped(limit: Duration) -> bool {
    let is_running = |control: &mut Control| control.phase != Phase::NotStarted;
    let (_control, waited) = THREAD_ENDED
        .wait_timeout_while(control(), limit, is_running)
        .unwrap_or_else(|error| error.into_inner());
    !waited.timed_out()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: isize = 7;
    const WAKE: Step = Step::Wake {
        hwnd: WINDOW,
        closes_menu: false,
    };
    const WAKE_AND_CLOSE_MENU: Step = Step::Wake {
        hwnd: WINDOW,
        closes_menu: true,
    };
    const PREVIEW_CLOSED: Request = Request::Preview {
        ticket: 1,
        answer: Answer::Closed,
    };

    fn open() -> Request {
        Request::ShortcutPressed(Instant::now())
    }

    #[test]
    fn a_menu_wait_accepts_only_one_shortcut_and_only_one_cancellation() {
        let mut control = Control::new();
        control.started(WINDOW);
        control.set_open(true);
        control.submit(open());
        control.wait_for_menu(Instant::now());
        assert!(control.requests.is_empty());
        assert_eq!(control.submit(open()), Step::Nothing);
        assert!(control.menu_closed(&Outcome::Cancelled));
        assert!(!control.menu_closed(&Outcome::Cancelled));
    }

    #[test]
    fn a_menu_choice_or_an_error_takes_precedence_over_the_shortcut() {
        for outcome in [
            Outcome::Invoked(None),
            Outcome::Rename,
            Outcome::Failed(String::new()),
        ] {
            let mut control = Control::new();
            let start = Instant::now();
            control.wait_for_menu(start);
            assert!(!control.menu_closed(&outcome));
            assert_eq!(control.menu_wait_left(start + Duration::from_secs(1)), None);
        }
    }

    #[test]
    fn a_stalled_menu_gives_way_once_at_half_a_second() {
        let mut control = Control::new();
        let start = Instant::now();
        control.wait_for_menu(start);
        assert_eq!(
            control.menu_wait_left(start + Duration::from_millis(499)),
            Some(Duration::from_millis(1))
        );
        assert_eq!(
            control.menu_wait_left(start + Duration::from_millis(500)),
            Some(Duration::ZERO)
        );
        control.set_open(false);
        assert!(!control.menu_closed(&Outcome::Cancelled));
    }

    #[test]
    fn an_old_timer_cannot_end_the_next_menu_wait() {
        let mut control = Control::new();
        let start = Instant::now();
        control.wait_for_menu(start);
        control.set_open(false);
        control.wait_for_menu(start + Duration::from_millis(400));
        assert_eq!(
            control.menu_wait_left(start + Duration::from_millis(500)),
            Some(Duration::from_millis(400))
        );
    }

    #[test]
    fn closing_or_quitting_forgets_the_menu_shortcut() {
        for quit in [true, false] {
            let mut control = Control::new();
            control.started(WINDOW);
            control.set_open(true);
            control.wait_for_menu(Instant::now());
            if quit {
                control.begin_exit();
            } else {
                control.set_open(false);
                control.set_open(true);
            }
            assert_eq!(control.menu_wait_left(Instant::now()), None);
            assert!(!control.menu_closed(&Outcome::Cancelled));
        }
    }

    #[test]
    fn another_shortcut_cancels_the_menu_and_reaches_the_open_window_once() {
        let mut control = Control::new();
        control.started(WINDOW);
        control.set_open(true);
        let repeated = Request::ShortcutPressed(Instant::now());
        assert_eq!(control.submit(repeated), WAKE_AND_CLOSE_MENU);
        assert!(control.closing());
        assert_eq!(control.requests.pop_front(), Some(repeated));
        assert!(control.requests.is_empty());
    }

    #[test]
    fn two_requests_at_the_same_time_start_only_one_thread() {
        let mut control = Control::new();
        assert_eq!(control.submit(open()), Step::StartThread);
        assert_eq!(control.submit(open()), Step::Nothing);
        assert_eq!(control.requests.len(), 2);

        control.started(WINDOW);
        assert_eq!(control.submit(open()), WAKE_AND_CLOSE_MENU);
        assert_eq!(control.requests.len(), 3);
    }

    #[test]
    fn only_opening_starts_the_thread() {
        let mut control = Control::new();
        for request in [Request::IndexChanged, PREVIEW_CLOSED, Request::Quit] {
            assert_eq!(control.submit(request), Step::Nothing);
            assert!(control.requests.is_empty());
        }
        assert_eq!(control.submit(open()), Step::StartThread);
    }

    #[test]
    fn a_hidden_window_sleeps_while_the_index_changes() {
        let mut control = Control::new();
        control.submit(open());
        control.requests.clear();
        control.started(WINDOW);
        assert_eq!(control.submit(Request::IndexChanged), Step::Nothing);
        assert!(control.requests.is_empty());

        control.set_open(true);
        assert_eq!(control.submit(Request::IndexChanged), WAKE);
        control.set_open(false);
        assert_eq!(control.submit(Request::IndexChanged), Step::Nothing);
    }

    #[test]
    fn a_menu_stays_open_when_nobody_wants_to_close_the_window() {
        let mut control = Control::new();
        control.submit(open());
        control.started(WINDOW);
        control.set_open(true);
        assert_eq!(control.submit(PREVIEW_CLOSED), WAKE);
        assert_eq!(control.submit(Request::IndexChanged), WAKE);
        assert_eq!(control.submit(open()), WAKE_AND_CLOSE_MENU);
    }

    #[test]
    fn quitting_during_a_confirmation_cancels_it() {
        let mut control = Control::new();
        control.started(WINDOW);
        control.set_open(true);
        assert_eq!(control.submit(Request::Quit), WAKE_AND_CLOSE_MENU);
        assert!(control.closing());
    }

    #[test]
    fn a_delete_answer_does_not_cancel_another_confirmation() {
        let mut control = Control::new();
        control.started(WINDOW);
        control.set_open(true);
        let answer = Request::DeleteAnswered {
            ticket: 1,
            answer: DeleteAnswer::Failed,
        };
        assert_eq!(control.submit(answer), WAKE);
        assert!(!control.closing());
    }

    #[test]
    fn while_the_program_ends_the_window_goes_and_cannot_come_back() {
        let mut control = Control::new();
        control.submit(open());
        control.requests.clear();
        control.started(WINDOW);
        assert_eq!(control.begin_exit(), WAKE_AND_CLOSE_MENU);
        assert_eq!(control.requests, [Request::Quit]);

        assert_eq!(control.submit(open()), Step::Nothing);
        control.stopped();
        assert_eq!(control.submit(open()), Step::Nothing);
        assert_eq!(control.phase, Phase::NotStarted);
    }

    #[test]
    fn it_is_open_only_while_the_window_can_be_seen() {
        let mut control = Control::new();
        assert!(!control.is_open());
        control.submit(open());
        control.started(WINDOW);
        assert!(!control.is_open());
        control.set_open(true);
        assert!(control.is_open());
        control.stopped();
        assert!(!control.is_open());
    }

    #[test]
    fn after_the_thread_has_ended_a_new_one_can_start() {
        let mut control = Control::new();
        control.submit(open());
        control.started(WINDOW);
        control.submit(Request::Quit);
        control.stopped();
        assert!(control.requests.is_empty());
        assert_eq!(control.submit(open()), Step::StartThread);
    }
}

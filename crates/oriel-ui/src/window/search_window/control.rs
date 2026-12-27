//! The one search window of this process. Any thread can ask for it, and nobody waits
//! for it: requests are put in a list, and the thread of the window is woken.

use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use windows::Win32::Foundation::HWND;

use super::{
    native::{CLOSE_MENU, WM_REQUEST},
    thread,
};
use crate::{
    pane::edit_ops::DeleteAnswer,
    window::{platform, preview::quicklook::Answer},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Request {
    /// Opens the window, or closes it if it is open. With the time when the user asked.
    Toggle(Instant),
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
        matches!(self, Self::Toggle(_) | Self::Quit)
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
            exiting: false,
        }
    }

    fn submit(&mut self, request: Request) -> Step {
        let opens = matches!(request, Request::Toggle(_));
        if opens && self.exiting {
            return Step::Nothing;
        }
        match self.phase {
            Phase::NotStarted if !opens => Step::Nothing,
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
        if let Phase::Running { is_open, .. } = &mut self.phase {
            *is_open = open;
        }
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
    control().stopped();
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
        Request::Toggle(Instant::now())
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

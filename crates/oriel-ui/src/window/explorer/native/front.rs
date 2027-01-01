//! Input after our HIDE cannot be aimed at Explorer. It only ends the takeover
//! once the user has clearly moved on to another application.
use super::*;

// A second window opened by a repeated click is in front until its own HIDE.
const SETTLE: Duration = Duration::from_millis(300);

// Nobody can aim at a window this soon after it appears. A click or key press
// right then was meant for the application before it.
const REACTION: Duration = Duration::from_millis(150);

#[derive(Default)]
pub(super) struct Front {
    known: Vec<u32>,
    touched: bool,
    foreign: Option<Instant>,
}

impl Front {
    // The application that was in front before Explorer appeared.
    pub(super) fn expect(&mut self, pid: Option<u32>) {
        self.known.extend(pid);
    }

    /// `input`: a click, key or scroll we cannot explain as plain mouse motion.
    /// `app`: the process in front, None for ourselves or a frame we have hidden.
    pub(super) fn check(
        &mut self,
        input: bool,
        app: Option<u32>,
        now: Instant,
    ) -> Result<(), &'static str> {
        self.touched |= input;
        let app = app.filter(|pid| !self.known.contains(pid));
        match app {
            None => self.foreign = None,
            // Hiding a window makes Windows pick the next one by itself.
            Some(pid) if !self.touched => self.known.push(pid),
            Some(_) => {
                if now.duration_since(*self.foreign.get_or_insert(now)) >= SETTLE {
                    return Err("foreground_changed");
                }
            }
        }
        Ok(())
    }
}

impl Candidate {
    // Once hidden, a repeated click or key press no longer returns Explorer.
    pub(super) fn check_input(&self) -> Check<()> {
        let result = self.input.get().check();
        match result {
            Ok(next) => self.input.set(next),
            Err(reason) if self.covered.is_none() && self.shown.elapsed() >= REACTION => {
                return Err((reason, 0));
            }
            Err(_) => {
                if let Some((next, _)) = Input::read() {
                    self.input.set(next);
                }
            }
        }
        // Oriel already shows the archive. Where the user goes next is irrelevant.
        if self.covered.is_none() || self.lease.displayed.get().is_some() {
            return Ok(());
        }
        self.front
            .borrow_mut()
            .check(result.is_err(), self.front_app(), Instant::now())
            .map_err(|reason| (reason, 0))
    }

    fn front_app(&self) -> Option<u32> {
        let id = window::foreground_id();
        let hwnd = HWND(id as _);
        let mut pid = 0;
        // SAFETY: read-only query. A dead or null handle yields no thread.
        let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        (id != self.id && tid != 0 && pid != std::process::id() && !cover::marked(hwnd))
            .then_some(pid)
    }
}

#[test]
fn bug068_input_after_hide_only_ends_takeover_for_another_app() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut front = Front::default();
    front.expect(Some(7));
    // Windows returns to the browser, the user clicks again or scrolls there.
    for (ms, input, app) in [(0, false, None), (20, false, Some(7)), (900, true, Some(7))] {
        assert_eq!(front.check(input, app, at(ms)), Ok(()));
    }
    // A repeated click shows a second Explorer window that is hidden soon after.
    for (ms, app) in [
        (1000, Some(9)),
        (1200, Some(9)),
        (1210, None),
        (1220, Some(9)),
    ] {
        assert_eq!(front.check(false, app, at(ms)), Ok(()));
    }
    assert_eq!(front.check(false, Some(9), at(1519)), Ok(()));
    assert_eq!(
        front.check(false, Some(9), at(1520)),
        Err("foreground_changed")
    );
}

#[test]
fn bug068_a_front_window_chosen_by_windows_is_not_a_user_switch() {
    let start = Instant::now();
    let mut front = Front::default();
    for (ms, input) in [(0, false), (400, false), (800, true), (2000, false)] {
        let now = start + Duration::from_millis(ms);
        assert_eq!(front.check(input, Some(5), now), Ok(()));
    }
}

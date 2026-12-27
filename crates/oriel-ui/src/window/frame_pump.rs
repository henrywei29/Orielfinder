//! M9.13 (user feedback, "两项都改"): display-paced frames. The pane scroll
//! timer (2), Settings scroll/slider (46) and animation clock (52) used to
//! tick from `WM_TIMER` with an effective resolution of about 15.6 ms.
//! Content moved ~64 times a second, so on a
//! 240 Hz display every image stayed up for about four refreshes. While one of
//! them is armed, one process-wide thread waits for the window's monitor's
//! vertical blank and posts `WM_FRAME_PUMP` (`WM_APP + 96`); the window then
//! runs the same `WM_TIMER` handlers for the armed ids. At most one post per
//! window is in flight. Before synchronous paint / Present(1), both UI loops
//! drain queued input through their usual dispatch paths, then dispatch at
//! most one due WM_TIMER, then paint. Posted frame messages beat
//! hardware input and timers in GetMessageW; without that order, a frame queued
//! during Present's vblank wait can starve both for an entire animation.
//! Nothing armed: the thread sleeps on a condition variable (idle = no work).
//! The thread starts on the first armed frame, never before the first paint.
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindow, KillTimer, PostMessageW, SetTimer, WM_APP,
};

pub(crate) const WM_FRAME_PUMP: u32 = WM_APP + 96;
/// Four visible pane scrolls, the animation clock and one touchpad viewport.
const MAX_IDS: usize = 8;
/// Fallback cadence when the output cannot report vertical blanks.
const FALLBACK: Duration = Duration::from_millis(16);

/// Timers whose ticks come from the pump instead of `WM_TIMER` (base ids).
pub(crate) fn paced(base: usize) -> bool {
    base == crate::pane::browse::TIMER_SCROLL
        || base == super::anim_clock::TIMER_FRAME
        || base == super::touchpad::TIMER
}

/// The ids due on one `WM_FRAME_PUMP`, without a per-frame allocation.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(crate) struct Due {
    ids: [usize; MAX_IDS],
    len: usize,
}
impl Due {
    pub(crate) fn as_slice(&self) -> &[usize] {
        &self.ids[..self.len]
    }
}

struct Entry {
    hwnd: isize,
    ids: Vec<usize>,
    /// A `WM_FRAME_PUMP` is queued and not yet handled.
    posted: bool,
}

/// Which windows want frames (pure bookkeeping, unit tested).
#[derive(Default)]
pub(crate) struct Registry {
    entries: Vec<Entry>,
}
impl Registry {
    pub(crate) const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
    /// Arms `id` on `hwnd`; false when the window already has `MAX_IDS`.
    pub(crate) fn start(&mut self, hwnd: isize, id: usize) -> bool {
        match self.entries.iter_mut().find(|e| e.hwnd == hwnd) {
            Some(e) if e.ids.contains(&id) => true,
            Some(e) if e.ids.len() >= MAX_IDS => false,
            Some(e) => {
                e.ids.push(id);
                true
            }
            None => {
                self.entries.push(Entry {
                    hwnd,
                    ids: vec![id],
                    posted: false,
                });
                true
            }
        }
    }
    pub(crate) fn stop(&mut self, hwnd: isize, id: usize) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.hwnd == hwnd) {
            e.ids.retain(|i| *i != id);
        }
        // Keep the queued-message marker across stop/rearm, until delivery.
        self.entries.retain(|e| !e.ids.is_empty() || e.posted);
    }
    pub(crate) fn forget(&mut self, hwnd: isize) {
        self.entries.retain(|e| e.hwnd != hwnd);
    }
    pub(crate) fn idle(&self) -> bool {
        self.entries.iter().all(|e| e.ids.is_empty())
    }
    /// Windows to post to now (marked in flight); the first window's handle
    /// picks the monitor whose vertical blank paces the next frame.
    pub(crate) fn take_posts(&mut self, out: &mut Vec<isize>) -> Option<isize> {
        out.clear();
        for e in &mut self.entries {
            if !e.ids.is_empty() && !e.posted {
                e.posted = true;
                out.push(e.hwnd);
            }
        }
        self.first()
    }
    fn first(&self) -> Option<isize> {
        self.entries
            .iter()
            .find(|e| !e.ids.is_empty())
            .map(|e| e.hwnd)
    }
    /// `WM_FRAME_PUMP` arrived: the ids to tick; the next post is allowed.
    pub(crate) fn due(&mut self, hwnd: isize) -> Due {
        let mut due = Due::default();
        if let Some(e) = self.entries.iter_mut().find(|e| e.hwnd == hwnd) {
            e.posted = false;
            for id in e.ids.iter().take(MAX_IDS) {
                due.ids[due.len] = *id;
                due.len += 1;
            }
        }
        self.entries.retain(|e| !e.ids.is_empty() || e.posted);
        due
    }
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry::new());
static WAKE: Condvar = Condvar::new();
static SPAWNED: OnceLock<bool> = OnceLock::new();

fn registry() -> MutexGuard<'static, Registry> {
    REGISTRY.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Arms a paced timer (raw / encoded id); false = use a normal window timer.
pub(crate) fn start(hwnd: HWND, id: usize) -> bool {
    // SAFETY: read-only handle validity check (unit tests pass a null HWND).
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd) }.as_bool() {
        return false;
    }
    let spawned = SPAWNED.get_or_init(|| {
        std::thread::Builder::new()
            .name("frame-pump".into())
            .spawn(run)
            .is_ok()
    });
    if !*spawned || !registry().start(hwnd.0 as isize, id) {
        return false;
    }
    WAKE.notify_one();
    true
}
pub(crate) fn stop(hwnd: HWND, id: usize) {
    registry().stop(hwnd.0 as isize, id);
}
/// Called during destruction, before the HWND can be reused.
pub(crate) fn forget(hwnd: HWND) {
    registry().forget(hwnd.0 as isize);
}
/// `WM_FRAME_PUMP`: the armed ids to run as `WM_TIMER` now.
pub(crate) fn due(hwnd: HWND) -> Due {
    registry().due(hwnd.0 as isize)
}

/// Frames for one movement in a window that has its own message loop. They come from
/// the pump, or from an ordinary timer if the pump could not start.
pub(crate) struct Frames {
    id: usize,
    source: Source,
}
#[derive(PartialEq, Eq)]
enum Source {
    None,
    Pump,
    Timer,
}
impl Frames {
    pub(crate) const fn new(id: usize) -> Self {
        Self {
            id,
            source: Source::None,
        }
    }
    /// False if no frame will come. The movement has to end at once then.
    pub(crate) fn start(&mut self, hwnd: HWND) -> bool {
        if self.source != Source::None {
            return true;
        }
        self.source = if start(hwnd, self.id) {
            Source::Pump
        // SAFETY: a timer of the caller's own window, without a callback.
        } else if unsafe { SetTimer(hwnd, self.id, FALLBACK.as_millis() as u32, None) } != 0 {
            Source::Timer
        } else {
            Source::None
        };
        self.source != Source::None
    }
    pub(crate) fn stop(&mut self, hwnd: HWND) {
        match self.source {
            Source::Pump => stop(hwnd, self.id),
            Source::Timer => {
                // SAFETY: the timer started above, on the window's own thread.
                let _ = unsafe { KillTimer(hwnd, self.id) };
            }
            Source::None => {}
        }
        self.source = Source::None;
    }
}

fn run() {
    let mut posts = Vec::with_capacity(4);
    let mut vblank = Pacer::default();
    loop {
        let first = {
            let mut r = registry();
            while r.idle() {
                r = WAKE.wait(r).unwrap_or_else(|poison| poison.into_inner());
            }
            r.first()
        };
        if let Some(hwnd) = first {
            vblank.wait(HWND(hwnd as _));
        }
        // Recheck demand after waiting. Serialize posting with stop/forget so
        // a stale snapshot cannot post after WM_DESTROY removed the window.
        let mut r = registry();
        r.take_posts(&mut posts);
        for hwnd in &posts {
            // SAFETY: a plain post of integers; a destroyed window fails the post.
            if unsafe { PostMessageW(HWND(*hwnd as _), WM_FRAME_PUMP, WPARAM(0), LPARAM(0)) }
                .is_err()
            {
                r.forget(*hwnd);
            }
        }
    }
}

/// Waits for the next vertical blank of a window's monitor.
#[derive(Default)]
struct Pacer {
    output: Option<(isize, oriel_render::VBlank)>,
    /// Consecutive waits that returned at once (display off / asleep).
    instant: u32,
}
impl Pacer {
    fn wait(&mut self, hwnd: HWND) {
        // SAFETY: monitor lookup for a window handle; works across threads.
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        if self.output.as_ref().map(|(m, _)| *m) != Some(monitor.0 as isize) {
            self.output =
                oriel_render::VBlank::for_monitor(monitor).map(|o| (monitor.0 as isize, o));
        }
        let started = Instant::now();
        let ok = self.output.as_ref().is_some_and(|(_, o)| o.wait());
        if !ok {
            self.output = None;
        }
        self.instant = if started.elapsed() < Duration::from_micros(500) {
            self.instant.saturating_add(1)
        } else {
            0
        };
        if !ok || self.instant > 2 {
            std::thread::sleep(FALLBACK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touchpad_is_paced_alongside_all_visible_scrolls_and_clock() {
        let touchpad = super::super::touchpad::TIMER;
        assert!(paced(touchpad));
        let mut registry = Registry::new();
        for pane in 1..=crate::workspace::multi::LIMIT {
            let id = super::super::platform::encode_timer(
                crate::pane::browse::TIMER_SCROLL,
                crate::workspace::PaneId(pane as u32),
            );
            assert!(registry.start(10, id));
        }
        assert!(registry.start(10, super::super::anim_clock::TIMER_FRAME));
        assert!(registry.start(10, touchpad));
        assert_eq!(
            registry.due(10).as_slice().len(),
            crate::workspace::multi::LIMIT + 2
        );
    }

    #[test]
    fn paced_ids_and_one_post_in_flight_per_window() {
        assert!(paced(crate::pane::browse::TIMER_SCROLL));
        assert!(paced(super::super::anim_clock::TIMER_FRAME));
        assert!(!paced(crate::pane::browse::TIMER_BENCH));

        let mut r = Registry::new();
        assert!(r.idle());
        let mut posts = Vec::new();
        assert_eq!(r.take_posts(&mut posts), None);
        assert!(r.start(10, 2));
        assert!(r.start(10, 2), "arming twice keeps one id");
        assert!(r.start(10, 52));
        assert!(r.start(20, 2));
        assert_eq!(r.take_posts(&mut posts), Some(10));
        assert_eq!(posts, [10, 20]);
        // Nothing handled yet: no second post.
        r.take_posts(&mut posts);
        assert!(posts.is_empty());
        assert_eq!(r.due(10).as_slice(), [2, 52]);
        r.take_posts(&mut posts);
        assert_eq!(posts, [10]);
        r.stop(10, 2);
        assert_eq!(r.due(10).as_slice(), [52]);
        r.stop(10, 52);
        r.stop(20, 2);
        assert!(r.idle(), "nothing armed: the thread sleeps");
        assert_eq!(r.due(10).as_slice(), [] as [usize; 0]);
    }

    #[test]
    fn settings_scroll_stops_and_forgets_independently_of_main_window() {
        let scroll = super::super::settings_window::TIMER_SCROLL;
        let mut r = Registry::new();
        let mut posts = Vec::new();
        assert!(r.start(10, crate::pane::browse::TIMER_SCROLL));
        assert!(r.start(10, super::super::anim_clock::TIMER_FRAME));
        assert!(r.start(20, scroll));
        r.take_posts(&mut posts);
        assert_eq!(posts, [10, 20]);
        assert_eq!(r.due(20).as_slice(), [46]);
        r.take_posts(&mut posts);
        assert_eq!(posts, [20]);
        r.stop(20, scroll);
        assert!(r.due(20).as_slice().is_empty());
        assert_eq!(r.due(10).as_slice(), [2, 52]);
        r.take_posts(&mut posts);
        assert_eq!(posts, [10]);
        r.forget(10);
        assert!(r.idle());
        assert!(r.start(20, scroll));
        r.take_posts(&mut posts);
        r.forget(20);
        assert!(r.idle() && r.entries.is_empty());
        assert!(r.due(20).as_slice().is_empty());
    }

    #[test]
    fn id_cap_and_forget() {
        let mut r = Registry::new();
        for id in 0..MAX_IDS {
            assert!(r.start(1, id));
        }
        assert!(!r.start(1, 99), "full window falls back to a WM_TIMER");
        assert_eq!(r.due(1).as_slice().len(), MAX_IDS);
        r.forget(1);
        assert!(r.idle());
    }

    #[test]
    fn invalid_window_is_not_paced() {
        assert!(!start(HWND::default(), crate::pane::browse::TIMER_SCROLL));
    }

    #[test]
    fn stop_and_rearm_before_delivery_keeps_one_post_in_flight() {
        let mut r = Registry::new();
        let mut posts = Vec::new();
        r.start(10, 52);
        r.take_posts(&mut posts);
        assert_eq!(posts, [10]);
        r.stop(10, 52);
        assert!(r.idle());
        r.start(10, 52);
        r.take_posts(&mut posts);
        assert!(posts.is_empty(), "the old message is still queued");
        assert_eq!(r.due(10).as_slice(), [52]);
        r.take_posts(&mut posts);
        assert_eq!(posts, [10]);
    }

    #[test]
    fn stopping_a_pane_keeps_other_encoded_ids_and_drains_the_last_post() {
        let mut r = Registry::new();
        let mut posts = Vec::new();
        let scroll = crate::pane::browse::TIMER_SCROLL;
        let left = super::super::platform::encode_timer(scroll, crate::workspace::PaneId(1));
        let right = super::super::platform::encode_timer(scroll, crate::workspace::PaneId(2));
        r.start(10, left);
        r.start(10, right);
        r.start(10, 52);
        r.take_posts(&mut posts);
        r.stop(10, left);
        assert_eq!(r.due(10).as_slice(), [right, 52]);
        assert_eq!(
            super::super::platform::decode_timer(right),
            (scroll, Some(crate::workspace::PaneId(2)))
        );
        r.take_posts(&mut posts);
        r.stop(10, right);
        r.stop(10, 52);
        assert!(r.idle());
        assert!(r.due(10).as_slice().is_empty());
        assert!(r.entries.is_empty());
    }

    #[test]
    fn delivery_on_another_window_keeps_the_pending_stop_marker() {
        let mut r = Registry::new();
        let mut posts = Vec::new();
        r.start(10, 52);
        r.start(20, 52);
        r.take_posts(&mut posts);
        r.stop(10, 52);
        r.due(20);
        r.start(10, 52);
        r.take_posts(&mut posts);
        assert_eq!(posts, [20]);
    }
}

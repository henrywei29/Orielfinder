pub(super) mod control;
#[path = "../../../oriel-keyhelper/src/deployment.rs"]
mod deployment;
#[path = "../../../oriel-keyhelper/src/protocol.rs"]
mod protocol;

pub(super) use protocol::Action;
use protocol::CHANNEL;
use std::{
    cell::Cell,
    sync::atomic::{AtomicU64, Ordering},
};
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, SystemInformation::GetTickCount64},
        UI::{Input::KeyboardAndMouse::GetDoubleClickTime, WindowsAndMessaging::*},
    },
};

const TIMEOUT: u64 = 3000;
const MAX_QUEUE_AGE: u64 = 1000;
const MIN_INTERVAL: u64 = 100;
pub(super) const WM_REFRESH: u32 = WM_APP + 0x641;

#[derive(Clone, Copy, Default)]
struct Receiver {
    hwnd: HWND,
    until: u64,
    last_message: u64,
    last_action: Option<(bool, u64)>,
}

#[derive(Debug, PartialEq, Eq)]
enum Change {
    Ignore,
    Online,
    Activate,
}

impl Receiver {
    fn receive(&mut self, action: Action, msg: &MSG, now: u64, double_click: u64) -> Change {
        if self.hwnd.0.is_null() || msg.hwnd != self.hwnd || msg.wParam.0 != 0 || msg.lParam.0 != 0
        {
            return Change::Ignore;
        }
        // MSG.time is the low 32 bits of the system tick at posting. A stalled
        // hub must not turn queued heartbeats into a new lease on recovery.
        let age = (now as u32).wrapping_sub(msg.time) as u64;
        let at = now.saturating_sub(age);
        if age > MAX_QUEUE_AGE || at < self.last_message {
            return Change::Ignore;
        }
        if msg.message == CHANNEL.heartbeat {
            let online = now < self.until;
            if online && at + TIMEOUT < self.until + MIN_INTERVAL {
                return Change::Ignore;
            }
            self.until = at + TIMEOUT;
            self.last_message = at;
            return if online {
                Change::Ignore
            } else {
                Change::Online
            };
        }
        if msg.message != CHANNEL.message(action) || now >= self.until {
            return Change::Ignore;
        }
        self.last_message = at;
        if self.allow(true, now, double_click) {
            Change::Activate
        } else {
            Change::Ignore
        }
    }

    fn local(&mut self, action: Action, now: u64, double_click: u64) -> bool {
        // The local hook already checked the lease and swallowed E. A heartbeat
        // queued ahead of its post must not cancel that decision.
        (action == Action::WinE || now >= self.until) && self.allow(false, now, double_click)
    }

    fn skip_raw_input(&self, at: u32, now: u64) -> bool {
        // A queued press from before the timeout cannot start a local pair.
        let age = (now as u32).wrapping_sub(at) as u64;
        now.saturating_sub(age) < self.until
    }

    fn allow(&mut self, helper: bool, now: u64, double_click: u64) -> bool {
        if let Some((previous, at)) = self.last_action {
            let elapsed = now.saturating_sub(at);
            if previous != helper && elapsed <= double_click
                || helper && previous && elapsed < MIN_INTERVAL
            {
                return false;
            }
        }
        self.last_action = Some((helper, now));
        true
    }
}

thread_local! {
    static CTRL: Cell<Receiver> = Cell::default();
    static WIN_E: Cell<Receiver> = Cell::default();
}

// Only the Win+E hook runs off the hub thread.
static WIN_E_UNTIL: AtomicU64 = AtomicU64::new(0);

fn now() -> u64 {
    // SAFETY: monotonic system tick, no pointers.
    unsafe { GetTickCount64() }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum WinESource {
    Local,
    Helper,
    Handoff,
}

pub(super) fn win_e_source() -> WinESource {
    win_e_source_at(&WIN_E_UNTIL, now)
}

fn win_e_source_at(deadline: &AtomicU64, clock: impl FnOnce() -> u64) -> WinESource {
    let until = deadline.load(Ordering::Acquire);
    if until == 0 {
        return WinESource::Local;
    }
    // Only the first Win/E event after expiry resets the hook. A concurrent
    // heartbeat must not be overwritten by the old deadline.
    if clock() < until
        || deadline
            .compare_exchange(until, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
    {
        return WinESource::Helper;
    }
    WinESource::Handoff
}

pub(super) fn skip_local_ctrl(at: u32) -> bool {
    let state = CTRL.get();
    state.until != 0 && state.skip_raw_input(at, now())
}

fn slot(action: Action) -> &'static std::thread::LocalKey<Cell<Receiver>> {
    match action {
        Action::Ctrl => &CTRL,
        Action::WinE => &WIN_E,
    }
}

pub(super) fn local(action: Action) -> bool {
    let slot = slot(action);
    let mut state = slot.get();
    // SAFETY: scalar system setting, queried only on a completed shortcut.
    let allow = state.local(action, now(), unsafe { GetDoubleClickTime() }.into());
    slot.set(state);
    allow
}

pub(super) fn listen(action: Action, enabled: bool) {
    let enabled = enabled && control::enabled();
    let slot = slot(action);
    let old = slot.get().hwnd;
    if enabled != old.0.is_null() {
        return;
    }
    if enabled {
        if let Some(hwnd) = create(action) {
            slot.set(Receiver {
                hwnd,
                ..Default::default()
            });
        }
    } else {
        slot.set(Receiver::default());
        if action == Action::WinE {
            WIN_E_UNTIL.store(0, Ordering::Release);
        }
        // SAFETY: the hub thread owns this window. Forget it before reentry.
        let _ = unsafe { DestroyWindow(old) };
    }
}

fn create(action: Action) -> Option<HWND> {
    // An isolated Dev instance must never replace the user's actual receiver.
    if oriel_core::identity::instance_scope().is_some() {
        return None;
    }
    let class = HSTRING::from(CHANNEL.class(action));
    // SAFETY: class lives through both calls. No data or pointers are attached.
    unsafe {
        let module = GetModuleHandleW(None).ok()?;
        let wc = WNDCLASSW {
            hInstance: module.into(),
            lpfnWndProc: Some(receiver_proc),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return None;
        }
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            &class,
            PCWSTR::null(),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            module,
            None,
        )
        .ok()
    }
}

unsafe extern "system" fn receiver_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Only queued posts enter receive(). Never act on a synchronous send.
    if msg == WM_CLOSE || msg >= WM_APP {
        return LRESULT(0);
    }
    // SAFETY: standard window lifecycle, original parameters.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

pub(super) fn receive(hub: HWND, msg: &MSG) -> Option<Action> {
    let action = if msg.hwnd == CTRL.get().hwnd {
        Action::Ctrl
    } else if msg.hwnd == WIN_E.get().hwnd {
        Action::WinE
    } else {
        return None;
    };
    let slot = slot(action);
    let mut state = slot.get();
    let prior = state.until;
    // SAFETY: scalar system setting only.
    let change = state.receive(action, msg, now(), unsafe { GetDoubleClickTime() }.into());
    slot.set(state);
    if action == Action::WinE && prior != state.until {
        WIN_E_UNTIL.store(state.until, Ordering::Release);
    }
    if action == Action::Ctrl && change == Change::Online {
        super::search_window::trigger::reset_gesture(hub);
    }
    (change == Change::Activate).then_some(action)
}

#[cfg(test)]
mod tests;

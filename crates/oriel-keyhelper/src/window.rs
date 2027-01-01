#[path = "../../oriel-ui/src/window/search_window/double_ctrl.rs"]
mod double_ctrl;
#[path = "../../oriel-ui/src/window/win_e/keys.rs"]
pub(crate) mod keys;
#[path = "../../oriel-ui/src/window/search_window/raw_input.rs"]
mod raw_input;

use crate::{
    protocol::{Action, CHANNEL},
    target::{refresh, Desktop, Owner, Retry, Target, Windows, RETRY_MS},
};
use double_ctrl::{DoubleCtrl, Input};
use keys::Keys;
use raw_input::Device;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            Input::KeyboardAndMouse::GetDoubleClickTime,
            WindowsAndMessaging::*,
        },
    },
};

const DISCOVER: usize = 1;
const EXPIRE: usize = 2;
const RENEW: usize = 3;
pub(crate) const WM_WIN_E: u32 = WM_APP + 1;

#[derive(Clone, Copy)]
struct Route {
    sink: HWND,
    receiver: HWND,
    pid: u32,
}

thread_local! {
    static WIN_E: Cell<Option<Route>> = const { Cell::new(None) };
    // A posted message can only wake us. Only a swallowed E supplies a request.
    static PENDING: RefCell<VecDeque<HWND>> = const { RefCell::new(VecDeque::new()) };
    static KEYS: Cell<Keys> = const { Cell::new(Keys::Idle) };
    static DESKTOP_CHANGED: Cell<bool> = const { Cell::new(false) };
}

pub fn run(owner: Owner, class: PCWSTR, loc: crate::deployment::Location) {
    // SAFETY: the class name is static. All registrations and the invisible
    // raw input sink belong to this thread until teardown below.
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let wc = WNDCLASSW {
            hInstance: module.into(),
            lpszClassName: class,
            lpfnWndProc: Some(sink),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return;
        }
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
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
        ) else {
            return;
        };
        if SetTimer(hwnd, DISCOVER, 1000, None) == 0 {
            return;
        }
        let Ok(_ready) = crate::maintenance::ready(loc) else {
            return;
        };
        let desktop = SetWinEventHook(
            EVENT_SYSTEM_DESKTOPSWITCH,
            EVENT_SYSTEM_DESKTOPSWITCH,
            HMODULE::default(),
            Some(desktop_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        let mut listener = Listener::default();
        listener.refresh(hwnd, module, &owner);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if crate::maintenance::STOP.load(std::sync::atomic::Ordering::Acquire) {
                break;
            }
            if DESKTOP_CHANGED.replace(false) {
                listener.reset(hwnd);
                listener.stop_retry(hwnd);
                PENDING.with_borrow_mut(VecDeque::clear);
            }
            if msg.hwnd != hwnd {
                continue;
            }
            match msg.message {
                WM_TIMER if msg.wParam.0 == DISCOVER => listener.refresh(hwnd, module, &owner),
                WM_TIMER if msg.wParam.0 == EXPIRE => listener.expire(hwnd),
                WM_TIMER if msg.wParam.0 == RENEW => listener.renew(hwnd),
                WM_WIN_E => {
                    if let Some(original) = PENDING.with_borrow_mut(VecDeque::pop_front) {
                        listener.notify(hwnd, Action::WinE, original);
                    }
                }
                WM_INPUT => {
                    listener.input(hwnd, msg.lParam, msg.time);
                    DefWindowProcW(hwnd, msg.message, msg.wParam, msg.lParam);
                }
                _ => {}
            }
        }
        listener.stop_retry(hwnd);
        listener.ctrl = None;
        listener.reset(hwnd);
        listener.unhook();
        if !desktop.0.is_null() {
            let _ = UnhookWinEvent(desktop);
        }
        let _ = DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn sink(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: standard creation and cleanup on the owning thread.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

unsafe extern "system" fn desktop_changed(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    KEYS.set(Keys::Idle);
    DESKTOP_CHANGED.set(true);
}

#[derive(Default)]
struct Listener {
    ctrl: Option<Target>,
    win_e: Option<Target>,
    retry: Option<Retry>,
    gesture: DoubleCtrl,
    keyboard: bool,
    mouse: bool,
    hook: Option<HHOOK>,
}

impl Listener {
    fn refresh(&mut self, hwnd: HWND, module: HMODULE, owner: &Owner) {
        if refresh(&mut self.ctrl, &Windows, || owner.find(Action::Ctrl)) {
            self.cancel_for(hwnd, Action::Ctrl);
            self.reset(hwnd);
        }
        if self
            .ctrl
            .as_ref()
            .is_some_and(|t| !self.keyboard || !t.post(&Windows, CHANNEL.heartbeat))
        {
            self.ctrl = None;
            self.cancel_for(hwnd, Action::Ctrl);
            self.reset(hwnd);
        }

        if refresh(&mut self.win_e, &Windows, || owner.find(Action::WinE)) {
            self.cancel_for(hwnd, Action::WinE);
            WIN_E.set(None);
            PENDING.with_borrow_mut(VecDeque::clear);
            KEYS.set(Keys::Handoff);
        }
        let Some(target) = &self.win_e else {
            self.unhook();
            return;
        };
        if self.hook.is_none() {
            // SAFETY: the callback runs on this pumping thread only.
            self.hook =
                unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0) }.ok();
        }
        if self.hook.is_none() || !target.post(&Windows, CHANNEL.heartbeat) {
            self.cancel_for(hwnd, Action::WinE);
            self.unhook();
            return;
        }
        WIN_E.set(Some(Route {
            sink: hwnd,
            receiver: target.hwnd,
            pid: target.pid,
        }));
    }

    fn unhook(&mut self) {
        self.win_e = None;
        WIN_E.set(None);
        PENDING.with_borrow_mut(VecDeque::clear);
        if let Some(hook) = self.hook.take() {
            // SAFETY: only this thread owns the hook.
            let _ = unsafe { UnhookWindowsHookEx(hook) };
        }
    }

    fn notify(&mut self, hwnd: HWND, action: Action, original: HWND) {
        self.stop_retry(hwnd);
        let target = match action {
            Action::Ctrl => &self.ctrl,
            Action::WinE => &self.win_e,
        };
        self.retry = target
            .as_ref()
            .and_then(|t| t.notify(&Windows, action, original));
        if self.retry.is_some() {
            self.devices(hwnd);
            // SAFETY: no callback. Never renew if we cannot observe interruptions.
            if !self.keyboard
                || !self.mouse
                || unsafe { SetTimer(hwnd, RENEW, RETRY_MS, None) } == 0
            {
                self.stop_retry(hwnd);
            }
        }
    }

    fn renew(&mut self, hwnd: HWND) {
        let Some(retry) = &mut self.retry else { return };
        let target = match retry.action {
            Action::Ctrl => &self.ctrl,
            Action::WinE => &self.win_e,
        };
        if !target.as_ref().is_some_and(|t| t.renew(&Windows, retry)) {
            self.stop_retry(hwnd);
        }
    }

    fn cancel_for(&mut self, hwnd: HWND, action: Action) {
        if self.retry.as_ref().is_some_and(|r| r.action == action) {
            self.stop_retry(hwnd);
        }
    }

    fn stop_retry(&mut self, hwnd: HWND) {
        if self.retry.take().is_some() {
            // SAFETY: this thread owns the timer.
            let _ = unsafe { KillTimer(hwnd, RENEW) };
            self.devices(hwnd);
        }
    }

    fn reset(&mut self, hwnd: HWND) {
        self.gesture = DoubleCtrl::default();
        self.expire(hwnd);
    }

    fn expire(&mut self, hwnd: HWND) {
        self.gesture.expire();
        // SAFETY: this thread owns the timer, including when already stopped.
        let _ = unsafe { KillTimer(hwnd, EXPIRE) };
        self.devices(hwnd);
    }

    fn devices(&mut self, hwnd: HWND) {
        // A Win+E-only receiver also needs to notice a key or click during renewal.
        let retry = self.retry.is_some();
        for (device, active, needed) in [
            (
                Device::Keyboard,
                &mut self.keyboard,
                retry || self.ctrl.is_some(),
            ),
            (
                Device::Mouse,
                &mut self.mouse,
                retry || self.gesture.is_waiting(),
            ),
        ] {
            if needed && !*active {
                *active = device.listen(hwnd).is_ok();
            } else if !needed && *active {
                let _ = device.stop();
                *active = false;
            }
        }
    }

    fn input(&mut self, hwnd: HWND, lp: LPARAM, at: u32) {
        let input = raw_input::read(lp);
        if interrupts_retry(input) {
            self.stop_retry(hwnd);
        }
        let Some(input) = input else { return };
        if self.ctrl.is_none() {
            return;
        }
        // SAFETY: scalar system setting, no pointers.
        let limit = unsafe { GetDoubleClickTime() };
        let matched = self.gesture.input(input, at, limit);
        if self.gesture.is_waiting() {
            // SAFETY: same-thread timer, no callback.
            unsafe { SetTimer(hwnd, EXPIRE, limit, None) };
            self.devices(hwnd);
        } else if self.mouse && self.retry.is_none() {
            self.expire(hwnd);
        }
        if matched && !raw_input::another_key_is_down() {
            self.notify(hwnd, Action::Ctrl, Windows.foreground());
        }
    }
}

fn interrupts_retry(input: Option<Input>) -> bool {
    matches!(input, Some(Input::CtrlDown | Input::Other))
}

unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: Windows lends this record for HC_ACTION only.
        let key = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        if let Some(route) = WIN_E.get() {
            let up = key.flags.contains(LLKHF_UP);
            if keys::is_win_down(key.vkCode, up) {
                let mut keys = KEYS.get();
                keys.win_down();
                KEYS.set(keys);
            } else if keys::is_candidate(key.vkCode, key.dwExtraInfo, true) {
                let mut keys = KEYS.get();
                let swallow = if up {
                    keys.e_up()
                } else {
                    keys.e_down(keys::modifiers(), || queue_win_e(route, &Windows))
                };
                KEYS.set(keys);
                if swallow {
                    return LRESULT(1);
                }
            }
        }
    }
    // SAFETY: unchanged hook arguments, including negative codes.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

fn queue_win_e<P>(route: Route, desktop: &impl Desktop<P>) -> bool {
    let original = desktop.foreground();
    if desktop.pid(route.receiver) != route.pid || !desktop.post(route.sink, WM_WIN_E) {
        return false;
    }
    PENDING.with_borrow_mut(|queue| queue.push_back(original));
    true
}

#[cfg(test)]
mod tests {
    use super::keys::*;
    use super::*;
    use crate::target::fake::{setup, Event};

    #[test]
    fn only_a_swallowed_press_queues_one_grant_and_one_mask() {
        let (target, mut desktop) = setup();
        let route = Route {
            sink: HWND(9 as _),
            receiver: target.hwnd,
            pid: target.pid,
        };
        let win = Modifiers {
            left_win: true,
            ..Default::default()
        };
        let mut keys = Keys::Idle;
        assert!(!keys.e_down(Modifiers::default(), || queue_win_e(route, &desktop)));
        assert!(!keys.e_up());
        assert!(desktop.events.take().is_empty());
        desktop.delivered = false;
        assert!(!keys.e_down(win, || queue_win_e(route, &desktop)));
        assert!(!keys.e_up());
        assert_eq!(desktop.events.take(), [Event::Post(WM_WIN_E)]);
        assert!(PENDING.with_borrow(VecDeque::is_empty));

        desktop.delivered = true;
        for _ in 0..3 {
            assert!(keys.e_down(win, || queue_win_e(route, &desktop)));
        }
        assert!(keys.e_up());
        assert_eq!(desktop.events.take(), [Event::Post(WM_WIN_E)]);
        let original = PENDING.with_borrow_mut(VecDeque::pop_front).unwrap();
        assert!(PENDING.with_borrow(VecDeque::is_empty));
        assert!(target.notify(&desktop, Action::WinE, original).is_some());
        assert_eq!(
            desktop.events.take(),
            [
                Event::Mouse,
                Event::Grant(7),
                Event::Post(CHANNEL.message(Action::WinE)),
                Event::Mask,
            ]
        );
    }

    #[test]
    fn double_ctrl_starts_one_round_and_motion_allows_renewal() {
        use Input::{CtrlDown, CtrlUp};
        let (target, desktop) = setup();
        let mut gesture = DoubleCtrl::default();
        let mut retry = None;
        for (at, input) in [CtrlDown, CtrlUp, CtrlDown, CtrlUp].into_iter().enumerate() {
            if gesture.input(input, at as u32, 500) {
                retry = target.notify(&desktop, Action::Ctrl, desktop.foreground());
            }
        }
        assert_eq!(
            desktop.events.take(),
            [
                Event::Mouse,
                Event::Grant(7),
                Event::Post(CHANNEL.message(Action::Ctrl)),
            ]
        );
        // Movement decodes to None, even when a zero-motion input follows it.
        if interrupts_retry(None) {
            retry = None;
        }
        desktop.now.set(550);
        assert!(target.renew(&desktop, &mut retry.unwrap()));
        assert_eq!(desktop.events.take(), [Event::Mouse, Event::Grant(7)]);
    }

    #[test]
    fn key_presses_and_clicks_stop_renewal_but_motion_and_releases_do_not() {
        // Both a non-Ctrl key and a button down decode to Other.
        assert!(interrupts_retry(Some(Input::CtrlDown)));
        assert!(interrupts_retry(Some(Input::Other)));
        assert!(!interrupts_retry(Some(Input::CtrlUp)));
        assert!(!interrupts_retry(None));
    }

    #[test]
    fn releasing_win_before_e_does_not_post_again() {
        let mut keys = Keys::default();
        let win = Modifiers {
            right_win: true,
            ..Default::default()
        };
        assert!(keys.e_down(win, || true));
        assert!(!keys.e_down(Modifiers::default(), || panic!()));
        assert!(!keys.e_up());
        assert!(keys.e_down(win, || true));
        assert!(keys.e_up());
    }
}

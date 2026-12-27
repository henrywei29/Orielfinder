//! Win+E bypasses the registered shell verb on some Windows builds.
mod keys;

use super::{hub, platform};
use keys::{Keys, Modifiers};
use std::{
    cell::Cell,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::atomic::{AtomicBool, AtomicIsize, Ordering},
    thread::{Builder, JoinHandle},
};
use windows::Win32::{
    Foundation::{HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{CreateEventW, SetEvent, INFINITE},
    },
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub(super) const WM_ACTIVATE_MAIN: u32 = WM_APP + 112;
static TARGET: AtomicIsize = AtomicIsize::new(0);
static EXITING: AtomicBool = AtomicBool::new(false);

thread_local! {
    // Owned by the hub. Only the hook thread uses the other two cells.
    static HOOK: Cell<Option<Hook>> = const { Cell::new(None) };
    static KEYS: Cell<Keys> = const { Cell::new(Keys::Idle) };
    static MASK_PENDING: Cell<bool> = const { Cell::new(false) };
}

/// Closing the last window can precede WM_CLOSE on the hub by a long time.
pub(super) fn begin_exit() {
    EXITING.store(true, Ordering::Release);
}

pub(super) fn listen(hwnd: HWND, enabled: bool) {
    let mut hook = HOOK.take();
    reconcile(&mut hook, enabled, EXITING.load(Ordering::Acquire), || {
        Hook::start(hwnd)
    });
    HOOK.set(hook);
}

fn reconcile<T>(
    hook: &mut Option<T>,
    enabled: bool,
    exiting: bool,
    start: impl FnOnce() -> Option<T>,
) {
    if !enabled || exiting {
        *hook = None;
    } else if hook.is_none() {
        *hook = start();
    }
}

struct Hook {
    stop: OwnedHandle,
    worker: Option<JoinHandle<()>>,
}

impl Hook {
    fn start(hwnd: HWND) -> Option<Self> {
        // SAFETY: private manual-reset event, owned until after the worker exits.
        let stop = unsafe {
            let event = CreateEventW(None, true, false, None).ok()?;
            OwnedHandle::from_raw_handle(event.0)
        };
        let signal = stop.as_raw_handle() as usize;
        let worker = Builder::new()
            .name("oriel-win-e".into())
            .spawn(move || run(HANDLE(signal as _)))
            .ok()?;
        TARGET.store(hwnd.0 as isize, Ordering::Release);
        Some(Self {
            stop,
            worker: Some(worker),
        })
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        TARGET.store(0, Ordering::Release);
        // SAFETY: the event also covers a stop before the thread has a queue.
        let _ = unsafe { SetEvent(HANDLE(self.stop.as_raw_handle())) };
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn run(stop: HANDLE) {
    // SAFETY: the callback is in this executable. This thread alone pumps the
    // hook and uninstalls it before returning. The hub owns stop until join.
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0) {
            Ok(hook) => hook,
            Err(error) => {
                hub::hub_event(
                    "win_e_install_failed",
                    &[("code", &error.code().0.to_string())],
                );
                return;
            }
        };
        hub::hub_event("win_e_installed", &[]);
        let mut msg = MSG::default();
        loop {
            let wake = MsgWaitForMultipleObjectsEx(
                Some(&[stop]),
                INFINITE,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            if wake.0 != WAIT_OBJECT_0.0 + 1 {
                break;
            }
            // Peek dispatches sent hook calls even if there is no posted MSG.
            // Mask immediately after the callback, without waiting for the hub.
            let posted = PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool();
            if MASK_PENDING.replace(false) {
                mask_start_menu();
            }
            if posted {
                if msg.message == WM_QUIT {
                    break;
                }
                DispatchMessageW(&msg);
            }
        }
        let _ = UnhookWindowsHookEx(hook);
    }
}

unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION the system lends this record for this call.
        let key = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let target = TARGET.load(Ordering::Acquire);
        let live = target != 0 && !EXITING.load(Ordering::Acquire);
        if keys::is_candidate(key.vkCode, key.dwExtraInfo, live) {
            let mut keys = KEYS.get();
            let swallow = if key.flags.contains(LLKHF_UP) {
                keys.e_up()
            } else {
                keys.e_down(modifiers(), || post_activation(HWND(target as _)))
            };
            KEYS.set(keys);
            if swallow {
                return LRESULT(1);
            }
        }
    }
    // SAFETY: forward the original parameters, including negative hook codes.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

fn post_activation(target: HWND) -> bool {
    if platform::post(target, WM_ACTIVATE_MAIN).is_err() {
        return false;
    }
    MASK_PENDING.set(true);
    true
}

fn modifiers() -> Modifiers {
    // E itself has not yet changed asynchronous state. Only query OTHER keys.
    // SAFETY: no pointers. A missing/inaccessible Win key reads as up.
    let down = |vk: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(vk.0)) } < 0;
    Modifiers {
        left_win: down(VK_LWIN),
        right_win: down(VK_RWIN),
        ctrl: down(VK_CONTROL),
        alt: down(VK_MENU),
        shift: down(VK_SHIFT),
    }
}

fn mask_start_menu() {
    // PowerToys HotkeyManager uses a single unmapped key-up. No Ctrl gesture
    // and no matching release to lose if the foreground changes.
    let mask = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0xff),
                dwFlags: KEYEVENTF_KEYUP,
                dwExtraInfo: keys::MASK_TAG,
                ..Default::default()
            },
        },
    };
    // SAFETY: Windows copies this one stack input during the call.
    unsafe { SendInput(&[mask], size_of::<INPUT>() as i32) };
}

#[cfg(test)]
mod tests {
    use super::reconcile;
    use std::cell::Cell;

    #[test]
    fn toggle_and_exit_own_at_most_one_hook() {
        struct Fake<'a>(&'a Cell<u32>);
        impl Drop for Fake<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let started = Cell::new(0);
        let stopped = Cell::new(0);
        let start = || {
            started.set(started.get() + 1);
            Some(Fake(&stopped))
        };
        let mut hook = None;
        reconcile(&mut hook, false, false, start);
        assert_eq!(started.get(), 0);
        reconcile(&mut hook, true, false, start);
        reconcile(&mut hook, true, false, start);
        assert_eq!(started.get(), 1);
        assert_eq!(stopped.get(), 0);
        reconcile(&mut hook, false, false, start);
        assert_eq!(stopped.get(), 1);
        reconcile(&mut hook, true, false, start);
        reconcile(&mut hook, true, true, start);
        reconcile(&mut hook, true, true, start);
        assert_eq!(started.get(), 2);
        assert_eq!(stopped.get(), 2);
    }
}

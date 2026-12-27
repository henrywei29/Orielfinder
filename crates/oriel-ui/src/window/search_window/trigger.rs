//! Waits for the shortcut that opens the search window. Everything here runs on the
//! thread of the hub, because its window is always there. While the setting is off,
//! nothing is registered and nothing is called.

use super::{
    control,
    double_ctrl::{DoubleCtrl, Input},
    full_screen,
    raw_input::{self, Device},
    shortcut::{hot_key_modifiers, Shortcut},
};
use crate::{
    command::KeyChord,
    window::{
        hub::{self, hub_event},
        platform,
        settings_window::Message,
    },
};
use oriel_core::settings::Settings;
use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, Ordering},
};
use windows::{
    core::Result,
    Win32::{
        Foundation::{HWND, LPARAM},
        UI::{
            Input::KeyboardAndMouse::{GetDoubleClickTime, RegisterHotKey, UnregisterHotKey},
            WindowsAndMessaging::{GetMessageTime, WM_APP},
        },
    },
};

/// Asks the hub to look at the settings again.
pub(in crate::window) const WM_SHORTCUT_CHANGED: u32 = WM_APP + 109;
/// Ends a gesture that nobody finished.
pub(in crate::window) const GESTURE_TIMER: usize = 0x5C01;
const HOT_KEY: i32 = 0x5C01;

/// Nothing is registered before the first window is on the screen.
static STARTED: AtomicBool = AtomicBool::new(false);
/// While the user chooses another shortcut, the old one must reach the settings window.
static PAUSED: AtomicBool = AtomicBool::new(false);
static TAKEN: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Listening {
    #[default]
    Nothing,
    Keyboard,
    HotKey(KeyChord),
}

/// What the settings ask for.
fn wanted(settings: &Settings, started: bool, paused: bool) -> Listening {
    if !started || paused || !settings.search_window_enabled() {
        return Listening::Nothing;
    }
    match Shortcut::from_setting(settings.search_window_shortcut()) {
        Shortcut::DoubleCtrl => Listening::Keyboard,
        Shortcut::Keys(keys) => Listening::HotKey(keys),
    }
}

/// The first window is on the screen, so this no longer slows down the start.
pub(in crate::window) fn start() {
    STARTED.store(true, Ordering::SeqCst);
    hub::post(WM_SHORTCUT_CHANGED);
}

pub(in crate::window) fn settings_changed() {
    hub::post(WM_SHORTCUT_CHANGED);
}

pub(in crate::window) fn pause(paused: bool) {
    if PAUSED.swap(paused, Ordering::SeqCst) != paused {
        hub::post(WM_SHORTCUT_CHANGED);
    }
}

/// Another program already uses the chosen keys.
pub(in crate::window) fn is_taken() -> bool {
    TAKEN.load(Ordering::Acquire)
}

thread_local! {
    static TRIGGER: RefCell<Trigger> = RefCell::default();
}

/// The hub calls it once when its window is there, and for `WM_SHORTCUT_CHANGED`.
pub(in crate::window) fn follow_settings(hwnd: HWND) {
    // A second program with its own settings must not answer to the same keys.
    let settings = hub::shared()
        .filter(|_| hub::is_owner() && !hub::process_exiting())
        .map(|shared| shared.store.snapshot());
    let (started, paused) = (
        STARTED.load(Ordering::SeqCst),
        PAUSED.load(Ordering::SeqCst),
    );
    let is_on = settings
        .as_ref()
        .is_some_and(Settings::search_window_enabled);
    if !is_on {
        super::quit();
    }
    let wanted = settings.map_or(Listening::Nothing, |settings| {
        wanted(&settings, started, paused)
    });
    let result = TRIGGER.with_borrow_mut(|trigger| trigger.listen(hwnd, wanted));
    report(wanted, result);
}

pub(in crate::window) fn on_raw_input(hwnd: HWND, lparam: LPARAM) {
    let Some(input) = raw_input::read(lparam) else {
        return;
    };
    // SAFETY: queries about the current message and a setting of Windows.
    let (at, limit) = unsafe { (GetMessageTime() as u32, GetDoubleClickTime()) };
    let is_double = TRIGGER.with_borrow_mut(|trigger| trigger.input(hwnd, input, at, limit));
    if is_double && !raw_input::another_key_is_down() {
        toggle();
    }
}

pub(in crate::window) fn on_gesture_timer(hwnd: HWND) {
    TRIGGER.with_borrow_mut(|trigger| {
        trigger.gesture.expire();
        trigger.follow_gesture(hwnd, 0);
    });
}

pub(in crate::window) fn on_hot_key(id: usize) {
    if id == HOT_KEY as usize {
        toggle();
    }
}

fn toggle() {
    // An open window can always be closed.
    let ignored = !control::is_open()
        && hub::shared().is_some_and(|shared| {
            shared.store.snapshot().search_window_ignore_fullscreen() && full_screen::is_in_front()
        });
    if ignored {
        hub_event("search_window_ignored", &[("reason", "full_screen")]);
    } else {
        super::toggle();
    }
}

#[derive(Default)]
struct Trigger {
    listening: Listening,
    gesture: DoubleCtrl,
    /// Only during the gesture. Otherwise every move of the mouse would wake this thread.
    listens_to_mouse: bool,
}

impl Trigger {
    /// After an error it listens to nothing, and the next change of a setting tries again.
    fn listen(&mut self, hwnd: HWND, wanted: Listening) -> Result<()> {
        if wanted == self.listening {
            return Ok(());
        }
        self.stop(hwnd);
        match wanted {
            Listening::Nothing => {}
            Listening::Keyboard => Device::Keyboard.listen(hwnd)?,
            Listening::HotKey(keys) => register_hot_key(hwnd, keys)?,
        }
        self.listening = wanted;
        Ok(())
    }

    fn stop(&mut self, hwnd: HWND) {
        match std::mem::take(&mut self.listening) {
            Listening::Nothing => {}
            Listening::Keyboard => {
                let _ = Device::Keyboard.stop();
                self.gesture = DoubleCtrl::default();
                self.follow_gesture(hwnd, 0);
            }
            // SAFETY: this thread has registered the key for its own window.
            Listening::HotKey(_) => unsafe {
                let _ = UnregisterHotKey(hwnd, HOT_KEY);
            },
        }
    }

    /// True if the user has pressed Ctrl twice.
    fn input(&mut self, hwnd: HWND, input: Input, at: u32, limit: u32) -> bool {
        let is_double = self.gesture.input(input, at, limit);
        self.follow_gesture(hwnd, limit);
        is_double
    }

    /// A click in the middle of the gesture ends it, so the mouse matters only then.
    fn follow_gesture(&mut self, hwnd: HWND, limit: u32) {
        let waiting = self.gesture.is_waiting();
        if waiting {
            platform::set_timer(hwnd, GESTURE_TIMER, limit);
        }
        if waiting == self.listens_to_mouse {
            return;
        }
        if waiting {
            self.listens_to_mouse = Device::Mouse.listen(hwnd).is_ok();
        } else {
            platform::kill_timer(hwnd, GESTURE_TIMER);
            let _ = Device::Mouse.stop();
            self.listens_to_mouse = false;
        }
    }
}

fn register_hot_key(hwnd: HWND, keys: KeyChord) -> Result<()> {
    let modifiers = hot_key_modifiers(keys);
    // SAFETY: a window of this thread, and no pointers.
    unsafe { RegisterHotKey(hwnd, HOT_KEY, modifiers, u32::from(keys.vk)) }
}

/// Tells the settings page and the user if the shortcut does not work.
fn report(wanted: Listening, result: Result<()>) {
    if let Err(error) = &result {
        super::report_failure(&error.to_string());
    }
    let taken_keys = match wanted {
        Listening::HotKey(keys) if result.is_err() => Some(keys),
        _ => None,
    };
    if TAKEN.swap(taken_keys.is_some(), Ordering::AcqRel) == taken_keys.is_some() {
        return;
    }
    hub::settings_message(Message::SearchShortcutChanged);
    if let Some(keys) = taken_keys {
        super::notice::shortcut_is_taken(Shortcut::Keys(keys));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(enabled: bool, shortcut: &str) -> Settings {
        let mut settings = Settings::default();
        settings.set_bool("SearchWindowEnabled", enabled);
        settings.set_string("SearchWindowShortcut", shortcut);
        settings
    }

    #[test]
    fn the_setting_decides_what_to_listen_to() {
        let combination = "Ctrl+Alt+K";
        assert_eq!(
            wanted(&settings(true, "DoubleCtrl"), true, false),
            Listening::Keyboard
        );
        assert_eq!(
            wanted(&settings(true, combination), true, false),
            Listening::HotKey(combination.parse().unwrap())
        );
    }

    #[test]
    fn nothing_is_registered_unless_the_user_wants_it() {
        for shortcut in ["DoubleCtrl", "Ctrl+Alt+K"] {
            assert_eq!(
                wanted(&settings(false, shortcut), true, false),
                Listening::Nothing
            );
        }
        assert_eq!(
            wanted(&Settings::default(), true, false),
            Listening::Nothing
        );
    }

    #[test]
    fn it_waits_for_the_start_and_rests_while_a_shortcut_is_recorded() {
        for shortcut in ["DoubleCtrl", "Ctrl+Alt+K"] {
            let settings = settings(true, shortcut);
            assert_eq!(wanted(&settings, false, false), Listening::Nothing);
            assert_eq!(wanted(&settings, true, true), Listening::Nothing);
        }
    }
}

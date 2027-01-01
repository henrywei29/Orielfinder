//! Waits for the shortcut that opens the search window. Everything here runs on the
//! thread of the hub, because its window is always there. While the setting is off,
//! nothing is registered and nothing is called.

use super::{
    control,
    double_ctrl::{DoubleCtrl, Input},
    full_screen,
    raw_input::{self, Device},
    shortcut::{hot_key_modifiers, Shortcut, Shortcuts},
};
use crate::{
    command::KeyChord,
    window::{
        hub::{self, hub_event},
        key_helper::{self, Action},
        platform,
        settings_window::Message,
    },
};
use oriel_core::settings::Settings;
use std::{
    cell::RefCell,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use windows::{
    core::Result,
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM},
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            Input::KeyboardAndMouse::{GetDoubleClickTime, RegisterHotKey, UnregisterHotKey},
            WindowsAndMessaging::{
                GetForegroundWindow, GetMessageTime, GetWindowThreadProcessId,
                EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT, WM_APP,
            },
        },
    },
};

/// Asks the hub to look at the settings again.
pub(in crate::window) const WM_SHORTCUT_CHANGED: u32 = WM_APP + 109;
/// Ends a gesture that nobody finished.
pub(in crate::window) const GESTURE_TIMER: usize = 0x5C01;
pub(in crate::window) const GAMES_TIMER: usize = 0x5C10;
const GAMES_REFRESH_MS: u32 = 5 * 60 * 1000;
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
    HotKey(KeyChord),
    /// Leave the keys to the foreground program without clearing a conflict notice.
    Suspended,
}

impl Listening {
    /// The one before, if this is a change.
    fn switch_to(&mut self, next: Self) -> Option<Self> {
        if *self == next {
            return None;
        }
        Some(std::mem::replace(self, next))
    }

    /// Whether another program has the keys, if this attempt has shown it.
    fn taken(self, failed: bool) -> Option<bool> {
        match self {
            Self::Suspended => None,
            Self::HotKey(_) => Some(failed),
            _ => Some(false),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Wanted {
    keyboard: bool,
    listening: Listening,
    refresh_games: bool,
    /// Whether to notice that another program comes to the front.
    watch: bool,
}

/// The list prevents opening search. Once open, either shortcut must still
/// work even when the list includes OrielFolder itself.
fn ignored_programs(settings: &Settings, open: bool) -> Vec<String> {
    if open {
        Vec::new()
    } else {
        settings.search_window_ignored_programs()
    }
}

/// What the settings ask for. `in_front` tells whether one of these programs is in front.
fn wanted(
    settings: &Settings,
    started: bool,
    paused: bool,
    open: bool,
    in_front: impl FnOnce(&[String]) -> bool,
) -> Wanted {
    if !started || paused || !settings.search_window_enabled() {
        return Wanted::default();
    }
    let shortcuts = Shortcuts::read(settings);
    let mut plan = Wanted {
        keyboard: shortcuts.double_ctrl,
        refresh_games: settings.search_window_ignore_fullscreen()
            && (shortcuts.double_ctrl || shortcuts.keys.is_some()),
        ..Wanted::default()
    };
    if let Some(keys) = shortcuts.keys {
        let programs = ignored_programs(settings, open);
        plan.watch = !programs.is_empty();
        plan.listening = if plan.watch && in_front(&programs) {
            Listening::Suspended
        } else {
            Listening::HotKey(keys)
        };
    }
    plan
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
    let plan = settings.map_or_else(Wanted::default, |settings| {
        wanted(
            &settings,
            started,
            paused,
            control::is_open(),
            ignored_in_front,
        )
    });
    key_helper::listen(Action::Ctrl, plan.keyboard);
    let result = TRIGGER.with_borrow_mut(|trigger| {
        trigger.watch_games(hwnd, plan.refresh_games);
        trigger.listen(hwnd, plan)
    });
    if let Some(result) = result {
        report(plan.listening, result);
    }
}

pub(in crate::window) fn stop(hwnd: HWND) {
    TRIGGER.with_borrow_mut(|trigger| {
        trigger.watch_games(hwnd, false);
        trigger.listen(hwnd, Wanted::default());
    });
}

pub(in crate::window) fn on_games_timer() {
    TRIGGER.with_borrow_mut(|trigger| {
        if trigger.games_timer {
            trigger.refresh_games();
        }
    });
}

pub(in crate::window) fn on_raw_input(hwnd: HWND, lparam: LPARAM) {
    let Some(input) = raw_input::read(lparam) else {
        return;
    };
    // SAFETY: queries about the current message and a setting of Windows.
    let (at, limit) = unsafe { (GetMessageTime() as u32, GetDoubleClickTime()) };
    if key_helper::skip_local_ctrl(at) {
        return;
    }
    let is_double = TRIGGER.with_borrow_mut(|trigger| trigger.input(hwnd, input, at, limit));
    if is_double && !raw_input::another_key_is_down() && key_helper::local(Action::Ctrl) {
        handle_shortcut();
    }
}

pub(in crate::window) fn reset_gesture(hwnd: HWND) {
    TRIGGER.with_borrow_mut(|trigger| {
        trigger.gesture = DoubleCtrl::default();
        trigger.follow_gesture(hwnd, 0);
    });
}

pub(in crate::window) fn helper_shortcut() {
    if !hub::is_owner() || hub::process_exiting() || !STARTED.load(Ordering::SeqCst) {
        return;
    }
    if hub::shared().is_some_and(|shared| {
        let settings = shared.store.snapshot();
        settings.search_window_enabled() && Shortcuts::read(&settings).double_ctrl
    }) && !raw_input::another_key_is_down()
    {
        handle_shortcut();
    }
}

pub(in crate::window) fn on_gesture_timer(hwnd: HWND) {
    TRIGGER.with_borrow_mut(|trigger| {
        trigger.gesture.expire();
        trigger.follow_gesture(hwnd, 0);
    });
}

pub(in crate::window) fn on_hot_key(id: usize) {
    if id == HOT_KEY as usize
        && TRIGGER.with_borrow(|trigger| matches!(trigger.listening, Listening::HotKey(_)))
    {
        handle_shortcut();
    }
}

fn handle_shortcut() {
    if PAUSED.load(Ordering::SeqCst) {
        return;
    }
    let open = control::is_open();
    let reason = hub::shared().and_then(|shared| {
        let settings = shared.store.snapshot();
        if !open && settings.search_window_ignore_fullscreen() && full_screen::is_in_front() {
            return Some("full_screen");
        }
        ignored_in_front(&ignored_programs(&settings, open)).then_some("program")
    });
    if let Some(reason) = reason {
        hub_event("search_window_ignored", &[("reason", reason)]);
    } else {
        super::shortcut_pressed();
    }
}

fn ignored_program(programs: &[String], image: &Path) -> bool {
    let Some(name) = image.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if name.eq_ignore_ascii_case("ApplicationFrameHost.exe") {
        return false;
    }
    let lower = name.to_lowercase();
    programs
        .iter()
        .any(|program| program.to_lowercase() == lower)
}

fn ignored_in_front(programs: &[String]) -> bool {
    if programs.is_empty() {
        return false;
    }
    let mut pid = 0;
    // SAFETY: queries only. The window may be gone by the second call.
    unsafe {
        let front = GetForegroundWindow();
        if front.0.is_null() || GetWindowThreadProcessId(front, Some(&mut pid)) == 0 {
            return false;
        }
    }
    platform::process_image(pid).is_some_and(|image| ignored_program(programs, &image))
}

unsafe extern "system" fn foreground_changed(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    // The event can already be stale. Ask the hub to check the current window.
    hub::post(WM_SHORTCUT_CHANGED);
}

#[derive(Default)]
struct Trigger {
    games_timer: bool,
    games_job: Option<std::thread::JoinHandle<()>>,
    keyboard: bool,
    listening: Listening,
    hook: Option<HWINEVENTHOOK>,
    gesture: DoubleCtrl,
    /// Only during the gesture. Otherwise every move of the mouse would wake this thread.
    listens_to_mouse: bool,
}

impl Trigger {
    fn watch_games(&mut self, hwnd: HWND, enabled: bool) {
        // Settings and foreground changes must not postpone the next refresh.
        if self.games_timer == enabled {
            return;
        }
        if enabled {
            self.games_timer = platform::set_timer(hwnd, GAMES_TIMER, GAMES_REFRESH_MS) != 0;
            self.refresh_games();
        } else {
            platform::kill_timer(hwnd, GAMES_TIMER);
            self.games_timer = false;
        }
    }

    fn refresh_games(&mut self) {
        if self
            .games_job
            .as_ref()
            .is_some_and(|job| !job.is_finished())
        {
            return;
        }
        self.games_job = std::thread::Builder::new()
            .name("oriel-search-games".into())
            .spawn(full_screen::refresh_games)
            .ok();
    }

    /// Retry failed registrations independently on the next change.
    fn listen(&mut self, hwnd: HWND, plan: Wanted) -> Option<Result<()>> {
        if self.keyboard != plan.keyboard {
            self.listen_for_ctrl(hwnd, plan.keyboard);
        }
        self.watch_foreground(plan.watch);
        let previous = self.listening.switch_to(plan.listening)?;
        if matches!(previous, Listening::HotKey(_)) {
            // SAFETY: this thread has registered the key for its own window.
            unsafe {
                let _ = UnregisterHotKey(hwnd, HOT_KEY);
            }
        }
        let result = match plan.listening {
            Listening::Nothing | Listening::Suspended => Ok(()),
            Listening::HotKey(keys) => register_hot_key(hwnd, keys),
        };
        if result.is_err() {
            self.listening = Listening::Nothing;
        }
        Some(result)
    }

    fn watch_foreground(&mut self, watch: bool) {
        if watch == self.hook.is_some() {
            return;
        }
        if let Some(hook) = self.hook.take() {
            // SAFETY: this hub thread owns the hook.
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
            return;
        }
        // SAFETY: static callback on this thread. Our own windows must restore the hotkey too.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                HMODULE::default(),
                Some(foreground_changed),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.0.is_null() {
            super::report_failure("foreground hook");
        } else {
            self.hook = Some(hook);
            // Cover a switch between the first foreground query and installing the hook.
            hub::post(WM_SHORTCUT_CHANGED);
        }
    }

    fn listen_for_ctrl(&mut self, hwnd: HWND, enabled: bool) {
        if enabled {
            if let Err(error) = Device::Keyboard.listen(hwnd) {
                super::report_failure(&error.to_string());
                return;
            }
        } else {
            let _ = Device::Keyboard.stop();
            self.gesture = DoubleCtrl::default();
            self.follow_gesture(hwnd, 0);
        }
        self.keyboard = enabled;
    }

    /// True if the user has pressed Ctrl twice.
    fn input(&mut self, hwnd: HWND, input: Input, at: u32, limit: u32) -> bool {
        if !self.keyboard {
            return false;
        }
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
    let Some(taken) = wanted.taken(result.is_err()) else {
        return;
    };
    let is_news = TAKEN.swap(taken, Ordering::AcqRel) != taken;
    if let Err(error) = &result {
        // Keys that stay taken can be tried again at every switch to another program.
        if is_news || !taken {
            super::report_failure(&error.to_string());
        }
    }
    if !is_news {
        return;
    }
    hub::settings_message(Message::SearchShortcutChanged);
    if let (true, Listening::HotKey(keys)) = (taken, wanted) {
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

    fn configured(enabled: bool, shortcut: &str, has_list: bool) -> Settings {
        let mut settings = settings(enabled, shortcut);
        if has_list {
            settings.set_string("SearchWindowIgnoredProgramsJson", r#"["Game.exe"]"#);
        }
        settings
    }

    fn active(shortcut: &str, has_list: bool, ignored: bool) -> Wanted {
        let settings = configured(true, shortcut, has_list);
        wanted(&settings, true, false, false, |_| ignored)
    }

    #[test]
    fn refresh_the_game_list_only_when_shortcuts_can_use_it() {
        for shortcut in ["DoubleCtrl", "Ctrl+Alt+K"] {
            let mut settings = settings(true, shortcut);
            let plan = |settings: &Settings| wanted(settings, true, false, false, |_| false);
            assert!(plan(&settings).refresh_games);
            settings.set_bool("SearchWindowIgnoreFullscreen", false);
            assert!(!plan(&settings).refresh_games);
        }
    }

    #[test]
    fn both_off_leaves_search_enabled_without_any_listener() {
        let mut settings = settings(true, "DoubleCtrl");
        settings.set_string("SearchWindowShortcutMode", "None");
        assert_eq!(
            wanted(&settings, true, false, false, |_| false),
            Wanted::default()
        );
        assert!(settings.search_window_enabled());
    }

    #[test]
    fn an_ignored_foreground_only_blocks_the_combination_while_search_is_closed() {
        let mut settings = settings(true, "Ctrl+Alt+K");
        settings.set_string("SearchWindowIgnoredProgramsJson", r#"["OrielFolder.exe"]"#);
        let plan = |open| {
            wanted(&settings, true, false, open, |programs| {
                ignored_program(programs, Path::new("OrielFolder.exe"))
            })
        };
        assert_eq!(plan(false).listening, Listening::Suspended);
        assert!(matches!(plan(true).listening, Listening::HotKey(_)));
        assert_eq!(plan(false).listening, Listening::Suspended);
    }

    #[test]
    fn double_ctrl_only_checks_the_program_when_the_shortcut_is_pressed() {
        for has_list in [false, true] {
            let settings = configured(true, "DoubleCtrl", has_list);
            let plan = wanted(&settings, true, false, false, |_| {
                panic!("unexpected lookup")
            });
            assert!(plan.keyboard);
            assert_eq!(plan.listening, Listening::Nothing);
            assert!(!plan.watch);
        }
    }

    #[test]
    fn only_a_custom_shortcut_with_a_list_watches_the_foreground() {
        for has_list in [false, true] {
            for ignored in [false, true] {
                let plan = active("Ctrl+Alt+K", has_list, ignored);
                assert!(!plan.keyboard);
                assert_eq!(plan.watch, has_list);
                let listening = if has_list && ignored {
                    Listening::Suspended
                } else {
                    Listening::HotKey("Ctrl+Alt+K".parse().unwrap())
                };
                assert_eq!(plan.listening, listening);
            }
        }
    }

    #[test]
    fn before_start_while_paused_or_disabled_nothing_listens_or_watches() {
        for shortcut in ["DoubleCtrl", "Ctrl+Alt+K"] {
            for has_list in [false, true] {
                let enabled = configured(true, shortcut, has_list);
                let disabled = configured(false, shortcut, has_list);
                let off = Wanted::default();
                for ignored in [true, false] {
                    assert_eq!(wanted(&disabled, true, false, false, |_| ignored), off);
                    assert_eq!(wanted(&enabled, false, false, false, |_| ignored), off);
                    assert_eq!(wanted(&enabled, true, true, false, |_| ignored), off);
                }
            }
        }
    }

    #[test]
    fn switching_away_and_back_only_changes_registration_once_each_way() {
        let keys = active("Ctrl+Alt+K", true, false).listening;
        let mut listening = keys;
        let mut changes = Vec::new();
        for ignored in [false, true, true, false, false] {
            let next = active("Ctrl+Alt+K", true, ignored).listening;
            if let Some(previous) = listening.switch_to(next) {
                changes.push((previous, next));
            }
        }
        assert_eq!(
            changes,
            [(keys, Listening::Suspended), (Listening::Suspended, keys)]
        );
    }

    #[test]
    fn both_listeners_survive_ignored_programs_and_only_the_failed_key_retries() {
        let mut settings = configured(true, "Ctrl+Alt+K", true);
        settings.set_string("SearchWindowShortcutMode", "Both");
        let plan = |ignored| wanted(&settings, true, false, false, |_| ignored);
        assert!(plan(true).keyboard);
        assert_eq!(plan(true).listening, Listening::Suspended);
        assert!(plan(false).keyboard);
        assert!(matches!(plan(false).listening, Listening::HotKey(_)));
        assert_eq!(
            wanted(&settings, true, true, false, |_| false),
            Wanted::default()
        );

        // Simulate an already registered keyboard. The invalid HWND takes no real keys.
        let mut trigger = Trigger {
            keyboard: true,
            ..Trigger::default()
        };
        for _ in 0..2 {
            let result = trigger.listen(
                HWND(-2isize as _),
                Wanted {
                    watch: false,
                    ..plan(false)
                },
            );
            assert!(result.unwrap().is_err());
            assert!(trigger.keyboard);
            assert_eq!(trigger.listening, Listening::Nothing);
        }
    }

    #[test]
    fn keys_that_could_not_be_registered_are_tried_again() {
        // Without a window Windows refuses all keys, so this takes none away from the user.
        let no_window = HWND(-2isize as _);
        let mut trigger = Trigger::default();
        for _ in 0..2 {
            let attempt = trigger.listen(no_window, active("Ctrl+Alt+K", false, false));
            assert!(attempt.unwrap().is_err());
        }
    }

    #[test]
    fn temporary_suspension_does_not_report_a_change_in_availability() {
        let keys = active("Ctrl+Alt+K", true, false).listening;
        assert_eq!(Listening::Suspended.taken(false), None);
        assert_eq!(keys.taken(true), Some(true));
        assert_eq!(keys.taken(false), Some(false));
    }

    #[test]
    fn matching_uses_the_name_and_excludes_the_store_frame_host() {
        let programs = ["Game.exe".into(), "ApplicationFrameHost.exe".into()];
        assert!(ignored_program(&programs, Path::new(r"D:\Apps\GAME.EXE")));
        assert!(!ignored_program(&programs, Path::new("Other.exe")));
        assert!(!ignored_program(
            &programs,
            Path::new("applicationframehost.exe")
        ));
    }
}

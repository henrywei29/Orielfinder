//! The real window with all its parts, but never shown: nothing appears on the screen
//! and the keyboard stays where it is.

use super::{
    control::{self, Request},
    input::Action,
    native,
    opening::Phase,
    pending::RowAction,
    preview::{CHANGE_PREVIEW, CHECK_FRONT},
    rows::{IndexStatus, Results, Row},
    thread::{run_with_ole, Outdated, SearchWindow, SHOW_AT_LAST},
};
use crate::window::{frame_pump, hub, preview::quicklook::Item};
use oriel_core::{
    settings::{Settings, SettingsStore},
    test_root::TestDir,
};
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::{LPARAM, RECT, WPARAM},
        System::Ole::{OleInitialize, OleUninitialize},
        UI::WindowsAndMessaging::{
            GetWindowRect, IsWindow, SendMessageW, SetWindowTextW, WM_ACTIVATE, WM_CLOSE,
            WM_DPICHANGED, WM_SETTINGCHANGE,
        },
    },
};

const TIMEOUT: Duration = Duration::from_secs(15);

fn store(folder: &TestDir) -> SettingsStore {
    SettingsStore::new(&Settings::default(), folder.path().join("settings.json"))
}

/// A window that believes it is on the screen.
fn window(store: SettingsStore) -> SearchWindow {
    let mut window = SearchWindow::new(store).unwrap();
    window.engine.opened(Instant::now()).unwrap();
    window.follow_changes(window.surface.screen()).unwrap();
    window.phase = Phase::Visible;
    window
}

fn on_ole_thread(test: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        // SAFETY: a new thread, and the pair of calls encloses everything on it.
        unsafe { OleInitialize(None) }.unwrap();
        test();
        // SAFETY: as above.
        unsafe { OleUninitialize() };
    })
    .join()
    .unwrap();
}

fn send(window: &mut SearchWindow, message: u32) {
    // SAFETY: a window of this thread. Its procedure only takes notes.
    unsafe { SendMessageW(window.hwnd, message, WPARAM(0), LPARAM(0)) };
    window.finish_turn().unwrap();
}

#[test]
fn the_window_follows_a_new_theme_and_a_new_scale() {
    on_ole_thread(|| {
        let folder = TestDir::new("search-window", "changes");
        let store = store(&folder);
        let mut window = window(store.clone());
        assert!(window.surface.layout.rows_per_page() > 1);
        window.paint().unwrap();

        window.outdated.settings = true;
        send(&mut window, WM_SETTINGCHANGE);
        let up_to_date = Outdated {
            settings: false,
            system: false,
        };
        assert_eq!(window.outdated, up_to_date);
        assert!(!window.dirty);

        let layout = window.surface.layout;
        send(&mut window, WM_DPICHANGED);
        assert_eq!(window.surface.layout, layout);

        let hwnd = window.hwnd;
        window.destroy();
        // SAFETY: only asks whether there is such a window.
        assert!(!unsafe { IsWindow(hwnd) }.as_bool());
    });
}

#[test]
fn a_hidden_window_follows_changes_when_it_is_opened_again() {
    on_ole_thread(|| {
        let folder = TestDir::new("search-window", "hidden");
        let mut window = window(store(&folder));
        window.phase = Phase::Hidden;
        send(&mut window, WM_SETTINGCHANGE);
        assert!(window.outdated.settings && window.outdated.system);
        window.destroy();
    });
}

#[test]
fn typing_starts_a_search_only_if_the_text_is_another_one() {
    on_ole_thread(|| {
        let folder = TestDir::new("search-window", "typing");
        let mut window = window(store(&folder));
        let mut type_text = |text: &str| {
            // SAFETY: the text box belongs to this thread and copies the text.
            unsafe { SetWindowTextW(window.search_box.hwnd(), &HSTRING::from(text)) }.unwrap();
            window.finish_turn().unwrap();
            (window.query.text.clone(), window.query.generation)
        };
        let (text, first) = type_text("report");
        assert_eq!(text, "report");
        let (_, same) = type_text("report");
        assert_eq!(same, first);
        let (text, next) = type_text("report 2026");
        assert_eq!(text, "report 2026");
        assert!(next > first);
        window.destroy();
    });
}

#[test]
fn a_message_goes_away_when_the_user_types() {
    on_ole_thread(|| {
        let folder = TestDir::new("search-window", "message");
        let mut window = window(store(&folder));
        window.show_failure("It cannot be opened.".into());
        assert!(window.failure.is_some());
        window.finish_turn().unwrap();
        assert!(!window.dirty);

        // SAFETY: as in the test above.
        unsafe { SetWindowTextW(window.search_box.hwnd(), &HSTRING::from("a")) }.unwrap();
        window.finish_turn().unwrap();
        assert!(window.failure.is_none());
        window.destroy();
    });
}

#[test]
fn closing_hides_the_window_and_keeps_it() {
    on_ole_thread(|| {
        let folder = TestDir::new("search-window", "closing");
        let mut window = window(store(&folder));
        send(&mut window, WM_CLOSE);
        assert_eq!(window.phase, Phase::Hidden);
        assert!(native::client_size(window.hwnd)[0] > 1);
        window.destroy();
    });
}

fn turn_preview_on(window: &mut SearchWindow) {
    window.preview.turn_on(Item {
        path: r"D:\notes.txt".into(),
        is_dir: false,
    });
    window.place_again();
}

fn bounds(window: &SearchWindow) -> RECT {
    let mut bounds = RECT::default();
    // SAFETY: a query about a window of this thread.
    unsafe { GetWindowRect(window.hwnd, &mut bounds) }.unwrap();
    bounds
}

#[test]
fn the_window_makes_room_for_the_preview_and_comes_back() {
    on_ole_thread(|| {
        let folder = TestDir::new("search-window", "preview-place");
        let mut window = window(store(&folder));
        let alone = bounds(&window);
        assert_eq!(window.surface.preview_place, None);

        turn_preview_on(&mut window);
        let aside = bounds(&window);
        assert!(window.surface.preview_place.is_some());
        assert_eq!(aside.right - aside.left, alone.right - alone.left);
        // Another text size must not move it back to the middle.
        window.outdated.settings = true;
        send(&mut window, WM_SETTINGCHANGE);
        assert_eq!(bounds(&window), aside);

        window.turn_preview_off();
        assert_eq!(bounds(&window), alone);
        assert_eq!(window.surface.preview_place, None);
        window.destroy();
    });
}

#[test]
fn the_window_closes_when_the_user_goes_elsewhere_but_waits_for_the_preview() {
    on_ole_thread(|| {
        let folder = TestDir::new("search-window", "front");
        let store = store(&folder);
        // Another program is in front during the test, just as after a click there.
        let mut alone = window(store.clone());
        send(&mut alone, WM_ACTIVATE);
        assert_eq!(alone.phase, Phase::Hidden);
        alone.destroy();

        let mut with_preview = window(store);
        turn_preview_on(&mut with_preview);
        send(&mut with_preview, WM_ACTIVATE);
        assert_eq!(with_preview.phase, Phase::Visible);
        with_preview.check_front_at_last();
        assert_eq!(with_preview.phase, Phase::Hidden);
        assert!(!with_preview.preview.is_on());
        with_preview.destroy();
    });
}

#[test]
fn without_a_main_window_there_is_no_preview() {
    on_ole_thread(|| {
        let folder = TestDir::new("search-window", "no-main");
        let mut window = window(store(&folder));
        window.toggle_preview();
        assert!(!window.preview.is_on());
        window.destroy();
    });
}

fn show_only(window: &mut SearchWindow, row: Row) {
    let results = Results::recent(1, String::new(), vec![row], IndexStatus::Ready, 0.0);
    window.results = Some(results);
}

/// The dialog is another window that is never shown.
#[test]
fn a_result_goes_to_the_dialog_that_the_user_has_come_from() {
    on_ole_thread(|| {
        let folder = TestDir::new("search-window", "dialog");
        let store = store(&folder);
        let mut window = window(store.clone());
        let dialog = SearchWindow::new(store).unwrap();
        window.front_before = dialog.hwnd;
        let file = || Row::at(r"D:\Work\notes.txt", 0);
        assert!(!window.give_to_dialog(&file()), "not a dialog yet");

        let (sender, given) = mpsc::channel();
        let registration = hub::register_picker(dialog.hwnd);
        registration.takes_found_items(move |item| sender.send(item).unwrap());
        let in_archive = Row::at(r"archive://D:\Work\old.zip\notes.txt", 0);
        assert!(!window.give_to_dialog(&in_archive));
        let website = Row::website("Google".into(), "https://www.google.com".into());
        assert!(!window.give_to_dialog(&website));

        let mut choose = |action| {
            window.phase = Phase::Visible;
            window.front_before = dialog.hwnd;
            show_only(&mut window, file());
            window.act(RowAction { action, row: 0 });
            given.try_recv()
        };
        let revealed = choose(Action::Reveal);
        assert!(revealed.is_err(), "this one is for a main window");
        let item = choose(Action::Open).unwrap();
        assert_eq!(item.path, Path::new(r"D:\Work\notes.txt"));
        assert!(!item.is_dir);
        assert_eq!(window.phase, Phase::Hidden);

        window.front_before = dialog.hwnd;
        drop(registration);
        assert!(!window.give_to_dialog(&file()), "the dialog is gone");
        dialog.destroy();
        window.destroy();
    });
}

#[test]
fn the_thread_ends_when_it_is_told_to() {
    let folder = TestDir::new("search-window", "thread");
    let store = store(&folder);
    let thread = std::thread::spawn(move || run_with_ole(store));
    let deadline = Instant::now() + TIMEOUT;
    while !thread.is_finished() {
        assert!(Instant::now() < deadline, "the thread is still running");
        control::submit(Request::Quit);
        std::thread::sleep(Duration::from_millis(10));
    }
    thread.join().unwrap().unwrap();
    assert!(!control::wait_until_stopped(Duration::ZERO));
    control::stopped();
    assert!(control::wait_until_stopped(TIMEOUT));
}

/// `platform::set_timer` sends some timers with every picture on the screen instead.
#[test]
fn the_window_gets_the_timers_that_wait_for_something() {
    for timer in [SHOW_AT_LAST, CHANGE_PREVIEW, CHECK_FRONT] {
        assert!(!frame_pump::paced(timer));
    }
}

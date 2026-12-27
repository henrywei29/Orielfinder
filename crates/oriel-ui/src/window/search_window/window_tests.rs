//! The real window with all its parts, but never shown: nothing appears on the screen
//! and the keyboard stays where it is.

use super::{
    control::{self, Request},
    footer::{Footer, FooterAction},
    input::Action,
    native,
    opening::Phase,
    paint::Cache,
    pending::RowAction,
    preview::{CHANGE_PREVIEW, CHECK_FRONT},
    rows::{IndexStatus, Results, Row},
    shortcut::Shortcut,
    thread::{run_with_ole, Outdated, SearchWindow, MENU_TIMEOUT, SHOW_AT_LAST},
};
use crate::window::{file_dialog_picker::FoundItem, frame_pump, hub, preview::quicklook::Item};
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
            GetWindowRect, IsWindow, SendMessageW, SetWindowTextW, MSG, WM_ACTIVATE, WM_CLOSE,
            WM_DPICHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_SETTINGCHANGE,
        },
    },
};

const TIMEOUT: Duration = Duration::from_secs(15);

#[test]
fn clicking_without_matches_still_runs_the_repeated_shortcut_action() {
    use oriel_core::view_mode::Metrics;
    use oriel_render::TextEngine;

    let mut cache = Cache::default();
    let engine = TextEngine::new().unwrap();
    let mut click = |text, dialog| {
        let footer = Footer::new(text, dialog, false, Shortcut::DoubleCtrl);
        let bar = [0., 0., 680., 40.];
        let strings = &crate::strings::EN;
        let drawn = cache.footer(&engine, bar, Metrics::default(), strings, footer);
        drawn.action_at([630., 20.])
    };
    assert_eq!(click("", false), None);
    assert_eq!(click("n", false), Some(FooterAction::AllResults));
    assert_eq!(click("notes", false), Some(FooterAction::AllResults));
    assert_eq!(click("notes", true), None);
    assert_eq!(click("   ", false), None);
}

fn store(folder: &TestDir) -> SettingsStore {
    SettingsStore::new(&Settings::default(), folder.path().join("settings.json"))
}

/// A window that believes it is on the screen.
fn window(store: SettingsStore) -> SearchWindow {
    let mut window = SearchWindow::new(store).unwrap();
    window.engine.opened(Instant::now()).unwrap();
    window.follow_changes(window.surface.screen()).unwrap();
    window.phase = Phase::Visible(Instant::now());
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
        assert!(matches!(with_preview.phase, Phase::Visible(_)));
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
            window.phase = Phase::Visible(Instant::now());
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
    for timer in [SHOW_AT_LAST, CHANGE_PREVIEW, CHECK_FRONT, MENU_TIMEOUT] {
        assert!(!frame_pump::paced(timer));
    }
}

#[test]
fn icons_are_asked_for_in_the_size_in_which_they_are_drawn() {
    on_ole_thread(|| {
        let folder = TestDir::new("search-window", "icon-size");
        let window = window(store(&folder));
        let scale = window.surface.dpi() as f32 / 96.0;
        let pixels = (32.0 * scale).round() as u32;
        assert_eq!(window.surface.icon_size().pixels(), pixels);
        window.destroy();
    });
}

fn mouse(window: &mut SearchWindow, message: u32, position: [f32; 2]) {
    let [x, y] = window.surface.in_pixels(position);
    window.mouse(&MSG {
        message,
        lParam: LPARAM(((y as isize) << 16) | x as isize),
        ..MSG::default()
    });
}

fn click(window: &mut SearchWindow, position: [f32; 2]) {
    mouse(window, WM_LBUTTONDOWN, position);
    mouse(window, WM_LBUTTONUP, position);
}

/// Three files, and a dialog that takes what the user opens.
struct WithDialog {
    window: SearchWindow,
    dialog: SearchWindow,
    opened: mpsc::Receiver<FoundItem>,
    _registration: hub::PickerRegistration,
}

impl WithDialog {
    fn new(folder: &TestDir) -> Self {
        let store = store(folder);
        let mut window = window(store.clone());
        let dialog = SearchWindow::new(store).unwrap();
        let (sender, opened) = mpsc::channel();
        let registration = hub::register_picker(dialog.hwnd);
        registration.takes_found_items(move |item| sender.send(item).unwrap());

        let rows = ["first.txt", "second.txt", "third.txt"]
            .map(|name| Row::at(&format!(r"D:\Work\{name}"), 0))
            .to_vec();
        window.front_before = dialog.hwnd;
        window.list.show(&rows, &window.surface.layout);
        let current = window.query.generation;
        let results = Results::recent(current, String::new(), rows, IndexStatus::Ready, 0.0);
        window.results = Some(results);
        Self {
            window,
            dialog,
            opened,
            _registration: registration,
        }
    }

    fn opened_name(&self) -> Option<String> {
        let item = self.opened.try_recv().ok()?;
        Some(item.path.file_name()?.to_string_lossy().into_owned())
    }

    fn destroy(self) {
        self.dialog.destroy();
        self.window.destroy();
    }
}

#[test]
fn ctrl_and_a_number_open_the_row_beside_it() {
    on_ole_thread(|| {
        let folder = TestDir::new("search-window", "ctrl-number");
        let mut test = WithDialog::new(&folder);
        test.window.press_number(4);
        assert_eq!(test.opened_name(), None);
        assert!(matches!(test.window.phase, Phase::Visible(_)));

        test.window.press_number(2);
        assert_eq!(test.opened_name().as_deref(), Some("second.txt"));
        assert_eq!(test.window.phase, Phase::Hidden);
        test.destroy();
    });
}

#[test]
fn a_click_opens_a_row_but_nothing_is_above_the_first_one() {
    on_ole_thread(|| {
        let folder = TestDir::new("search-window", "click");
        let mut test = WithDialog::new(&folder);
        let first_row = test.window.surface.layout.list[1];
        click(&mut test.window, [100.0, first_row - 4.0]);
        assert_eq!(test.opened_name(), None);

        click(&mut test.window, [100.0, first_row + 4.0]);
        assert_eq!(test.opened_name().as_deref(), Some("first.txt"));
        test.destroy();
    });
}

#[test]
fn a_message_goes_away_with_a_click_that_opens_nothing() {
    on_ole_thread(|| {
        let folder = TestDir::new("search-window", "click-on-message");
        let mut test = WithDialog::new(&folder);
        test.window.show_failure("It cannot be opened.".into());
        let layout = test.window.surface.layout;
        let settings = [26.0, (layout.footer[1] + layout.footer[3]) / 2.0];
        // The settings can still be opened. The button is not let go of there.
        mouse(&mut test.window, WM_LBUTTONDOWN, settings);
        mouse(&mut test.window, WM_LBUTTONUP, [1.0, 1.0]);
        assert!(test.window.failure.is_some());

        click(&mut test.window, [100.0, layout.list[1] + 4.0]);
        assert!(test.window.failure.is_none());
        assert_eq!(test.opened_name(), None);
        test.destroy();
    });
}

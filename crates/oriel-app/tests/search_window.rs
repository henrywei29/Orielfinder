//! The search window in the real program, with real keys. It appears on the screen and
//! takes the keyboard, so nobody should use the computer meanwhile.
//!
//! The mouse stays where the user has left it. Text is only typed after checking that
//! the program under test is in front.
#![cfg(not(feature = "release"))]
#[path = "support/m99.rs"]
mod support;

use oriel_core::json::{self, Value};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use support::{count, number, object, Fixture, Run};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, RECT, WPARAM},
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        System::Threading::{AttachThreadInput, GetCurrentThreadId},
        UI::{
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::{
                FindWindowExW, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW,
                GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
                SendMessageW, SetForegroundWindow, GWL_EXSTYLE, WM_GETTEXT, WS_EX_APPWINDOW,
                WS_EX_TOOLWINDOW,
            },
        },
    },
};

const TIMEOUT: Duration = Duration::from_secs(10);
/// Longer than anything that opens the window takes.
const NOTHING_HAPPENS: Duration = Duration::from_millis(900);
const COMBINATION: &str = "Ctrl+Alt+F23";

// ---- The program under test ----

struct Program {
    run: Run,
    // Deletes the folder at the end, so it goes last.
    fixture: Fixture,
}

impl Program {
    /// With the switch on, and an index of the test folder.
    fn start() -> Self {
        Self::with_settings(&[], |_| {})
    }

    fn with_settings(settings: &[(&str, Value)], prepare: impl FnOnce(&Path)) -> Self {
        let fixture = Fixture::new();
        prepare(&fixture.folder);
        let file = fixture.paths.settings();
        let mut all: Value = json::from_slice(&fs::read(&file).unwrap()).unwrap();
        all["PersistentIndexEnabled"] = true.into();
        all["SearchWindowEnabled"] = true.into();
        for (key, value) in settings {
            all[*key] = value.clone();
        }
        fs::write(&file, all.to_string()).unwrap();

        let mut run = fixture.start("tab:state", false);
        run.wait(|events| {
            events
                .iter()
                .any(|e| e["event"] == "index_status_line" && e["state"] == "ready")
        });
        Self { run, fixture }
    }

    fn search_window(&self) -> Option<HWND> {
        let class = oriel_core::identity::CURRENT.window_class;
        self.window_of_class(&format!("{class}.Search"))
    }

    /// Also when it is hidden.
    fn preview_window(&self) -> Option<HWND> {
        let class = oriel_core::identity::CURRENT.window_class;
        self.window_of_class(&class.replace(".Main", ".QuickLook"))
    }

    fn window_of_class(&self, class: &str) -> Option<HWND> {
        let class = HSTRING::from(class);
        let mut found = HWND::default();
        loop {
            // SAFETY: only looks for windows, with a name that lives long enough.
            found = unsafe { FindWindowExW(None, found, &class, PCWSTR::null()) }.ok()?;
            if process_of(found) == self.run.child.id() {
                return Some(found);
            }
        }
    }

    fn is_open(&self) -> bool {
        self.search_window().is_some_and(is_on_screen)
    }

    fn wait_until_open(&self) {
        wait("the window opens", || {
            self.is_open() && self.is_in_front(self.search_window())
        });
    }

    fn wait_until_closed(&self) {
        wait("the window closes", || !self.is_open());
    }

    fn has_preview(&self) -> bool {
        self.preview_window().is_some_and(is_on_screen)
    }

    /// Types it, and then shows the first result.
    fn open_preview_of(&self, name: &str) {
        self.open();
        self.type_and_wait_for_results(name);
        self.tap_with(VK_MENU, VK_P);
        self.wait_for_preview_of(name);
    }

    fn wait_for_preview_of(&self, name: &str) {
        wait(&format!("a preview of {name}"), || {
            self.has_preview() && title(self.preview_window().unwrap()).contains(name)
        });
    }

    /// Like a click on it, but the mouse stays where it is.
    fn go_to_the_preview(&self) {
        let preview = self.preview_window().unwrap();
        bring_to_front(preview);
        wait("the preview is in front", || foreground() == preview);
    }

    fn is_in_front(&self, window: Option<HWND>) -> bool {
        window.is_some_and(|window| foreground() == window)
    }

    fn open(&self) {
        press_ctrl_twice();
        self.wait_until_open();
    }

    /// Puts the main window in front, so that no key can reach a program of the user.
    fn bring_main_window_to_front(&self) {
        self.open();
        // Only a program in front may put another window there, and now it is.
        let folder = self.fixture.folder.join("start here");
        self.type_and_wait_for_results("start here");
        self.tap(VK_RETURN);
        wait("the main window is in front", || {
            self.is_in_front(Some(self.run.hwnd()))
        });
        assert!(folder.is_dir());
    }

    fn type_and_wait_for_results(&self, text: &str) {
        let shown = || count(&self.run.events(), "search_window_shown");
        let before = shown();
        self.type_text(text);
        wait("results", || shown() > before);
    }

    fn text(&self) -> String {
        let window = self.search_window().unwrap();
        let mut text = [0u16; 256];
        // SAFETY: Windows copies the text of a control in another process into the buffer.
        let length = unsafe {
            let edit = FindWindowExW(window, None, w!("EDIT"), PCWSTR::null()).unwrap();
            let (size, buffer) = (WPARAM(text.len()), LPARAM(text.as_mut_ptr() as isize));
            SendMessageW(edit, WM_GETTEXT, size, buffer).0
        };
        String::from_utf16_lossy(&text[..length as usize])
    }

    // ---- Keys for this program only ----

    fn send(&self, inputs: &[INPUT]) {
        let in_front = process_of(foreground());
        assert_eq!(in_front, self.run.child.id(), "another program is in front");
        send(inputs);
    }

    fn tap(&self, key: VIRTUAL_KEY) {
        self.send(&tap(key));
    }

    fn tap_with(&self, modifier: VIRTUAL_KEY, key: VIRTUAL_KEY) {
        self.send(&with(modifier, &tap(key)));
    }

    fn type_text(&self, text: &str) {
        self.send(&typing(text));
    }

    /// How often `event` has happened with this value.
    fn times(&self, event: &str, field: &str, value: &str) -> usize {
        let events = self.run.events();
        let is_it = |e: &&Value| e["event"] == event && e[field] == value;
        events.iter().filter(is_it).count()
    }

    fn wait_for_folder(&self, folder: &Path, times: usize) {
        let folder = folder.to_string_lossy();
        wait(&format!("{folder} opens"), || {
            self.times("forwarded_path_applied", "path", &folder) >= times
        });
    }

    /// In the main window.
    fn wait_until_selected(&mut self, name: &str) {
        let started = Instant::now();
        loop {
            let state = object(&self.run.event("group:state", "group_state"), "data");
            if state["selection"] == 1 && state["focused_name"] == name {
                return;
            }
            assert!(started.elapsed() < TIMEOUT, "{state}");
        }
    }

    /// The state of one control on the open settings page.
    fn control(&mut self, id: &str) -> Value {
        let details = object(&self.run.state(), "control_details");
        let found = details.as_array().unwrap().iter().find(|c| c["id"] == id);
        found.unwrap_or_else(|| panic!("no control {id}")).clone()
    }
}

// ---- Windows and keys ----

fn wait(what: &str, is_done: impl Fn() -> bool) {
    let started = Instant::now();
    while !is_done() {
        assert!(started.elapsed() < TIMEOUT, "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn foreground() -> HWND {
    // SAFETY: a query without arguments.
    unsafe { GetForegroundWindow() }
}

/// Windows lets a program do this only if it shares the input with the one in front.
fn bring_to_front(window: HWND) {
    // SAFETY: the two threads are separated again at once, and no pointers are used.
    unsafe {
        let (own, front) = (
            GetCurrentThreadId(),
            GetWindowThreadProcessId(foreground(), None),
        );
        let _ = AttachThreadInput(own, front, true);
        let _ = SetForegroundWindow(window);
        let _ = AttachThreadInput(own, front, false);
    }
}

fn title(window: HWND) -> String {
    let mut text = [0u16; 256];
    // SAFETY: Windows writes at most the length of the array.
    let length = unsafe { GetWindowTextW(window, &mut text) };
    String::from_utf16_lossy(&text[..length.max(0) as usize])
}

fn process_of(window: HWND) -> u32 {
    let mut process = 0;
    // SAFETY: writes the one number.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process
}

/// The window is shown for a moment before anybody can see it.
fn is_on_screen(window: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: read-only queries that write one number of the size they are told.
    unsafe {
        let _ = DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        IsWindowVisible(window).as_bool() && cloaked == 0
    }
}

fn key(key: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

fn down(vk: VIRTUAL_KEY) -> INPUT {
    key(vk, KEYBD_EVENT_FLAGS(0))
}

fn up(vk: VIRTUAL_KEY) -> INPUT {
    key(vk, KEYEVENTF_KEYUP)
}

fn tap(vk: VIRTUAL_KEY) -> Vec<INPUT> {
    vec![down(vk), up(vk)]
}

fn with(modifier: VIRTUAL_KEY, inputs: &[INPUT]) -> Vec<INPUT> {
    let mut all = vec![down(modifier)];
    all.extend_from_slice(inputs);
    all.push(up(modifier));
    all
}

/// Characters, whatever the keyboard layout is.
fn typing(text: &str) -> Vec<INPUT> {
    let unicode = |unit, flags| {
        let mut input = key(VIRTUAL_KEY(0), KEYEVENTF_UNICODE | flags);
        input.Anonymous.ki.wScan = unit;
        input
    };
    text.encode_utf16()
        .flat_map(|unit| {
            [
                unicode(unit, KEYBD_EVENT_FLAGS(0)),
                unicode(unit, KEYEVENTF_KEYUP),
            ]
        })
        .collect()
}

fn send(inputs: &[INPUT]) {
    // SAFETY: plain structures that Windows copies.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    assert_eq!(sent as usize, inputs.len());
}

/// Ctrl alone does nothing in any program, so it does not matter which one is in front.
fn press_ctrl_twice() {
    for _ in 0..2 {
        send(&[down(VK_CONTROL)]);
        std::thread::sleep(Duration::from_millis(30));
        send(&[up(VK_CONTROL)]);
        std::thread::sleep(Duration::from_millis(60));
    }
}

fn double_click_time() -> Duration {
    // SAFETY: a query without arguments.
    Duration::from_millis(unsafe { GetDoubleClickTime() }.into())
}

fn some_folders(folder: &Path) {
    fs::create_dir(folder.join("start here")).unwrap();
    fs::create_dir(folder.join("two words")).unwrap();
}

fn start_with_folders() -> Program {
    Program::with_settings(&[], some_folders)
}

// ---- Opening and closing ----

#[test]
fn pressing_ctrl_twice_opens_and_closes_it() {
    let program = Program::start();
    assert!(!program.is_open());
    program.open();
    std::thread::sleep(double_click_time());
    press_ctrl_twice();
    program.wait_until_closed();
}

#[test]
fn after_escape_the_window_from_before_is_in_front_again() {
    let program = start_with_folders();
    program.bring_main_window_to_front();
    program.open();
    program.tap(VK_ESCAPE);
    program.wait_until_closed();
    assert!(program.is_in_front(Some(program.run.hwnd())));
}

#[test]
fn it_closes_when_another_window_comes_to_the_front() {
    let program = start_with_folders();
    program.bring_main_window_to_front();
    program.open();
    program.run.hook("settings:open:tools");
    program.wait_until_closed();
}

#[test]
fn using_ctrl_for_something_else_does_not_open_it() {
    let program = start_with_folders();
    program.bring_main_window_to_front();

    // Not Ctrl+C: some translation programs open their window when it is pressed twice.
    program.tap_with(VK_CONTROL, VK_A);
    program.tap_with(VK_CONTROL, VK_A);
    std::thread::sleep(NOTHING_HAPPENS);
    assert!(!program.is_open(), "Ctrl+A twice");

    for _ in 0..2 {
        program.send(&[down(VK_CONTROL)]);
        std::thread::sleep(double_click_time() + Duration::from_millis(100));
        program.send(&[up(VK_CONTROL)]);
    }
    std::thread::sleep(NOTHING_HAPPENS);
    assert!(!program.is_open(), "held down");

    program.send(&with(
        VK_SHIFT,
        &[tap(VK_CONTROL), tap(VK_CONTROL)].concat(),
    ));
    std::thread::sleep(NOTHING_HAPPENS);
    assert!(!program.is_open(), "together with Shift");
}

#[test]
fn it_is_neither_in_the_taskbar_nor_in_alt_tab() {
    let program = Program::start();
    program.open();
    let window = program.search_window().unwrap();
    // SAFETY: a query of a window that is still there.
    let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
    assert_ne!(style & WS_EX_TOOLWINDOW.0, 0);
    assert_eq!(style & WS_EX_APPWINDOW.0, 0);
}

// ---- Typing and opening ----

#[test]
fn text_goes_into_the_box_right_after_opening() {
    let program = start_with_folders();
    program.open();
    program.type_text("two words 中文");
    wait("the text", || program.text() == "two words 中文");
    program.tap(VK_LEFT);
    program.type_text("x");
    wait("the text", || program.text() == "two words 中x文");
}

/// The first result for "place 0" is another folder than the one for "place 07".
#[test]
fn enter_opens_what_was_typed_even_if_it_comes_at_once() {
    const ROUNDS: usize = 20;
    let name = |round: usize| format!("place {round:02}");
    let program = Program::with_settings(&[], |folder| {
        for round in 0..ROUNDS {
            fs::create_dir(folder.join(name(round))).unwrap();
        }
    });
    for round in (0..ROUNDS).rev() {
        program.open();
        let mut keys = typing(&name(round));
        keys.extend(tap(VK_RETURN));
        program.send(&keys);
        program.wait_for_folder(&program.fixture.folder.join(name(round)), 1);
        program.wait_until_closed();
        std::thread::sleep(double_click_time());
    }
}

#[test]
fn ctrl_enter_shows_where_a_file_is() {
    let mut program = Program::with_settings(&[], |folder| {
        let inside = folder.join("inside");
        fs::create_dir(&inside).unwrap();
        fs::write(inside.join("needle.txt"), b"").unwrap();
    });
    program.open();
    program.type_text("needle");
    program.tap_with(VK_CONTROL, VK_RETURN);
    program.wait_until_closed();
    program.wait_until_selected("needle.txt");
}

#[test]
fn right_opens_the_menu_and_escape_closes_only_the_menu() {
    let program = start_with_folders();
    program.open();
    program.type_and_wait_for_results("two words");
    let windows = visible_windows(program.run.child.id());
    program.tap(VK_RIGHT);
    wait("the menu opens", || {
        visible_windows(program.run.child.id()) > windows
    });
    program.tap(VK_ESCAPE);
    wait("the menu closes", || {
        visible_windows(program.run.child.id()) == windows
    });
    assert!(program.is_open());
}

fn visible_windows(process: u32) -> usize {
    let mut windows = 0;
    let mut found = HWND::default();
    // SAFETY: only looks for windows.
    while let Ok(next) = unsafe { FindWindowExW(None, found, PCWSTR::null(), PCWSTR::null()) } {
        found = next;
        windows += usize::from(process_of(found) == process && has_size(found));
    }
    windows
}

fn has_size(window: HWND) -> bool {
    let mut rect = RECT::default();
    let mut class = [0u16; 64];
    // SAFETY: read-only queries with buffers of the right size.
    unsafe {
        let _ = GetWindowRect(window, &mut rect);
        GetClassNameW(window, &mut class) != 0
            && is_on_screen(window)
            && rect.right > rect.left
            && rect.bottom > rect.top
    }
}

// ---- The preview ----

fn some_files(folder: &Path) {
    for name in ["first note.txt", "second note.txt"] {
        fs::write(folder.join(name), name).unwrap();
    }
}

fn start_with_files() -> Program {
    Program::with_settings(&[], some_files)
}

fn left_edge(window: HWND) -> i32 {
    let mut rect = RECT::default();
    // SAFETY: a query of a window that is still there.
    unsafe { GetWindowRect(window, &mut rect) }.unwrap();
    rect.left
}

#[test]
fn alt_p_shows_a_preview_and_the_keyboard_stays_in_the_box() {
    let program = start_with_files();
    program.open();
    let middle = left_edge(program.search_window().unwrap());
    program.type_and_wait_for_results("first");
    program.tap_with(VK_MENU, VK_P);
    program.wait_for_preview_of("first note");
    assert!(program.is_in_front(program.search_window()));

    let preview = program.preview_window().unwrap();
    // SAFETY: a query of a window that is still there.
    let style = unsafe { GetWindowLongPtrW(preview, GWL_EXSTYLE) } as u32;
    assert_ne!(style & WS_EX_TOOLWINDOW.0, 0);
    assert_eq!(style & WS_EX_APPWINDOW.0, 0);
    assert!(left_edge(program.search_window().unwrap()) < middle);

    program.type_text(" note");
    wait("the text", || program.text() == "first note");
    program.tap_with(VK_MENU, VK_P);
    wait("the preview closes", || !program.has_preview());
    assert!(program.is_open());
    assert_eq!(left_edge(program.search_window().unwrap()), middle);
}

#[test]
fn the_preview_follows_the_selected_result() {
    let program = start_with_files();
    program.open_preview_of("note");
    let first = title(program.preview_window().unwrap());
    let other = if first.contains("first note") {
        "second note"
    } else {
        "first note"
    };
    program.tap(VK_DOWN);
    program.wait_for_preview_of(other);
    assert!(program.is_in_front(program.search_window()));
}

#[test]
fn escape_closes_the_window_that_has_the_keyboard() {
    let program = start_with_files();
    program.open_preview_of("first note");
    program.go_to_the_preview();
    std::thread::sleep(NOTHING_HAPPENS);
    assert!(program.is_open(), "the user is still working with it");

    program.tap(VK_ESCAPE);
    wait("the preview closes", || !program.has_preview());
    wait("the search window is in front again", || {
        program.is_in_front(program.search_window())
    });

    program.tap_with(VK_MENU, VK_P);
    program.wait_for_preview_of("first note");
    program.tap(VK_ESCAPE);
    program.wait_until_closed();
    wait("the preview closes too", || !program.has_preview());
}

/// The main window that shows the preview has another file selected.
#[test]
fn delete_in_the_preview_deletes_nothing() {
    let mut program = start_with_files();
    program.open();
    program.type_and_wait_for_results("first note");
    program.tap_with(VK_CONTROL, VK_RETURN);
    program.wait_until_closed();
    program.wait_until_selected("first note.txt");

    program.open_preview_of("second note");
    program.go_to_the_preview();
    program.tap(VK_DELETE);
    program.tap_with(VK_SHIFT, VK_DELETE);
    for hook in ["ql:delete", "ql:delete:permanent"] {
        program.run.hook(hook);
    }
    std::thread::sleep(NOTHING_HAPPENS);
    assert_eq!(count(&program.run.events(), "quicklook_delete"), 0);
    for name in ["first note.txt", "second note.txt"] {
        assert!(program.fixture.folder.join(name).is_file(), "{name}");
    }
    assert!(program.has_preview());
}

#[test]
fn the_quick_look_of_the_main_window_works_as_before_and_after() {
    let mut program = start_with_files();
    program.open_preview_of("second note");
    program.tap_with(VK_CONTROL, VK_RETURN);
    program.wait_until_closed();
    program.wait_until_selected("second note.txt");
    wait("the preview closes too", || !program.has_preview());

    program.run.hook("ql:open");
    program.wait_for_preview_of("second note");
    // SAFETY: a query of a window that is still there.
    let style = unsafe { GetWindowLongPtrW(program.preview_window().unwrap(), GWL_EXSTYLE) };
    assert_ne!(style as u32 & WS_EX_APPWINDOW.0, 0);
    assert_eq!(style as u32 & WS_EX_TOOLWINDOW.0, 0);
}

#[test]
fn without_quick_look_there_is_no_preview() {
    let off = [("EnableQuickLook", false.into())];
    let program = Program::with_settings(&off, some_files);
    program.open();
    program.type_and_wait_for_results("first note");
    program.tap_with(VK_MENU, VK_P);
    std::thread::sleep(NOTHING_HAPPENS);
    assert!(!program.has_preview() && program.is_open());
}

// ---- Settings ----

#[test]
fn nothing_happens_while_the_switch_is_off() {
    let off = [("SearchWindowEnabled", false.into())];
    let mut program = Program::with_settings(&off, |_| {});
    press_ctrl_twice();
    std::thread::sleep(NOTHING_HAPPENS);
    assert!(
        program.search_window().is_none(),
        "not even a hidden window"
    );

    program.run.hook("settings:open:tools");
    program.run.wait(|e| count(e, "settings_page") > 0);
    for is_on in [true, false] {
        let changes = count(&program.run.events(), "settings_changed");
        program.run.hook("settings:click:tools.searchWindowEnabled");
        program.run.wait(|e| count(e, "settings_changed") > changes);
        press_ctrl_twice();
        std::thread::sleep(NOTHING_HAPPENS);
        assert_eq!(program.is_open(), is_on);
    }
    wait("the thread ends", || program.search_window().is_none());
}

#[test]
fn a_combination_opens_it_and_ctrl_no_longer_does() {
    let settings = [("SearchWindowShortcut", COMBINATION.into())];
    let program = Program::with_settings(&settings, |_| {});
    press_ctrl_twice();
    std::thread::sleep(NOTHING_HAPPENS);
    assert!(!program.is_open());
    send(&with(VK_CONTROL, &with(VK_MENU, &tap(VK_F23))));
    program.wait_until_open();
}

#[test]
fn the_user_is_told_that_another_program_has_the_combination() {
    const ID: i32 = 1;
    // SAFETY: a hot key of this thread, which is released below.
    unsafe { RegisterHotKey(None, ID, MOD_CONTROL | MOD_ALT, VK_F23.0.into()) }.unwrap();
    let settings = [("SearchWindowShortcut", COMBINATION.into())];
    let mut program = Program::with_settings(&settings, |_| {});
    let on_screen = program.run.event("uia:dump", "uia_dump");
    assert!(on_screen["children"]
        .as_str()
        .unwrap()
        .contains(COMBINATION));

    program.run.hook("settings:open:tools");
    program.run.wait(|e| count(e, "settings_page") > 0);
    let warning = "tools.searchWindowShortcutWarning";
    assert_eq!(program.control(warning)["visible"], true);

    // SAFETY: the hot key from above.
    unsafe { UnregisterHotKey(None, ID) }.unwrap();
    program
        .run
        .hook("settings:click:tools.searchWindowShortcutReset");
    let started = Instant::now();
    while program.control(warning)["visible"] == true {
        assert!(started.elapsed() < TIMEOUT, "the warning stays");
    }
}

// ---- The end of the program, and how long everything takes ----

#[test]
fn the_program_ends_quickly_while_the_window_is_open() {
    let mut program = Program::start();
    program.open();
    let started = Instant::now();
    program.run.close();
    assert!(started.elapsed() < Duration::from_secs(3));
}

/// Prints the times. The limits are for the release build, so nothing is asserted here.
#[test]
fn how_long_opening_and_typing_take() {
    let program = start_with_folders();
    for _ in 0..10 {
        program.open();
        for letter in ["t", "w", "o"] {
            program.type_text(letter);
            std::thread::sleep(Duration::from_millis(150));
        }
        program.tap(VK_ESCAPE);
        program.wait_until_closed();
        std::thread::sleep(double_click_time());
    }
    for event in ["search_window_open", "search_window_shown"] {
        let events = program.run.events();
        let times = events.iter().filter(|e| e["event"] == event);
        let times: Vec<f64> = times.map(|e| number(e, "ms")).collect();
        println!("{event}: {times:?} ms");
    }
}

//! The search window in the real program, with real keys. It appears on the screen and
//! takes the keyboard, so nobody should use the computer meanwhile.
//!
//! The mouse stays where the user has left it. Text is only typed after checking that
//! the program under test is in front.
#![cfg(not(feature = "release"))]
#[path = "support/picker.rs"]
mod picker;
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
                FindWindowExW, GetClassNameW, GetDlgItem, GetForegroundWindow, GetWindowLongPtrW,
                GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
                PostMessageW, SendMessageW, SetForegroundWindow, GWL_EXSTYLE, WM_GETTEXT,
                WM_KEYDOWN, WM_SETTEXT, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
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
    scope: String,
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

        let scope = support::new_scope();
        let mut run = fixture.start_in_scope(&scope, "tab:state");
        run.wait(|events| {
            events
                .iter()
                .any(|e| e["event"] == "index_status_line" && e["state"] == "ready")
        });
        Self {
            scope,
            run,
            fixture,
        }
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

    fn repeat_shortcut(&self) {
        press_ctrl_twice();
        self.wait_for_main_window();
    }

    fn wait_for_main_window(&self) {
        self.wait_until_closed();
        let main = self.run.hwnd();
        wait("the main window is in front", || {
            is_on_screen(main) && foreground() == main
        });
    }

    fn tab_count(&mut self) -> f64 {
        number(&self.run.event("tab:state", "tab_state"), "count")
    }

    fn tabs_and_activations(&mut self) -> (f64, usize) {
        (
            self.tab_count(),
            count(&self.run.events(), "forward_activated"),
        )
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

    fn type_query(&self, text: &str) {
        self.type_text(text);
        wait("the edit has the query", || self.text() == text);
    }

    fn type_and_wait_for_results(&self, text: &str) {
        let shown = || count(&self.run.events(), "search_window_shown");
        let before = shown();
        self.type_query(text);
        wait("results", || shown() > before);
    }

    /// The number of results for this text instead of the one from before.
    fn rows_for(&self, text: &str) -> usize {
        if !self.text().is_empty() {
            self.write_and_count_rows("");
        }
        self.write_and_count_rows(text)
    }

    /// Without keys: while the user types, there are also results for the first letters.
    fn write_and_count_rows(&self, text: &str) -> usize {
        let before = self.rows_shown().len();
        write(self.text_box(), text);
        wait("results", || self.rows_shown().len() > before);
        self.rows_shown()[before]
    }

    /// One number for every text that has its results on the screen.
    fn rows_shown(&self) -> Vec<usize> {
        let events = self.run.events();
        let shown = events
            .iter()
            .filter(|e| e["event"] == "search_window_shown");
        shown.map(|e| number(e, "rows") as usize).collect()
    }

    fn text_box(&self) -> HWND {
        let window = self.search_window().unwrap();
        // SAFETY: only looks for a child window.
        unsafe { FindWindowExW(window, None, w!("EDIT"), PCWSTR::null()) }.unwrap()
    }

    fn text(&self) -> String {
        text_in(self.text_box())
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

    /// It arrives a little after the window has opened for the first time.
    fn wait_for_list(&self, list: &str) {
        wait(list, || self.times("search_window_list", "list", list) > 0);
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

    fn wait_for_rows_in_main_window(&mut self, text: &str, rows: usize) {
        let started = Instant::now();
        loop {
            let state = self.run.event("search:state", "search_state");
            if state["query"] == text
                && state["done"] == "true"
                && number(&state, "rows") as usize == rows
            {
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

    fn wait_until_visible(&mut self, control: &str, is_visible: bool) {
        let started = Instant::now();
        while self.control(control)["visible"] != is_visible {
            assert!(started.elapsed() < TIMEOUT, "{control}: {is_visible}");
        }
    }

    fn open_settings(&mut self) {
        self.run.hook("settings:open:search");
        self.run.wait(|e| count(e, "settings_page") > 0);
    }

    /// Writes into a text box of the settings page and presses Enter in it, without the
    /// real keyboard. A box with this number of Windows has to be there.
    fn write_into_box(&self, number: i32, text: &str) {
        let boxes = windows_of(self.run.child.id());
        // SAFETY: only looks for a child window.
        let mut boxes = boxes.filter_map(|window| unsafe { GetDlgItem(window, number) }.ok());
        let edit = boxes.next().expect("no such text box");
        write(edit, text);
        // SAFETY: a message without pointers.
        unsafe { PostMessageW(edit, WM_KEYDOWN, WPARAM(VK_RETURN.0.into()), None) }.unwrap();
    }
}

// ---- Windows and keys ----

fn wait(what: &str, is_done: impl Fn() -> bool) {
    assert!(within_timeout(is_done), "waited too long: {what}");
}

fn within_timeout(is_done: impl Fn() -> bool) -> bool {
    let started = Instant::now();
    while !is_done() {
        if started.elapsed() >= TIMEOUT {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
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

fn class_name(window: HWND) -> String {
    let mut class = [0u16; 256];
    // SAFETY: Windows writes at most the length of the array.
    let length = unsafe { GetClassNameW(window, &mut class) };
    String::from_utf16_lossy(&class[..length as usize])
}

fn title(window: HWND) -> String {
    let mut text = [0u16; 256];
    // SAFETY: Windows writes at most the length of the array.
    let length = unsafe { GetWindowTextW(window, &mut text) };
    String::from_utf16_lossy(&text[..length.max(0) as usize])
}

fn text_in(edit: HWND) -> String {
    let mut text = [0u16; 256];
    let (size, buffer) = (WPARAM(text.len()), LPARAM(text.as_mut_ptr() as isize));
    // SAFETY: Windows copies the text of a control in another process into the buffer.
    let length = unsafe { SendMessageW(edit, WM_GETTEXT, size, buffer) }.0;
    String::from_utf16_lossy(&text[..length as usize])
}

/// Puts the text into a control of another process.
fn write(edit: HWND, text: &str) {
    let text = HSTRING::from(text);
    // SAFETY: Windows copies the text into the other process before the call returns.
    unsafe { SendMessageW(edit, WM_SETTEXT, None, LPARAM(text.as_ptr() as isize)) };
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
fn pressing_ctrl_twice_opens_it_and_escape_closes_it() {
    let program = Program::start();
    assert!(!program.is_open());
    program.open();
    program.tap(VK_ESCAPE);
    program.wait_until_closed();
}

#[test]
fn repeating_ctrl_with_text_lists_the_file_in_a_new_computer_tab() {
    check_new_computer_tab(start_with_files());
}

fn check_new_computer_tab(mut program: Program) {
    let before = program.tab_count();
    program.open();
    program.type_query("first note");
    program.repeat_shortcut();
    program.wait_for_rows_in_main_window("first note", 1);
    assert_eq!(program.tab_count(), before + 1.);
    let page = program.run.event("search:state", "search_state");
    assert_eq!(page["root"], "computer");
    program.run.hook("search:key:Down");
    program.wait_until_selected("first note.txt");
}

#[test]
fn repeating_ctrl_without_text_only_activates_the_main_window() {
    check_activation_without_a_new_tab(Program::start());
}

fn check_activation_without_a_new_tab(mut program: Program) {
    let (before, activations) = program.tabs_and_activations();
    program.open();
    program.repeat_shortcut();
    program
        .run
        .wait(|e| count(e, "forward_activated") > activations);
    assert_eq!(program.tab_count(), before);
}

#[test]
fn repeating_ctrl_with_text_opens_a_new_tab_from_the_tray() {
    check_new_computer_tab(in_tray());
}

#[test]
fn repeating_ctrl_without_text_restores_the_tray_window_without_a_new_tab() {
    check_activation_without_a_new_tab(in_tray());
}

fn in_tray() -> Program {
    let mut program = Program::with_settings(&[("MinimizeToTray", true.into())], some_files);
    program.run.wait(|e| count(e, "tray_icon") > 0);
    program.run.event("tray:close-last", "close_to_tray");
    assert!(!is_on_screen(program.run.hwnd()));
    program
}

fn explorer_windows() -> Vec<HWND> {
    let mut windows = Vec::new();
    let mut after = HWND::default();
    // SAFETY: read-only search for top-level windows, including hidden ones.
    while let Ok(hwnd) = unsafe { FindWindowExW(None, after, w!("CabinetWClass"), None) } {
        windows.push(hwnd);
        after = hwnd;
    }
    windows
}

fn start_menu_host(image: &str) -> bool {
    let name = image.rsplit('\\').next().unwrap_or_default();
    name.eq_ignore_ascii_case("StartMenuExperienceHost.exe")
        || name.eq_ignore_ascii_case("SearchHost.exe")
}

fn start_menu_visible() -> bool {
    use windows::{
        core::PWSTR,
        Win32::{
            Foundation::CloseHandle,
            System::Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    };
    // Match the host instead of a localized title. Start keeps a cloaked
    // CoreWindow while closed, even when its process is still running.
    let mut after = HWND::default();
    // SAFETY: only query the image name of visible CoreWindow owners. The
    // temporary process handle is closed even when the query fails.
    unsafe {
        while let Ok(hwnd) = FindWindowExW(None, after, w!("Windows.UI.Core.CoreWindow"), None) {
            after = hwnd;
            if !has_size(hwnd) {
                continue;
            }
            let Ok(handle) =
                OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_of(hwnd))
            else {
                continue;
            };
            let mut name = [0u16; 1024];
            let mut len = name.len() as u32;
            let result = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(name.as_mut_ptr()),
                &mut len,
            );
            let _ = CloseHandle(handle);
            if result.is_ok() && start_menu_host(&String::from_utf16_lossy(&name[..len as usize])) {
                return true;
            }
        }
    }
    false
}

fn takeover_program() -> Program {
    let mut program = Program::with_settings(&[("ExplorerTakeover", true.into())], some_files);
    program
        .run
        .wait(|e| count(e, "tray_icon") > 0 && count(e, "win_e_installed") == 1);
    let main = program.run.hwnd();
    wait("main window shown", || {
        is_on_screen(main) && !minimized(main)
    });
    program
}

fn minimized(hwnd: HWND) -> bool {
    // SAFETY: read-only query on the test's main window.
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd) }.as_bool()
}

/// Run the Win+E cases serially on an idle desktop.
#[test]
fn win_e_restores_takeover_from_tray_and_leaves_plain_e_alone() {
    let mut program = takeover_program();
    program.run.event("tray:close-last", "close_to_tray");
    let main = program.run.hwnd();
    wait("main window hidden", || !is_on_screen(main));
    check_win_e(main);
}

#[test]
fn win_e_restores_minimized_main_window() {
    use windows::Win32::UI::WindowsAndMessaging::{SC_MINIMIZE, WM_SYSCOMMAND};

    let program = takeover_program();
    let main = program.run.hwnd();
    // SAFETY: an integer-only system command to this test's Dev window.
    unsafe { PostMessageW(main, WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), None) }.unwrap();
    wait("main window minimized", || {
        minimized(main) && foreground() != main
    });
    check_win_e(main);
}

#[test]
fn win_e_raises_completely_covered_main_window() {
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
    };

    struct Cover(HWND);
    impl Drop for Cover {
        fn drop(&mut self) {
            // SAFETY: only the creating thread owns this test popup.
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    let program = takeover_program();
    let main = program.run.hwnd();
    let mut rect = RECT::default();
    // SAFETY: the rectangle is writable. STATIC is a system class with no
    // creation data. The popup is unowned and not topmost so Dev can pass it.
    let cover = unsafe {
        GetWindowRect(main, &mut rect).unwrap();
        Cover(
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                PCWSTR::null(),
                WS_POPUP | WS_VISIBLE,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                None,
                None,
                None,
                None,
            )
            .unwrap(),
        )
    };
    bring_to_front(cover.0);
    wait("test window covers Dev", || {
        foreground() == cover.0 && has_size(cover.0) && is_on_screen(main) && !minimized(main)
    });
    let mut actual = RECT::default();
    // SAFETY: query both live windows again after activation and DPI changes.
    unsafe {
        GetWindowRect(cover.0, &mut actual).unwrap();
        GetWindowRect(main, &mut rect).unwrap();
    }
    assert!(actual.left <= rect.left && actual.top <= rect.top);
    assert!(actual.right >= rect.right && actual.bottom >= rect.bottom);
    check_win_e(main);
}

fn check_win_e(main: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, MSG, PM_REMOVE};

    struct Held(VIRTUAL_KEY);
    impl Held {
        fn press(key: VIRTUAL_KEY) -> Self {
            let held = Self(key);
            send(&[down(key)]);
            held
        }
    }
    impl Drop for Held {
        fn drop(&mut self) {
            // SAFETY: release even when an assertion unwinds between inputs.
            let sent = unsafe { SendInput(&[up(self.0)], size_of::<INPUT>() as i32) };
            if !std::thread::panicking() {
                assert_eq!(sent, 1);
            }
        }
    }

    // A swallowed key never goes down in Windows. An IME can delay text input.
    // SAFETY: read only the high bit of the virtual key's current state.
    let e_is_down = || unsafe { GetAsyncKeyState(i32::from(VK_E.0)) } < 0;

    wait("Dev is in the background", || foreground() != main);
    let before = explorer_windows();
    assert!(!start_menu_visible());
    let shell_unchanged = || {
        // SAFETY: service this thread's popup, including deactivation while
        // Dev is trying to take the foreground from it.
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        assert!(explorer_windows().iter().all(|h| before.contains(h)));
        assert!(!start_menu_visible());
    };
    {
        let _win = Held::press(VK_LWIN);
        std::thread::sleep(Duration::from_millis(30));
        let e = Held::press(VK_E);
        std::thread::sleep(Duration::from_millis(30));
        assert!(!e_is_down(), "Win+E should swallow E");
        drop(e);
        std::thread::sleep(Duration::from_millis(60));
        shell_unchanged();
    }
    wait("Win+E brings Dev to the front", || {
        shell_unchanged();
        foreground() == main && is_on_screen(main) && !minimized(main)
    });
    let started = Instant::now();
    while started.elapsed() < NOTHING_HAPPENS {
        shell_unchanged();
        assert_eq!(foreground(), main);
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(foreground(), main);
    let e = Held::press(VK_E);
    std::thread::sleep(Duration::from_millis(30));
    assert!(e_is_down(), "plain E should reach Windows");
    drop(e);
    shell_unchanged();
}

#[test]
fn alt_f4_does_not_activate_or_search_in_the_main_window() {
    let mut program = Program::start();
    for text in ["", "two words"] {
        let before = program.tabs_and_activations();
        let forwarded = count(&program.run.events(), "forward_tab");
        program.open();
        if !text.is_empty() {
            program.type_and_wait_for_results(text);
        }
        program.tap_with(VK_MENU, VK_F4);
        program.wait_until_closed();
        // A forwarded request would arrive on another thread after the close.
        std::thread::sleep(NOTHING_HAPPENS);
        assert_eq!(program.tabs_and_activations(), before);
        assert_eq!(count(&program.run.events(), "forward_tab"), forwarded);
    }
}

#[test]
fn after_escape_the_window_from_before_is_in_front_again() {
    let mut program = start_with_folders();
    program.bring_main_window_to_front();
    let before = program.tabs_and_activations();
    program.open();
    program.type_query("two words");
    program.tap(VK_ESCAPE);
    program.wait_until_closed();
    assert!(program.is_in_front(Some(program.run.hwnd())));
    assert_eq!(program.tabs_and_activations(), before);
}

#[test]
fn it_closes_when_another_window_comes_to_the_front() {
    let mut program = start_with_folders();
    program.bring_main_window_to_front();
    let before = program.tabs_and_activations();
    program.open();
    program.type_query("two words");
    program.run.hook("settings:open:search");
    program.wait_until_closed();
    assert_eq!(program.tabs_and_activations(), before);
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
    program.type_query("needle");
    program.tap_with(VK_CONTROL, VK_RETURN);
    program.wait_until_closed();
    program.wait_until_selected("needle.txt");
}

#[test]
fn ctrl_2_opens_the_second_row() {
    let program = Program::with_settings(&[], |folder| {
        fs::create_dir(folder.join("qzx 1")).unwrap();
        fs::create_dir(folder.join("qzx 2")).unwrap();
        fs::create_dir(folder.join("qzx 3")).unwrap();
    });
    program.open();
    program.type_and_wait_for_results("qzx");
    program.tap_with(VK_CONTROL, VK_2);
    program.wait_for_folder(&program.fixture.folder.join("qzx 2"), 1);
    program.wait_until_closed();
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

#[test]
fn repeating_ctrl_dismisses_the_windows_menu_before_showing_the_main_window() {
    let mut program = start_with_files();
    let before = program.tab_count();
    program.open();
    program.type_and_wait_for_results("first note");
    let search = program.search_window().unwrap();
    let process = program.run.child.id();
    let visible_menus = || {
        windows_of(process)
            .filter(|&window| class_name(window) == "#32768" && is_on_screen(window))
            .count()
    };
    let wait_for_menu = |what: &str, ready: &dyn Fn() -> bool| {
        if !within_timeout(ready) {
            let owner = foreground();
            panic!(
                "waited too long: {what}, foreground class: {:?}, in test process: {}, visible menus: {}",
                class_name(owner),
                process_of(owner) == process,
                visible_menus()
            );
        }
    };
    program.tap(VK_RIGHT);
    wait_for_menu("the result menu opens", &|| visible_menus() > 0);
    // Nothing is selected yet. Up selects the last item, the Windows menu.
    program.tap(VK_UP);
    program.tap(VK_RETURN);
    wait_for_menu("the Windows menu has its own foreground owner", &|| {
        let owner = foreground();
        owner != search && process_of(owner) == process && visible_menus() > 0
    });
    program.repeat_shortcut();
    wait_for_menu("the Windows menu closes", &|| visible_menus() == 0);
    program.wait_for_rows_in_main_window("first note", 1);
    assert_eq!(program.tab_count(), before + 1.);
}

fn windows_of(process: u32) -> impl Iterator<Item = HWND> {
    // SAFETY: only looks for windows.
    let after = |window| unsafe { FindWindowExW(None, window, PCWSTR::null(), PCWSTR::null()) };
    let all = std::iter::successors(after(HWND::default()).ok(), move |last| after(*last).ok());
    all.filter(move |window| process_of(*window) == process)
}

fn visible_windows(process: u32) -> usize {
    windows_of(process)
        .filter(|window| has_size(*window))
        .count()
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

// ---- OrielFolder's own open dialog ----

#[test]
fn in_an_open_dialog_the_result_is_filled_in_and_not_confirmed() {
    const NAME_BOX: i32 = 101;
    let program = Program::with_settings(&[], |folder| {
        some_folders(folder);
        fs::write(folder.join("two words").join("needle.txt"), b"").unwrap();
    });
    // The dialog may only come to the front from a program that is there.
    program.bring_main_window_to_front();
    let (process, folder) = (program.run.child.id(), &program.fixture.folder);
    let dialog = picker::Picker::open_in(&program.scope, process, folder);
    wait("the dialog", || foreground() == dialog.hwnd);

    program.open();
    assert_eq!(program.rows_for(UNKNOWN_WORDS), 0, "only files");
    assert_eq!(program.rows_for("needle"), 1);
    program.tap(VK_RETURN);
    program.wait_until_closed();
    wait("the dialog is in front again", || {
        foreground() == dialog.hwnd
    });
    // SAFETY: only looks for a child window.
    let name = unsafe { GetDlgItem(dialog.hwnd, NAME_BOX) }.unwrap();
    wait("the name", || text_in(name) == "needle.txt");
    dialog.cancel();
}

// ---- Programs, settings and websites ----

/// Nothing in the test folder has this name.
const UNKNOWN_WORDS: &str = "g qzx qzx";

/// Does not start it, because that would leave the program open on the screen.
///
/// Cannot pick just any entry: the program under test runs with its own user data folder
/// and cannot see per-user desktop shortcuts (whose `app_id` may be a path containing `!`),
/// while other built-in apps can share a name with a Windows Settings page. The Microsoft
/// Store (`Microsoft.WindowsStore_...`) is present on every machine and has no Settings
/// page of the same name.
#[test]
fn a_program_of_the_start_menu_is_found() {
    let programs = oriel_shell::system_items::programs().unwrap().programs;
    let store = programs
        .iter()
        .find(|found| found.app_id.starts_with("Microsoft.WindowsStore_"));
    let name = &store.expect("no Microsoft Store").name;
    let program = Program::start();
    program.open();
    program.wait_for_list("programs");
    assert!(program.rows_for(name) > 0);
}

/// Does not open it, because that would leave another window on the screen.
#[test]
fn a_page_of_windows_settings_is_found() {
    let settings = oriel_shell::system_items::windows_settings().unwrap();
    let name = &settings.first().expect("no settings").name;
    let program = Program::start();
    program.open();
    program.wait_for_list("settings");
    assert!(program.rows_for(name) > 0);
}

/// Does not open it: a browser would appear.
#[test]
fn a_keyword_offers_a_website_until_that_is_switched_off() {
    let mut program = Program::start();
    program.open();
    assert_eq!(program.rows_for(UNKNOWN_WORDS), 1);
    assert_eq!(program.rows_for("qzx qzx"), 0);

    program.open_settings();
    let changes = count(&program.run.events(), "settings_changed");
    program.run.hook("settings:click:search.windowWeb");
    program.run.wait(|e| count(e, "settings_changed") > changes);
    program.open();
    assert_eq!(program.rows_for(UNKNOWN_WORDS), 0);
}

#[test]
fn the_user_can_add_a_website() {
    const NEW: i32 = 13;
    const NUMBER_OF_FIRST_BOX: i32 = 400;
    let mut program = Program::start();
    program.open_settings();
    let line = format!("search.windowWeb.{NEW}.left");
    assert_eq!(program.control(&line)["visible"], false);
    program.run.hook("settings:click:search.windowWebEdit");
    program.wait_until_visible(&line, true);

    let changes = count(&program.run.events(), "settings_changed");
    let left = NUMBER_OF_FIRST_BOX + 8 * NEW;
    program.write_into_box(left, "qzx");
    let started = Instant::now();
    while program.control(&line)["committed"] != "qzx" {
        assert!(started.elapsed() < TIMEOUT, "keyword commit");
    }
    program.write_into_box(left + 1, "https://example.com/?q={query}");
    program.run.wait(|e| count(e, "settings_changed") > changes);
    program.open();
    assert_eq!(program.rows_for("qzx qzx"), 1);
}

// ---- Saved filters ----

/// The main window only searches its own folder, which is somewhere on the drive of the tests.
fn condition_with(word: &str) -> String {
    let drive = &env!("CARGO_TARGET_TMPDIR")[..3];
    format!("{drive} {word}")
}

/// `qz:` finds the files with this word.
fn start_with_filter(word: &str) -> Program {
    let filters = json::json!([["qz", condition_with(word)]]).to_string();
    Program::with_settings(&[("SearchFiltersJson", filters.into())], some_files)
}

fn change_filter(program: &mut Program, word: &str) {
    const CONDITION_OF_FIRST_FILTER: i32 = 407;
    program.open_settings();
    program.run.hook("settings:click:search.filtersEdit");
    program.wait_until_visible("search.filters.0.right", true);
    program.write_into_box(CONDITION_OF_FIRST_FILTER, &condition_with(word));
}

#[test]
fn a_saved_filter_works_in_both_searches_and_a_change_is_searched_again() {
    let mut program = start_with_filter("first");
    program.run.hook("search:type:qz:");
    program.wait_for_rows_in_main_window("qz:", 1);

    change_filter(&mut program, "note");
    program.wait_for_rows_in_main_window("qz:", 2);

    program.open();
    assert_eq!(program.rows_for("qz:"), 2);
}

/// A window searches in one tab at a time.
#[test]
fn after_a_change_of_a_filter_the_other_tab_searches_again_once_it_is_active() {
    let mut program = start_with_filter("first");
    program.run.hook("search:type:qz:");
    program.wait_for_rows_in_main_window("qz:", 1);
    let tabs = program.run.event("tab:dup:0", "tab_state");
    assert_eq!(number(&tabs, "count"), 2.);
    assert_eq!(number(&tabs, "active"), 1.);
    program.run.hook("search:type:qz: note");
    program.wait_for_rows_in_main_window("qz: note", 1);

    change_filter(&mut program, "note");
    program.wait_for_rows_in_main_window("qz: note", 2);
    let tabs = program.run.event("tab:switch:0", "tab_state");
    assert_eq!(number(&tabs, "active"), 0.);
    program.wait_for_rows_in_main_window("qz:", 2);
}

// ---- The whole computer in the main window ----

#[test]
fn the_main_window_searches_the_whole_computer_in_a_new_tab() {
    let mut program = start_with_files();
    program.run.hook("search:computer:note");
    program.wait_for_rows_in_main_window("note", 2);
    let page = program.run.event("search:state", "search_state");
    assert_eq!(page["root"], "computer");
    assert_eq!(page["source"], "index");
    assert_eq!(page["native_search_focused"], "true");
    let tabs = program.run.event("tab:state", "tab_state");
    assert_eq!(number(&tabs, "count"), 2.);
    assert_eq!(number(&tabs, "active"), 1.);

    program.run.hook("search:type:first note");
    program.wait_for_rows_in_main_window("first note", 1);
    let page = program.run.event("search:state", "search_state");
    assert_eq!(page["root"], "computer");

    program.run.hook("search:type:");
    let page = program.run.event("search:state", "search_state");
    assert_eq!(page["active"], "false", "Home is back");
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

    program.open_settings();
    for is_on in [true, false] {
        let changes = count(&program.run.events(), "settings_changed");
        program.run.hook("settings:click:search.windowEnabled");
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
fn repeating_the_custom_combination_opens_a_computer_tab() {
    let settings = [("SearchWindowShortcut", COMBINATION.into())];
    let mut program = Program::with_settings(&settings, some_files);
    let before = program.tab_count();
    let keys = with(VK_CONTROL, &with(VK_MENU, &tap(VK_F23)));
    send(&keys);
    program.wait_until_open();
    program.type_query("first note");
    program.send(&keys);
    program.wait_for_main_window();
    program.wait_for_rows_in_main_window("first note", 1);
    assert_eq!(program.tab_count(), before + 1.);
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

    program.open_settings();
    let warning = "search.windowShortcutWarning";
    assert_eq!(program.control(warning)["visible"], true);

    // SAFETY: the hot key from above.
    unsafe { UnregisterHotKey(None, ID) }.unwrap();
    program
        .run
        .hook("settings:click:search.windowShortcutReset");
    program.wait_until_visible(warning, false);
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

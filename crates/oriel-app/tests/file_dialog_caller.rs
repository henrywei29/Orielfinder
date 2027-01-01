//! OrielFolder's own open and save dialogs close when the program that asked for them is
//! gone. The dialogs appear on the screen, but the mouse stays where the user has left it.
#![cfg(not(feature = "release"))]
#[path = "support/picker.rs"]
mod picker;
#[path = "support/m99.rs"]
mod support;

use oriel_core::file_dialog::{FileTypeFilter, PickerMode, PickerRequest};
use picker::{open_file_in, Picker};
use std::{
    os::windows::io::AsRawHandle,
    process::Child,
    thread::sleep,
    time::{Duration, Instant},
};
use support::{new_scope, Fixture};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, RECT, WPARAM},
        System::Threading::GetProcessHandleCount,
        UI::{
            HiDpi::{
                GetDpiForWindow, SetThreadDpiAwarenessContext,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            },
            Input::KeyboardAndMouse::VK_RETURN,
            WindowsAndMessaging::{
                FindWindowExW, GetClientRect, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
                PostMessageW, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
            },
        },
    },
};

const TIMEOUT: Duration = Duration::from_secs(10);
/// The classes that Windows has for its menus and message boxes.
const MENU: PCWSTR = w!("#32768");
const MESSAGE_BOX: PCWSTR = w!("#32770");

fn wait(what: &str, is_done: impl Fn() -> bool) {
    let started = Instant::now();
    while !is_done() {
        assert!(started.elapsed() < TIMEOUT, "waited too long: {what}");
        sleep(Duration::from_millis(5));
    }
}

fn process_of(window: HWND) -> u32 {
    let mut process = 0;
    // SAFETY: writes the one number.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process
}

/// A window of this class on the screen, in the process that shows the dialog.
fn beside(dialog: HWND, class: PCWSTR) -> Option<HWND> {
    let mut found = HWND::default();
    loop {
        // SAFETY: only looks for windows, with a name that lives as long as the program.
        found = unsafe { FindWindowExW(None, found, class, PCWSTR::null()) }.ok()?;
        // SAFETY: a query that also takes the handle of a window that is gone.
        let is_visible = unsafe { IsWindowVisible(found) }.as_bool();
        if is_visible && process_of(found) == process_of(dialog) {
            return Some(found);
        }
    }
}

fn exists(window: HWND) -> bool {
    // SAFETY: a query that also takes the handle of a window that is gone.
    unsafe { IsWindow(window) }.as_bool()
}

fn post(window: HWND, message: u32, wparam: usize, lparam: isize) {
    // SAFETY: a message without pointers to a window of this test.
    unsafe { PostMessageW(window, message, WPARAM(wparam), LPARAM(lparam)) }.unwrap();
}

/// The list of file types is at the right, above the button that opens the file.
fn click_file_types(dialog: HWND) {
    const FROM_RIGHT: i32 = 30;
    const FROM_BOTTOM: i32 = 56;
    const LEFT_BUTTON: usize = 1;
    let mut client = RECT::default();
    // SAFETY: queries about a live window that write one rectangle. The size has to be the
    // real one, because the message with the click is not converted.
    let dpi = unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        GetClientRect(dialog, &mut client).unwrap();
        GetDpiForWindow(dialog) as i32
    };
    let x = client.right - FROM_RIGHT * dpi / 96;
    let y = client.bottom - FROM_BOTTOM * dpi / 96;
    let point = (y << 16 | x) as isize;
    post(dialog, WM_LBUTTONDOWN, LEFT_BUTTON, point);
    post(dialog, WM_LBUTTONUP, 0, point);
}

fn with_file_types(request: PickerRequest) -> PickerRequest {
    let file_type = |label: &str, spec: &str| FileTypeFilter {
        label: label.into(),
        spec: spec.into(),
    };
    PickerRequest {
        file_types: vec![file_type("Text", "*.txt"), file_type("All", "*.*")],
        ..request
    }
}

/// Saves over a file that is already there.
fn save_over_sample(fixture: &Fixture) -> PickerRequest {
    const ASK_BEFORE_OVERWRITING: u32 = 2;
    PickerRequest {
        mode: PickerMode::Save,
        options: ASK_BEFORE_OVERWRITING,
        initial_file_name: "sample.txt".into(),
        ..open_file_in(&fixture.folder)
    }
}

#[test]
fn a_dialog_closes_when_its_caller_is_gone() {
    let fixture = Fixture::new();
    let mut dialog = Picker::open(&fixture, &fixture.folder);
    dialog.end_caller();
    dialog.wait_until_closed();
}

#[test]
fn an_open_list_of_file_types_closes_too() {
    let fixture = Fixture::new();
    let request = with_file_types(open_file_in(&fixture.folder));
    let mut dialog = Picker::open_for(&fixture, &request);
    click_file_types(dialog.hwnd);
    wait("the list opens", || beside(dialog.hwnd, MENU).is_some());
    let menu = beside(dialog.hwnd, MENU).unwrap();

    dialog.end_caller();
    dialog.wait_until_closed();
    assert!(!exists(menu));
}

#[test]
fn the_question_about_overwriting_closes_too() {
    let fixture = Fixture::new();
    let mut dialog = Picker::open_for(&fixture, &save_over_sample(&fixture));
    post(dialog.hwnd, WM_KEYDOWN, VK_RETURN.0.into(), 0);
    let question = || beside(dialog.hwnd, MESSAGE_BOX);
    wait("the question", || question().is_some());
    let question = question().unwrap();

    dialog.end_caller();
    dialog.wait_until_closed();
    assert!(!exists(question));
    let sample = std::fs::read(fixture.folder.join("sample.txt")).unwrap();
    assert_eq!(sample, b"M9.9", "the file is as before");
}

fn handles_of(process: &Child) -> u32 {
    let mut handles = 0;
    // SAFETY: this test's own child process; writes the one number.
    unsafe { GetProcessHandleCount(HANDLE(process.as_raw_handle()), &mut handles) }.unwrap();
    handles
}

#[test]
fn the_running_program_goes_on_and_keeps_nothing_of_the_dialogs() {
    // Three dialogs can finish in a second, while the app is still starting.
    // Allow time for both app startup and Windows' first-use loading to finish.
    const WARMUP_DIALOGS: u32 = 30;
    const MEASURED_DIALOGS: u32 = 40;
    let fixture = Fixture::new();
    let scope = new_scope();
    let mut run = fixture.start_in_scope(&scope, "tab:state");
    let process = run.child.id();
    let open_and_end_caller = || {
        let mut dialog = Picker::open_in(&scope, process, &fixture.folder);
        dialog.end_caller();
        dialog.wait_until_closed();
    };

    (0..WARMUP_DIALOGS).for_each(|_| open_and_end_caller());
    let before = handles_of(&run.child);
    (0..MEASURED_DIALOGS).for_each(|_| open_and_end_caller());
    // Let exiting threads release their handles. One leak per dialog must still fail.
    wait("the handles are closed", || {
        handles_of(&run.child) < before + MEASURED_DIALOGS
    });
    assert!(exists(run.hwnd()), "the main window is still there");
    run.close();
}

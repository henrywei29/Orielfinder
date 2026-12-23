//! IMP-011: a real Dev window made narrow folds toolbar buttons into the panel.
//! Only messages to the test's own window; the clipboard and the cursor are not used.
#![cfg(not(feature = "release"))]
#[path = "support/instance_scope.rs"]
mod instance_scope;
use oriel_core::{
    ipc,
    json::{self, Value},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::DataExchange::COPYDATASTRUCT,
    UI::{
        HiDpi::{
            GetDpiForWindow, SetThreadDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        WindowsAndMessaging::{
            PostMessageW, SendMessageW, SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
            WM_CHAR, WM_COPYDATA, WM_GETTEXT, WM_LBUTTONDOWN, WM_LBUTTONUP,
        },
    },
};

/// A window that loses the foreground closes its panel: one Dev window at a time.
static ALONE: Mutex<()> = Mutex::new(());

struct Run {
    child: Child,
    output: PathBuf,
    hwnd: HWND,
}
impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}
fn center(rect: &str) -> (i32, i32) {
    let v: Vec<i32> = rect.split(',').map(|n| n.parse().unwrap()).collect();
    ((v[0] + v[2]) / 2, (v[1] + v[3]) / 2)
}
impl Run {
    fn start() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("imp011-{}-{nanos}", std::process::id()));
        let folder = root.join("folder");
        let data = root.join("OrielFolderDev");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&data).unwrap();
        fs::write(folder.join("sample.txt"), b"IMP-011").unwrap();
        fs::write(data.join("settings.json"), br#"{"version":1,"Language":"en","MinimizeToTray":false,"RestoreTabsOnStartup":false,"PersistentIndexEnabled":false,"ShowGitIntegration":false}"#).unwrap();
        let output = root.join("events.jsonl");
        let child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
            .env("ORIEL_NO_ONBOARDING", "1")
            .env("LOCALAPPDATA", &root)
            .env("USERPROFILE", &root)
            .env("ORIEL_INDEX_ROOTS", &folder)
            .env("ORIEL_INSTANCE_SCOPE", instance_scope::new())
            .arg(&folder)
            .arg("--out")
            .arg(&output)
            .args(["--exit-after-ms", "90000"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut run = Self {
            child,
            output,
            hwnd: HWND::default(),
        };
        let events = run.wait(|e| {
            e.iter().any(|v| v["event"] == "window_created")
                && e.iter().any(|v| v["event"] == "edit_ready")
        });
        let created = events
            .iter()
            .find(|v| v["event"] == "window_created")
            .unwrap();
        run.hwnd = HWND(text(created, "hwnd").parse::<isize>().unwrap() as _);
        run
    }
    fn events(&self) -> Vec<Value> {
        fs::read_to_string(&self.output)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| json::from_str(l).ok())
            .collect()
    }
    fn wait(&mut self, done: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let until = Instant::now() + Duration::from_secs(40);
        loop {
            let events = self.events();
            if done(&events) {
                return events;
            }
            assert!(self.child.try_wait().unwrap().is_none(), "Dev exited");
            assert!(Instant::now() < until, "timed out: {events:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn bar(&self, step: &str) {
        let bytes = ipc::encode(&format!("bar:{step}").encode_utf16().collect::<Vec<_>>()).unwrap();
        let data = COPYDATASTRUCT {
            dwData: ipc::COPYDATA_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as _,
        };
        // SAFETY: the test's own child window; the receiver copies the data and defers work.
        let accepted = unsafe {
            SendMessageW(
                self.hwnd,
                WM_COPYDATA,
                WPARAM(0),
                LPARAM(&data as *const _ as isize),
            )
        };
        assert_eq!(accepted.0, 1);
    }
    fn state(&mut self) -> Value {
        let count = |e: &[Value]| e.iter().filter(|v| v["event"] == "toolbar_state").count();
        let before = count(&self.events());
        self.bar("state");
        self.wait(|e| count(e) > before)
            .into_iter()
            .rev()
            .find(|v| v["event"] == "toolbar_state")
            .unwrap()
    }
    fn until(&mut self, what: &str, done: impl Fn(&Value) -> bool) -> Value {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let state = self.state();
            if done(&state) {
                return state;
            }
            assert!(Instant::now() < until, "{what}: {state:?}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    fn width(&self, dip: i32) {
        // SAFETY: resizes the test's own window without activating it.
        unsafe {
            let scale = GetDpiForWindow(self.hwnd) as i32;
            SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                dip * scale / 96,
                640 * scale / 96,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
        .unwrap();
    }
    /// Shrink until the requested button moves into the panel.
    fn fold(&mut self, button: &str) -> Value {
        // At 460 DIP the leading file actions still fit. Keep shrinking until
        // even Cut folds, while leaving room for the arrow and search field.
        for width in (352..=1000).rev().step_by(12) {
            self.width(width);
            let state = self.state();
            if text(&state, "folded").split(',').any(|n| n == button) {
                assert!(
                    !text(&state, "arrow").is_empty(),
                    "no arrow at {width}: {state:?}"
                );
                return state;
            }
        }
        panic!("{button} never folded");
    }
    fn click(&self, rect: &str) {
        let (x, y) = center(rect);
        let at = LPARAM((y as isize) << 16 | x as isize);
        // SAFETY: pointer messages to the test's own window; the real cursor stays put.
        unsafe {
            PostMessageW(self.hwnd, WM_LBUTTONDOWN, WPARAM(1), at).unwrap();
            PostMessageW(self.hwnd, WM_LBUTTONUP, WPARAM(0), at).unwrap();
        }
    }
    /// Another program taking the foreground closes the panel, so opening may repeat.
    fn open(&mut self) -> Value {
        for _ in 0..5 {
            let state = self.state();
            if text(&state, "panel").is_empty() {
                self.click(text(&state, "arrow"));
            }
            let state = self.state();
            if !text(&state, "panel").is_empty() {
                return state;
            }
        }
        panic!("the panel did not open");
    }
}

#[test]
fn search_shrinks_before_preview_folds_and_keeps_native_input_on_resize() {
    let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: only this test thread and its own child window.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut run = Run::start();
    // SAFETY: read the DPI of the test's own window.
    let scale = unsafe { GetDpiForWindow(run.hwnd) } as f32 / 96.;
    let width = |s: &Value| {
        let rect: Vec<f32> = text(s, "search")
            .split(',')
            .map(|n| n.parse().unwrap())
            .collect();
        (rect[2] - rect[0]) / scale
    };
    run.width(1300);
    run.until("full search", |s| (width(s) - 110.).abs() < 1.);
    let mut shrunk = false;
    let mut window = 1050;
    let narrow = loop {
        assert!(window > 460, "preview never folded");
        run.width(window);
        let s = run.state();
        let field = width(&s);
        if !text(&s, "folded").is_empty() {
            assert!(shrunk);
            assert_eq!(text(&s, "folded"), "preview");
            assert!((field - 60.).abs() < 1.);
            break s;
        }
        shrunk |= (61.0..109.0).contains(&field);
        window -= if field > 76. { 12 } else { 1 };
    };
    run.click(text(&narrow, "search"));
    let active = run.until("expanded", |s| {
        !text(s, "focused_search").is_empty() && (width(s) - 220.).abs() < 1.
    });
    assert_eq!(text(&active, "folded"), "preview");
    assert_eq!(text(&active, "arrow"), text(&narrow, "arrow"));
    run.click(text(&active, "arrow"));
    let covered = run.state();
    assert_eq!(text(&covered, "panel"), "");
    assert_eq!(
        text(&covered, "focused_search"),
        text(&active, "focused_search")
    );
    let edit = HWND(text(&active, "focused_search").parse::<isize>().unwrap() as _);
    let mut expected = String::new();
    for (dip, ch) in [(window, '样'), (1300, '本'), (650, 'a')] {
        run.width(dip);
        let s = run.state();
        assert_eq!(text(&s, "focused_search"), text(&active, "focused_search"));
        let mut buf = [0u16; 16];
        // SAFETY: only the test's own focused EDIT. WM_GETTEXT marshals the bounded buffer synchronously.
        let len = unsafe {
            SendMessageW(edit, WM_CHAR, WPARAM(ch as usize), LPARAM(1));
            SendMessageW(
                edit,
                WM_GETTEXT,
                WPARAM(buf.len()),
                LPARAM(buf.as_mut_ptr() as isize),
            )
        };
        expected.push(ch);
        assert_eq!(String::from_utf16_lossy(&buf[..len.0 as usize]), expected);
    }
}

#[test]
fn narrow_window_folds_buttons_and_the_panel_runs_them() {
    let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: only this test thread; window rectangles are real pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut run = Run::start();
    run.width(1300);
    let wide = run.until("wide", |s| text(s, "folded").is_empty());
    assert_eq!(text(&wide, "arrow"), "");

    let narrow = run.fold("icons");
    let folded: Vec<_> = text(&narrow, "folded").split(',').collect();
    assert_eq!(folded, ["icons", "view", "sort", "split", "preview"]);
    assert_eq!(text(&narrow, "panel"), "");

    let open = run.open();
    let cells: Vec<_> = text(&open, "cells")
        .split(';')
        .map(|c| c.split_once('=').unwrap())
        .collect();
    assert_eq!(cells.iter().map(|c| c.0).collect::<Vec<_>>(), folded);

    // A second click on the arrow only closes the panel.
    run.click(text(&open, "arrow"));
    run.until("closed by the arrow", |s| text(s, "panel").is_empty());

    // Narrower still: the view buttons are in the panel and work from there.
    let narrow = run.fold("cut");
    assert_eq!(
        text(&narrow, "folded"),
        "cut,copy,paste,rename,delete,extract,newfolder,new,miller,details,list,icons,view,sort,split,preview"
    );
    for (cell, view) in [("list", "list"), ("details", "details")] {
        let mut done = false;
        for _ in 0..5 {
            let open = run.open();
            let rect = text(&open, "cells")
                .split(';')
                .find_map(|c| c.strip_prefix(&format!("{cell}=")))
                .unwrap()
                .to_owned();
            run.click(&rect);
            let after = run.state();
            done = text(&after, "active_view") == view && text(&after, "panel").is_empty();
            if done {
                break;
            }
        }
        assert!(done, "{cell} did not run from the panel");
    }

    // Growing the window closes the panel and brings every button back.
    run.open();
    run.width(1300);
    let back = run.until("wide again", |s| text(s, "folded").is_empty());
    assert_eq!((text(&back, "arrow"), text(&back, "panel")), ("", ""));
}

#[test]
fn keyboard_opens_the_panel_moves_in_it_and_escape_returns_to_the_arrow() {
    let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: only this test thread; window rectangles are real pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut run = Run::start();
    run.fold("list");
    let mut moved = None;
    for _ in 0..5 {
        if text(&run.state(), "panel").is_empty() {
            run.bar("overflow");
        }
        run.bar("key:36");
        let first = text(&run.state(), "panel_focus").to_owned();
        run.bar("key:39");
        let next = text(&run.state(), "panel_focus").to_owned();
        if !first.is_empty() && !next.is_empty() {
            moved = Some((first, next));
            break;
        }
    }
    let (first, next) = moved.expect("keyboard focus in the panel");
    assert_eq!((first.as_str(), next.as_str()), ("list", "icons"));
    run.bar("key:27");
    run.until("escape", |s| {
        text(s, "panel").is_empty() && text(s, "panel_focus").is_empty()
    });
}

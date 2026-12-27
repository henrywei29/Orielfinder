//! Drives the sidebar of a Dev window without touching the user's cursor.
#![allow(dead_code)] // Each test file uses only some of these.
use crate::{
    client::Client,
    support::{Fixture, Run},
};
use oriel_core::json::Value;
use std::{
    path::Path,
    thread::sleep,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM},
    Graphics::{Gdi::*, Imaging::*},
    System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    UI::{
        HiDpi::{
            GetDpiForWindow, SetThreadDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        WindowsAndMessaging::*,
    },
};

/// Over the files, right of where the names end.
pub const FILES: (i32, i32) = (480, 250);

pub fn state(run: &mut Run) -> Value {
    run.event("side:collapse", "sidebar_collapse")
}

pub fn wait(run: &mut Run, pinned: bool, overlay: bool) -> Value {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let s = state(run);
        let flag = |field: &str| s[field].as_str().unwrap().parse::<bool>().unwrap();
        if flag("pinned") == pinned && flag("overlay") == overlay && s["moving"] == "false" {
            return s;
        }
        assert!(Instant::now() < until, "sidebar did not settle: {s}");
        sleep(Duration::from_millis(30));
    }
}

pub fn send(hwnd: HWND, msg: u32, wp: usize, x: i32, y: i32) {
    let xy = (y as u16 as isize) << 16 | (x as u16 as isize);
    // SAFETY: synchronous integer-only messages to our own isolated child window.
    unsafe {
        SendMessageW(hwnd, msg, WPARAM(wp), LPARAM(xy));
    }
}

/// Hooks run later than the messages sent after them, so wait for this one.
/// Otherwise the app could still see the previous cursor position.
pub fn set_cursor(run: &mut Run, at: &str) {
    run.event(&format!("side:cursor:{at}"), "sidebar_cursor");
}

/// Moves the simulated cursor and sends the move the window would get. The
/// user's own cursor is somewhere else, so Windows answers with a real
/// WM_MOUSELEAVE and the app asks where the cursor is, as at a window border.
pub fn move_to(run: &mut Run, (x, y): (i32, i32)) {
    set_cursor(run, &format!("{x},{y}"));
    send(run.hwnd(), WM_MOUSEMOVE, 0, x, y);
}

/// Takes the window off every monitor, where the user's mouse cannot reach it.
pub fn park(hwnd: HWND) {
    // SAFETY: moves only this fixture's Dev window, without activating it.
    unsafe {
        let right = GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN);
        SetWindowPos(
            hwnd,
            HWND::default(),
            right + 200,
            100,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .unwrap();
    }
}

pub fn click_at(run: &mut Run, (x, y): (i32, i32)) {
    let hwnd = run.hwnd();
    move_to(run, (x, y));
    send(hwnd, WM_LBUTTONDOWN, 1, x, y);
    send(hwnd, WM_LBUTTONUP, 0, x, y);
}

/// Waits until `current`, the row of the folder that is open, becomes `row`.
pub fn wait_current(run: &mut Run, row: &str) {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let s = state(run);
        if s["current"] == row {
            return;
        }
        assert!(Instant::now() < until, "current row is not {row}: {s}");
        sleep(Duration::from_millis(50));
    }
}

/// The visible part of a row or icon in client pixels and what a drop there means.
pub struct Cell {
    pub name: String,
    pub rect: [i32; 4],
    pub target: String,
}

pub fn cells(state: &Value) -> Vec<Cell> {
    let text = state["cells"].as_str().unwrap();
    text.split('|')
        .map(|cell| {
            let (name, rest) = cell.split_once('=').unwrap();
            let v: Vec<_> = rest.splitn(5, ',').collect();
            Cell {
                name: name.into(),
                rect: std::array::from_fn(|i| v[i].parse().unwrap()),
                target: v[4].into(),
            }
        })
        .collect()
}

pub fn cell<'a>(cells: &'a [Cell], name: &str) -> &'a Cell {
    cells
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no visible row {name}"))
}

pub fn middle([left, top, right, bottom]: [i32; 4]) -> (i32, i32) {
    ((left + right) / 2, (top + bottom) / 2)
}

pub fn center(cells: &[Cell], name: &str) -> (i32, i32) {
    middle(cell(cells, name).rect)
}

/// A `left,top,right,bottom` field in client pixels.
pub fn rect(state: &Value, field: &str) -> [i32; 4] {
    let mut edges = state[field].as_str().unwrap().split(',');
    std::array::from_fn(|_| edges.next().unwrap().parse().unwrap())
}

pub fn resize(hwnd: HWND, width: i32, height: i32) {
    // SAFETY: resize only this fixture's Dev window, leaving position and z-order alone.
    unsafe {
        let px = |dip: i32| dip * GetDpiForWindow(hwnd) as i32 / 96;
        SetWindowPos(
            hwnd,
            HWND::default(),
            0,
            0,
            px(width),
            px(height),
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .unwrap();
    }
}

pub fn click_toggle(run: &mut Run) {
    let toggle = middle(rect(&state(run), "toggle"));
    click_at(run, toggle);
}

/// Only the active window reveals its sidebar.
pub fn activate(run: &mut Run) {
    if state(run)["active"] != "true" {
        send(run.hwnd(), WM_ACTIVATE, WA_ACTIVE as usize, 0, 0);
    }
}

/// Brings the pointer in from the files, so it counts as newly arrived.
pub fn enter(run: &mut Run, at: (i32, i32)) {
    activate(run);
    move_to(run, FILES);
    move_to(run, at);
}

pub fn launch(fixture: &Fixture) -> (Run, Client) {
    // SAFETY: affects only this test thread. Without it Windows rescales the
    // coordinates of messages sent to the per-monitor-aware child.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let run = fixture.start("uia:state", true);
    let client = Client::new(run.hwnd().0 as isize, run.child.id()).unwrap();
    client.timeouts(2000).unwrap();
    (run, client)
}

/// Starts with a collapsed sidebar, off the screen. The favorites are the ones
/// Windows shows this user in Quick Access, so a test must never change them.
pub fn launch_collapsed(fixture: &Fixture) -> (Run, Client) {
    let (mut run, client) = launch(fixture);
    park(run.hwnd());
    resize(run.hwnd(), 1100, 960);
    wait(&mut run, true, false);
    click_toggle(&mut run);
    wait(&mut run, false, false);
    (run, client)
}

/// Hovers `path` over a cell until its type is known. Never drops it.
pub fn hover_files(run: &mut Run, cell: &str, path: &Path, wanted: &[&str]) {
    let mut stage = "hover";
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let step = format!("side:cell:{stage}:{cell}:{}", path.display());
        let e = run.event(&step, "test_dnd");
        let got = e["result"].as_str().unwrap().to_owned();
        if wanted.contains(&got.as_str()) {
            return;
        }
        // The dropped paths are classified on a worker thread.
        assert!(Instant::now() < until, "{cell}: {got}");
        stage = "over";
        sleep(Duration::from_millis(30));
    }
}

#[link(name = "user32")]
unsafe extern "system" {
    fn PrintWindow(hwnd: HWND, dc: HDC, flags: u32) -> BOOL;
}

// PW_RENDERFULLCONTENT captures only the test window, even when partially obscured.
pub fn capture(hwnd: HWND, output: &Path) {
    use std::os::windows::ffi::OsStrExt;
    let path = output
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    // SAFETY: the UIA client holds the COM apartment. Each GDI handle is released
    // once after the bitmap is deselected. WIC copies its pixels before deletion.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).unwrap();
        let src = GetWindowDC(hwnd);
        let dc = CreateCompatibleDC(src);
        let bitmap = CreateCompatibleBitmap(src, r.right - r.left, r.bottom - r.top);
        let previous = SelectObject(dc, bitmap);
        let printed = PrintWindow(hwnd, dc, 2);
        SelectObject(dc, previous);
        let _ = DeleteDC(dc);
        ReleaseDC(hwnd, src);
        let image =
            factory.CreateBitmapFromHBITMAP(bitmap, HPALETTE::default(), WICBitmapIgnoreAlpha);
        let _ = DeleteObject(bitmap);
        assert!(printed.as_bool());
        let stream = factory.CreateStream().unwrap();
        stream
            .InitializeFromFilename(windows::core::PCWSTR(path.as_ptr()), 0x4000_0000)
            .unwrap();
        let encoder = factory
            .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())
            .unwrap();
        encoder
            .Initialize(&stream, WICBitmapEncoderNoCache)
            .unwrap();
        let (mut frame, mut bag) = (None, None);
        encoder.CreateNewFrame(&mut frame, &mut bag).unwrap();
        let frame = frame.unwrap();
        frame.Initialize(bag.as_ref()).unwrap();
        frame
            .WriteSource(&image.unwrap(), std::ptr::null())
            .unwrap();
        frame.Commit().unwrap();
        encoder.Commit().unwrap();
    }
}

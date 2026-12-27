//! Real Dev HWND, isolated settings and child-only input. Never move the cursor.
#![cfg(not(feature = "release"))]
#[allow(dead_code)]
#[path = "../../oriel-ui/src/window/uia/client_test.rs"]
mod client;
#[path = "support/m99.rs"]
mod support;

use client::{Client, Item};
use oriel_core::json::Value;
use std::{
    fs,
    path::Path,
    thread::sleep,
    time::{Duration, Instant},
};
use support::{Fixture, Run};
use windows::Win32::{
    Foundation::{BOOL, HWND, LPARAM, POINT, RECT, WPARAM},
    Graphics::{Gdi::*, Imaging::*},
    System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    UI::{
        Accessibility::UIA_ButtonControlTypeId,
        Controls::WM_MOUSELEAVE,
        HiDpi::{
            GetDpiForWindow, SetThreadDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        WindowsAndMessaging::*,
    },
};

fn state(run: &mut Run) -> Value {
    run.event("side:collapse", "sidebar_collapse")
}

fn wait(run: &mut Run, pinned: bool, overlay: bool) -> Value {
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

fn send(hwnd: HWND, msg: u32, wp: usize, x: i32, y: i32) {
    let xy = (y as u16 as isize) << 16 | (x as u16 as isize);
    // SAFETY: synchronous integer-only messages to our own isolated child window.
    unsafe {
        SendMessageW(hwnd, msg, WPARAM(wp), LPARAM(xy));
    }
}

/// Over the files, right of where the names end.
const FILES: (i32, i32) = (480, 250);
const EDGE: (i32, i32) = (1, 250);
/// Well past the slide and the wait for dragged files.
const REST: Duration = Duration::from_millis(600);

/// Hooks run later than the messages sent after them, so wait for this one.
/// Otherwise the app could still see the previous cursor position.
fn set_cursor(run: &mut Run, at: &str) {
    run.event(&format!("side:cursor:{at}"), "sidebar_cursor");
}

/// Moves the simulated cursor and sends the move the window would get. The
/// user's own cursor is somewhere else, so Windows answers with a real
/// WM_MOUSELEAVE and the app asks where the cursor is, as at a window border.
fn move_to(run: &mut Run, (x, y): (i32, i32)) {
    set_cursor(run, &format!("{x},{y}"));
    send(run.hwnd(), WM_MOUSEMOVE, 0, x, y);
}

/// The last move before the cursor is over another window.
fn leave_window(run: &mut Run) {
    set_cursor(run, "elsewhere");
    send(run.hwnd(), WM_MOUSEMOVE, 0, FILES.0, FILES.1);
}

fn stays_collapsed(run: &mut Run, why: &str) {
    sleep(REST);
    assert_eq!(state(run)["overlay"], "false", "{why}");
}

fn stays_open(run: &mut Run, why: &str) {
    sleep(REST);
    assert_eq!(state(run)["overlay"], "true", "{why}");
}

/// Takes the window off every monitor, where the user's mouse cannot reach it.
fn park(hwnd: HWND) {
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

fn click_at(run: &mut Run, (x, y): (i32, i32)) {
    let hwnd = run.hwnd();
    move_to(run, (x, y));
    send(hwnd, WM_LBUTTONDOWN, 1, x, y);
    send(hwnd, WM_LBUTTONUP, 0, x, y);
}

/// Waits until `current`, the row of the folder that is open, becomes `row`.
fn wait_current(run: &mut Run, row: &str) {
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

/// The visible part of every rail cell in client pixels and what a drop there means.
struct Cell {
    name: String,
    rect: [i32; 4],
    target: String,
}

fn cells(state: &Value) -> Vec<Cell> {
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

fn cell<'a>(cells: &'a [Cell], name: &str) -> &'a Cell {
    cells
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no visible rail cell {name}"))
}

fn middle([left, top, right, bottom]: [i32; 4]) -> (i32, i32) {
    ((left + right) / 2, (top + bottom) / 2)
}

fn center(cells: &[Cell], name: &str) -> (i32, i32) {
    middle(cell(cells, name).rect)
}

/// A `left,top,right,bottom` field in client pixels.
fn rect(state: &Value, field: &str) -> [i32; 4] {
    let mut edges = state[field].as_str().unwrap().split(',');
    std::array::from_fn(|_| edges.next().unwrap().parse().unwrap())
}

fn resize(hwnd: HWND, width: i32, height: i32) {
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

/// Moves the window beside the user's own cursor but keeps it on the screen,
/// for a test that has to show a menu. When a menu closes, Windows sends a move
/// for the real cursor; over this window it would count as leaving the icon.
fn place_beside_cursor(hwnd: HWND) {
    const GAP: i32 = 20;
    // SAFETY: read-only cursor, monitor and window queries with stack outputs,
    // then a move of this fixture's own window without activating it.
    unsafe {
        let (mut cursor, mut window) = (POINT::default(), RECT::default());
        GetCursorPos(&mut cursor).unwrap();
        GetWindowRect(hwnd, &mut window).unwrap();
        let mut monitor = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let nearest = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        assert!(GetMonitorInfoW(nearest, &mut monitor).as_bool());

        let left_of_cursor = cursor.x - GAP - (window.right - window.left);
        let left = if left_of_cursor >= monitor.rcWork.left {
            left_of_cursor
        } else {
            // The files may run off the screen here, but the icons do not.
            cursor.x + GAP
        };
        SetWindowPos(
            hwnd,
            HWND::default(),
            left,
            monitor.rcWork.top,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .unwrap();
    }
}

fn screen(hwnd: HWND, x: i32, y: i32) -> POINT {
    let mut p = POINT { x, y };
    // SAFETY: coordinate conversion for the fixture's live window.
    unsafe { ClientToScreen(hwnd, &mut p).unwrap() };
    p
}

fn wheel(hwnd: HWND, x: i32, y: i32, notches: i32) {
    let p = screen(hwnd, x, y);
    let delta = (notches * 120) as i16 as u16 as usize;
    send(hwnd, WM_MOUSEWHEEL, delta << 16, p.x, p.y);
}

/// The popup menu the fixture's own UI thread is showing.
fn open_menu(hwnd: HWND) -> Option<RECT> {
    let mut found = RECT::default();
    // SAFETY: read-only enumeration of one thread's windows; the out-pointer
    // outlives the synchronous call.
    unsafe {
        unsafe extern "system" fn each(hwnd: HWND, out: LPARAM) -> BOOL {
            let mut name = [0; 16];
            // SAFETY: valid buffer; `out` is the caller's live RECT.
            unsafe {
                let n = GetClassNameW(hwnd, &mut name) as usize;
                if String::from_utf16_lossy(&name[..n]) == "#32768"
                    && IsWindowVisible(hwnd).as_bool()
                {
                    let _ = GetWindowRect(hwnd, out.0 as *mut RECT);
                }
            }
            BOOL(1)
        }
        let thread = GetWindowThreadProcessId(hwnd, None);
        let _ = EnumThreadWindows(thread, Some(each), LPARAM(&raw mut found as isize));
    }
    (found.right > found.left).then_some(found)
}

fn click_toggle(run: &mut Run) {
    let toggle = middle(rect(&state(run), "toggle"));
    click_at(run, toggle);
}

/// Only the active window reveals its sidebar.
fn activate(run: &mut Run) {
    if state(run)["active"] != "true" {
        send(run.hwnd(), WM_ACTIVATE, WA_ACTIVE as usize, 0, 0);
    }
}

/// Brings the pointer in from the files, so it counts as newly arrived.
fn enter(run: &mut Run, at: (i32, i32)) {
    activate(run);
    move_to(run, FILES);
    move_to(run, at);
}

fn set_auto_reveal(run: &mut Run, on: bool) {
    if state(run)["auto"] == on.to_string().as_str() {
        return;
    }
    let applied = |events: &[Value]| {
        events
            .iter()
            .filter(|e| e["event"] == "settings_applied" && e["keys"] == "SidebarAutoReveal")
            .count()
    };
    let before = applied(&run.events());
    run.hook(&format!("settings:set:SidebarAutoReveal={on}"));
    run.wait(|events| applied(events) > before);
}

/// Opens the names with the keyboard and moves from the button at the top to
/// the first row. Returns the state once that row has the focus.
fn focus_first_row(run: &mut Run) -> Value {
    run.hook("key:Shift+F6");
    assert_eq!(wait(run, false, true)["focus"], "Toggle");
    run.hook("key:Down");
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let names = state(run);
        if names["focus"] != "Toggle" {
            return names;
        }
        assert!(Instant::now() < until, "the focus did not move: {names}");
        sleep(Duration::from_millis(30));
    }
}

fn button(client: &Client, root: &Item, name: &str, expanded: bool) -> Item {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(item) = client.find(root, UIA_ButtonControlTypeId, Some(name)) {
            if item.expanded().ok() == Some(expanded) {
                assert_eq!(item.name().unwrap(), name);
                return item;
            }
        }
        assert!(Instant::now() < until, "missing UIA button/state: {name}");
        sleep(Duration::from_millis(40));
    }
}

fn launch(fixture: &Fixture) -> (Run, Client) {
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
fn launch_collapsed(fixture: &Fixture) -> (Run, Client) {
    let (mut run, client) = launch(fixture);
    park(run.hwnd());
    wait(&mut run, true, false);
    click_toggle(&mut run);
    wait(&mut run, false, false);
    (run, client)
}

#[test]
fn collapse_pin_restart_and_broadcast() {
    let fixture = Fixture::new();
    let (mut run, client) = launch(&fixture);
    park(run.hwnd());
    let root = client.root();
    let initial = wait(&mut run, true, false);
    assert_ne!(initial["left"], "0");
    button(&client, &root, "Collapse sidebar", true);
    click_toggle(&mut run);
    let hidden = wait(&mut run, false, false);
    // SAFETY: read-only query on the fixture's live window.
    let rail = (56 * unsafe { GetDpiForWindow(run.hwnd()) } / 96).to_string();
    assert_eq!(hidden["left"], rail);
    let rows = hidden["rail"].as_str().unwrap();
    assert!(rows.contains("Drive(0)"), "{rows}");
    assert!(rows.split(',').all(|r| ["Favorite(", "Drive(", "Cloud("]
        .iter()
        .any(|k| r.starts_with(k))));
    button(&client, &root, "Expand sidebar", false);
    client.item("Recycle Bin").unwrap();
    assert!(client.item("Home").is_err());
    // The pointer still rests on the button that collapsed the sidebar.
    stays_collapsed(&mut run, "closed by the user");
    click_toggle(&mut run);
    assert_eq!(wait(&mut run, true, false)["left"], initial["left"]);
    click_toggle(&mut run);
    wait(&mut run, false, false);
    drop(root);
    drop(client);
    run.close();

    let (mut run, client) = launch(&fixture);
    park(run.hwnd());
    let root = client.root();
    let hidden = state(&mut run);
    assert_eq!(hidden["left"], rail, "collapsed at startup");
    assert_eq!(hidden["auto"], "true");
    button(&client, &root, "Expand sidebar", false);
    enter(&mut run, EDGE);
    let overlay = wait(&mut run, false, true);
    assert_eq!(hidden["body"], overlay["body"]);
    assert_eq!(overlay["left"], rail);
    button(&client, &root, "Pin sidebar", false);
    click_toggle(&mut run);
    wait(&mut run, true, false);
    click_toggle(&mut run);
    wait(&mut run, false, false);
    run.hook("key:Ctrl+N");
    let second = |e: &&Value| e["event"] == "window_created" && e["window"] == "2";
    let events = run.wait(|events| {
        events
            .iter()
            .filter(|e| e["event"] == "first_frame")
            .count()
            >= 2
    });
    let hwnd = events.iter().find(second).unwrap()["hwnd"]
        .as_str()
        .unwrap()
        .parse::<isize>()
        .unwrap();
    let other = client.window_by_hwnd(hwnd, run.child.id()).unwrap();
    button(&client, &other, "Expand sidebar", false);
    button(&client, &root, "Expand sidebar", false)
        .invoke()
        .unwrap();
    button(&client, &other, "Collapse sidebar", true)
        .expand(false)
        .unwrap();
    button(&client, &root, "Expand sidebar", false);
    send(HWND(hwnd as _), WM_CLOSE, 2, 0, 0);
    run.close();
}

#[test]
fn names_slide_out_beside_icons_that_do_not_move() {
    let fixture = Fixture::new();
    let (mut run, client) = launch_collapsed(&fixture);
    let icons = state(&mut run);
    let drive = center(&cells(&icons), "Drive(0)");

    enter(&mut run, drive);
    let names = wait(&mut run, false, true);
    assert_eq!(names["body"], icons["body"], "the files stay in place");
    assert_eq!(names["toggle"], icons["toggle"]);
    let (narrow, wide) = (cells(&icons), cells(&names));
    assert_eq!(narrow.len(), wide.len());
    for (icon, named) in narrow.iter().zip(&wide) {
        assert_eq!(icon.name, named.name);
        assert_eq!(icon.target, named.target, "{}", icon.name);
        assert_eq!(icon.rect[..2], named.rect[..2], "{} moved", icon.name);
        assert_eq!(icon.rect[3], named.rect[3], "{} grew", icon.name);
        assert!(named.rect[2] > icon.rect[2], "{} has no name", icon.name);
    }
    assert!(client.item("Home").is_err(), "names of the icons only");
    leave_window(&mut run);
    wait(&mut run, false, false);

    // The names are still sliding out when the button goes down.
    move_to(&mut run, FILES);
    click_at(&mut run, drive);
    wait_current(&mut run, "Some(Drive(0))");
    stays_open(&mut run, "clicked and resting on the icon");
    run.hook("key:Alt+Left");
    wait_current(&mut run, "None");
    let name = center(&wide, "Drive(0)");
    assert!(
        name.0 > cell(&narrow, "Drive(0)").rect[2],
        "not on the name"
    );
    click_at(&mut run, name);
    wait_current(&mut run, "Some(Drive(0))");
    stays_open(&mut run, "clicked and resting on the name");

    // A favorite also tells its path, but beside the names instead of over them.
    let favorite = cell(&wide, "Favorite(0)").rect;
    move_to(&mut run, middle(favorite));
    let until = Instant::now() + Duration::from_secs(10);
    let mut shown = state(&mut run);
    while shown["tooltip_item"] != "Favorite(0)" {
        assert!(Instant::now() < until, "no path is shown: {shown}");
        sleep(Duration::from_millis(50));
        shown = state(&mut run);
    }
    let path = rect(&shown, "tooltip_box");
    assert!(path[0] >= favorite[2], "{path:?} covers the names");

    move_to(&mut run, FILES);
    assert_eq!(state(&mut run)["overlay"], "false", "closes at once");
    wait(&mut run, false, false);
    drop(client);
    run.close();
}

#[test]
fn escape_and_keyboard_focus() {
    let fixture = Fixture::new();
    let (mut run, client) = launch_collapsed(&fixture);
    let icons = cells(&state(&mut run));
    let [drive, bin] = ["Drive(0)", "Bin"].map(|name| center(&icons, name));

    enter(&mut run, bin);
    wait(&mut run, false, true);
    run.hook("key:Esc");
    wait(&mut run, false, false);
    move_to(&mut run, drive);
    stays_collapsed(&mut run, "closed by the user");
    move_to(&mut run, FILES);

    for auto_reveal in [true, false] {
        set_auto_reveal(&mut run, auto_reveal);
        let names = focus_first_row(&mut run);
        cell(&cells(&names), names["focus"].as_str().unwrap());
        run.hook("key:Esc");
        wait(&mut run, false, false);
    }
    drop(client);
    run.close();
}

/// Everything is about the message right after the move, so nothing waits here.
#[test]
fn names_show_at_once_beside_the_icon_when_sliding_is_off() {
    let fixture = Fixture::new();
    let (mut run, client) = launch_collapsed(&fixture);
    set_auto_reveal(&mut run, false);
    activate(&mut run);
    enter(&mut run, EDGE);
    stays_collapsed(&mut run, "turned off, at the edge");

    for icon in cells(&state(&mut run)) {
        let (x, y) = middle(icon.rect);
        move_to(&mut run, (x, y));
        let s = state(&mut run);
        assert_eq!(s["tooltip_item"], icon.name.as_str());
        let name = rect(&s, "tooltip_box");
        assert!(name[0] >= icon.rect[2], "{} is covered", icon.name);
        assert!((middle(name).1 - y).abs() <= 1, "{}: {name:?}", icon.name);
    }
    stays_collapsed(&mut run, "turned off, on an icon");
    move_to(&mut run, FILES);
    assert_eq!(state(&mut run)["tooltip_item"], "", "over the files");

    let drive = center(&cells(&state(&mut run)), "Drive(0)");
    move_to(&mut run, drive);
    assert_eq!(state(&mut run)["tooltip_item"], "Drive(0)");
    set_cursor(&mut run, "elsewhere");
    send(run.hwnd(), WM_MOUSELEAVE, 0, 0, 0);
    assert_eq!(state(&mut run)["tooltip_item"], "", "outside the window");
    drop(client);
    run.close();
}

/// Hovers `path` over a cell until its type is known. Never drops it.
fn hover_files(run: &mut Run, cell: &str, path: &Path, wanted: &[&str]) {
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

/// Takes files over an icon and away again before the names may slide out.
fn pass_files_over(run: &mut Run, cell: &str, path: &Path) {
    // The app waits 150 ms. Leave room for the time before the first event.
    const BRIEFLY: f64 = 100.;
    for _ in 0..10 {
        let step = format!("side:cell:hover:{cell}:{}", path.display());
        let entered = support::number(&run.event(&step, "test_dnd"), "t_ms");
        let left = support::number(&run.event("side:leave", "test_dnd"), "t_ms");
        if left - entered < BRIEFLY {
            return;
        }
        // This computer was busy, so the names may be out. Try again.
        wait(run, false, false);
    }
    panic!("could not take the files away within {BRIEFLY} ms");
}

#[test]
fn dragged_files_keep_their_target_when_names_slide_out() {
    let fixture = Fixture::new();
    let sub = fixture.folder.join("dropped");
    fs::create_dir(&sub).unwrap();
    let (mut run, client) = launch_collapsed(&fixture);
    activate(&mut run);
    move_to(&mut run, FILES);

    // Each icon's centre must mean that icon.
    let icons = cells(&state(&mut run));
    for icon in &icons {
        let ok = match icon.name.split('(').next().unwrap() {
            "Favorite" => icon.target == "favorites",
            "Drive" => icon.target.ends_with(":\\") || icon.target == "none",
            "Bin" => icon.target == "bin",
            _ => icon.target == "none",
        };
        assert!(ok, "{} -> {}", icon.name, icon.target);
    }
    let drives = icons.iter().filter(|c| c.name.starts_with("Drive("));
    let mut roots: Vec<_> = drives.map(|c| &c.target).filter(|t| *t != "none").collect();
    assert!(!roots.is_empty());
    let count = roots.len();
    roots.dedup();
    assert_eq!(roots.len(), count, "two drive cells share one target");

    pass_files_over(&mut run, "Drive(0)", &sub);
    stays_collapsed(&mut run, "the files only passed over the icon");

    for (name, wanted, bin_lights_up) in [
        ("Favorite(0)", &["over=4"][..], "false"),
        ("Drive(0)", &["over=1", "over=2"], "false"),
        ("Bin", &["over=2"], "true"),
        ("Settings", &["over=0"], "false"),
    ] {
        hover_files(&mut run, name, &sub, wanted);
        let names = wait(&mut run, false, true);
        let targets = |cells: &[Cell]| cells.iter().map(|c| c.target.clone()).collect::<Vec<_>>();
        assert_eq!(targets(&cells(&names)), targets(&icons), "{name}");
        // The same place still means the same now that the names are out.
        let step = format!("side:cell:over:{name}:{}", sub.display());
        let still = run.event(&step, "test_dnd");
        assert!(
            wanted.contains(&still["result"].as_str().unwrap()),
            "{still}"
        );
        assert_eq!(state(&mut run)["drop_hot"], bin_lights_up, "{name}");
        run.event("side:leave", "test_dnd");
        let left = wait(&mut run, false, false);
        assert_eq!(left["drop_hot"], "false");
    }
    assert!(sub.is_dir(), "hovering never drops");
    drop(client);
    run.close();
}

/// Waits for the popup menu that a right-click at this point has to open.
fn wait_menu_at(hwnd: HWND, (x, y): (i32, i32)) {
    let at = screen(hwnd, x, y);
    // A menu's own border and shadow move its corner by a few pixels.
    // SAFETY: read-only query on the fixture's live window.
    let slack = 16 * unsafe { GetDpiForWindow(hwnd) } as i32 / 96;
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        // Windows shows the menu window at the origin just before placing it.
        let menu = open_menu(hwnd);
        if menu.is_some_and(|m| {
            (m.left - at.x).abs() <= slack && m.top - slack <= at.y && at.y <= m.bottom + slack
        }) {
            return;
        }
        assert!(
            Instant::now() < until,
            "menu {menu:?} is not at the clicked icon {at:?}"
        );
        sleep(Duration::from_millis(30));
    }
}

#[test]
fn context_menu_opens_at_its_icon_and_holds_the_names() {
    let fixture = Fixture::new();
    let (mut run, client) = launch_collapsed(&fixture);
    let hwnd = run.hwnd();
    place_beside_cursor(hwnd);
    let drive = center(&cells(&state(&mut run)), "Drive(0)");

    for auto_reveal in [true, false] {
        set_auto_reveal(&mut run, auto_reveal);
        enter(&mut run, drive);
        wait(&mut run, false, auto_reveal);
        let shown = support::count(&run.events(), "context_menu_app");
        let xy = LPARAM((drive.1 as isize) << 16 | drive.0 as isize);
        // The real right-click path. The menu loop runs inside the posted message.
        // SAFETY: integer-only messages posted to our own isolated child window.
        unsafe {
            PostMessageW(hwnd, WM_RBUTTONDOWN, WPARAM(2), xy).unwrap();
            PostMessageW(hwnd, WM_RBUTTONUP, WPARAM(0), xy).unwrap();
        }
        wait_menu_at(hwnd, drive);
        // The pointer leaves the panel on its way to a menu command.
        set_cursor(&mut run, &format!("{},{}", FILES.0, FILES.1));
        if auto_reveal {
            stays_open(&mut run, "the menu belongs to a name");
        } else {
            stays_collapsed(&mut run, "turned off, behind an open menu");
        }
        assert!(open_menu(hwnd).is_some(), "the menu closed too early");
        send(hwnd, WM_CANCELMODE, 0, 0, 0);
        run.wait(|e| support::count(e, "context_menu_app") > shown);
        wait(&mut run, false, false);
        stays_collapsed(&mut run, "the menu closed over the files");
    }
    drop(client);
    run.close();
}

#[test]
fn wheel_over_the_rail_moves_only_the_icons() {
    let fixture = Fixture::new();
    for i in 0..120 {
        fs::write(fixture.folder.join(format!("file-{i:03}.txt")), b"").unwrap();
    }
    let (mut run, client) = launch_collapsed(&fixture);
    let hwnd = run.hwnd();
    move_to(&mut run, FILES);
    resize(hwnd, 1100, 400);
    sleep(Duration::from_millis(300));
    let top = state(&mut run);
    let fixed = |cells: &[Cell]| ["Bin", "Settings"].map(|n| center(cells, n));
    let (bin, first) = (fixed(&cells(&top)), cells(&top)[0].rect);
    let (x, y) = middle(first);
    for _ in 0..30 {
        wheel(hwnd, x, y, -1);
    }
    let end = state(&mut run);
    assert_ne!(end["rail_scroll"], top["rail_scroll"], "{end}");
    assert_eq!(end["files_scroll"], top["files_scroll"]);
    let shown = cells(&end);
    assert_eq!(fixed(&shown), bin, "bin and settings never move");
    let last = end["rail"].as_str().unwrap().rsplit(',').next().unwrap();
    let height = |r: [i32; 4]| r[3] - r[1];
    assert!(
        (height(cell(&shown, last).rect) - height(first)).abs() <= 1,
        "last icon is cut"
    );
    for pair in shown.windows(2) {
        assert!(pair[0].rect[3] <= pair[1].rect[1] + 1, "icons overlap");
    }

    // The first row was scrolled away. It comes back when it gets the focus.
    let names = focus_first_row(&mut run);
    let focused = cell(&cells(&names), names["focus"].as_str().unwrap()).rect;
    assert!((height(focused) - height(first)).abs() <= 1, "focus is cut");
    run.hook("key:Esc");
    wait(&mut run, false, false);

    for _ in 0..30 {
        wheel(hwnd, x, y, 1);
    }
    assert_eq!(state(&mut run)["rail_scroll"], top["rail_scroll"]);
    // Control: the same wheel over the files does scroll them.
    // SAFETY: read-only query on the fixture's live window.
    let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
    wheel(hwnd, 900 * dpi / 96, 250 * dpi / 96, -3);
    let until = Instant::now() + Duration::from_secs(5);
    while state(&mut run)["files_scroll"] == top["files_scroll"] {
        assert!(Instant::now() < until, "the files did not scroll");
        sleep(Duration::from_millis(30));
    }
    assert_eq!(state(&mut run)["rail_scroll"], top["rail_scroll"]);
    drop(client);
    run.close();
}

#[link(name = "user32")]
unsafe extern "system" {
    fn PrintWindow(hwnd: HWND, dc: HDC, flags: u32) -> BOOL;
}

// PW_RENDERFULLCONTENT captures only the test window, even when partially obscured.
fn capture(hwnd: HWND, output: &Path) {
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

#[test]
#[ignore = "interactive desktop and ORIEL_SIDEBAR_PNG_DIR required"]
fn sidebar_collapse_png() {
    let dir = std::path::PathBuf::from(std::env::var_os("ORIEL_SIDEBAR_PNG_DIR").unwrap());
    fs::create_dir_all(&dir).unwrap();
    let fixture = Fixture::new();
    let (mut run, client) = launch_collapsed(&fixture);
    let hwnd = run.hwnd();
    resize(hwnd, 1100, 700);
    let picture = |name: &str| {
        sleep(Duration::from_millis(400));
        capture(hwnd, &dir.join(format!("{name}.png")));
    };
    let icons = cells(&state(&mut run));
    let [drive, favorite] = ["Drive(0)", "Favorite(0)"].map(|name| center(&icons, name));
    click_at(&mut run, drive);
    wait_current(&mut run, "Some(Drive(0))");

    for theme in ["light", "dark"] {
        run.hook(&format!("theme:set:{theme}"));
        move_to(&mut run, FILES);
        wait(&mut run, false, false);
        picture(&format!("icons-{theme}"));
        enter(&mut run, favorite);
        wait(&mut run, false, true);
        picture(&format!("names-{theme}"));
        set_auto_reveal(&mut run, false);
        enter(&mut run, favorite);
        picture(&format!("tooltip-{theme}"));
        set_auto_reveal(&mut run, true);
        click_toggle(&mut run);
        wait(&mut run, true, false);
        move_to(&mut run, FILES);
        picture(&format!("pinned-{theme}"));
        click_toggle(&mut run);
        wait(&mut run, false, false);
    }

    move_to(&mut run, FILES);
    let sample = fixture.folder.join("dropped");
    fs::create_dir(&sample).unwrap();
    hover_files(&mut run, "Bin", &sample, &["over=2"]);
    wait(&mut run, false, true);
    picture("drop-bin");
    run.event("side:leave", "test_dnd");
    wait(&mut run, false, false);
    resize(hwnd, 1100, 400);
    picture("short-top");
    for _ in 0..30 {
        wheel(hwnd, drive.0, drive.1, -1);
    }
    picture("short-end");
    drop(client);
    run.close();
}

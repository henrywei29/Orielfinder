//! Real Dev HWND, isolated settings and child-only input. Never move the cursor.
#![cfg(not(feature = "release"))]
#[allow(dead_code)]
#[path = "../../oriel-ui/src/window/uia/client_test.rs"]
mod client;
#[path = "support/sidebar.rs"]
mod sidebar;
#[path = "support/m99.rs"]
mod support;

use client::{Client, Item};
use oriel_core::json::Value;
use sidebar::*;
use std::{
    fs,
    path::Path,
    thread::sleep,
    time::{Duration, Instant},
};
use support::{Fixture, Run};
use windows::Win32::{
    Foundation::{BOOL, HWND, LPARAM, POINT, RECT, WPARAM},
    Graphics::Gdi::*,
    UI::{
        Accessibility::UIA_ButtonControlTypeId, Controls::WM_MOUSELEAVE, HiDpi::GetDpiForWindow,
        WindowsAndMessaging::*,
    },
};

const EDGE: (i32, i32) = (1, 250);
/// Well past the slide and the wait for dragged files.
const REST: Duration = Duration::from_millis(600);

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
    wheel_delta(hwnd, x, y, (notches * 120) as i16);
}

fn wheel_delta(hwnd: HWND, x: i32, y: i32, delta: i16) {
    let p = screen(hwnd, x, y);
    send(hwnd, WM_MOUSEWHEEL, (delta as u16 as usize) << 16, p.x, p.y);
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

fn assert_home_below_toggle(client: &Client, sidebar: &Value) {
    client.item("Home").unwrap();
    let [left, top, right, bottom] = rect(sidebar, "toggle");
    let home = rect(sidebar, "home");
    assert_eq!([home[0], home[2]], [left, right]);
    assert!(home[1] >= bottom, "Home overlaps the toggle: {home:?}");
    assert!(
        home[3] <= cells(sidebar)[0].rect[1],
        "Home is below the header"
    );
    // Rounding the two vertical edges at fractional DPI can cost one pixel.
    assert!(((home[3] - home[1]) - (bottom - top)).abs() <= 1);
}

fn focus_next_with_down(run: &mut Run, expected: &str) -> Value {
    run.hook("key:Down");
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let names = state(run);
        if names["focus"] == expected {
            return names;
        }
        assert!(
            Instant::now() < until,
            "expected focus on {expected}: {names}"
        );
        sleep(Duration::from_millis(30));
    }
}

fn focus_home_from_files(run: &mut Run) {
    run.hook("key:Shift+F6");
    assert_eq!(wait(run, false, true)["focus"], "Toggle");
    focus_next_with_down(run, "Home");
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

#[test]
fn collapse_pin_restart_and_broadcast() {
    let fixture = Fixture::new();
    let (mut run, client) = launch(&fixture);
    park(run.hwnd());
    resize(run.hwnd(), 1100, 960);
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
    assert!(rows
        .split(',')
        .all(|r| ["Favorite(", "ColorLabel(", "Drive(", "Cloud("]
            .iter()
            .any(|k| r.starts_with(k))));
    button(&client, &root, "Expand sidebar", false);
    client.item("Recycle Bin").unwrap();
    assert_home_below_toggle(&client, &hidden);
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
    resize(run.hwnd(), 1100, 960);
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
    assert_home_below_toggle(&client, &icons);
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
    assert_home_below_toggle(&client, &names);
    assert_eq!(names["home"], icons["home"]);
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
        focus_home_from_files(&mut run);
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
    let first = top["rail"].as_str().unwrap().split(',').next().unwrap();
    let icons = cells(&top);
    let bin = fixed(&icons);
    let (x, y) = center(&icons, first);
    for _ in 0..30 {
        wheel(hwnd, x, y, -1);
    }
    let end = state(&mut run);
    assert_ne!(end["rail_scroll"], top["rail_scroll"], "{end}");
    assert_eq!(end["home"], top["home"]);
    assert_eq!(end["files_scroll"], top["files_scroll"]);
    let shown = cells(&end);
    assert_eq!(fixed(&shown), bin, "bin and settings never move");
    // SAFETY: read-only query on the fixture's live window.
    let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
    let full_height = |name: &str| {
        let dip = if name.starts_with("ColorLabel(") {
            28
        } else {
            38
        };
        dip * dpi / 96
    };
    let last = end["rail"].as_str().unwrap().rsplit(',').next().unwrap();
    let height = |r: [i32; 4]| r[3] - r[1];
    assert!(
        (height(cell(&shown, last).rect) - full_height(last)).abs() <= 1,
        "last icon is cut"
    );
    for pair in shown.windows(2) {
        assert!(pair[0].rect[3] <= pair[1].rect[1] + 1, "icons overlap");
    }

    for _ in 0..30 {
        wheel(hwnd, x, y, 1);
    }
    assert_eq!(state(&mut run)["rail_scroll"], top["rail_scroll"]);

    // Down visits visible rows only. Leave the first row partly above the
    // viewport so focusing it must scroll it back into full view.
    focus_home_from_files(&mut run);
    wheel_delta(hwnd, x, y, -30); // A quarter notch scrolls less than one row.
    let clipped = state(&mut run);
    let original_height = height(cell(&icons, first).rect);
    assert!(height(cell(&cells(&clipped), first).rect) < original_height);
    let focused = focus_next_with_down(&mut run, first);
    assert_eq!(focused["rail_scroll"], top["rail_scroll"]);
    assert_eq!(height(cell(&cells(&focused), first).rect), original_height);
    run.hook("key:Esc");
    wait(&mut run, false, false);

    // Control: the same wheel over the files does scroll them.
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

#[test]
#[ignore = "interactive desktop and ORIEL_SIDEBAR_PNG_DIR required"]
fn sidebar_collapse_png() {
    let dir = std::path::PathBuf::from(std::env::var_os("ORIEL_SIDEBAR_PNG_DIR").unwrap());
    fs::create_dir_all(&dir).unwrap();
    let fixture = Fixture::new();
    let (mut run, client) = launch_collapsed(&fixture);
    let hwnd = run.hwnd();
    resize(hwnd, 1100, 960);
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

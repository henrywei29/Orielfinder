//! The icons a user chose for folders and drives, as a real Dev window shows
//! them. Every icon here is a square of one bright colour, and the tests look
//! for these squares in pictures of their own window, parked off the screen.
#![cfg(not(feature = "release"))]
#[allow(dead_code)]
#[path = "../../oriel-ui/src/window/uia/client_test.rs"]
mod client;
#[path = "support/colored_icons.rs"]
mod colored_icons;
#[path = "support/picker.rs"]
mod picker;
#[path = "support/sidebar.rs"]
mod sidebar;
#[path = "support/m99.rs"]
mod support;

use colored_icons::*;
use oriel_core::json::{self, Value};
use sidebar::*;
use std::{
    fs,
    path::PathBuf,
    thread::sleep,
    time::{Duration, Instant},
};
use support::{count, Fixture, Run};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::{Input::KeyboardAndMouse::VK_RETURN, WindowsAndMessaging::*},
    },
};

fn is_beside_sidebar(square: &Square, run: &mut Run) -> bool {
    let sidebar = cell(&cells(&state(run)), "Drive(0)").rect;
    square.center(run.hwnd()).0 > sidebar[2]
}

/// How often a window was told to draw because of a new icon. The events of the
/// first window carry no number.
fn redraws(events: &[Value], window: &str) -> usize {
    let is_from = |event: &&Value| event["window"].as_str().unwrap_or("1") == window;
    let shown = events.iter().filter(|e| e["event"] == "folder_icons_shown");
    shown.filter(is_from).count()
}

/// The child window for a new name, `EDIT_ID` in `pane/rename.rs`.
const RENAME_BOX: i32 = 103;

/// Types a new name into the box that is open over a folder.
fn finish_rename(run: &mut Run, name: &str) {
    run.wait(|events| count(events, "rename_begin") > 0);
    let main = run.hwnd();
    let until = Instant::now() + Duration::from_secs(5);
    // SAFETY: only finds children of the test's own window. The text outlives
    // the synchronous message, and the key is the last thing the box gets.
    unsafe {
        let edit = loop {
            let edit = GetDlgItem(main, RENAME_BOX).unwrap_or_default();
            if !edit.is_invalid() && IsWindowVisible(edit).as_bool() {
                break edit;
            }
            assert!(Instant::now() < until, "no box for the new name");
            sleep(Duration::from_millis(20));
        };
        let name = HSTRING::from(name);
        SendMessageW(edit, WM_SETTEXT, WPARAM(0), LPARAM(name.as_ptr() as isize));
        PostMessageW(edit, WM_KEYDOWN, WPARAM(VK_RETURN.0 as usize), LPARAM(0)).unwrap();
    }
}

#[test]
fn a_folder_shows_its_icon_in_every_view_and_pane() {
    let fixture = Fixture::new();
    let saved = fs::read(fixture.paths.settings()).unwrap();
    let mut settings: Value = json::from_slice(&saved).unwrap();
    settings["PreviewShowFolderInfo"] = true.into();
    fs::write(fixture.paths.settings(), settings.to_string()).unwrap();
    let chosen = new_folder(&fixture.folder, "chosen");
    new_folder(&fixture.folder, "plain");
    let (mut run, client) = launch_parked(&fixture);
    let main = run.hwnd();
    let magenta = image(&fixture, MAGENTA);
    set_icon(&mut run, &magenta, &chosen);

    for (view, side) in [(1, 16), (2, 16), (3, 16), (4, 44)] {
        run.hook(&format!("key:Ctrl+{view}"));
        let [icon] = wait_for(main, MAGENTA, [side]);
        assert!(is_beside_sidebar(&icon, &mut run), "view {view}: {icon:?}");
    }

    // The preview of the selected folder and the shelf show it as well.
    let [icon] = wait_for(main, MAGENTA, [44]);
    click_at(&mut run, icon.center(main));
    run.hook("preview:toggle");
    wait_for(main, MAGENTA, [16, 44]);
    run.hook("preview:toggle");
    wait_for(main, MAGENTA, [44]);
    run.hook("shelf:open");
    run.hook(&format!("shelf:add:{}", chosen.display()));
    wait_for(main, MAGENTA, [44, 16]);

    set_icon(&mut run, "usual", &chosen);
    wait_for(main, MAGENTA, []);
    drop(client);
    run.close();
}

#[test]
fn drives_and_open_folders_show_their_icon_in_every_window() {
    let fixture = Fixture::new();
    let inner = new_folder(&fixture.folder, "inner");
    let (mut run, client) = launch_parked(&fixture);
    let main = run.hwnd();
    let rows = cells(&state(&mut run));
    let drive = PathBuf::from(&cell(&rows, "Drive(0)").target);
    let (cyan, lime) = (image(&fixture, CYAN), image(&fixture, LIME));
    set_icon(&mut run, &cyan, &drive);
    set_icon(&mut run, &lime, &fixture.folder);

    let [on_row] = wait_for(main, CYAN, [16]);
    assert!(on_row.is_in(main, cell(&rows, "Drive(0)").rect));
    let [on_tab] = wait_for(main, LIME, [14]);
    assert!(on_tab.top < on_row.top);

    go_to(&mut run, &inner);
    wait_for(main, LIME, []);
    run.hook("nav:history:back");
    wait_for(main, LIME, [16]);
    run.hook("nav:popup-close");

    click_toggle(&mut run);
    let icons = cells(&wait(&mut run, false, false));
    let [on_bar] = wait_for(main, CYAN, [18]);
    assert!(on_bar.is_in(main, cell(&icons, "Drive(0)").rect));

    // The home page has a card for the drive and lists the folder as recent.
    run.hook("addr:submit:::home::");
    wait_for(main, CYAN, [28, 18]);
    wait_for(main, LIME, [20]);

    let second = open_second_window(&mut run);
    resize(second, 1100, 900);
    wait_for(second, CYAN, [28, 18]);
    let before = ["1", "2"].map(|window| redraws(&run.events(), window));
    set_icon(&mut run, "usual", &drive);
    set_icon(&mut run, &cyan, &fixture.folder);
    // Taking a picture makes a window draw itself, so the pictures below do
    // not prove that the app did it.
    run.wait(|events| {
        let after = ["1", "2"].map(|window| redraws(events, window));
        after[0] > before[0] && after[1] > before[1]
    });
    for window in [main, second] {
        wait_for(window, CYAN, [20]);
        wait_for(window, LIME, []);
    }
    send(second, WM_CLOSE, 2, 0, 0);
    drop(client);
    run.close();
}

#[test]
fn the_open_dialog_shows_the_same_icons() {
    let fixture = Fixture::new();
    let chosen = new_folder(&fixture.folder, "chosen");
    let (mut run, client) = launch_parked(&fixture);
    let drive = PathBuf::from(&cell(&cells(&state(&mut run)), "Drive(0)").target);
    let (cyan, magenta) = (image(&fixture, CYAN), image(&fixture, MAGENTA));
    set_icon(&mut run, &cyan, &drive);
    set_icon(&mut run, &magenta, &chosen);

    let dialog = picker::Picker::open(&fixture, &fixture.folder);
    park(dialog.hwnd);
    let [in_sidebar] = wait_for(dialog.hwnd, CYAN, [16]);
    let [in_list] = wait_for(dialog.hwnd, MAGENTA, [20]);
    assert!(in_sidebar.left < in_list.left);
    dialog.cancel();
    drop(client);
    run.close();
}

#[test]
fn icons_survive_a_restart_and_follow_moved_and_renamed_folders() {
    let fixture = Fixture::new();
    let elsewhere = new_folder(&fixture.root, "elsewhere");
    let chosen = new_folder(&elsewhere, "chosen");
    let inner = new_folder(&chosen, "inner");
    let (mut run, client) = launch_parked(&fixture);
    let main = run.hwnd();
    let magenta = image(&fixture, MAGENTA);
    set_icon(&mut run, &magenta, &chosen);
    set_icon(&mut run, &magenta, &inner);
    wait_for(main, MAGENTA, []);
    drop(client);
    run.close();

    let (from, to) = (chosen.display(), fixture.folder.display());
    let steps = format!("move:{from}>{to}+select:chosen+cmd:rename");
    let mut run = fixture.start(&steps, true);
    let main = run.hwnd();
    park(main);
    run.hook("key:Ctrl+2");
    let moves = |events: &[Value]| count(events, "folder_icons_move");
    run.wait(|events| moves(events) == 1);
    wait_for(main, MAGENTA, [16]);

    finish_rename(&mut run, "renamed");
    run.wait(|events| moves(events) == 2);
    wait_for(main, MAGENTA, [16]);
    go_to(&mut run, &fixture.folder.join("renamed"));
    let [on_tab, in_list] = wait_for(main, MAGENTA, [14, 16]);
    assert!(on_tab.top < in_list.top);
    run.close();
}

#[test]
#[ignore = "interactive desktop and ORIEL_FOLDER_ICONS_PNG_DIR required"]
fn folder_icons_png() {
    let dir = PathBuf::from(std::env::var_os("ORIEL_FOLDER_ICONS_PNG_DIR").unwrap());
    fs::create_dir_all(&dir).unwrap();
    let fixture = Fixture::new();
    let icons = [
        ("Code", "preset:code,Blue"),
        ("Games", "preset:gamepad,Red"),
        ("Music", "preset:music,Purple"),
        ("Photos", "preset:camera,None"),
        ("Plants", "emoji:\u{1fab4}"),
        ("Rocket", "emoji:\u{1f680}"),
    ];
    new_folder(&fixture.folder, "Usual");
    let (mut run, client) = launch_parked(&fixture);
    let main = run.hwnd();
    for (name, icon) in icons {
        let folder = new_folder(&fixture.folder, name);
        set_icon(&mut run, icon, &folder);
    }
    let rows = cells(&state(&mut run));
    for (row, icon) in [
        ("Drive(0)", "preset:star,Yellow"),
        ("Drive(1)", "emoji:\u{1f4be}"),
    ] {
        let drive = PathBuf::from(&cell(&rows, row).target);
        set_icon(&mut run, icon, &drive);
    }
    set_icon(&mut run, "emoji:\u{1f3af}", &fixture.folder);
    let picture = |hwnd: HWND, name: &str| {
        sleep(Duration::from_millis(600));
        capture(hwnd, &dir.join(format!("{name}.png")));
    };
    for theme in ["light", "dark"] {
        run.hook(&format!("theme:set:{theme}"));
        for (view, title) in [(1, "columns"), (2, "details"), (3, "list"), (4, "icons")] {
            run.hook(&format!("key:Ctrl+{view}"));
            picture(main, &format!("{title}-{theme}"));
        }
        click_toggle(&mut run);
        wait(&mut run, false, false);
        run.hook("addr:submit:::home::");
        picture(main, &format!("home-{theme}"));
        run.hook("key:Alt+Left");
        click_toggle(&mut run);
        wait(&mut run, true, false);
    }
    drop(client);
    run.close();
}

//! Moving sidebar entries between groups, in a real Dev window with isolated
//! settings. The mouse messages go to that window only.
#![cfg(not(feature = "release"))]
#[allow(dead_code)]
#[path = "../../oriel-ui/src/window/uia/client_test.rs"]
mod client;
#[path = "support/dialog.rs"]
mod dialog;
#[path = "support/sidebar.rs"]
mod sidebar;
#[path = "support/m99.rs"]
mod support;

use client::{Client, Item, Limits};
use oriel_core::json::{self, Value};
use sidebar::*;
use std::{
    fs,
    thread::sleep,
    time::{Duration, Instant},
};
use support::{count, Fixture, Run};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::{
        Accessibility::{UIA_TabItemControlTypeId, UIA_TreeItemControlTypeId},
        WindowsAndMessaging::*,
    },
};

const MOVE_BACK: &str = "Move back to original group";
const RESTORE_ORDER: &str = "Restore standard order";

/// Everything that stores an order. All of them are empty in the standard one.
const ORDER_KEYS: [&str; 7] = [
    "SidebarLayoutJson",
    "SidebarSectionOrderJson",
    "SidebarLabelOrderJson",
    "SidebarDriveOrderJson",
    "SidebarCloudOrderJson",
    "SidebarNetworkOrderJson",
    "FavoritesOrderJson",
];

fn saved(fixture: &Fixture) -> Value {
    json::from_slice(&fs::read(fixture.paths.settings()).unwrap()).unwrap()
}

/// The favorites are the user's own Quick Access. Tests that do not need them
/// leave them out, so their number cannot push other rows out of sight.
fn without_favorites() -> Fixture {
    let fixture = Fixture::new();
    let mut settings = saved(&fixture);
    settings["SidebarShowFavorites"] = false.into();
    fs::write(fixture.paths.settings(), settings.to_string()).unwrap();
    fixture
}

/// Off the screen, with a sidebar long enough to show every row.
fn launch_pinned(fixture: &Fixture) -> (Run, Client) {
    let (mut run, client) = launch(fixture);
    park(run.hwnd());
    resize(run.hwnd(), 1100, 900);
    wait(&mut run, true, false);
    (run, client)
}

/// Every group with the entries it lists, such as `drives=drives.0,labels.0`.
/// The numbers count the entries of one kind in their natural order.
fn order(run: &mut Run) -> String {
    let state = run.event("side:state", "sidebar_state");
    state["rows"].as_str().unwrap().to_owned()
}

/// The entries of one group, or `None` when the sidebar does not show it.
fn listed(run: &mut Run, group: &str) -> Option<Vec<String>> {
    let order = order(run);
    let mut groups = order.split('|').filter_map(|text| text.split_once('='));
    let (_, entries) = groups.find(|(name, _)| *name == group)?;
    Some(entries.split(',').map(str::to_owned).collect())
}

#[derive(Clone, Copy)]
enum Gap {
    Above(&'static str),
    Below(&'static str),
}

/// Presses a row and moves it over a gap, still holding the button.
fn pull(run: &mut Run, row: &str, gap: Gap) -> (i32, i32) {
    let shown = cells(&state(run));
    let from = center(&shown, row);
    let quarter = |name: &str| {
        let [_, top, _, bottom] = cell(&shown, name).rect;
        (bottom - top) / 4
    };
    let y = match gap {
        Gap::Above(name) => cell(&shown, name).rect[1] + quarter(name),
        Gap::Below(name) => cell(&shown, name).rect[3] - quarter(name),
    };
    let to = (from.0, y);
    let hwnd = run.hwnd();
    move_to(run, from);
    send(hwnd, WM_LBUTTONDOWN, 1, from.0, from.1);
    set_cursor(run, &format!("{},{}", to.0, to.1));
    send(hwnd, WM_MOUSEMOVE, 1, to.0, to.1);
    to
}

fn drag(run: &mut Run, row: &str, gap: Gap) {
    let (x, y) = pull(run, row, gap);
    send(run.hwnd(), WM_LBUTTONUP, 0, x, y);
}

/// The items of a sidebar context menu, separated by `|`, or empty without one.
fn menu_items(run: &mut Run, target: &str) -> String {
    let menu = run.event(&format!("side:menu:{target}"), "sidebar_menu");
    menu["items"].as_str().unwrap().to_owned()
}

/// Right-clicks a row and picks a command from the menu that really opens.
fn pick_in_menu(run: &mut Run, row: &str, command: &str) {
    let (x, y) = center(&cells(&state(run)), row);
    let xy = LPARAM((y as isize) << 16 | x as isize);
    let shown = count(&run.events(), "context_menu_app");
    run.hook(&format!("menupick:{command}"));
    // The menu loop runs inside the posted message, so do not wait for it here.
    // SAFETY: integer-only messages posted to our own isolated child window.
    unsafe {
        PostMessageW(run.hwnd(), WM_RBUTTONDOWN, WPARAM(2), xy).unwrap();
        PostMessageW(run.hwnd(), WM_RBUTTONUP, WPARAM(0), xy).unwrap();
    }
    run.wait(|events| count(events, "context_menu_app") > shown);
}

fn open_second_window(run: &mut Run) -> HWND {
    run.hook("key:Ctrl+N");
    let events = run.wait(|events| count(events, "first_frame") >= 2);
    let second = |e: &&Value| e["event"] == "window_created" && e["window"] == "2";
    let created = events.iter().find(second).unwrap();
    let hwnd = created["hwnd"].as_str().unwrap().parse::<isize>().unwrap();
    let hwnd = HWND(hwnd as _);
    park(hwnd);
    hwnd
}

/// Waits until the second window lists the same rows as the first one.
fn wait_for_second_window(run: &mut Run, wanted: &str) {
    run.wait(|events| {
        let mut newest = events.iter().rev();
        let latest = newest.find(|e| e["event"] == "sidebar_order" && e["window"] == "2");
        latest.is_some_and(|e| e["rows"] == wanted)
    });
}

/// What a screen reader finds inside a group, from top to bottom.
fn names_in(client: &Client, window: &Item, group: &str) -> Vec<String> {
    let group = client.find(window, UIA_TreeItemControlTypeId, Some(group));
    let report = client.snapshot(&group.unwrap(), Limits::default());
    assert_eq!(report.error, None);
    let children = report.nodes.into_iter().filter(|node| node.depth == 1);
    children.map(|node| node.name).collect()
}

/// Opens the sidebar page of the settings, off the screen like the main window.
fn open_sidebar_settings(run: &mut Run) -> HWND {
    let created = run.event("settings:open:sidebar", "settings_window_created");
    let hwnd = created["hwnd"].as_str().unwrap().parse::<isize>().unwrap();
    let hwnd = HWND(hwnd as _);
    park(hwnd);
    hwnd
}

/// The buttons for restoring that the settings show now, and whether they work.
fn restore_buttons(run: &mut Run) -> Vec<(String, bool)> {
    let controls = support::object(&run.state(), "control_details");
    let controls = controls.as_array().unwrap().iter();
    controls
        .map(|c| (c["id"].as_str().unwrap(), c["enabled"].as_bool().unwrap()))
        .filter_map(|(id, enabled)| Some((id.strip_prefix("sidebar.restore")?.into(), enabled)))
        .collect()
}

fn buttons<const N: usize>(wanted: [(&str, bool); N]) -> Vec<(String, bool)> {
    wanted.map(|(id, enabled)| (id.into(), enabled)).into()
}

/// Waits until a tab shows the page with this title.
fn wait_for_tab(client: &Client, title: &str) {
    let until = Instant::now() + Duration::from_secs(10);
    while client
        .find(&client.root(), UIA_TabItemControlTypeId, Some(title))
        .is_err()
    {
        assert!(Instant::now() < until, "no tab shows {title}");
        sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_label_dragged_between_two_drives_stays_there() {
    let fixture = without_favorites();
    let (mut run, client) = launch_pinned(&fixture);
    let standard = listed(&mut run, "drives").unwrap();
    assert!(standard.len() >= 2, "this test needs two drives");
    let drive_names = names_in(&client, &client.root(), "Local Disks");
    let second = open_second_window(&mut run);

    drag(&mut run, "ColorLabel(0)", Gap::Below("Drive(0)"));
    let mut mixed = standard;
    mixed.insert(1, "labels.0".into());
    assert_eq!(listed(&mut run, "drives").unwrap(), mixed);
    let everything = order(&mut run);
    wait_for_second_window(&mut run, &everything);

    let mut names = drive_names;
    names.insert(1, "Red".into());
    let other = client
        .window_by_hwnd(second.0 as isize, run.child.id())
        .unwrap();
    for window in [client.root(), other] {
        assert_eq!(names_in(&client, &window, "Local Disks"), names);
        let labels = names_in(&client, &window, "Colour labels");
        assert!(!labels.contains(&"Red".into()), "{labels:?}");
    }

    let label = center(&cells(&state(&mut run)), "ColorLabel(0)");
    click_at(&mut run, label);
    wait_for_tab(&client, "Red");
    send(second, WM_CLOSE, 2, 0, 0);
    drop(client);
    run.close();

    let (mut run, client) = launch_pinned(&fixture);
    assert_eq!(order(&mut run), everything, "after a restart");
    drop(client);
    run.close();
}

#[test]
fn drives_moved_away_take_their_caption_along_and_the_menu_brings_it_back() {
    let fixture = without_favorites();
    let (mut run, client) = launch_pinned(&fixture);
    let dropped = fixture.folder.join("dropped");
    fs::create_dir(&dropped).unwrap();
    let drives = listed(&mut run, "drives").unwrap();
    let labels = listed(&mut run, "labels").unwrap();
    let root = |run: &mut Run| cell(&cells(&state(run)), "Drive(0)").target.clone();
    let first_root = root(&mut run);
    assert!(first_root.ends_with(":\\"), "{first_root}");

    for index in 0..drives.len() {
        let drive = format!("Drive({index})");
        drag(&mut run, &drive, Gap::Below("ColorLabel(0)"));
    }
    assert_eq!(listed(&mut run, "drives"), None);
    assert!(client.item("Local Disks").is_err(), "the caption is left");
    // Each one was put right below the label, above those moved before it.
    let mut mixed = labels.clone();
    mixed.splice(1..1, drives.iter().rev().cloned());
    assert_eq!(listed(&mut run, "labels").unwrap(), mixed);

    // Files dropped on the drive still go to that drive.
    assert_eq!(root(&mut run), first_root);
    hover_files(&mut run, "Drive(0)", &dropped, &["over=1", "over=2"]);
    run.event("side:leave", "test_dnd");
    assert!(dropped.is_dir(), "hovering never drops");

    pick_in_menu(&mut run, "Drive(0)", MOVE_BACK);
    assert_eq!(listed(&mut run, "drives").unwrap(), ["drives.0"]);
    client.item("Local Disks").unwrap();
    mixed.retain(|entry| entry != "drives.0");
    assert_eq!(listed(&mut run, "labels").unwrap(), mixed);
    drop(client);
    run.close();
}

#[test]
fn the_icon_bar_follows_the_order_even_inside_collapsed_groups() {
    let fixture = without_favorites();
    let (mut run, client) = launch_pinned(&fixture);
    drag(&mut run, "Drive(0)", Gap::Below("ColorLabel(6)"));
    drag(&mut run, "ColorLabel(0)", Gap::Above("Drive(1)"));
    let labels = center(&cells(&state(&mut run)), "ColorLabelsToggle");
    click_at(&mut run, labels);
    let collapsed = cells(&state(&mut run));
    let is_shown = |name: &str| collapsed.iter().any(|row| row.name == name);
    assert!(!is_shown("Drive(0)"), "hidden with the group it was put in");
    assert!(is_shown("Drive(1)") && is_shown("ColorLabel(0)"));

    click_toggle(&mut run);
    let icons = wait(&mut run, false, false);
    let rail = icons["rail"].as_str().unwrap();
    let expected = [
        "ColorLabel(1)",
        "ColorLabel(2)",
        "ColorLabel(3)",
        "ColorLabel(4)",
        "ColorLabel(5)",
        "ColorLabel(6)",
        "Drive(0)",
        "ColorLabel(0)",
        "Drive(1)",
    ]
    .join(",");
    assert!(rail.starts_with(&expected), "{rail}");

    // Each icon or dot opens its target, wherever that is listed.
    let shown_icons = cells(&icons);
    click_at(&mut run, center(&shown_icons, "Drive(0)"));
    wait_current(&mut run, "Some(Drive(0))");

    click_at(&mut run, center(&shown_icons, "ColorLabel(0)"));
    wait_current(&mut run, "Some(ColorLabel(0))");
    assert!(client.item("Red").unwrap().selected().unwrap());
    drop(client);
    run.close();
}

#[test]
fn context_menu_restores_the_standard_order_after_confirmation() {
    let fixture = without_favorites();
    let (mut run, client) = launch_pinned(&fixture);
    let standard = order(&mut run);
    assert!(
        listed(&mut run, "drives").unwrap().len() >= 2,
        "this test needs two drives"
    );
    assert_eq!(menu_items(&mut run, "ColorLabel(0)"), "");
    let second = open_second_window(&mut run);

    drag(&mut run, "ColorLabel(0)", Gap::Below("Drive(0)"));
    let mixed = order(&mut run);
    assert_ne!(mixed, standard);
    wait_for_second_window(&mut run, &mixed);
    assert_eq!(
        menu_items(&mut run, "ColorLabel(0)"),
        format!("{MOVE_BACK}|{RESTORE_ORDER}")
    );

    pick_in_menu(&mut run, "ColorLabel(0)", RESTORE_ORDER);
    dialog::confirm(&run, dialog::CANCEL);
    assert_eq!(order(&mut run), mixed, "cancelled");
    assert_eq!(
        menu_items(&mut run, "ColorLabel(0)"),
        format!("{MOVE_BACK}|{RESTORE_ORDER}")
    );

    pick_in_menu(&mut run, "ColorLabel(0)", RESTORE_ORDER);
    dialog::confirm(&run, dialog::PRIMARY);
    wait_for_second_window(&mut run, &standard);
    let until = Instant::now() + Duration::from_secs(10);
    while order(&mut run) != standard {
        assert!(Instant::now() < until, "first window did not restore");
        sleep(Duration::from_millis(30));
    }
    assert_eq!(menu_items(&mut run, "ColorLabel(0)"), "");
    assert!(!menu_items(&mut run, "Drive(0)").contains(RESTORE_ORDER));

    send(second, WM_CLOSE, 2, 0, 0);
    drop(client);
    run.close();

    let saved = saved(&fixture);
    for key in ORDER_KEYS {
        assert_eq!(saved[key].as_str().unwrap_or("[]"), "[]", "{key}");
    }
}

#[test]
fn restoring_the_standard_order_asks_first_and_reaches_every_window() {
    let fixture = Fixture::new();
    let (mut run, client) = launch_pinned(&fixture);
    // Reading names would show the user's own favorites when this test fails.
    let favorites = names_in(&client, &client.root(), "Favorites");
    let standard = order(&mut run);
    let second = open_second_window(&mut run);
    open_sidebar_settings(&mut run);
    assert_eq!(restore_buttons(&mut run), buttons([("", false)]));

    drag(&mut run, "Favorite(0)", Gap::Below("Drive(0)"));
    drag(&mut run, "ColorLabel(0)", Gap::Above("Drive(0)"));
    let mixed = order(&mut run);
    assert_ne!(mixed, standard);
    wait_for_second_window(&mut run, &mixed);
    assert_eq!(restore_buttons(&mut run), buttons([("", true)]));

    let asking = buttons([(".prompt", true), (".confirm", true), (".cancel", true)]);
    let scroll = |run: &mut Run| support::number(&run.state(), "scroll");
    run.hook("settings:scroll:100000"); // to the end
    let before = scroll(&mut run);
    run.hook("settings:click:sidebar.restore");
    assert_eq!(restore_buttons(&mut run), asking);
    assert!(scroll(&mut run) > before, "the answers are out of sight");
    assert_eq!(run.state()["focused"], "sidebar.restore.cancel");
    run.hook("settings:click:sidebar.restore.cancel");
    assert_eq!(restore_buttons(&mut run), buttons([("", true)]));
    assert_eq!(order(&mut run), mixed, "cancelled");

    run.hook("settings:click:sidebar.restore");
    run.hook("settings:click:sidebar.restore.confirm");
    assert_eq!(restore_buttons(&mut run), buttons([("", false)]));
    wait_for_second_window(&mut run, &standard);
    assert_eq!(order(&mut run), standard);
    let until = Instant::now() + Duration::from_secs(10);
    while names_in(&client, &client.root(), "Favorites") != favorites {
        assert!(Instant::now() < until, "the favorites kept another order");
        sleep(Duration::from_millis(50));
    }
    send(second, WM_CLOSE, 2, 0, 0);
    drop(client);
    run.close();

    let saved = saved(&fixture);
    for key in ORDER_KEYS {
        assert_eq!(saved[key].as_str().unwrap_or("[]"), "[]", "{key}");
    }
}

#[test]
#[ignore = "interactive desktop and ORIEL_SIDEBAR_PNG_DIR required"]
fn sidebar_arrangement_png() {
    let dir = std::path::PathBuf::from(std::env::var_os("ORIEL_SIDEBAR_PNG_DIR").unwrap());
    fs::create_dir_all(&dir).unwrap();
    let fixture = Fixture::new();
    let (mut run, client) = launch_pinned(&fixture);
    let main = run.hwnd();
    let settings = open_sidebar_settings(&mut run);
    let picture = |hwnd: HWND, name: &str| {
        sleep(Duration::from_millis(400));
        capture(hwnd, &dir.join(format!("{name}.png")));
    };
    picture(main, "standard");
    picture(settings, "settings-standard");

    drag(&mut run, "Drive(0)", Gap::Below("Favorite(0)"));
    drag(&mut run, "ColorLabel(0)", Gap::Below("Favorite(0)"));
    drag(&mut run, "Favorite(1)", Gap::Below("ColorLabel(2)"));
    drag(&mut run, "ColorLabel(3)", Gap::Below("Drive(1)"));
    for theme in ["light", "dark"] {
        run.hook(&format!("theme:set:{theme}"));
        move_to(&mut run, FILES);
        picture(main, &format!("mixed-{theme}"));
        picture(settings, &format!("settings-mixed-{theme}"));
        run.hook("settings:click:sidebar.restore");
        picture(settings, &format!("settings-asking-{theme}"));
        run.hook("settings:click:sidebar.restore.cancel");

        pull(&mut run, "ColorLabel(1)", Gap::Below("Drive(0)"));
        picture(main, &format!("dragging-{theme}"));
        // Letting go over the files leaves the label where it was.
        send(main, WM_MOUSEMOVE, 1, FILES.0, FILES.1);
        send(main, WM_LBUTTONUP, 0, FILES.0, FILES.1);

        click_toggle(&mut run);
        move_to(&mut run, FILES);
        let icons = wait(&mut run, false, false);
        picture(main, &format!("icons-{theme}"));

        let label = center(&cells(&icons), "ColorLabel(0)");
        click_at(&mut run, label);
        wait_current(&mut run, "Some(ColorLabel(0))");
        move_to(&mut run, FILES);
        wait(&mut run, false, false);
        picture(main, &format!("icons-label-open-{theme}"));

        let drive = center(&cells(&icons), "Drive(0)");
        enter(&mut run, drive);
        wait(&mut run, false, true);
        picture(main, &format!("names-{theme}"));
        run.hook("key:Alt+Left");
        wait_current(&mut run, "None");
        click_toggle(&mut run);
        wait(&mut run, true, false);
    }

    run.hook("settings:set:ShowFavoritesTree=true");
    let until = Instant::now() + Duration::from_secs(10);
    let favorite = loop {
        // Only a favorite with folders inside it can be expanded.
        let group = client.item("Favorites").unwrap();
        if let Ok(favorite) = group.expandable_child(&client) {
            break favorite;
        }
        assert!(Instant::now() < until, "no favorite can be expanded");
        sleep(Duration::from_millis(50));
    };
    favorite.expand(true).unwrap();
    picture(main, "tree-dark");
    run.hook("theme:set:light");
    picture(main, "tree-light");
    drop(client);
    run.close();
}

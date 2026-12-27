//! The card on which a user picks an icon for folders and drives, in a real Dev
//! window parked off the screen. Mouse messages go to that window only.
#![cfg(not(feature = "release"))]
#[allow(dead_code)]
#[path = "../../oriel-ui/src/window/uia/client_test.rs"]
mod client;
#[path = "support/colored_icons.rs"]
mod colored_icons;
#[path = "support/sidebar.rs"]
mod sidebar;
#[path = "support/m99.rs"]
mod support;

use client::{Client, Item};
use colored_icons::*;
use oriel_core::json::{self, json, Value};
use sidebar::*;
use std::{
    fs,
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, Instant},
};
use support::{count, Fixture, Run};
use windows::Win32::UI::Accessibility::*;

/// Where some presets and colors are on the card, counted from 0.
const BRIEFCASE: usize = 8;
const GAMEPAD: usize = 40;
const RED: usize = 1;
const BLUE: usize = 5;

const EMOJI_PAGE: usize = 1;
const FILES_PAGE: usize = 2;

/// A copy of what is on the card: every field of `icon_picker_state`.
fn card(run: &mut Run) -> Value {
    run.event("picker:state", "icon_picker_state")
}

fn is_open(run: &mut Run) -> bool {
    card(run)["open"] == "true"
}

/// Clicks and keys take effect a moment after they were sent.
#[track_caller]
fn wait_for_card(run: &mut Run, wanted: &[(&str, &str)]) -> Value {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let shown = card(run);
        if wanted.iter().all(|(field, value)| shown[*field] == *value) {
            return shown;
        }
        assert!(Instant::now() < until, "{shown}, not {wanted:?}");
        sleep(Duration::from_millis(30));
    }
}

#[track_caller]
fn open_card(run: &mut Run, places: &[&Path]) {
    let paths: Vec<String> = places.iter().map(|p| p.display().to_string()).collect();
    run.hook(&format!("picker:open|{}", paths.join("|")));
    wait_for_card(run, &[("open", "true")]);
}

fn click(run: &mut Run, target: &str) {
    run.hook(&format!("picker:click:{target}"));
}

/// Clicks something that changes the icon, and waits until that is saved.
#[track_caller]
fn click_and_save(run: &mut Run, target: &str) {
    let saved = run.event(&format!("picker:click:{target}"), "folder_icons_write");
    assert_eq!(saved["error"], "", "{target}");
}

/// The icon in the user's file, or null.
fn saved_icon(fixture: &Fixture, place: &Path) -> Value {
    let Ok(file) = fs::read(fixture.paths.folder_icons()) else {
        return Value::Null;
    };
    let file: Value = json::from_slice(&file).unwrap();
    let place = place.display().to_string();
    let icons = file["Icons"].as_object().unwrap();
    let own = icons
        .iter()
        .find(|(path, _)| path.eq_ignore_ascii_case(&place));
    own.map_or(Value::Null, |(_, icon)| icon.clone())
}

fn close_with_escape(run: &mut Run) {
    run.hook("key:Esc");
    wait_for_card(run, &[("open", "false")]);
}

/// Finds an element of the card once a screen reader can see it.
#[track_caller]
fn find(client: &Client, kind: UIA_CONTROLTYPE_ID, name: &str) -> Item {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        match client.find(&client.root(), kind, Some(name)) {
            Ok(item) => return item,
            Err(error) => assert!(Instant::now() < until, "{name}: {error}"),
        }
        sleep(Duration::from_millis(30));
    }
}

#[test]
fn the_menus_of_folders_and_drives_open_the_card() {
    let fixture = Fixture::new();
    let pair = new_folder(&fixture.folder, "pair");
    new_folder(&pair, "first");
    new_folder(&pair, "second");
    let (mut run, client) = launch_parked(&fixture);

    pick_in_file_menu(&mut run, "pair", "ChangeIcon");
    wait_for_card(&mut run, &[("open", "true"), ("title", "pair")]);
    close_with_escape(&mut run);

    // A file keeps the icon of its kind, also if folders are chosen with it.
    pick_in_file_menu(&mut run, "sample.txt", "ChangeIcon");
    assert!(!is_open(&mut run));
    run.hook("key:Ctrl+A");
    pick_in_file_menu(&mut run, "pair", "ChangeIcon");
    assert!(!is_open(&mut run));

    go_to(&mut run, &pair);
    run.hook("key:Ctrl+A");
    pick_in_file_menu(&mut run, "second", "ChangeIcon");
    wait_for_card(&mut run, &[("open", "true"), ("title", "2 items")]);
    close_with_escape(&mut run);

    pick_in_menu(&mut run, "Drive(0)", "ChangeIcon");
    wait_for_card(&mut run, &[("open", "true"), ("page", "Presets")]);
    drop(client);
    run.close();
}

#[test]
fn a_click_gives_all_chosen_folders_the_icon_at_once() {
    let fixture = Fixture::new();
    let first = new_folder(&fixture.folder, "first");
    let second = new_folder(&fixture.folder, "second");
    let (mut run, client) = launch_parked(&fixture);
    let both = |icon: Value| {
        for folder in [&first, &second] {
            assert_eq!(saved_icon(&fixture, folder), icon, "{}", folder.display());
        }
    };

    open_card(&mut run, &[&first, &second]);
    let shown = card(&mut run);
    assert_eq!(
        (&shown["cells"], &shown["chosen"]),
        (&json!("72"), &json!("None"))
    );
    assert_eq!(shown["changed"], "false");
    click_and_save(&mut run, &format!("cell,{BRIEFCASE}"));
    both(json!({ "Preset": "briefcase" }));
    wait_for_card(&mut run, &[("changed", "true"), ("chosen", "Some(8)")]);

    // The color goes to the icon they have, and to the next one as well.
    click_and_save(&mut run, &format!("color,{BLUE}"));
    both(json!({ "Preset": "briefcase", "Color": "Blue" }));
    click_and_save(&mut run, &format!("cell,{GAMEPAD}"));
    both(json!({ "Preset": "gamepad", "Color": "Blue" }));

    click(&mut run, &format!("page,{EMOJI_PAGE}"));
    let shown = wait_for_card(&mut run, &[("page", "Emoji"), ("cells", "128")]);
    assert_eq!(shown["chosen"], "None");
    click_and_save(&mut run, "cell,0");
    both(json!({ "Emoji": "\u{1f4c1}" }));
    wait_for_card(&mut run, &[("chosen", "Some(0)")]);
    let typed = run.event("picker:type:a \u{1fabf}", "folder_icons_write");
    assert_eq!(typed["error"], "");
    both(json!({ "Emoji": "\u{1fabf}" }));
    wait_for_card(&mut run, &[("chosen", "None"), ("changed", "true")]);

    // Only one of them is another now, so the card shows no icon as chosen.
    set_icon(&mut run, "emoji:\u{1f4c1}", &first);
    wait_for_card(&mut run, &[("chosen", "None"), ("changed", "true")]);
    click_and_save(&mut run, "usual");
    both(Value::Null);
    let shown = wait_for_card(&mut run, &[("changed", "false")]);
    assert_eq!(shown["open"], "true", "only the user closes the card");
    drop(client);
    run.close();
}

#[test]
fn the_card_opens_where_the_current_icon_is() {
    let fixture = Fixture::new();
    let folder = new_folder(&fixture.folder, "folder");
    let (mut run, client) = launch_parked(&fixture);
    let last_emoji = "\u{1f5d1}\u{fe0f}";
    for (icon, page, color, chosen) in [
        ("preset:gamepad,Red", "Presets", "Red", "Some(40)"),
        (&format!("emoji:{last_emoji}"), "Emoji", "None", "Some(127)"),
        (&image(&fixture, LIME), "Files", "None", "None"),
    ] {
        set_icon(&mut run, icon, &folder);
        open_card(&mut run, &[&folder]);
        let place = [("page", page), ("color", color), ("chosen", chosen)];
        let shown = wait_for_card(&mut run, &place);
        let is_scrolled = shown["scroll"] != "0.0";
        assert_eq!(is_scrolled, page == "Emoji", "{shown}");
        close_with_escape(&mut run);
    }
    drop(client);
    run.close();
}

#[test]
fn icons_come_from_windows_and_from_a_file_of_the_user() {
    let fixture = Fixture::new();
    let folder = new_folder(&fixture.folder, "folder");
    let (mut run, client) = launch_parked(&fixture);
    let main = run.hwnd();
    open_card(&mut run, &[&folder]);

    click(&mut run, &format!("page,{FILES_PAGE}"));
    let until = Instant::now() + Duration::from_secs(20);
    while card(&mut run)["cells"]
        .as_str()
        .unwrap()
        .parse::<usize>()
        .unwrap()
        < 300
    {
        assert!(Instant::now() < until, "{}", card(&mut run));
        sleep(Duration::from_millis(50));
    }
    click_and_save(&mut run, "cell,3");
    assert!(saved_icon(&fixture, &folder)["Image"].is_string());
    wait_for_card(&mut run, &[("chosen", "Some(3)"), ("changed", "true")]);

    // There is nothing to choose from in a file with a single icon.
    let single = fixture.paths.data.join("single.ico");
    fs::write(&single, ico(MAGENTA)).unwrap();
    let step = format!("picker:file:{}", single.display());
    let saved = run.event(&step, "folder_icons_write");
    assert_eq!(saved["error"], "");
    wait_for_card(&mut run, &[("chosen", "Some(0)"), ("error", "")]);
    // On the card, in the list behind it, and in the first cell.
    wait_for(main, MAGENTA, [40, 24]);

    let empty = fixture.paths.data.join("empty.ico");
    fs::write(&empty, "no icon").unwrap();
    run.hook(&format!("picker:file:{}", empty.display()));
    wait_for_card(&mut run, &[("error", "This file has no icon")]);
    close_with_escape(&mut run);
    wait_for(main, MAGENTA, [16]);

    // The card tells why an icon was not saved, and keeps the one before.
    open_card(&mut run, &[&folder]);
    let before = saved_icon(&fixture, &folder);
    let lost = fixture.paths.data.join("lost.ico");
    fs::write(&lost, ico(CYAN)).unwrap();
    run.event(
        &format!("picker:file:{}", lost.display()),
        "folder_icons_write",
    );
    wait_for(main, CYAN, [40, 24]);
    fs::remove_file(&lost).unwrap();
    let failed = run.event("picker:click:cell,0", "folder_icons_write");
    assert_ne!(failed["error"], "");
    let shown = wait_for_card(&mut run, &[("changed", "true"), ("chosen", "Some(0)")]);
    let error = shown["error"].as_str().unwrap();
    assert!(error.starts_with("The icon was not saved: "), "{error}");
    assert_ne!(saved_icon(&fixture, &folder), before);
    drop(client);
    run.close();
}

#[test]
fn the_keyboard_reaches_everything_on_the_card() {
    let fixture = Fixture::new();
    let folder = new_folder(&fixture.folder, "folder");
    let (mut run, client) = launch_parked(&fixture);
    open_card(&mut run, &[&folder]);
    let first = wait_for_card(&mut run, &[("focus", "Cell(0)")]);
    assert_eq!(
        first["shows_focus"], "false",
        "nobody has used the keyboard"
    );
    let list_behind = |run: &mut Run| run.event("group:state", "group_state")["data"].clone();
    let list_before = list_behind(&mut run);

    let press = |run: &mut Run, key: &str, focus: &str| {
        run.hook(&format!("key:{key}"));
        wait_for_card(run, &[("focus", focus), ("shows_focus", "true")]);
    };
    press(&mut run, "Down", "Cell(8)");
    let saved = run.event("key:Enter", "folder_icons_write");
    assert_eq!(saved["error"], "");
    assert_eq!(
        saved_icon(&fixture, &folder),
        json!({ "Preset": "briefcase" })
    );
    wait_for_card(&mut run, &[("changed", "true")]);

    press(&mut run, "Tab", "Usual");
    press(&mut run, "Tab", "Close");
    press(&mut run, "Tab", "Page(Presets)");
    press(&mut run, "Tab", "Color(0)");
    press(&mut run, "Right", "Color(1)");
    run.event("key:Space", "folder_icons_write");
    let red = json!({ "Preset": "briefcase", "Color": "Red" });
    assert_eq!(saved_icon(&fixture, &folder), red);
    press(&mut run, "Shift+Tab", "Page(Presets)");
    press(&mut run, "Right", "Page(Emoji)");
    press(&mut run, "Down", "EmojiBox");
    press(&mut run, "Down", "Cell(0)");
    press(&mut run, "End", "Cell(127)");
    assert_ne!(card(&mut run)["scroll"], "0.0");

    // The list and the commands of the window wait until the card is closed.
    assert_eq!(list_behind(&mut run), list_before);
    let commands = |events: &[Value]| count(events, "shortcut_dispatch");
    let before = commands(&run.events());
    for shortcut in ["Ctrl+T", "Ctrl+F", "Ctrl+Shift+P", "F1", "F5"] {
        run.hook(&format!("key:{shortcut}"));
    }
    let shown = card(&mut run);
    assert_eq!(
        (&shown["open"], &shown["focus"]),
        (&json!("true"), &json!("Cell(127)"))
    );
    assert_eq!(commands(&run.events()), before);
    close_with_escape(&mut run);
    run.hook("key:Down");
    assert_ne!(list_behind(&mut run), list_before);
    run.hook("key:F5");
    run.wait(|events| commands(events) > before);
    drop(client);
    run.close();
}

#[test]
fn the_mouse_scrolls_and_closes_the_card() {
    let fixture = Fixture::new();
    let folder = new_folder(&fixture.folder, "folder");
    let (mut run, client) = launch_parked(&fixture);
    open_card(&mut run, &[&folder]);
    click(&mut run, &format!("page,{EMOJI_PAGE}"));
    wait_for_card(&mut run, &[("page", "Emoji"), ("scroll", "0.0")]);
    run.hook("picker:wheel:-1");
    let scrolled = wait_for_card(&mut run, &[("scroll", "84.0")]);
    assert_eq!(scrolled["chosen"], "None");
    run.hook("picker:wheel:1");
    wait_for_card(&mut run, &[("scroll", "0.0")]);

    for way_out in ["close", "outside"] {
        click(&mut run, way_out);
        wait_for_card(&mut run, &[("open", "false")]);
        open_card(&mut run, &[&folder]);
    }
    assert_eq!(saved_icon(&fixture, &folder), Value::Null);
    drop(client);
    run.close();
}

#[test]
fn a_screen_reader_can_use_the_card() {
    let fixture = Fixture::new();
    let folder = new_folder(&fixture.folder, "folder");
    let (mut run, client) = launch_parked(&fixture);
    open_card(&mut run, &[&folder]);

    find(&client, UIA_WindowControlTypeId, "Change icon\u{2026}");
    let gamepad = find(&client, UIA_ListItemControlTypeId, "Game controller");
    assert!(!gamepad.selected().unwrap());
    let before = count(&run.events(), "folder_icons_write");
    gamepad.invoke().unwrap();
    run.wait(|events| count(events, "folder_icons_write") > before);
    assert_eq!(
        saved_icon(&fixture, &folder),
        json!({ "Preset": "gamepad" })
    );
    wait_for_card(&mut run, &[("chosen", "Some(40)")]);
    let gamepad = find(&client, UIA_ListItemControlTypeId, "Game controller");
    assert!(gamepad.selected().unwrap());

    let red = find(&client, UIA_ListItemControlTypeId, "Red");
    assert!(!red.selected().unwrap());
    let emoji = find(&client, UIA_TabItemControlTypeId, "Emoji");
    emoji.invoke().unwrap();
    wait_for_card(&mut run, &[("page", "Emoji")]);
    find(&client, UIA_ListItemControlTypeId, "\u{1f4c1}");
    find(&client, UIA_ButtonControlTypeId, "Restore default");

    let close = find(&client, UIA_ButtonControlTypeId, "Close");
    close.invoke().unwrap();
    wait_for_card(&mut run, &[("open", "false")]);
    let card = client.find(&client.root(), UIA_WindowControlTypeId, None);
    assert!(card.is_err(), "nothing is left of the card");
    drop(client);
    run.close();
}

#[test]
#[ignore = "interactive desktop and ORIEL_ICON_PICKER_PNG_DIR required"]
fn icon_picker_png() {
    let dir = PathBuf::from(std::env::var_os("ORIEL_ICON_PICKER_PNG_DIR").unwrap());
    fs::create_dir_all(&dir).unwrap();
    let fixture = Fixture::new();
    let games = new_folder(&fixture.folder, "Games");
    let other = new_folder(&fixture.folder, "Music");
    let (mut run, client) = launch_parked(&fixture);
    let main = run.hwnd();
    let picture = |name: &str| {
        sleep(Duration::from_millis(700));
        capture(main, &dir.join(format!("{name}.png")));
    };
    for theme in ["light", "dark"] {
        run.hook(&format!("theme:set:{theme}"));
        set_icon(&mut run, "usual", &games);
        open_card(&mut run, &[&games]);
        picture(&format!("usual-{theme}"));
        click_and_save(&mut run, &format!("cell,{GAMEPAD}"));
        click_and_save(&mut run, &format!("color,{RED}"));
        picture(&format!("presets-{theme}"));
        run.hook("key:Up");
        picture(&format!("keyboard-{theme}"));
        click(&mut run, &format!("page,{EMOJI_PAGE}"));
        picture(&format!("emoji-{theme}"));
        click_and_save(&mut run, "cell,40");
        picture(&format!("emoji-chosen-{theme}"));
        click(&mut run, &format!("page,{FILES_PAGE}"));
        sleep(Duration::from_secs(3));
        click_and_save(&mut run, "cell,5");
        picture(&format!("files-{theme}"));
        let empty = fixture.paths.data.join("empty.ico");
        fs::write(&empty, "no icon").unwrap();
        run.hook(&format!("picker:file:{}", empty.display()));
        picture(&format!("error-{theme}"));
        close_with_escape(&mut run);
        open_card(&mut run, &[&games, &other]);
        picture(&format!("two-{theme}"));
        resize(main, 520, 420);
        picture(&format!("small-{theme}"));
        close_with_escape(&mut run);
        resize(main, 1100, 900);
    }
    drop(client);
    run.close();
}

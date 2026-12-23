//! M9.12: isolated Dev process, posted hooks only. Launches are always recorded.
#![cfg(not(feature = "release"))]
#[path = "support/m99.rs"]
mod support;
use oriel_core::json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};
use support::*;

// addr:suggest focuses the native EDIT. Another test taking focus posts
// WM_EDIT_BLUR and closes the popup before its owner can inspect or pick a row.
// Include window creation. Tests without an address EDIT can still run together.
static ADDRESS_FOCUS: std::sync::RwLock<()> = std::sync::RwLock::new(());

fn state(run: &mut Run) -> Value {
    object(&run.event("nav:popup-state", "nav_popup_state"), "data")
}

static RUN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn start(f: &Fixture, folder: &std::path::Path) -> Run {
    let serial = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let scope = format!("m912-{:x}-{serial:x}", std::process::id());
    assert!(oriel_core::identity::valid_scope(&scope));
    let output = f.root.join(format!("nav-{serial}.jsonl"));
    let child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
        .env("LOCALAPPDATA", &f.root)
        .env("USERPROFILE", &f.root)
        .env("ORIEL_INSTANCE_SCOPE", &scope)
        .env("ORIEL_INDEX_ROOTS", &f.folder)
        .env("ORIEL_NO_ONBOARDING", "1")
        .env("ORIEL_LAUNCH_DRY_RUN", "1")
        .arg(folder)
        .arg("--out")
        .arg(&output)
        .args(["--exit-after-ms", "90000"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut run = Run {
        child,
        output,
        paths: f.paths.clone(),
    };
    run.wait(|e| count(e, "first_frame") > 0 && count(e, "edit_ready") > 0);
    run
}
fn local(path: &std::path::Path) -> std::path::PathBuf {
    fs::canonicalize(path)
        .unwrap()
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .into()
}
fn event_path(value: &Value) -> &Path {
    Path::new(value.as_str().expect("expected a path in Dev event"))
}
fn wait_path(run: &mut Run, path: &std::path::Path) {
    run.wait(|e| {
        e.iter()
            .rev()
            .find(|e| e["event"] == "nav_location")
            .is_some_and(|e| e["path"].as_str().map(Path::new) == Some(path))
    });
}
fn open_crumb(run: &mut Run, path: &Path, parent: &Path) {
    let segments = oriel_ui::pane::breadcrumb::segments(path);
    let index = segments.iter().position(|s| s.path == parent).unwrap();
    // nav_location announces navigation before paint updates AddressBar.
    // A compact layout may hide the parent but still supports its segment index.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);
    loop {
        let layout = run.event("nav:address-state", "nav_address_state");
        if number(&layout, "segments") == segments.len() as f64 && number(&layout, "pieces") > 0. {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "address layout for {path:?}: {layout}"
        );
    }
    run.event(&format!("crumb:menu:{index}"), "nav_popup");
}
fn suggestion(run: &mut Run, text: &str) -> Value {
    run.event(&format!("addr:suggest:{text}"), "nav_suggest");
    state(run)
}
#[test]
fn home_back_returns_to_current_folder_before_older_history() {
    let _focus = ADDRESS_FOCUS.read().unwrap_or_else(|e| e.into_inner());
    let f = Fixture::new();
    let folder = local(&f.folder);
    let child = folder.join("child");
    fs::create_dir(&child).unwrap();
    let mut run = start(&f, &folder);
    run.hook(&format!("nav:go:{}", child.display()));
    wait_path(&mut run, &child);
    run.event("addr:submit:::home::", "special_enter");
    run.hook("nav:history:back");
    let s = state(&mut run);
    assert_eq!(event_path(&s["rows"][2]["path"]), child);
    assert_eq!(event_path(&s["rows"][3]["path"]), folder);
    run.hook("nav:popup-close");
    run.event("key:Alt+Left", "special_leave");
    let current = run.event("tab:state", "tab_state");
    assert_eq!(current["headers"], "child");
    run.hook("key:Alt+Left");
    wait_path(&mut run, &folder);
    run.close();
}

/// BUG-061: the side button, right after opening something that still loads.
#[test]
fn side_button_back_while_loading_keeps_the_shown_folder() {
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{PostMessageW, WM_XBUTTONDOWN, WM_XBUTTONUP},
    };
    let _focus = ADDRESS_FOCUS.write().unwrap_or_else(|e| e.into_inner());
    let f = Fixture::new();
    let folder = local(&f.folder);
    let child = folder.join("child");
    fs::create_dir(&child).unwrap();
    let mut run = start(&f, &folder);
    wait_path(&mut run, &folder);
    let back = |run: &Run| {
        // SAFETY: the side button's own messages, posted to the test's child window.
        unsafe {
            for (msg, down) in [(WM_XBUTTONDOWN, 0x40), (WM_XBUTTONUP, 0)] {
                PostMessageW(run.hwnd(), msg, WPARAM(1 << 16 | down), LPARAM(0)).unwrap();
            }
        }
    };
    let locations = |run: &Run| count(&run.events(), "nav_location");
    // A server that does not exist: the request is still open when Back arrives.
    for (round, shown) in [&folder, &child].into_iter().enumerate() {
        if round == 1 {
            run.hook(&format!("addr:submit:{}", child.display()));
            wait_path(&mut run, &child);
        }
        let before = locations(&run);
        run.hook(&format!(
            r"addr:submit:\\oriel-nonexistent-061-{round}.invalid\share\x"
        ));
        back(&run);
        run.wait(|e| count(e, "nav_load_cancelled") == round + 1);
        // The late answer of the server must not open its error page either.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert_eq!(locations(&run), before);
        wait_path(&mut run, shown);
    }
    // Once nothing loads, the same button goes back in the history.
    back(&run);
    wait_path(&mut run, &folder);
    run.close();
}

#[test]
fn main_close_to_tray_reopens_on_home_with_optional_background_tabs() {
    let _focus = ADDRESS_FOCUS.read().unwrap_or_else(|e| e.into_inner());
    for keep in [false, true] {
        let f = Fixture::new();
        let mut prefs: Value =
            oriel_core::json::from_slice(&fs::read(f.paths.settings()).unwrap()).unwrap();
        prefs["MinimizeToTray"] = true.into();
        prefs["Tab1StartupBehavior"] = i32::from(keep).into();
        fs::write(f.paths.settings(), prefs.to_string()).unwrap();
        let mut run = start(&f, &local(&f.folder));
        run.wait(|e| count(e, "tray_icon") > 0);
        run.hook("key:Ctrl+T");
        run.wait(|e| count(e, "tab_new") > 0);
        run.hook("key:Ctrl+Shift+Tab");
        run.wait(|e| count(e, "tab_switch") > 0);
        run.event("tray:close-last", "close_to_tray");
        run.event("tray:show", "tray_show");
        let tabs = run.event("tab:state", "tab_state");
        assert_eq!(tabs["headers"], if keep { "folder|Home" } else { "Home" });
        assert_eq!(tabs["active"], if keep { "1" } else { "0" });
        run.close();
        let saved: Value =
            oriel_core::json::from_slice(&fs::read(f.paths.settings()).unwrap()).unwrap();
        let tabs = saved["TabsJson"].as_array().unwrap();
        assert_eq!(tabs.len(), if keep { 2 } else { 1 });
        assert_eq!(
            tabs[saved["ActiveTabIndex"].as_u64().unwrap() as usize]["kind"],
            "home"
        );
        if keep {
            assert_eq!(event_path(&tabs[0]["path"]), local(&f.folder));
        } else {
            assert!(saved.get("lastFolder").is_none());
        }
    }
}

#[test]
fn history_jump_preserves_forward_copy_folder_and_commands_are_dry_run() {
    let _focus = ADDRESS_FOCUS.read().unwrap_or_else(|e| e.into_inner());
    let f = Fixture::new();
    let folder = std::path::PathBuf::from(
        fs::canonicalize(&f.folder)
            .unwrap()
            .to_string_lossy()
            .trim_start_matches(r"\\?\"),
    );
    let mut folders = vec![folder.clone()];
    for name in ["one", "two", "three"] {
        let path = folder.join(name);
        fs::create_dir(&path).unwrap();
        folders.push(path);
    }
    let mut run = start(&f, &folder);
    for folder in &folders[1..] {
        run.hook(&format!("nav:go:{}", folder.display()));
        wait_path(&mut run, folder);
    }
    run.hook("nav:history:back");
    let s = state(&mut run);
    assert_eq!(s["open"], true);
    assert_eq!(s["kind"], "HistoryBack");
    assert_eq!(s["current"], 3);
    assert_eq!(event_path(&s["rows"][0]["path"]), folders[3]);
    assert_eq!(s["rows"][0]["enabled"], false);
    assert_eq!(event_path(&s["rows"][2]["path"]), folders[2]);
    assert_eq!(event_path(&s["rows"][3]["path"]), folders[1]);
    run.wait(|e| count(e, "nav_popup") > 0);
    run.hook("nav:popup-pick:2");
    wait_path(&mut run, &folders[2]);
    run.hook("nav:history:fwd");
    let s = state(&mut run);
    assert_eq!(s["current"], 2);
    assert_eq!(event_path(&s["rows"][2]["path"]), folders[3]);
    run.hook("nav:popup-close");
    let copied = run.event("nav:copy-path", "pane_path_copied");
    assert_eq!(event_path(&copied["path"]), folders[2]);
    assert_eq!(copied["toast"], "Path copied to clipboard");
    let launched = run.event("addr:submit:cmd", "address_command");
    assert_eq!(launched["file"], "cmd.exe");
    assert_eq!(event_path(&launched["cwd"]), folders[2]);
    assert_eq!(launched["dry_run"], "true");
    // A real folder named like a command retains the existing path semantics.
    let cmd_folder = folders[2].join("cmd");
    fs::create_dir(&cmd_folder).unwrap();
    let launches = count(&run.events(), "address_command");
    run.hook("addr:submit:cmd");
    wait_path(&mut run, &cmd_folder);
    assert_eq!(count(&run.events(), "address_command"), launches);
    run.close();
}

#[test]
fn crumb_order_includes_hidden_marks_child_and_suggestions_follow_edit_keys() {
    use windows::{
        core::HSTRING,
        Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN},
    };
    let f = Fixture::new();
    let root = local(&f.folder);
    let a = root.join("a");
    fs::create_dir(&a).unwrap();
    for name in ["b", "c", "d", ".hidden"] {
        fs::create_dir(a.join(name)).unwrap();
    }
    // SAFETY: only this test's own hidden fixture directory is modified.
    unsafe {
        SetFileAttributesW(
            &HSTRING::from(a.join(".hidden").as_os_str()),
            FILE_ATTRIBUTE_HIDDEN,
        )
        .unwrap();
    }
    let _focus = ADDRESS_FOCUS.write().unwrap_or_else(|e| e.into_inner());
    let mut run = start(&f, &a.join("b"));
    wait_path(&mut run, &a.join("b"));
    open_crumb(&mut run, &a.join("b"), &a);
    let s = state(&mut run);
    assert_eq!(s["kind"], "Crumb");
    let rows = s["rows"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| r["label"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [".hidden", "b", "c", "d"]
    );
    assert_eq!(rows[1]["checked"], true);
    run.hook("nav:popup-pick:2");
    wait_path(&mut run, &a.join("c"));
    let input = format!("{}\\", a.display());
    let s = suggestion(&mut run, &input);
    assert_eq!(s["rows"].as_array().unwrap().len(), 3);
    assert_eq!(event_path(&s["rows"][0]["path"]), a.join("b"));
    run.hook("key:Esc");
    run.hook("key:Esc");
    run.hook(&format!("nav:go:{}", a.join("b").display()));
    wait_path(&mut run, &a.join("b"));
    // Reuse the same owner routing in tiled and floating workspace address bars.
    for mode in [1, 2] {
        run.event(&format!("multi:mode:{mode}"), "multi_state");
        if mode == 1 {
            run.event("multi:toggle", "multi_state");
        }
        run.event("multi:pane:1", "multi_state");
        run.hook(&format!("nav:go:{}", a.join("c").display()));
        wait_path(&mut run, &a.join("c"));
        let s = suggestion(&mut run, &input);
        assert_eq!(s["rows"].as_array().unwrap().len(), 3);
        run.hook("nav:popup-pick:2");
        wait_path(&mut run, &a.join("d"));
        let panes = run.event("multi:state", "multi_state");
        assert_eq!(event_path(&panes["pane_0_path"]), a.join("b"));
        assert_eq!(event_path(&panes["pane_1_path"]), a.join("d"));
        run.event("multi:pane:0", "multi_state");
        open_crumb(&mut run, &a.join("b"), &a);
        let s = state(&mut run);
        assert_eq!(s["rows"][1]["checked"], true);
        run.hook("nav:popup-pick:2");
        wait_path(&mut run, &a.join("c"));
        let panes = run.event("multi:state", "multi_state");
        assert_eq!(event_path(&panes["pane_1_path"]), a.join("d"));
        run.hook(&format!("nav:go:{}", a.join("b").display()));
        wait_path(&mut run, &a.join("b"));
    }
    let prefix = format!("{}\\c", a.display());
    let s = suggestion(&mut run, &prefix);
    assert_eq!(s["rows"].as_array().unwrap().len(), 1);
    run.hook("key:Down");
    assert_eq!(
        event_path(&run.event("edit:state", "shortcut_edit_state")["text"]),
        a.join("c")
    );
    run.hook("key:Esc");
    assert_eq!(state(&mut run)["open"], false);
    assert_eq!(
        run.event("edit:state", "shortcut_edit_state")["text"],
        prefix
    );
    run.hook("key:Esc");
    assert_eq!(
        run.event("edit:state", "shortcut_edit_state")["focus"],
        "content"
    );
    suggestion(&mut run, &input);
    let navigations = count(&run.events(), "nav_location");
    run.hook("key:Tab");
    assert_eq!(
        event_path(&run.event("edit:state", "shortcut_edit_state")["text"]),
        a.join("b")
    );
    assert_eq!(count(&run.events(), "nav_location"), navigations);
    assert_eq!(state(&mut run)["open"], false);
    run.hook("key:Enter");
    wait_path(&mut run, &a.join("b"));
    let s = suggestion(&mut run, "");
    assert!(s["rows"].as_array().unwrap().len() <= 15);
    assert_eq!(event_path(&s["rows"][0]["path"]), a.join("b"));
    run.close();
}

#[test]
fn archive_index_supplies_crumbs_and_suggestions_without_local_directory_probes() {
    let f = Fixture::new();
    let root = local(&f.folder);
    let file = root.join("nav.zip");
    let mut zip = oriel_archive::ZipWriter::new(fs::File::create(&file).unwrap());
    for name in ["parent/alpha", "parent/zulu"] {
        zip.directory(name, (0, 0)).unwrap();
    }
    zip.finish().unwrap();
    let target = format!("archive://{}/parent/alpha", file.display());
    let _focus = ADDRESS_FOCUS.write().unwrap_or_else(|e| e.into_inner());
    let mut run = start(&f, &root);
    // Review regression: a command candidate that resolves to an existing ZIP
    // must retain navigate_input's pending/address resolution path.
    run.hook("addr:submit:nav.zip");
    wait_path(
        &mut run,
        std::path::Path::new(&format!("archive://{}", file.display())),
    );
    run.hook(&format!("addr:submit:{target}"));
    wait_path(&mut run, std::path::Path::new(&target));
    let parent = format!("archive://{}/parent", file.display());
    open_crumb(&mut run, Path::new(&target), Path::new(&parent));
    let s = state(&mut run);
    assert_eq!(s["rows"].as_array().unwrap().len(), 2);
    assert_eq!(s["rows"][0]["checked"], true);
    assert_eq!(s["rows"][1]["label"], "zulu");
    run.hook("nav:popup-pick:1");
    let destination = format!("{parent}/zulu");
    wait_path(&mut run, std::path::Path::new(&destination));
    run.event("nav:history:back", "nav_popup");
    let history = state(&mut run);
    assert_eq!(history["rows"][0]["label"], "zulu");
    assert_eq!(history["rows"][2]["label"], "alpha");
    assert_eq!(history["rows"][3]["label"], "nav.zip");
    run.hook("nav:popup-close");
    let s = suggestion(&mut run, &format!("{parent}/"));
    assert_eq!(s["rows"].as_array().unwrap().len(), 2);
    assert!(run
        .events()
        .iter()
        .any(|e| e["event"] == "nav_list" && e["source"] == "archive"));
    run.close();
}

fn group_state(run: &mut Run) -> Value {
    object(&run.event("group:state", "group_state"), "data")
}
fn expected_type_groups(s: &Value) {
    let groups = s["groups"].as_array().unwrap();
    assert_eq!(
        groups
            .iter()
            .map(|g| g["label"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [".PNG", ".TXT", "Folder", "Unknown"]
    );
    assert_eq!(
        groups
            .iter()
            .map(|g| g["count"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [1, 2, 1, 1]
    );
}
#[test]
fn grouped_list_icons_broadcast_collapse_and_restart_persist_the_shared_preference() {
    let _focus = ADDRESS_FOCUS.read().unwrap_or_else(|e| e.into_inner());
    let f = Fixture::new();
    let root = local(&f.folder);
    fs::write(root.join("other.txt"), b"text").unwrap();
    fs::write(root.join("photo.png"), b"image").unwrap();
    fs::write(root.join("README"), b"unknown").unwrap();
    fs::create_dir(root.join("dir")).unwrap();
    let mut run = start(&f, &root);
    run.event("multi:view:0:list", "view_switched");
    run.event("group:set:Type", "group_set");
    expected_type_groups(&group_state(&mut run));
    run.event("multi:mode:1", "multi_state");
    run.event("multi:toggle", "multi_state");
    run.event("multi:pane:1", "multi_state");
    // The second pane opens on Home; take it to the same folder in List view.
    run.hook(&format!("nav:go:{}", root.display()));
    run.wait(|e| {
        e.iter()
            .filter(|e| {
                e["event"] == "nav_location"
                    && e["path"].as_str().map(Path::new) == Some(root.as_ref())
            })
            .count()
            >= 2
    });
    // No event when the pane already opened in List (last folder view).
    run.hook("multi:view:1:list");
    expected_type_groups(&group_state(&mut run));
    run.event("group:set:Name", "group_set");
    run.event("multi:pane:0", "multi_state");
    assert_eq!(group_state(&mut run)["mode"], "Name");
    run.event("group:set:Type", "group_set");
    run.event("multi:pane:1", "multi_state");
    expected_type_groups(&group_state(&mut run));
    // Collapse PNG, then move from Home across the TXT block into Folder.
    let s = object(&run.event("group:toggle:0", "group_state"), "data");
    assert_eq!(s["groups"][0]["collapsed"], true);
    assert_eq!(s["total"], 4);
    run.hook("key:Home");
    run.hook("key:Down");
    run.hook("key:Down");
    assert_eq!(group_state(&mut run)["focused_name"], "dir");
    run.hook("key:Ctrl+A");
    assert_eq!(group_state(&mut run)["selection"], 4);
    run.event("multi:view:1:icon", "view_switched");
    run.event("group:set:Type", "group_set");
    expected_type_groups(&group_state(&mut run));
    assert_eq!(group_state(&mut run)["groups"][0]["collapsed"], true);
    run.event("group:toggle:0", "group_state");
    run.hook("key:Home");
    run.event("group:toggle:1", "group_state");
    run.hook("key:Down");
    assert_eq!(group_state(&mut run)["focused_name"], "dir");
    run.close();
    // Same private LOCALAPPDATA, a fresh unique instance scope and log file.
    let mut restarted = start(&f, &root);
    // The restored pane is usually already in List: no view_switched then.
    restarted.hook("multi:view:0:list");
    let s = group_state(&mut restarted);
    assert_eq!(s["mode"], "Type");
    expected_type_groups(&s);
    assert!(s["groups"]
        .as_array()
        .unwrap()
        .iter()
        .all(|g| g["collapsed"] == false));
    restarted.close();
}

#[test]
fn split_histories_are_owned_and_long_breadcrumbs_compact_without_changing_paths() {
    let _focus = ADDRESS_FOCUS.read().unwrap_or_else(|e| e.into_inner());
    let f = Fixture::new();
    let root = local(&f.folder);
    let mut path = root.clone();
    for _ in 0..6 {
        path = path.join("Adobe Acrobat Pro DC 2019");
        fs::create_dir(&path).unwrap();
    }
    let left = path.join("left");
    let right = root.join("right");
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    let mut run = start(&f, &root);
    run.hook(&format!("nav:go:{}", path.display()));
    wait_path(&mut run, &path);
    let compact = run.event("nav:address-state", "nav_address_state");
    assert_eq!(compact["compact"], "true");
    run.event("multi:mode:0", "multi_state");
    run.event("multi:toggle", "multi_state");
    run.event("multi:pane:0", "multi_state");
    run.hook(&format!("nav:go:{}", left.display()));
    wait_path(&mut run, &left);
    run.event("nav:history:back", "nav_popup");
    let left_history = state(&mut run);
    assert_eq!(event_path(&left_history["rows"][0]["path"]), left);
    assert_eq!(event_path(&left_history["rows"][2]["path"]), path);
    run.hook("nav:popup-close");
    run.event("multi:pane:1", "multi_state");
    // Home is not a history entry: give the right pane its own back entry first.
    run.hook(&format!("nav:go:{}", root.display()));
    wait_path(&mut run, &root);
    run.hook(&format!("nav:go:{}", right.display()));
    wait_path(&mut run, &right);
    run.event("nav:history:back", "nav_popup");
    let right_history = state(&mut run);
    assert_eq!(event_path(&right_history["rows"][0]["path"]), right);
    assert!(!right_history["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["path"].as_str().map(Path::new) == Some(left.as_ref())));
    run.hook("nav:popup-close");
    run.event("multi:pane:0", "multi_state");
    // The root crumb lists [Adobe… (current child, checked), right]; picking `right`
    // navigates only the pane that owns this address bar (pane 0).
    let index = oriel_ui::pane::breadcrumb::segments(&left)
        .iter()
        .position(|s| s.path == root)
        .unwrap();
    run.event(&format!("crumb:menu:{index}"), "nav_popup");
    let crumb = state(&mut run);
    assert_eq!(crumb["rows"][0]["checked"], true);
    assert_eq!(event_path(&crumb["rows"][1]["path"]), right);
    run.hook("nav:popup-pick:1");
    run.wait(|e| {
        e.iter()
            .rev()
            .find(|e| e["event"] == "nav_location")
            .is_some_and(|e| {
                e["pane"] == "1" && e["path"].as_str().map(Path::new) == Some(right.as_ref())
            })
    });
    let panes = run.event("multi:state", "multi_state");
    assert_eq!(event_path(&panes["pane_0_path"]), right);
    assert_eq!(event_path(&panes["pane_1_path"]), right);
    // Each pane keeps its own history: pane 0 can go back to `left`.
    run.event("nav:history:back", "nav_popup");
    assert_eq!(event_path(&state(&mut run)["rows"][2]["path"]), left);
    run.close();
}

#[test]
fn dead_unc_queries_are_cache_only_and_state_keeps_answering_without_toast_storm() {
    use std::time::{Duration, Instant};
    let f = Fixture::new();
    let dead = std::path::Path::new(r"\\oriel-nonexistent-912.invalid\share\x");
    let _focus = ADDRESS_FOCUS.write().unwrap_or_else(|e| e.into_inner());
    let mut run = start(&f, dead);
    // edit_ready precedes deferred startup work. Wait for the first GPU frame
    // or software fallback before timing the complete request and state read.
    run.wait(|e| count(e, "first_gpu_frame") > 0 || count(e, "gpu_unavailable") > 0);
    let begin = Instant::now();
    let s = suggestion(&mut run, r"\\oriel-nonexistent-912.invalid\share\x\");
    assert!(begin.elapsed() < Duration::from_secs(1));
    assert_eq!(s["rows"][0]["enabled"], false);
    run.hook("key:Esc");
    run.hook("key:Esc");
    let begin = Instant::now();
    run.event("crumb:menu:0", "nav_popup");
    let s = state(&mut run);
    assert!(begin.elapsed() < Duration::from_secs(1));
    assert_eq!(s["rows"][0]["enabled"], false);
    let events = run.events();
    assert!(events
        .iter()
        .filter(|e| e["event"] == "nav_list")
        .all(|e| e["source"] == "unc" || e["source"] == "cache"));
    assert_eq!(count(&events, "address_command_failed"), 0);
    run.close();
}

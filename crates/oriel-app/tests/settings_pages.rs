//! M9.7: isolated real-process settings pages and feature effects.
#![cfg(not(feature = "release"))]
use oriel_core::{
    identity::CURRENT,
    ipc,
    json::{self, json, Value},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::*,
        System::{DataExchange::COPYDATASTRUCT, Registry::*},
        UI::WindowsAndMessaging::*,
    },
};

struct Run {
    child: Child,
    root: PathBuf,
    output: PathBuf,
    registry_root: String,
    registry_created: bool,
    task_created: bool,
}
impl Run {
    fn start(ops: &str) -> Self {
        Self::with_settings(ops, true)
    }
    fn with_settings(ops: &str, existing: bool) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "m97-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .components()
            .collect::<PathBuf>()
            .join(&name);
        fs::create_dir(&root).unwrap();
        let folder = root.join("folder");
        fs::create_dir(&folder).unwrap();
        fs::create_dir(folder.join("child")).unwrap();
        fs::write(folder.join("sample.txt"), b"settings pages").unwrap();
        fs::write(folder.join("hidden.txt"), b"hidden").unwrap();
        // SAFETY: this fixture's own file only, not a system or user setting.
        unsafe {
            windows::Win32::Storage::FileSystem::SetFileAttributesW(
                &HSTRING::from(folder.join("hidden.txt").as_os_str()),
                windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN,
            )
            .unwrap();
        }
        // A tiny BMP is decoded by the real thumbnail service (no external fixture).
        let mut bmp = vec![0u8; 58];
        bmp[..2].copy_from_slice(b"BM");
        bmp[2..6].copy_from_slice(&58u32.to_le_bytes());
        bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&1u32.to_le_bytes());
        bmp[22..26].copy_from_slice(&1u32.to_le_bytes());
        bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
        bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
        bmp[54..57].copy_from_slice(&[30, 90, 150]);
        fs::write(folder.join("sample.bmp"), bmp).unwrap();
        let data = root.join(CURRENT.data_dir_name);
        fs::create_dir(&data).unwrap();
        let bindings = json!({"version":1,"overrides":[
            {"command":"span.settings.toggle.checkboxes","keys":["Ctrl+Shift+F10"]},
            {"command":"span.settings.toggle.windowPosition","keys":["Ctrl+Shift+F11"]},
            {"command":"span.settings.toggle.copilot","keys":["Ctrl+Shift+F12"]}
        ]})
        .to_string();
        if existing {
            fs::write(data.join("settings.json"), json!({"version":1,"Language":"en","MinimizeToTray":false,"Tab1StartupBehavior":0,"PersistentIndexEnabled":false,"ShowGitIntegration":false,"DefaultPreviewEnabled":false,"UseIsolatedThumbnails":false,"KeyBindingsJson":bindings}).to_string()).unwrap();
        }
        let output = root.join("events.jsonl");
        let registry_root = format!(r"Software\OrielFolderDevTest\{name}");
        let child = spawn(&root, &output, &registry_root, Some(&folder), ops);
        Self {
            child,
            root,
            output,
            registry_root,
            registry_created: false,
            task_created: false,
        }
    }
    fn events(&self) -> Vec<Value> {
        fs::read_to_string(&self.output)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| json::from_str(l).ok())
            .collect()
    }
    fn wait(&mut self, predicate: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let until = Instant::now() + Duration::from_secs(45);
        loop {
            let e = self.events();
            if predicate(&e) {
                return e;
            }
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "Dev exited: {}",
                self.root.display()
            );
            assert!(
                Instant::now() < until,
                "M9.7 timed out: {}; last events: {:?}",
                self.root.display(),
                &e[e.len().saturating_sub(8)..]
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    fn ready(&mut self, page: &str, mains: usize) {
        self.wait(|e| {
            count(e, "window_created") == mains
                && e.iter()
                    .any(|e| e["event"] == "settings_page" && e["page"] == page)
        });
    }
    fn hwnd(&self, no: &str) -> HWND {
        self.events()
            .iter()
            .find(|e| e["event"] == "window_created" && window(e) == no)
            .map(|e| HWND(e["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _))
            .unwrap()
    }
    fn hook(&self, no: &str, op: &str) {
        let forwarded;
        let op = if op.starts_with("settings:") {
            op
        } else {
            forwarded = format!("settings:run:{op}");
            &forwarded
        };
        let bytes = ipc::encode(&op.encode_utf16().collect::<Vec<_>>()).unwrap();
        let data = COPYDATASTRUCT {
            dwData: ipc::COPYDATA_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as _,
        };
        // SAFETY: an isolated child's HWND; WM_COPYDATA copies the owned buffer.
        let result = unsafe {
            SendMessageW(
                self.hwnd(no),
                WM_COPYDATA,
                WPARAM(0),
                LPARAM(&data as *const _ as isize),
            )
        };
        assert_eq!(result.0, 1);
    }
    fn event(&mut self, no: &str, hook: &str, name: &str) -> Value {
        let before = count(&self.events(), name);
        self.hook(no, hook);
        self.wait(|e| count(e, name) > before)
            .into_iter()
            .rev()
            .find(|e| e["event"] == name)
            .unwrap()
    }
    fn state(&mut self) -> Value {
        self.event("1", "settings:ui-state", "settings_ui_state")
    }
    fn feature(&mut self, no: &str) -> Value {
        self.event(no, "settings:feature-state", "settings_feature_state")
    }
    fn set(&mut self, id: &str, value: Value, key: &str) {
        let before = count(&self.events(), "settings_changed");
        self.hook("1", &format!("settings:set-control:{id}={value}"));
        self.wait(|e| {
            count(e, "settings_changed") > before
                && e.iter()
                    .rev()
                    .find(|e| e["event"] == "settings_changed")
                    .is_some_and(|e| {
                        e["keys"]
                            .as_str()
                            .unwrap_or("")
                            .split(',')
                            .any(|k| k == key)
                    })
        });
    }
    fn enable_tab1_path(&mut self) {
        self.set("general.tab1Behavior", 2.into(), "Tab1StartupBehavior");
        // settings_changed acknowledges the broadcast before the page rebuilds its controls.
        let until = Instant::now() + Duration::from_secs(8);
        while control(&self.state(), "general.tab1Path")[4] != "true" {
            assert!(Instant::now() < until, "left startup path did not enable");
        }
    }
    fn open(&mut self, page: &str) {
        let before = count(&self.events(), "settings_page");
        self.hook("1", &format!("settings:open:{page}"));
        self.wait(|e| count(e, "settings_page") > before);
    }
    fn close(&mut self) {
        for e in self
            .events()
            .iter()
            .filter(|e| e["event"] == "window_created")
        {
            let hwnd = HWND(e["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _);
            let mut pid = 0;
            // SAFETY: close only HWNDs still owned by this child, bypassing tray.
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid == self.child.id() {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(2), LPARAM(0));
                }
            }
        }
        let until = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success());
                return;
            }
            assert!(Instant::now() < until, "settings pages exit timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn saved(&self) -> Value {
        json::from_slice(
            &fs::read(self.root.join(CURRENT.data_dir_name).join("settings.json")).unwrap(),
        )
        .unwrap()
    }
    fn restart(&mut self, ops: &str) {
        self.close();
        self.output = self.root.join("restart-events.jsonl");
        self.child = spawn(&self.root, &self.output, &self.registry_root, None, ops);
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        if self.task_created {
            // Deletes only the task named after this run's private registry root.
            let _ = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
                .args(["--dev-autostart", "off"])
                .env("LOCALAPPDATA", &self.root)
                .env("ORIEL_AUTOSTART_TEST_ROOT", &self.registry_root)
                .stdout(Stdio::null())
                .status();
        }
        if self.registry_created
            && self
                .registry_root
                .starts_with(r"Software\OrielFolderDevTest\m97-")
        {
            // SAFETY: only the unique fixture created by this test, under the checked prefix.
            let result = unsafe {
                RegDeleteTreeW(
                    HKEY_CURRENT_USER,
                    &HSTRING::from(self.registry_root.as_str()),
                )
            };
            if !std::thread::panicking()
                && !matches!(result, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)
            {
                result.ok().expect("remove private autostart fixture");
            }
        }
    }
}
fn spawn(
    root: &Path,
    output: &Path,
    registry_root: &str,
    folder: Option<&Path>,
    ops: &str,
) -> Child {
    static NEXT_SCOPE: AtomicU64 = AtomicU64::new(0);
    let serial = NEXT_SCOPE.fetch_add(1, Ordering::Relaxed);
    let scope = format!("m97-{:x}-{serial:x}", std::process::id());
    assert!(oriel_core::identity::valid_scope(&scope));
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"));
    cmd.env("ORIEL_NO_ONBOARDING", "1")
        .env("LOCALAPPDATA", root)
        .env("USERPROFILE", root)
        .env("ORIEL_INSTANCE_SCOPE", scope)
        .env("ORIEL_INDEX_ROOTS", root.join("folder"))
        .env("ORIEL_AUTOSTART_TEST_ROOT", registry_root);
    if let Some(folder) = folder {
        cmd.arg(folder);
    }
    cmd.arg("--out")
        .arg(output)
        .arg("--test-hook")
        .arg(format!("ops={ops}"))
        .args(["--exit-after-ms", "120000"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}
fn count(e: &[Value], name: &str) -> usize {
    e.iter().filter(|e| e["event"] == name).count()
}
fn window(e: &Value) -> &str {
    e["window"].as_str().unwrap_or("1")
}
fn control(state: &Value, id: &str) -> Vec<String> {
    state["controls"]
        .as_str()
        .unwrap()
        .lines()
        .find(|l| l.split('|').next() == Some(id))
        .unwrap_or_else(|| panic!("missing control {id}"))
        .split('|')
        .map(str::to_owned)
        .collect()
}

#[test]
fn general_main_window_choice_saves_home_with_optional_folder() {
    for keep in [true, false] {
        let mut r = Run::start("settings:open:general");
        r.ready("general", 1);
        r.set("general.tab1Behavior", 1.into(), "Tab1StartupBehavior");
        if !keep {
            r.set("general.tab1Behavior", 0.into(), "Tab1StartupBehavior");
        }
        r.close();
        let saved = r.saved();
        let tabs = saved["TabsJson"].as_array().unwrap();
        assert_eq!(tabs.len(), if keep { 2 } else { 1 });
        assert_eq!(tabs[0]["kind"], "home");
        assert_eq!(saved["ActiveTabIndex"], 0);
        if keep {
            assert_eq!(tabs[1]["kind"], "folder");
        }
    }
}

#[test]
fn new_window_starts_on_home_and_leaves_the_source_folder_open() {
    let mut r = Run::start("settings:open:general");
    r.ready("general", 1);
    r.hook("1", "key:Ctrl+N");
    let events = r.wait(|e| count(e, "window_created") == 2 && count(e, "first_frame") == 2);
    let new_window = events
        .iter()
        .find(|e| e["event"] == "window_created" && window(e) != "1")
        .expect("secondary main window");
    assert_eq!(
        r.event(window(new_window), "tab:state", "tab_state")["headers"],
        "Home"
    );
    assert_eq!(r.event("1", "tab:state", "tab_state")["headers"], "folder");
    r.close();
}

#[test]
fn recommended_first_run_uses_the_app_loader_and_lazy_navigation() {
    let mut r = Run::with_settings("settings:open:sidebar", false);
    r.ready("sidebar", 1);
    assert_eq!(r.state()["pages_built"], "sidebar");
    assert_eq!(count(&r.events(), "settings_autostart"), 0);
    r.open("recommended");
    let state = r.state();
    assert_eq!(state["pages_built"], "recommended,sidebar");
    for id in [
        "preview",
        "shelf",
        "explorerTakeover",
        "tray",
        "quickLook",
        "indexEnabled",
        "tags",
    ] {
        assert_eq!(control(&state, &format!("recommended.{id}"))[3], "false");
    }
    for (key, id) in [
        ("Tab", "preview"),
        ("Down", "layout"),
        ("Tab", "shelf"),
        ("Up", "layout"),
        ("Right", "shelf"),
        ("Left", "layout"),
    ] {
        r.hook("1", &format!("settings:key:{key}"));
        assert_eq!(r.state()["focused"], format!("recommended.{id}"));
    }
    r.wait(|events| count(events, "settings_autostart") > 0);
    assert_eq!(count(&r.events(), "advanced_git"), 0);
    r.close();
    let saved = r.saved();
    for key in [
        "DefaultPreviewEnabled",
        "ShelfEnabled",
        "ExplorerTakeover",
        "MinimizeToTray",
        "EnableQuickLook",
        "PersistentIndexEnabled",
        "FolderTagsEnabled",
    ] {
        assert_eq!(saved[key], false, "{key}");
    }
}

#[test]
fn recommended_and_original_pages_share_live_values_in_two_windows() {
    let mut r = Run::start("tab:window+settings:open:general");
    r.ready("general", 2);
    for no in ["1", "2"] {
        assert_eq!(
            r.event(no, "multi:toggle", "multi_state")["shape"],
            "classic"
        );
    }
    r.open("recommended");
    let state = r.state();
    assert_eq!(state["page"], "recommended");
    for old in ["recommended.defaultFM", "recommended.fileDialog"] {
        assert!(!state["controls"].as_str().unwrap().contains(old));
    }
    assert_eq!(control(&state, "recommended.explorerTakeover")[4], "true");
    r.set("recommended.layout", 1.into(), "MultiPaneLayoutMode");
    for no in ["1", "2"] {
        assert_eq!(r.event(no, "multi:state", "multi_state")["shape"], "tiled");
    }
    r.set("recommended.preview", true.into(), "DefaultPreviewEnabled");
    r.open("general");
    assert_eq!(control(&r.state(), "general.preview")[3], "true");
    r.set("general.preview", false.into(), "DefaultPreviewEnabled");
    r.set("general.layout", 0.into(), "MultiPaneLayoutMode");
    r.open("recommended");
    assert_eq!(control(&r.state(), "recommended.preview")[3], "false");
    for no in ["1", "2"] {
        assert_eq!(
            r.event(no, "multi:state", "multi_state")["shape"],
            "classic"
        );
    }
    r.close();
    assert_eq!(r.saved()["DefaultPreviewEnabled"], false);
}

#[test]
fn general_layout_is_live_in_two_main_windows() {
    let mut r = Run::start("tab:window+settings:open:general");
    r.ready("general", 2);
    for no in ["1", "2"] {
        assert_eq!(
            r.event(no, "multi:toggle", "multi_state")["shape"],
            "classic"
        );
    }
    r.set("general.layout", 1.into(), "MultiPaneLayoutMode");
    for no in ["1", "2"] {
        let state = r.event(no, "multi:state", "multi_state");
        assert_eq!(state["mode"], "1");
        assert_eq!(state["shape"], "tiled");
    }
    let state = r.state();
    assert_eq!(control(&state, "general.backupExport")[4], "true");
    assert_eq!(control(&state, "general.tab1Path")[4], "false");
    r.close();
}

fn checkbox_state(r: &mut Run, no: &str) -> Value {
    r.event(no, "checkbox:state", "checkbox_state")
}
fn checkbox_wait(r: &mut Run, no: &str, checked: &str) -> Value {
    let until = Instant::now() + Duration::from_secs(12);
    loop {
        let state = checkbox_state(r, no);
        if state["checked"] == checked {
            return state;
        }
        assert!(Instant::now() < until, "checkbox selection: {state}");
    }
}

#[test]
fn checkbox_mode_is_live_in_four_views_two_windows_and_inactive_panes() {
    let mut r = Run::start("tab:window+settings:open:browsing");
    r.ready("browsing", 2);
    // Existing panes, including an inactive tab and split right pane, predate the
    // broadcast. `checkbox:all` visits the actual pane store, not just the active tab.
    r.hook("1", "key:Ctrl+T");
    r.hook("1", "key:Ctrl+Shift+Tab");
    for no in ["1", "2"] {
        r.event(no, "multi:toggle", "multi_state");
    }
    r.set("browsing.checkboxes", true.into(), "ShowCheckboxes");
    for no in ["1", "2"] {
        let before = count(&r.events(), "checkbox_state");
        r.hook(no, "checkbox:all");
        let panes = if no == "1" { 3 } else { 2 };
        let events = r.wait(|e| count(e, "checkbox_state") >= before + panes);
        for e in events
            .iter()
            .filter(|e| e["event"] == "checkbox_state")
            .skip(before)
        {
            assert_eq!(e["enabled"], "true");
        }
        for view in ["details", "list", "icon", "miller"] {
            r.event(no, &format!("multi:view:0:{view}"), "multi_state");
            let s = checkbox_state(&mut r, no);
            assert_eq!(s["view"], view);
            assert_eq!(s["enabled"], "true");
        }
    }
    r.set("browsing.checkboxes", false.into(), "ShowCheckboxes");
    for no in ["1", "2"] {
        assert_eq!(checkbox_state(&mut r, no)["enabled"], "false");
    }
    r.close();
}

#[test]
fn checkbox_clicks_accumulate_in_every_view_header_and_keyboard_share_selection() {
    let mut r = Run::start("settings:open:browsing");
    r.ready("browsing", 1);
    fs::write(r.root.join("folder/child/a.txt"), b"a").unwrap();
    fs::write(r.root.join("folder/child/b.txt"), b"b").unwrap();
    r.set("browsing.checkboxes", true.into(), "ShowCheckboxes");
    for view in ["details", "list", "icon", "miller"] {
        r.event("1", &format!("multi:view:0:{view}"), "multi_state");
        r.hook("1", "key:Ctrl+Shift+A");
        let initial = checkbox_wait(&mut r, "1", "0");
        let until = Instant::now() + Duration::from_secs(12);
        while checkbox_state(&mut r, "1")["total"]
            .as_str()
            .unwrap()
            .parse::<usize>()
            .unwrap()
            < 3
        {
            assert!(Instant::now() < until);
        }
        r.hook("1", "checkbox:click:0");
        let one = checkbox_wait(&mut r, "1", "1");
        if view == "miller" {
            std::thread::sleep(Duration::from_millis(350));
            let after = checkbox_state(&mut r, "1");
            assert_eq!(after["path"], initial["path"]);
            assert_eq!(after["columns"], initial["columns"]);
        }
        r.hook("1", "checkbox:click:1");
        let two = checkbox_wait(&mut r, "1", "2");
        assert_eq!(two["anchor"], two["focus"]);
        assert_eq!(one["listing_generation"], two["listing_generation"]);
        // Plain Space toggles the focused row; it must reach selection before QuickLook.
        r.hook("1", "key:Space");
        checkbox_wait(&mut r, "1", "1");
        r.hook("1", "key:Space");
        checkbox_wait(&mut r, "1", "2");
        if view == "details" {
            assert_eq!(two["header"], "some");
            r.hook("1", "checkbox:header");
            let total = two["total"].as_str().unwrap();
            assert_eq!(checkbox_wait(&mut r, "1", total)["header"], "all");
            r.hook("1", "key:Ctrl+I");
            assert_eq!(checkbox_wait(&mut r, "1", "0")["header"], "none");
            r.hook("1", "key:Ctrl+A");
            assert_eq!(checkbox_wait(&mut r, "1", total)["header"], "all");
            r.hook("1", "checkbox:header");
            assert_eq!(checkbox_wait(&mut r, "1", "0")["header"], "none");
        }
        if view == "miller" {
            // Index 0 is the folder (folders first). Give the ordinary 150 ms
            // single-click open timer several dispatches; no navigation is allowed.
            std::thread::sleep(Duration::from_millis(500));
            let after = checkbox_state(&mut r, "1");
            assert_eq!(after["path"], initial["path"]);
            assert_eq!(after["columns"], initial["columns"]);
            assert_eq!(after["checked"], "2");
            r.hook("1", "settings:run:click-item:child");
            let child = r
                .root
                .join("folder")
                .join("child")
                .to_string_lossy()
                .into_owned();
            let until = Instant::now() + Duration::from_secs(12);
            while r.feature("1")["path"] != child {
                assert!(
                    Instant::now() < until,
                    "row-body click must still open the folder"
                );
            }
            r.event("1", "multi:column:-1", "multi_state");
            let new_column = checkbox_state(&mut r, "1");
            assert_eq!(new_column["enabled"], "true");
            assert_eq!(new_column["total"], "2");
            r.hook("1", "checkbox:click:0");
            checkbox_wait(&mut r, "1", "1");
            r.hook("1", "checkbox:click:1");
            checkbox_wait(&mut r, "1", "2");
        }
        if view == "list" {
            r.hook("1", "key:Home");
            checkbox_wait(&mut r, "1", "0");
            r.hook("1", "key:Space");
            assert_eq!(
                checkbox_state(&mut r, "1")["checked"],
                "0",
                "the parent pseudo-row has no checkbox"
            );
            r.hook("1", "key:Space");
            assert_eq!(checkbox_state(&mut r, "1")["checked"], "0");
        }
        let before = checkbox_state(&mut r, "1");
        r.set("browsing.checkboxes", false.into(), "ShowCheckboxes");
        let off = checkbox_state(&mut r, "1");
        assert_eq!(off["enabled"], "false");
        assert_eq!(off["checked"], before["checked"]);
        assert_eq!(off["listing_generation"], before["listing_generation"]);
        r.set("browsing.checkboxes", true.into(), "ShowCheckboxes");
    }
    assert!(!r.events().iter().any(|e| e["event"] == "quick_look_open"));
    r.close();
}

#[test]
fn general_tray_can_be_toggled_repeatedly() {
    let mut r = Run::start("settings:open:general");
    r.ready("general", 1);
    for on in [true, false, true, false] {
        r.set("general.tray", on.into(), "MinimizeToTray");
        let until = Instant::now() + Duration::from_secs(8);
        loop {
            let state = r.event("1", "tray:state", "tray_state");
            if state["icon"].as_str() == Some(if on { "true" } else { "false" }) {
                break;
            }
            assert!(Instant::now() < until);
        }
    }
    r.close();
}

#[test]
fn general_picker_saves_verbatim_refuses_credentials_and_starts_the_left_folder() {
    let mut r = Run::start("settings:open:general");
    r.ready("general", 1);
    let state = r.state();
    assert_eq!(state["com_ready"], "true");
    let group = |state: &Value, id: &str| {
        let details: Value = json::from_str(state["control_details"].as_str().unwrap()).unwrap();
        details
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["id"] == id)
            .unwrap()["group"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(group(&state, "general.tab1Path"), "general.tab1Behavior");
    assert_eq!(group(&state, "general.tab1Pick"), "general.tab1Behavior");
    assert_eq!(group(&state, "general.tab2View"), "general.tab2Behavior");
    assert_eq!(group(&state, "general.backupExport"), "general.backup");
    assert_eq!(group(&state, "general.backupImport"), "general.backup");
    let tool = r
        .events()
        .iter()
        .find(|e| e["event"] == "settings_window_created")
        .unwrap()["hwnd"]
        .as_str()
        .unwrap()
        .parse::<isize>()
        .unwrap();
    // SAFETY: read-only thread-id queries of this test process's own windows.
    unsafe {
        assert_ne!(
            GetWindowThreadProcessId(HWND(tool as _), None),
            GetWindowThreadProcessId(r.hwnd("1"), None)
        );
    }
    r.enable_tab1_path();
    r.hook("1", "settings:click:general.tab1Path");
    assert_eq!(r.state()["focused"], "general.tab1Path");
    r.hook("1", "settings:key:Tab");
    assert_eq!(r.state()["focused"], "general.tab1Pick");
    r.hook("1", "settings:key:Tab");
    assert_eq!(r.state()["focused"], "general.tab1View");
    let folder = r.root.join("folder").join("child");
    let path = folder.to_string_lossy().into_owned();
    let changed = count(&r.events(), "settings_changed");
    r.hook(
        "1",
        &format!("settings:pick-folder:general.tab1Pick={path}"),
    );
    r.wait(|e| count(e, "settings_changed") > changed);
    let state = r.state();
    assert_eq!(control(&state, "general.tab1Path")[3], path);
    let before = count(&r.events(), "settings_control_changed");
    r.hook("1", "settings:set-control:general.tab1Path=\"sftp://test-user:test-pass@example.invalid/folder\"");
    let state = r.state();
    assert_eq!(control(&state, "general.tab1Path")[3], path);
    assert!(state["controls"]
        .as_str()
        .unwrap()
        .contains("general.pathError|"));
    assert_eq!(count(&r.events(), "settings_control_changed"), before);
    r.restart("settings:feature-state");
    r.wait(|e| {
        e.iter()
            .any(|e| e["event"] == "session_restored" && e["source"] == "path")
            && count(e, "first_list_frame") > 0
    });
    assert_eq!(r.saved()["Tab1StartupPath"], path);
    assert_eq!(Path::new(r.feature("1")["path"].as_str().unwrap()), folder);
    r.close();
}

#[test]
fn general_disabling_tray_restores_a_hidden_main_window() {
    let mut r = Run::start("settings:open:general");
    r.ready("general", 1);
    r.set("general.tray", true.into(), "MinimizeToTray");
    let until = Instant::now() + Duration::from_secs(8);
    while r.event("1", "tray:state", "tray_state")["icon"] != "true" {
        assert!(Instant::now() < until);
    }
    r.hook("1", "tray:close-last");
    let until = Instant::now() + Duration::from_secs(8);
    while r.event("1", "tray:state", "tray_state")["hidden_windows"] != "1" {
        assert!(Instant::now() < until);
    }
    r.set("general.tray", false.into(), "MinimizeToTray");
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        let state = r.event("1", "tray:state", "tray_state");
        if state["icon"] == "false" {
            assert_eq!(state["visible_windows"], "1");
            break;
        }
        assert!(Instant::now() < until);
    }
    r.hook("1", "tray:taskbar-created");
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(r.event("1", "tray:state", "tray_state")["icon"], "false");
    r.close();
}

#[test]
fn general_missing_startup_folder_falls_back_to_home() {
    let mut r = Run::start("settings:open:general");
    r.ready("general", 1);
    r.enable_tab1_path();
    let missing = r.root.join("missing").to_string_lossy().into_owned();
    r.set("general.tab1Path", missing.into(), "Tab1StartupPath");
    r.restart("settings:feature-state");
    r.wait(|e| {
        count(e, "session_tab_fallback") > 0
            || e.iter()
                .any(|e| e["event"] == "settings_feature_state" && e["location"] == "::home::")
    });
    assert_eq!(r.feature("1")["location"], "::home::");
    r.close();
}

fn registry_value(path: &str) -> Option<Vec<u8>> {
    let mut size = 0;
    let path = HSTRING::from(path);
    let name = HSTRING::from(CURRENT.run_value_name);
    // SAFETY: read-only snapshot; this function never creates or modifies a key.
    unsafe {
        let result = RegGetValueW(
            HKEY_CURRENT_USER,
            &path,
            &name,
            RRF_RT_ANY | RRF_NOEXPAND,
            None,
            None,
            Some(&mut size),
        );
        if matches!(result, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            return None;
        }
        result.ok().unwrap();
        let mut bytes = vec![0u8; size as usize];
        RegGetValueW(
            HKEY_CURRENT_USER,
            &path,
            &name,
            RRF_RT_ANY | RRF_NOEXPAND,
            None,
            Some(bytes.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .unwrap();
        bytes.truncate(size as usize);
        Some(bytes)
    }
}
#[test]
fn general_autostart_writes_only_the_isolated_registry_root() {
    const REAL_RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    let real_before = registry_value(REAL_RUN);
    let mut r = Run::start("settings:open:general");
    r.ready("general", 1);
    let run_key = format!(r"{}\Run", r.registry_root);
    let mut key = HKEY::default();
    // SAFETY: create only the unique private fixture Run key; never REAL_RUN.
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(run_key.as_str()),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WRITE,
            None,
            &mut key,
            None,
        )
        .ok()
        .unwrap();
        RegCloseKey(key).ok().unwrap();
    }
    r.registry_created = true;
    let until = Instant::now() + Duration::from_secs(8);
    while r.state()["autostart_busy"] != "false" {
        assert!(Instant::now() < until);
    }
    r.task_created = true;
    assert_eq!(control(&r.state(), "general.startupShow")[4], "false");
    for (mode, expected) in [
        ("registry", "Enabled"),
        ("task", "Enabled"),
        ("registry", "Enabled"),
        ("task", "Enabled"),
        ("off", "Disabled"),
    ] {
        let before = count(&r.events(), "settings_autostart");
        r.hook(
            "1",
            &format!("settings:set-control:general.autostart={mode}"),
        );
        r.wait(|e| {
            count(e, "settings_autostart") > before
                && e.iter()
                    .rev()
                    .find(|e| e["event"] == "settings_autostart")
                    .is_some_and(|e| {
                        assert_eq!(e["failed"], "false", "{}", e["reason"]);
                        e["state"] == expected && e["mode"] == mode
                    })
        });
        // Only one method is ever left behind.
        assert_eq!(registry_value(&run_key).is_some(), mode == "registry");
        let state = r.state();
        assert_eq!(state["autostart"], expected);
        assert_eq!(state["autostart_mode"], mode);
        assert_eq!(
            control(&state, "general.startupShow")[4],
            (mode != "off").to_string()
        );
        let recorded = r.saved()["AutostartTaskExe"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        assert_eq!(!recorded.is_empty(), mode == "task", "{recorded}");
        if mode == "task" {
            r.set("general.startupShow", true.into(), "StartupShowWindow");
            r.set("general.startupShow", false.into(), "StartupShowWindow");
        }
    }
    r.close();
    assert_eq!(
        registry_value(REAL_RUN),
        real_before,
        "the real Run value changed"
    );
}

#[test]
fn browsing_live_changes_reach_an_already_open_miller_pane() {
    let mut r = Run::start("settings:open:browsing");
    r.ready("browsing", 1);
    r.set("browsing.hidden", true.into(), "showHiddenFiles");
    r.set("browsing.extensions", false.into(), "showFileExtensions");
    let state = r.feature("1");
    assert_eq!(state["hidden"], "true");
    assert_eq!(state["extensions"], "false");
    assert!(state["names"]
        .as_str()
        .unwrap()
        .lines()
        .any(|n| n == "hidden"));
    r.set(
        "browsing.millerClick",
        "double".into(),
        "millerClickBehavior",
    );
    assert_eq!(r.feature("1")["miller_single"], "false");
    r.set(
        "browsing.millerClick",
        "single".into(),
        "millerClickBehavior",
    );
    assert_eq!(r.feature("1")["miller_single"], "true");
    r.set("browsing.undoHistory", 10.into(), "UndoHistorySize");
    assert_eq!(r.feature("1")["undo_limit"], "10");
    r.set("browsing.undoHistory", 100.into(), "UndoHistorySize");
    assert_eq!(r.feature("1")["undo_limit"], "100");
    let generation = r.feature("1")["thumb_generation"]
        .as_str()
        .unwrap()
        .parse::<u64>()
        .unwrap();
    r.set("browsing.thumbnails", false.into(), "showThumbnails");
    let off = r.feature("1");
    assert_eq!(off["thumb_bitmaps"], "0");
    assert!(
        off["thumb_generation"]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            > generation
    );
    r.set("browsing.thumbnails", true.into(), "showThumbnails");
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        let state = r.feature("1");
        if state["thumb_bitmaps"]
            .as_str()
            .unwrap()
            .parse::<usize>()
            .unwrap()
            > 0
        {
            break;
        }
        assert!(Instant::now() < until, "enabled thumbnails did not load");
        std::thread::sleep(Duration::from_millis(50));
    }
    r.set(
        "browsing.millerClick",
        "double".into(),
        "millerClickBehavior",
    );
    let original_columns =
        r.event("1", "multi:state", "multi_state")["pane_0_miller_columns"].clone();
    r.hook("1", "settings:run:click-item:child");
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        let state = r.event("1", "multi:state", "multi_state");
        if state["pane_0_selection"] == "child" {
            assert_eq!(state["pane_0_miller_columns"], original_columns);
            break;
        }
        assert!(Instant::now() < until);
    }
    r.set(
        "browsing.millerClick",
        "single".into(),
        "millerClickBehavior",
    );
    r.hook("1", "settings:run:click-item:child");
    let until = Instant::now() + Duration::from_secs(8);
    let child_path = r
        .root
        .join("folder")
        .join("child")
        .to_string_lossy()
        .into_owned();
    while r.feature("1")["path"] != child_path {
        assert!(Instant::now() < until);
    }
    r.close();
}

#[test]
fn tools_shelf_context_menu_and_index_are_wired_with_environment_roots_winning() {
    let mut r = Run::start("tab:window+settings:open:tools");
    r.ready("tools", 2);
    r.set("tools.shelf", false.into(), "ShelfEnabled");
    for no in ["1", "2"] {
        let state = r.event(no, "shelf:state", "shelf_state");
        let value: Value = json::from_str(state["snapshot"].as_str().unwrap()).unwrap();
        assert_eq!(value["enabled"], false);
    }
    r.set("tools.contextMenu", false.into(), "ShowContextMenu");
    let before = count(&r.events(), "context_menu_app");
    r.hook("1", "menu:key");
    r.feature("1");
    assert_eq!(count(&r.events(), "context_menu_app"), before);
    r.open("search");
    r.set("search.indexEnabled", true.into(), "PersistentIndexEnabled");
    r.wait(|e| {
        e.iter()
            .any(|e| e["event"] == "index_restarted" && e["enabled"] == "true")
    });
    r.wait(|e| {
        e.iter()
            .any(|e| e["event"] == "index_status_line" && e["state"] == "ready")
    });
    let scans = count(&r.events(), "index_scan");
    r.hook("1", "settings:click:search.indexRebuild");
    r.wait(|e| count(e, "index_scan") > scans);
    let state = r.state();
    let details: Value = json::from_str(state["control_details"].as_str().unwrap()).unwrap();
    for id in [
        "search.index",
        "search.indexEnabled",
        "search.indexStatus",
        "search.indexRoots",
        "search.indexRoots.add",
        "search.indexExcluded.add",
        "search.indexRebuild",
    ] {
        let detail = details
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["id"] == id)
            .unwrap();
        assert_eq!(detail["group"], "search.indexEnabled", "{id}");
    }
    assert_eq!(state["index_env_override"], "true");
    assert!(state["controls"]
        .as_str()
        .unwrap()
        .contains("search.indexRoots.effective.0"));
    let root = r
        .root
        .join("folder")
        .join("child")
        .to_string_lossy()
        .into_owned();
    let changed = count(&r.events(), "settings_changed");
    r.hook(
        "1",
        &format!("settings:pick-folder:search.indexRoots.add={root}"),
    );
    r.wait(|e| count(e, "settings_changed") > changed);
    assert!(r.state()["controls"]
        .as_str()
        .unwrap()
        .contains("search.indexRoots.remove.0"));
    r.hook("1", "settings:click:search.indexRoots.remove.0");
    r.wait(|e| count(e, "settings_changed") > changed + 1);
    r.set(
        "search.indexEnabled",
        false.into(),
        "PersistentIndexEnabled",
    );
    assert_eq!(
        r.event("1", "index:state", "index_state")["status"],
        "disabled"
    );
    r.close();
    assert_eq!(r.saved()["IndexRootsJson"], "[]");
}

#[test]
fn page_commands_flip_the_key_and_refresh_the_settings_window() {
    let mut r = Run::start("settings:open:browsing");
    r.ready("browsing", 1);
    for (page, id, chord, value) in [
        ("browsing", "browsing.checkboxes", "Ctrl+Shift+F10", "true"),
        (
            "general",
            "general.windowPosition",
            "Ctrl+Shift+F11",
            "false",
        ),
        ("tools", "tools.copilot", "Ctrl+Shift+F12", "true"),
    ] {
        r.open(page);
        let before = count(&r.events(), "settings_changed");
        r.hook("1", &format!("key:{chord}"));
        r.wait(|e| count(e, "settings_changed") > before);
        assert_eq!(control(&r.state(), id)[3], value);
        if id == "browsing.checkboxes" {
            assert_eq!(checkbox_state(&mut r, "1")["enabled"], "true");
        }
    }
    r.close();
    assert_eq!(r.saved()["ShowCheckboxes"], true);
    assert_eq!(r.saved()["RememberWindowPosition"], false);
    assert_eq!(r.saved()["ShowCopilotMenu"], true);
}

#[test]
fn imp014_dev_takeover_syncs_both_pages_and_disk() {
    let mut r = Run::start("settings:open:recommended");
    r.ready("recommended", 1);
    let path = r.root.join(CURRENT.data_dir_name).join("settings.json");
    for (from, to, on) in [
        ("recommended", "advanced", true),
        ("advanced", "recommended", false),
    ] {
        let id = format!("{from}.explorerTakeover");
        let before = count(&r.events(), "settings_control_changed");
        r.set(&id, on.into(), "ExplorerTakeover");
        r.wait(|events| {
            events
                .iter()
                .filter(|e| e["event"] == "settings_control_changed")
                .skip(before)
                .any(|e| e["id"] == id && e["key"] == "ExplorerTakeover")
                && json::from_slice::<Value>(&fs::read(&path).unwrap_or_default())
                    .is_ok_and(|v| v["ExplorerTakeover"] == on)
        });
        r.open(to);
        assert_eq!(
            control(&r.state(), &format!("{to}.explorerTakeover"))[3],
            on.to_string()
        );
    }
    r.close();
    assert_eq!(r.saved()["ExplorerTakeover"], false);
}

//! M9.8 round 2: real isolated Dev processes, owned HWND messages, no real input.
#![cfg(not(feature = "release"))]
#[path = "support/instance_scope.rs"]
mod instance_scope;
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
use windows::Win32::{
    Foundation::*, System::DataExchange::COPYDATASTRUCT, UI::WindowsAndMessaging::*,
};
const NEW: &str = "span.edit.newFolder";
struct Run {
    child: Child,
    root: PathBuf,
    output: PathBuf,
}
fn count(events: &[Value], name: &str) -> usize {
    events.iter().filter(|e| e["event"] == name).count()
}
fn window(event: &Value) -> &str {
    event["window"].as_str().unwrap_or("1")
}
fn array(state: &Value, field: &str) -> Value {
    json::from_str(state[field].as_str().unwrap()).unwrap()
}
fn keys(state: &Value, id: &str) -> Vec<String> {
    array(state, "rows")
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .unwrap()["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k.as_str().unwrap().into())
        .collect()
}
impl Run {
    fn start() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .components()
            .collect::<PathBuf>()
            .join(format!(
                "m98-keys-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&root).unwrap();
        let folder = root.join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("sample.txt"), b"keys").unwrap();
        let data = root.join(CURRENT.data_dir_name);
        fs::create_dir(&data).unwrap();
        fs::write(data.join("settings.json"),json!({"version":1,"Language":"en","MinimizeToTray":false,"PersistentIndexEnabled":false,"ShowGitIntegration":false,"DefaultPreviewEnabled":false,"UseIsolatedThumbnails":false}).to_string()).unwrap();
        let output = root.join("events.jsonl");
        let child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
            .env("ORIEL_NO_ONBOARDING", "1")
            .env("LOCALAPPDATA", &root)
            .env("USERPROFILE", &root)
            .env("ORIEL_INSTANCE_SCOPE", instance_scope::new())
            .env("ORIEL_INDEX_ROOTS", &folder)
            .arg(&folder)
            .arg("--out")
            .arg(&output)
            .arg("--test-hook")
            .arg("ops=tab:window+settings:open:general")
            .args(["--exit-after-ms", "120000"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut r = Self {
            child,
            root,
            output,
        };
        r.wait(|e| {
            count(e, "window_created") == 2
                && e.iter()
                    .any(|e| e["event"] == "settings_page" && e["page"] == "general")
        });
        r
    }
    fn events(&self) -> Vec<Value> {
        fs::read_to_string(&self.output)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| json::from_str(l).ok())
            .collect()
    }
    fn wait(&mut self, predicate: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let until = Instant::now() + Duration::from_secs(35);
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
                "Shortcut test timeout: {}, last events: {:?}",
                self.root.display(),
                &e[e.len().saturating_sub(5)..]
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn hwnd(&self, no: &str) -> HWND {
        self.events()
            .iter()
            .find(|e| e["event"] == "window_created" && window(e) == no)
            .map(|e| HWND(e["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _))
            .unwrap()
    }
    fn hook(&self, no: &str, op: &str) {
        let op = if op.starts_with("settings:") {
            op.into()
        } else {
            format!("settings:run:{op}")
        };
        let bytes = ipc::encode(&op.encode_utf16().collect::<Vec<_>>()).unwrap();
        let data = COPYDATASTRUCT {
            dwData: ipc::COPYDATA_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as _,
        };
        // SAFETY: synchronous copy to a window belonging to this test's child process.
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
    fn event(&mut self, no: &str, hook: &str, event: &str) -> Value {
        let own = !matches!(
            event,
            "keys_state" | "settings_ui_state" | "settings_page" | "keys_record" | "keys_saved"
        );
        let matching = |e: &&Value| e["event"] == event && (!own || window(e) == no);
        let before = self.events().iter().filter(matching).count();
        self.hook(no, hook);
        self.wait(|e| e.iter().filter(matching).count() > before)
            .into_iter()
            .rev()
            .find(|e| e["event"] == event && (!own || window(e) == no))
            .unwrap()
    }
    fn state(&mut self) -> Value {
        self.event("1", "settings:keys:state", "keys_state")
    }
    fn ui(&mut self) -> Value {
        self.event("1", "settings:ui-state", "settings_ui_state")
    }
    fn open(&mut self) {
        self.event("1", "settings:open:shortcuts", "settings_page");
        assert!(array(&self.state(), "rows").as_array().unwrap().len() > 50);
    }
    fn wait_tool_closed(&mut self, expected: usize) {
        self.wait(|e| count(e, "settings_window_closed") == expected);
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            self.hook("1", "settings:ui-state");
            std::thread::sleep(Duration::from_millis(20));
            if self
                .events()
                .iter()
                .rev()
                .find(|e| e["event"] == "settings_ui_state")
                .is_some_and(|e| e["open"] == "false")
            {
                return;
            }
            assert!(Instant::now() < until, "settings tool did not unregister");
        }
    }
    fn click(&mut self, id: &str) -> Value {
        self.hook("1", &format!("settings:click:shortcuts.{id}"));
        self.state()
    }
    fn record(&mut self, id: &str, chord: &str) -> Value {
        assert_eq!(
            self.click(&format!("{id}.record"))["global_blocked"],
            "true"
        );
        self.event("1", &format!("settings:keys:record:{chord}"), "keys_record")
    }
    fn save(&mut self) {
        let before = count(&self.events(), "keys_saved");
        self.hook("1", "settings:click:shortcuts.save");
        self.wait(|e| count(e, "keys_saved") > before);
        let state = self.state();
        assert_eq!(state["changed"], "false");
        assert_eq!(state["saved"], "true");
    }
    fn saved(&mut self, expected: impl Fn(&Value) -> bool) -> Value {
        let path = self.root.join(CURRENT.data_dir_name).join("settings.json");
        self.wait(|_| {
            json::from_slice::<Value>(&fs::read(&path).unwrap_or_default())
                .is_ok_and(|v| expected(&v))
        });
        json::from_slice(&fs::read(path).unwrap()).unwrap()
    }
    fn close(&mut self) {
        for no in ["2", "1"] {
            let hwnd = self.hwnd(no);
            let mut pid = 0;
            // SAFETY: force-close only live windows still owned by this isolated child.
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
            assert!(Instant::now() < until, "Dev exit timeout");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

#[test]
fn lazy_editor_records_appends_blocks_every_window_saves_and_updates_dispatch_and_help() {
    let mut r = Run::start();
    assert!(!r.ui()["pages_built"]
        .as_str()
        .unwrap()
        .contains("shortcuts"));
    r.open();
    let state = r.click(&format!("{NEW}.record"));
    assert_eq!(state["recording"], "true");
    assert_eq!(state["global_blocked"], "true");
    let tool = r
        .events()
        .iter()
        .find(|e| e["event"] == "settings_window_created")
        .map(|e| HWND(e["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _))
        .unwrap();
    // SAFETY: owned child HWND; native notification only, no system focus/input change.
    unsafe {
        SendMessageW(tool, WM_ACTIVATE, WPARAM(WA_INACTIVE as usize), LPARAM(0));
    }
    assert_eq!(r.state()["recording"], "true");
    let before = count(&r.events(), "shortcut_dispatch");
    for no in ["1", "2"] {
        r.hook(no, "key:Ctrl+T");
        r.event(no, "bindings:state", "shortcut_bindings_state"); // queue barrier on that window
    }
    // SAFETY: exercise the real hidden notification path without touching the desktop.
    unsafe {
        SendMessageW(tool, WM_SHOWWINDOW, WPARAM(0), LPARAM(0));
    }
    assert_eq!(r.state()["global_blocked"], "false");
    r.click(&format!("{NEW}.record"));
    assert_eq!(count(&r.events(), "shortcut_dispatch"), before);
    assert_eq!(
        r.event("1", "settings:keys:record:Ctrl+Alt+N", "keys_record")["outcome"],
        "set"
    );
    let state = r.state();
    assert_eq!(state["recording"], "false");
    assert_eq!(state["global_blocked"], "false");
    assert_eq!(keys(&state, NEW), ["Ctrl+Shift+N", "Ctrl+Alt+N"]);
    r.save();
    let saved = r.saved(|v| {
        v["KeyBindingsJson"]
            .as_str()
            .is_some_and(|v| v.contains("Ctrl+Alt+N"))
    });
    let bindings: Value = json::from_str(saved["KeyBindingsJson"].as_str().unwrap()).unwrap();
    assert!(bindings["overrides"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["command"] == NEW));
    for no in ["1", "2"] {
        r.hook(no, "focus:content");
        r.hook(no, "key:F1");
        let help = r.event(no, "help:state", "help_state");
        assert!(help[NEW].as_str().unwrap().contains("Ctrl+Alt+N"));
        r.hook(no, "key:Escape");
        r.hook(no, "focus:content");
        let dispatched = r.event(no, "key:Ctrl+Alt+N", "shortcut_dispatch");
        assert_eq!(dispatched["command"], NEW);
    }
    r.close();
}

#[test]
fn conflicts_warnings_alt_escape_remove_reset_and_discard_follow_m71() {
    let mut r = Run::start();
    r.open();
    assert_eq!(r.record(NEW, "Ctrl+C")["outcome"], "replace");
    let state = r.state();
    assert_eq!(state["global_blocked"], "true");
    assert_eq!(state["pending"], "Ctrl+C");
    let state = r.click("replace");
    assert_eq!(state["global_blocked"], "false");
    assert!(keys(&state, "span.edit.copy").is_empty());
    assert_eq!(keys(&state, NEW), ["Ctrl+Shift+N", "Ctrl+C"]);
    assert_eq!(r.record(NEW, "Alt+F4")["outcome"], "reserved");
    assert_eq!(r.state()["recording"], "true");
    assert_eq!(
        r.event("1", "settings:keys:record:Left", "keys_record")["outcome"],
        "structural"
    );
    assert_eq!(
        r.event("1", "settings:keys:record:Escape", "keys_record")["outcome"],
        "cancelled"
    );
    assert_eq!(r.state()["global_blocked"], "false");
    assert_eq!(r.record(NEW, "Alt+X")["outcome"], "set");
    assert!(keys(&r.state(), NEW).contains(&"Alt+X".into()));
    let state = r.click(&format!("{NEW}.remove:0"));
    assert_eq!(keys(&state, NEW), ["Ctrl+C", "Alt+X"]);
    let state = r.click(&format!("{NEW}.reset"));
    assert_eq!(keys(&state, NEW), ["Ctrl+Shift+N"]);
    let state = r.click("discard");
    assert_eq!(state["prompt"], "Discard");
    let state = r.click("confirm");
    assert_eq!(state["changed"], "false");
    assert_eq!(keys(&state, "span.edit.copy"), ["Ctrl+C"]);
    r.record(NEW, "Ctrl+Alt+N");
    r.save();
    assert_eq!(r.click("resetAll")["prompt"], "ResetAll");
    r.click("cancel");
    assert!(keys(&r.state(), NEW).contains(&"Ctrl+Alt+N".into()));
    r.click("resetAll");
    r.click("confirm");
    r.save();
    r.saved(|v| v["KeyBindingsJson"] == "");
    let state = r.click("span.view.fullscreen.record");
    assert_eq!(state["recording"], "false");
    r.close();
}

#[test]
fn screenshot_bottom_recording_row_and_conflict_prompt_are_revealed_and_confirmation_fits_content()
{
    let mut r = Run::start();
    r.open();
    assert_eq!(r.record("span.shelf.clear", "Ctrl+C")["outcome"], "replace");
    let state = r.state();
    let viewport = array(&state, "viewport");
    let row = array(&state, "recording_rect");
    assert!(row[1].as_f64().unwrap() >= viewport[1].as_f64().unwrap());
    assert!(row[3].as_f64().unwrap() <= viewport[3].as_f64().unwrap());
    assert_eq!(state["global_blocked"], "true");
    r.hook("1", "settings:scroll:0");
    let scrolled = r.state();
    assert!(
        array(&scrolled, "recording_rect")[1].as_f64().unwrap() > viewport[3].as_f64().unwrap(),
        "reveal runs on a recording update, not on every paint while the user scrolls"
    );
    r.click("cancel");
    r.record(NEW, "Ctrl+Alt+N");
    let state = r.click("resetAll");
    let panel = array(&state, "prompt_rect");
    assert!(panel[3].as_f64().unwrap() - panel[1].as_f64().unwrap() < 150.);
    assert_eq!(r.ui()["focused"], "shortcuts.cancel");
    r.click("cancel");
    r.close();
}

#[test]
fn navigation_and_close_prompt_save_discard_cancel_and_recording_cleanup() {
    let mut r = Run::start();
    r.open();
    r.record(NEW, "Ctrl+Alt+N");
    r.hook("1", "settings:click:nav.appearance");
    assert!(r.state()["prompt"].as_str().unwrap().starts_with("Leave"));
    assert_eq!(r.ui()["page"], "shortcuts");
    r.click("cancel");
    assert_eq!(r.ui()["page"], "shortcuts");
    r.hook("1", "settings:click:nav.appearance");
    r.click("save");
    r.wait(|e| {
        e.iter()
            .rev()
            .find(|e| e["event"] == "settings_page")
            .is_some_and(|e| e["page"] == "appearance")
    });
    r.open();
    r.record(NEW, "Alt+X");
    r.hook("1", "settings:close");
    assert!(r.state()["prompt"].as_str().unwrap().starts_with("Leave"));
    r.click("cancel");
    assert_eq!(r.ui()["open"], "true");
    assert_eq!(count(&r.events(), "settings_window_closed"), 0);
    r.hook("1", "settings:close");
    r.hook("1", "settings:click:shortcuts.discard");
    r.wait_tool_closed(1);
    r.open();
    assert_eq!(keys(&r.state(), NEW), ["Ctrl+Shift+N", "Ctrl+Alt+N"]);
    r.click(&format!("{NEW}.record"));
    r.hook("1", "settings:click:nav.general");
    assert_eq!(r.state()["global_blocked"], "false");
    r.open();
    r.click(&format!("{NEW}.record"));
    r.hook("1", "settings:close");
    r.wait_tool_closed(2);
    r.open();
    assert_eq!(r.state()["global_blocked"], "false");
    r.close();
}

#[test]
fn external_bindings_refresh_clean_editor_keep_dirty_edits_and_categories_respect_both_animation_switches(
) {
    let mut r = Run::start();
    r.open();
    let external = json!({"version":1,"overrides":[{"command":NEW,"keys":["Alt+X"]}]}).to_string();
    let before = count(&r.events(), "settings_changed");
    r.hook(
        "1",
        &format!("settings:set:KeyBindingsJson={}", json!(external)),
    );
    r.wait(|e| count(e, "settings_changed") > before);
    assert_eq!(keys(&r.state(), NEW), ["Alt+X"]);
    assert_eq!(r.state()["changed"], "false");
    r.record(NEW, "Ctrl+Alt+N");
    let before = count(&r.events(), "settings_changed");
    r.hook("1", "settings:set:KeyBindingsJson=\"\"");
    r.wait(|e| count(e, "settings_changed") > before);
    assert_eq!(keys(&r.state(), NEW), ["Alt+X", "Ctrl+Alt+N"]);
    r.click("discard");
    r.click("confirm");
    r.hook("1", "sys:anim:0");
    r.event("1", "theme:state", "theme_state");
    let state = r.click("cat.edit");
    assert_eq!(state["anim_running"], "false");
    assert!(array(&state, "collapsed")
        .as_array()
        .unwrap()
        .contains(&json!("edit")));
    r.hook("1", "sys:anim:1");
    r.event("1", "theme:state", "theme_state");
    let before = count(&r.events(), "keys_anim");
    r.click("cat.edit");
    r.wait(|e| count(e, "keys_anim") > before);
    let until = Instant::now() + Duration::from_secs(3);
    while r.state()["anim_running"] == "true" {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    let before = count(&r.events(), "settings_changed");
    r.hook("1", "settings:set:AnimationsEnabled=false");
    r.wait(|e| count(e, "settings_changed") > before);
    assert_eq!(r.click("cat.edit")["anim_running"], "false");
    let state = r.state();
    let rows = array(&state, "rows");
    assert!(rows.as_array().unwrap().iter().all(|row| ![
        "commandPalette",
        "settings",
        "sidebar",
        "theme",
        "density",
        "language",
        "iconPack",
        "settingsSection"
    ]
    .contains(&row["category"].as_str().unwrap())));
    let controls = array(&state, "controls");
    assert!(controls
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == "shortcuts.span.edit.newFolder.record"
            && c["name"].as_str().unwrap().contains("New folder")));
    r.close();
}

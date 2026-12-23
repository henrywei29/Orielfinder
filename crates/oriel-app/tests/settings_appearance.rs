//! M9.8 round 1: isolated Dev processes; no real input, registry or system changes.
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

struct Run {
    child: Child,
    root: PathBuf,
    output: PathBuf,
}
impl Run {
    fn start(tags: bool) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "m98-{}-{}-{}",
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
        let file = folder.join("tagged.txt");
        fs::write(&file, b"appearance").unwrap();
        let data = root.join(CURRENT.data_dir_name);
        fs::create_dir(&data).unwrap();
        fs::write(data.join("settings.json"), json!({"version":1,"Language":"en","Theme":"light","MinimizeToTray":false,"PersistentIndexEnabled":false,"ShowGitIntegration":false,"DefaultPreviewEnabled":false,"UseIsolatedThumbnails":false,"FolderTagsEnabled":tags}).to_string()).unwrap();
        fs::write(
            data.join("folder-tags.json"),
            json!({"Version":1,"Tags":{(file.to_string_lossy().into_owned()):"Red"},"Names":{}})
                .to_string(),
        )
        .unwrap();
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
            .arg("ops=sys:hc:0+tab:window+settings:open:appearance")
            .args(["--exit-after-ms", "120000"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut run = Self {
            child,
            root,
            output,
        };
        run.wait(|e| {
            count(e, "window_created") == 2
                && e.iter()
                    .any(|e| e["event"] == "settings_page" && e["page"] == "appearance")
                && e.iter().any(|e| e["event"] == "tags_load")
        });
        run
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
            let events = self.events();
            if predicate(&events) {
                return events;
            }
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "Dev exited: {}",
                self.root.display()
            );
            assert!(
                Instant::now() < until,
                "M9.8 timeout: {}; last events {:?}",
                self.root.display(),
                &events[events.len().saturating_sub(6)..]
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
        let forwarded = if op.starts_with("settings:") {
            op.into()
        } else {
            format!("settings:run:{op}")
        };
        let bytes = ipc::encode(&forwarded.encode_utf16().collect::<Vec<_>>()).unwrap();
        let data = COPYDATASTRUCT {
            dwData: ipc::COPYDATA_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as _,
        };
        // SAFETY: WM_COPYDATA copies the buffer synchronously into our isolated child.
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
        let own = name != "settings_ui_state" && name != "settings_page";
        let matches = |e: &&Value| e["event"] == name && (!own || window(e) == no);
        let before = self.events().iter().filter(matches).count();
        self.hook(no, hook);
        self.wait(|e| e.iter().filter(matches).count() > before)
            .into_iter()
            .rev()
            .find(|e| e["event"] == name && (!own || window(e) == no))
            .unwrap()
    }
    fn state(&mut self) -> Value {
        self.event("1", "settings:ui-state", "settings_ui_state")
    }
    fn set(&mut self, id: &str, value: Value, key: &str) {
        let before = self.events().len();
        self.hook("1", &format!("settings:set-control:{id}={value}"));
        // Enabling the picker also seeds CustomAccentColor. Its broadcast
        // can already follow UseCustomAccent in the same read of the log.
        self.wait(|e| {
            let mut new = e.iter().skip(before);
            new.clone().any(|e| {
                e["event"] == "settings_control_changed" && e["id"] == id && e["key"] == key
            }) && new.any(|e| {
                e["event"] == "settings_changed"
                    && e["keys"]
                        .as_str()
                        .unwrap_or("")
                        .split(',')
                        .any(|k| k == key)
            })
        });
    }
    fn saved(&self) -> Value {
        json::from_slice(
            &fs::read(self.root.join(CURRENT.data_dir_name).join("settings.json"))
                .unwrap_or_default(),
        )
        .unwrap_or_default()
    }
    fn wait_saved(&mut self, key: &str, expected: Value) {
        let path = self.root.join(CURRENT.data_dir_name).join("settings.json");
        self.wait(|_| {
            json::from_slice::<Value>(&fs::read(&path).unwrap_or_default())
                .is_ok_and(|v| v[key] == expected)
        });
    }
    fn tag_saved(&mut self, color: &str, text: &str) {
        let before = count(&self.events(), "tag_name_saved");
        self.hook("1", &format!("settings:tag-name:{color}={text}"));
        self.wait(|e| count(e, "tag_name_saved") > before);
    }
    fn close(&mut self) {
        for event in self
            .events()
            .iter()
            .filter(|e| e["event"] == "window_created")
        {
            let hwnd = HWND(event["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _);
            let mut pid = 0;
            // SAFETY: force-close only windows still belonging to this test child.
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
            assert!(Instant::now() < until, "Dev exit timed out");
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
        // Test-owned generated files stay under build for failed-run evidence.
    }
}
fn count(events: &[Value], name: &str) -> usize {
    events.iter().filter(|e| e["event"] == name).count()
}
fn window(e: &Value) -> &str {
    e["window"].as_str().unwrap_or("1")
}
fn details(state: &Value) -> Vec<Value> {
    json::from_str(state["control_details"].as_str().unwrap()).unwrap()
}
fn detail(state: &Value, id: &str) -> Value {
    details(state)
        .into_iter()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn panel(state: &Value) -> Value {
    json::from_str(state["accent_panel"].as_str().unwrap()).unwrap()
}

#[test]
fn external_accent_toggle_seeds_the_picker_and_keyboard_preserves_grey_hue() {
    let mut r = Run::start(false);
    r.hook("2", "settings:set:UseCustomAccent=true");
    r.wait_saved("UseCustomAccent", true.into());
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if panel(&r.state())["open"] == true {
            break;
        }
        assert!(Instant::now() < until);
    }
    let color = panel(&r.state())["hex"].clone();
    r.wait_saved("CustomAccentColor", color);
    r.hook("1", "settings:accent-drag:hue:0.5,0");
    r.hook("1", "settings:accent-drag:box:0,0.2");
    assert_eq!(panel(&r.state())["hsv"]["h"], 180.);
    r.hook("1", "settings:click:appearance.accent.box");
    r.hook("1", "settings:key:Shift+Right");
    let s = panel(&r.state());
    assert_eq!(s["hsv"]["s"], 0.1);
    assert_eq!(s["hsv"]["h"], 180.);
    r.hook("1", "settings:key:Up");
    assert!((panel(&r.state())["hsv"]["v"].as_f64().unwrap() - 0.81).abs() < 0.0001);
    r.close();
}

#[test]
fn theme_cards_apply_in_two_main_windows_and_external_changes_refresh_the_selection() {
    let mut r = Run::start(false);
    let before = count(&r.events(), "theme_applied");
    r.hook("1", "settings:click:appearance.theme.nord");
    r.wait(|e| {
        count(e, "theme_applied") > before
            && e.iter().any(|e| {
                e["event"] == "theme_applied"
                    && e["theme"] == "nord"
                    && e["windows"]
                        .as_str()
                        .unwrap_or("0")
                        .parse::<usize>()
                        .unwrap()
                        >= 3
            })
    });
    for no in ["1", "2"] {
        assert_eq!(r.event(no, "theme:state", "theme_state")["name"], "nord");
    }
    assert_eq!(detail(&r.state(), "appearance.theme")["selected"], 4);
    r.hook("1", "settings:key:Right");
    r.wait(|e| {
        e.iter()
            .any(|e| e["event"] == "theme_applied" && e["theme"] == "onedark")
    });
    r.hook("2", "theme:set:monokai");
    r.wait(|e| {
        e.iter()
            .any(|e| e["event"] == "theme_applied" && e["theme"] == "monokai")
    });
    assert_eq!(detail(&r.state(), "appearance.theme")["value"], "monokai");
    r.close();
}

#[test]
fn custom_accent_drags_save_apply_everywhere_and_reset_keeps_the_last_colour() {
    let mut r = Run::start(false);
    // If the system accent equals the final drag colour, a coalesced drag
    // need not change the palette at all. Give this Dev process a distinct seed.
    r.hook("1", "sys:accent:#123456");
    r.set("appearance.customAccent", true.into(), "UseCustomAccent");
    // settings_changed can precede the deferred page refresh. accent_step
    // ignores a hook while its control is hidden or disabled.
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let state = r.state();
        if panel(&state)["open"] == true
            && panel(&state)["hex"] == "#123456"
            && ["appearance.accent.hue", "appearance.accent.box"]
                .iter()
                .all(|id| {
                    let c = detail(&state, id);
                    c["visible"] == true && c["enabled"] == true
                })
        {
            break;
        }
        assert!(Instant::now() < until, "accent picker did not open");
    }
    r.wait_saved("CustomAccentColor", "#123456".into());
    let previews = count(&r.events(), "accent_preview");
    r.hook("1", "settings:accent-drag:hue:0.5,0");
    for i in 0..12 {
        r.hook(
            "1",
            &format!("settings:accent-drag:box:{},0.2", f64::from(i) / 20.),
        );
    }
    r.hook("1", "settings:accent-drag:box:0.8,0.2");
    r.hook("1", "settings:accent-drag-end");
    let expected = oriel_ui::controls::color::format_hex(
        oriel_ui::controls::color::Hsv::new(180., 0.8, 0.8).rgb(),
    );
    r.wait_saved("CustomAccentColor", expected.clone().into());
    r.wait(|e| {
        count(e, "accent_preview") >= previews + 14
            && e.iter()
                .rfind(|v| v["event"] == "accent_preview")
                .is_some_and(|v| v["hex"] == expected)
    });
    for no in ["1", "2"] {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let state = r.event(no, "theme:state", "theme_state");
            if state["accent"] == expected {
                assert_eq!(state["accent_override"], "true");
                break;
            }
            assert!(Instant::now() < until, "accent did not settle");
        }
    }
    r.wait(|events| {
        ["1", "2", "settings"].iter().all(|target| {
            events.iter().any(|event| {
                event["event"] == "accent_rebuilds"
                    && event["target"] == *target
                    && event["hex"] == expected
            })
        })
    });
    assert!(r
        .events()
        .iter()
        .filter(|e| e["event"] == "accent_rebuilds")
        .all(|e| e["rebuilds"] == "1"));
    r.hook("1", "settings:click:appearance.accent.reset");
    r.wait_saved("UseCustomAccent", false.into());
    assert_eq!(r.saved()["CustomAccentColor"], expected);
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if panel(&r.state())["open"] == false {
            break;
        }
        assert!(Instant::now() < until);
    }
    for no in ["1", "2"] {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let state = r.event(no, "theme:state", "theme_state");
            if state["accent_override"] == "false" && state["accent"] == "#123456" {
                break;
            }
            assert!(
                Instant::now() < until,
                "window {no} did not reset its accent"
            );
        }
    }
    r.close();
}

#[test]
fn spacing_scale_and_list_width_are_live_and_store_invariant_values() {
    let mut r = Run::start(false);
    for (id, key, value) in [
        ("appearance.density", "density", json!(3.25)),
        ("appearance.scale", "iconFontScale", json!(16.5)),
        ("appearance.listWidth", "listColumnWidth", json!(321)),
    ] {
        r.set(id, value, key);
    }
    for no in ["1", "2"] {
        let state = r.event(no, "appearance:state", "appearance_state");
        assert_eq!(state["density"], "3.25");
        assert_eq!(state["scale"], "3.5");
        assert_eq!(state["list_width"], "321");
    }
    r.wait_saved("density", "3.25".into());
    r.wait_saved("iconFontScale", json!(3.5));
    assert!(count(&r.events(), "slider_step") >= 3);
    r.close();
}

#[test]
fn icon_pack_product_icon_font_and_folder_toggles_apply_without_restart_notices() {
    let mut r = Run::start(false);
    r.set("appearance.iconPack", "remix".into(), "IconPack");
    r.set("appearance.productIcon", "classic".into(), "ProductIcon");
    r.set(
        "appearance.folderIcons",
        true.into(),
        "FolderCustomIconsEnabled",
    );
    r.set("appearance.animations", false.into(), "AnimationsEnabled");
    r.set("appearance.font", "Inter".into(), "FontFamily");
    for no in ["1", "2"] {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let s = r.event(no, "appearance:state", "appearance_state");
            if s["icon_pack"] == "remix" && s["font"] == "Inter" && s["product_icon"] == "classic" {
                assert_eq!(s["product_icon_ready"], "true");
                break;
            }
            assert!(Instant::now() < until, "assets not live");
        }
    }
    r.wait(|events| {
        ["1", "2"].iter().all(|no| {
            events.iter().any(|event| {
                event["event"] == "font_applied"
                    && window(event) == *no
                    && event["family"] == "Inter"
            }) && events.iter().any(|event| {
                event["event"] == "iconpack_loaded"
                    && window(event) == *no
                    && event["pack"] == "remix"
            })
        })
    });
    let state = r.state();
    assert!(!state["controls"]
        .as_str()
        .unwrap()
        .to_lowercase()
        .contains("restart"));
    assert_eq!(state["product_previews"], "2");
    r.hook("2", "iconpack:set:tabler");
    r.wait_saved("IconPack", "tabler".into());
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if detail(&r.state(), "appearance.iconPack")["value"] == "tabler" {
            break;
        }
        assert!(Instant::now() < until);
    }
    r.close();
}

#[test]
fn tag_names_commit_unicode_truncate_revert_and_broadcast_to_both_main_windows() {
    let mut r = Run::start(false);
    r.set("appearance.tags", true.into(), "FolderTagsEnabled");
    r.tag_saved("Red", "  Urgent 😀  ");
    for no in ["1", "2"] {
        let state = r.event(no, "tags:state", "tags_state");
        assert_eq!(state["enabled"], "true");
        assert!(state["names"].as_str().unwrap().starts_with("Urgent 😀|"));
    }
    let state = r.state();
    let edit = detail(&state, "appearance.tags.name.Red");
    assert_eq!(edit["committed"], "Urgent 😀");
    assert_eq!(edit["native_id"], 312);
    assert_eq!(edit["hosted"], true);
    r.hook("1", "settings:tag-name-draft:Red=Discard this");
    r.hook("1", "settings:tag-name-key:Red:Escape");
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if detail(&r.state(), "appearance.tags.name.Red")["text"] == "Urgent 😀" {
            break;
        }
        assert!(Instant::now() < until);
    }
    r.tag_saved("Red", &"😀".repeat(41));
    let tags: Value = json::from_slice(
        &fs::read(r.root.join(CURRENT.data_dir_name).join("folder-tags.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(tags["Names"]["Red"].as_str().unwrap().chars().count(), 40);
    r.tag_saved("Red", "  ");
    assert!(r.event("2", "tags:state", "tags_state")["names"]
        .as_str()
        .unwrap()
        .starts_with("Red|"));
    r.close();
}

#[test]
fn screenshot_tag_edits_use_validated_gdi_ui_faces_and_page_scroll_ignores_edit_focus() {
    let mut r = Run::start(true);
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let edits = details(&r.state())
            .into_iter()
            .filter(|c| {
                c["id"]
                    .as_str()
                    .unwrap_or("")
                    .starts_with("appearance.tags.name.")
            })
            .collect::<Vec<_>>();
        if edits.len() == 7
            && edits.iter().all(|c| {
                c["font_face"]
                    .as_str()
                    .unwrap_or("")
                    .starts_with("Segoe UI")
            })
        {
            break;
        }
        assert!(
            Instant::now() < until,
            "all seven tag EDITs need a validated GDI UI face"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    r.set("appearance.font", "Inter".into(), "FontFamily");
    r.tag_saved("Red", "Urgent work");
    let cjk = matches!(
        oriel_fs::archive::system_ansi_code_page(),
        932 | 936 | 949 | 950
    );
    let inter = oriel_core::fonts::FONT_CATALOG
        .iter()
        .find(|f| f.key == "Inter")
        .unwrap()
        .bundled
        .unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let red = detail(&r.state(), "appearance.tags.name.Red");
        let face = red["font_face"].as_str().unwrap();
        let ready = if cjk {
            face.starts_with("Segoe UI")
        } else {
            face == inter.gdi_face
        };
        if ready {
            break;
        }
        assert!(Instant::now() < until, "unexpected Inter EDIT face: {face}");
        std::thread::sleep(Duration::from_millis(20));
    }
    r.hook("1", "settings:scroll:0");
    assert_eq!(r.state()["scroll"], "0");
    r.tag_saved("Red", "Urgent work again");
    r.hook("1", "settings:scroll:1000000");
    assert!(
        r.state()["scroll"]
            .as_str()
            .unwrap()
            .parse::<f32>()
            .unwrap()
            > 0.
    );
    r.close();
}

#[test]
fn view_categories_opens_a_new_labels_tab_in_the_settings_owner_window() {
    let mut r = Run::start(true);
    r.event("2", "settings:open:appearance", "settings_page");
    assert_eq!(r.state()["owner"], "2");
    let tabs = r.event("2", "tab:state", "tab_state")["count"]
        .as_str()
        .unwrap()
        .parse::<usize>()
        .unwrap();
    let before = count(&r.events(), "forwarded_path_applied");
    r.hook("1", "settings:click:appearance.tags.view");
    r.wait(|e| {
        count(e, "forwarded_path_applied") > before
            && e.iter().any(|e| {
                e["event"] == "forwarded_path_applied"
                    && window(e) == "2"
                    && e["path"] == "labels://"
            })
    });
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if r.event("2", "tags:state", "tags_state")["location"] == "labels://" {
            break;
        }
        assert!(Instant::now() < until);
    }
    assert_eq!(
        r.event("2", "tab:state", "tab_state")["count"]
            .as_str()
            .unwrap()
            .parse::<usize>()
            .unwrap(),
        tabs + 1
    );
    r.close();
}

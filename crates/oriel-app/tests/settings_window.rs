//! M9.6 real-process tests. Hooks execute on a selected main UI thread, then
//! cross to the singleton tool through WM_APP+90 and its owned hub inbox.
#![cfg(not(feature = "release"))]
use oriel_core::{
    ipc,
    json::{self, Value},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::DataExchange::COPYDATASTRUCT,
    UI::HiDpi::{GetDpiForWindow, GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext},
    UI::WindowsAndMessaging::{
        GetWindowThreadProcessId, PostMessageW, SendMessageW, WM_CLOSE, WM_COPYDATA,
        WM_LBUTTONDOWN, WM_LBUTTONUP,
    },
};

struct Run {
    child: Child,
    root: PathBuf,
    output: PathBuf,
}
impl Run {
    fn start(ops: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "m96-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            serial
        ));
        fs::create_dir(&root).unwrap();
        let folder = root.join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("sample.txt"), b"M9.6").unwrap();
        let data = root.join("OrielFolderDev");
        fs::create_dir(&data).unwrap();
        fs::write(data.join("settings.json"),br#"{"version":1,"Language":"en","MinimizeToTray":false,"RestoreTabsOnStartup":false,"PersistentIndexEnabled":false,"ShowGitIntegration":false}"#).unwrap();
        let output = root.join("events.jsonl");
        let scope = format!("m96-{:x}-{serial:x}", std::process::id());
        assert!(oriel_core::identity::valid_scope(&scope));
        let child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
            .env("ORIEL_NO_ONBOARDING", "1")
            .env("LOCALAPPDATA", &root)
            .env("USERPROFILE", &root)
            .env("ORIEL_INDEX_ROOTS", &folder)
            .env("ORIEL_INSTANCE_SCOPE", scope)
            .arg(&folder)
            .arg("--out")
            .arg(&output)
            .arg("--test-hook")
            .arg(format!("ops={ops}"))
            .args(["--exit-after-ms", "90000"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self {
            child,
            root,
            output,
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
        let until = Instant::now() + Duration::from_secs(40);
        loop {
            let events = self.events();
            if predicate(&events) {
                return events;
            }
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "Dev exited; {} {events:?}",
                self.root.display()
            );
            assert!(
                Instant::now() < until,
                "settings timed out; {} {events:?}",
                self.root.display()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn hwnd(&self, no: &str) -> HWND {
        self.events()
            .iter()
            .find(|e| e["event"] == "window_created" && window(e) == no)
            .map(|e| HWND(e["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _))
            .expect("created main")
    }
    fn hook(&self, no: &str, op: &str) {
        let hwnd = self.hwnd(no);
        let bytes =
            ipc::encode(&format!("settings:{op}").encode_utf16().collect::<Vec<_>>()).unwrap();
        let data = COPYDATASTRUCT {
            dwData: ipc::COPYDATA_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as _,
        };
        // SAFETY: test child HWND and OS-marshalled COPYDATA; receiver copies and
        // defers work, so no cross-thread UI/COM action runs inside this send.
        let accepted = unsafe {
            SendMessageW(
                hwnd,
                WM_COPYDATA,
                WPARAM(0),
                LPARAM(&data as *const _ as isize),
            )
        };
        assert_eq!(accepted.0, 1);
    }
    fn state(&mut self, no: &str) -> Value {
        let before = count(&self.events(), "settings_ui_state");
        self.hook(no, "ui-state");
        self.wait(|e| count(e, "settings_ui_state") > before)
            .into_iter()
            .rev()
            .find(|e| e["event"] == "settings_ui_state")
            .unwrap()
    }
    fn close_main(&self, no: &str) {
        let hwnd = self.hwnd(no);
        let mut pid = 0;
        // SAFETY: PID check prevents a recycled HWND from affecting another app.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == self.child.id() {
                PostMessageW(hwnd, WM_CLOSE, WPARAM(2), LPARAM(0)).unwrap();
            }
        }
    }
    fn exit(&mut self) -> Vec<Value> {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert_eq!(status.code(), Some(0));
                return self.events();
            }
            assert!(Instant::now() < until, "child exit timed out");
            std::thread::sleep(Duration::from_millis(5));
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
fn window(e: &Value) -> &str {
    e["window"].as_str().unwrap_or("1")
}
fn count(events: &[Value], name: &str) -> usize {
    events.iter().filter(|e| e["event"] == name).count()
}
fn has_value(state: &Value, id: &str, value: &str) -> bool {
    state["controls"].as_str().unwrap_or("").lines().any(|s| {
        let fields = s.split('|').collect::<Vec<_>>();
        fields.len() == 5 && fields[0] == id && fields[3] == value
    })
}

#[test]
fn singleton_uses_own_thread_changes_owner_and_survives_opener_close() {
    let mut run = Run::start("tab:window+settings:open:sidebar+settings:ui-state");
    let events = run.wait(|e| {
        count(e, "window_created") == 2
            && e.iter()
                .any(|e| e["event"] == "settings_ui_state" && e["page"] == "sidebar")
    });
    assert_eq!(count(&events, "settings_window_created"), 1);
    let first_state = events
        .iter()
        .find(|e| e["event"] == "settings_ui_state")
        .unwrap();
    assert_eq!(first_state["pages_built"], "sidebar");
    assert!(first_state["controls"]
        .as_str()
        .unwrap()
        .contains("nav.sidebar|TabItem|Sidebar|true|true"));
    assert!(first_state["controls"]
        .as_str()
        .unwrap()
        .contains("|Group|Browser||true"));
    let settings = events
        .iter()
        .find(|e| e["event"] == "settings_window_created")
        .unwrap();
    let tool = HWND(settings["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _);
    // SAFETY: read-only thread-id queries for this isolated child's windows.
    unsafe {
        assert_ne!(
            GetWindowThreadProcessId(tool, None),
            GetWindowThreadProcessId(run.hwnd("1"), None)
        );
    }
    let opened = count(&events, "settings_window_open");
    run.hook("2", "open:sidebar");
    run.wait(|e| count(e, "settings_window_open") > opened);
    assert_eq!(run.state("2")["owner"], "2");
    assert_eq!(count(&run.events(), "settings_window_created"), 1);
    run.close_main("2");
    run.wait(|e| {
        e.iter()
            .any(|e| e["event"] == "window_thread_done" && window(e) == "2")
    });
    let state = run.state("1");
    assert_eq!(state["open"], "true");
    assert_eq!(state["owner"], "1");
    run.close_main("1");
    let events = run.exit();
    assert_eq!(count(&events, "settings_window_closed"), 1);
}

#[test]
fn sidebar_toggle_persists_applies_to_both_mains_and_external_load_does_not_write() {
    let mut run = Run::start(
        "tab:window+settings:open:sidebar+settings:click:sidebar.showHome+settings:ui-state",
    );
    let events = run.wait(|e| {
        e.iter().any(|e| {
            e["event"] == "settings_changed"
                && e["keys"] == "SidebarShowHome"
                && e["windows"] == "3"
        })
    });
    let applied = events
        .iter()
        .filter(|e| e["event"] == "settings_applied" && e["keys"] == "SidebarShowHome")
        .collect::<Vec<_>>();
    assert_eq!(applied.len(), 2);
    assert!(applied.iter().all(|e| e["sidebar_home"] == "false"));
    let state = run.state("1");
    assert!(has_value(&state, "sidebar.showHome", "false"));
    let path = run.root.join("OrielFolderDev/settings.json");
    run.wait(|_| {
        fs::read(&path)
            .ok()
            .and_then(|v| json::from_slice::<Value>(&v).ok())
            .is_some_and(|s| s["SidebarShowHome"] == false)
    });
    run.hook("2", "set:SidebarShowHome=true");
    let events = run.wait(|e| {
        e.iter()
            .filter(|e| e["event"] == "settings_changed" && e["keys"] == "SidebarShowHome")
            .count()
            == 2
    });
    assert!(has_value(&run.state("1"), "sidebar.showHome", "true"));
    assert_eq!(count(&events, "settings_control_changed"), 1);
    let changes = events
        .iter()
        .filter(|e| e["event"] == "settings_changed" && e["keys"] == "SidebarShowHome")
        .collect::<Vec<_>>();
    assert_eq!(changes.len(), 2);
    assert!(changes
        .iter()
        .all(|e| e["ms"].as_str().unwrap().parse::<f64>().unwrap() >= 0.));
    run.close_main("2");
    run.close_main("1");
    run.exit();
    let persisted: Value = json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(persisted["SidebarShowHome"], true);
}

#[test]
fn keyboard_only_navigation_toggle_paging_and_lazy_pages() {
    let mut run =
        Run::start("settings:open:sidebar+settings:key:Tab+settings:key:Space+settings:ui-state");
    run.wait(|e| {
        e.iter()
            .any(|e| e["event"] == "settings_ui_state" && e["focused"] == "sidebar.showHome")
    });
    assert!(has_value(&run.state("1"), "sidebar.showHome", "false"));
    run.hook("1", "key:Shift+Tab");
    run.hook("1", "key:Down");
    let state = run.state("1");
    assert_eq!(state["page"], "tools");
    assert_eq!(state["focused"], "nav.tools");
    assert!(!state["pages_built"].as_str().unwrap().contains("shortcuts"));
    run.hook("1", "key:Up");
    assert_eq!(run.state("1")["page"], "sidebar");
    run.hook("1", "key:End");
    assert!(
        run.state("1")["scroll"]
            .as_str()
            .unwrap()
            .parse::<f32>()
            .unwrap()
            >= 0.
    );
    run.close_main("1");
    run.exit();
}

#[test]
fn last_main_close_exits_with_settings_open_within_budget() {
    let mut run = Run::start("settings:open:sidebar+settings:ui-state");
    run.wait(|e| count(e, "settings_ui_state") == 1);
    run.close_main("1");
    let events = run.exit();
    let t = |name| {
        events.iter().find(|e| e["event"] == name).unwrap()["t_ms"]
            .as_f64()
            .unwrap()
    };
    assert_eq!(count(&events, "settings_window_closed"), 1);
    assert!(
        t("exit_released") - t("close_requested") <= 200.,
        "close -> exit {} ms",
        t("exit_released") - t("close_requested")
    );
}

#[test]
fn default_startup_never_creates_a_settings_window_or_thread() {
    let mut run = Run::start("settings:state");
    let events = run.wait(|e| count(e, "settings_state") == 1);
    assert!(events.iter().any(|e| e["event"] == "first_frame"));
    assert!(!events.iter().any(|e| e["event"]
        .as_str()
        .is_some_and(|s| s.starts_with("settings_window_") || s == "settings_page")));
    run.close_main("1");
    let events = run.exit();
    assert_eq!(count(&events, "settings_window_created"), 0);
}

#[test]
fn gallery_controls_are_keyboard_driven_and_never_write_settings() {
    let mut run = Run::start("settings:open:gallery+settings:ui-state");
    run.wait(|e| {
        e.iter()
            .any(|e| e["event"] == "settings_ui_state" && e["page"] == "gallery")
    });
    let state = run.state("1");
    assert_eq!(state["pages_built"], "gallery");
    assert!(!state["controls"].as_str().unwrap().contains("nav.gallery|"));
    let path = run.root.join("OrielFolderDev/settings.json");
    let before = fs::read(&path).unwrap();
    run.hook("1", "click:gallery.slider");
    for _ in 0..3 {
        run.hook("1", "key:Right");
    }
    run.hook("1", "key:PageUp");
    let state = run.state("1");
    assert!(has_value(&state, "gallery.slider", "63.0"));
    run.hook("1", "key:Shift+Tab");
    run.hook("1", "key:Alt+Down");
    run.hook("1", "key:Down");
    let state = run.state("1");
    let details: Value = json::from_str(state["control_details"].as_str().unwrap()).unwrap();
    let combo = details
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "gallery.combo")
        .unwrap();
    assert_eq!(combo["open"], true);
    assert_eq!(combo["highlighted"], 1);
    run.hook("1", "key:Enter");
    assert!(has_value(&run.state("1"), "gallery.combo", "Apricot"));
    run.hook("1", "click:gallery.combo");
    run.hook("1", "key:End");
    let state = run.state("1");
    let details: Value = json::from_str(state["control_details"].as_str().unwrap()).unwrap();
    let combo = details
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "gallery.combo")
        .unwrap();
    assert_eq!(combo["open"], true);
    assert_eq!(combo["highlighted"], 11);
    assert!(combo["first_visible"].as_u64().unwrap() > 0);
    run.hook("1", "key:Esc");
    run.hook("1", "set-control:gallery.radio=Nord");
    run.hook("1", "set-control:gallery.textBox=Memory only");
    run.hook("1", "click:gallery.hyperlink");
    let state = run.state("1");
    assert!(has_value(&state, "gallery.radio", "Nord"));
    assert!(has_value(&state, "gallery.textBox", "Memory only"));
    let details: Value = json::from_str(state["control_details"].as_str().unwrap()).unwrap();
    let edit = details
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "gallery.textBox")
        .unwrap();
    assert!(edit["native_id"].as_u64().unwrap() >= 300);
    assert_eq!(edit["hosted"], true);
    let events = run.events();
    let changes = events
        .iter()
        .filter(|e| e["event"] == "settings_control_changed")
        .collect::<Vec<_>>();
    assert!(changes.len() >= 7);
    assert!(changes.iter().all(|e| e["key"] == ""));
    assert!(events
        .iter()
        .any(|e| e["event"] == "settings_gallery_action" && e["id"] == "gallery.hyperlink"));
    run.hook("1", "click:gallery.textBox");
    run.hook("1", "key:X");
    assert!(has_value(
        &run.state("1"),
        "gallery.textBox",
        "Memory onlyX"
    ));
    run.hook("1", "key:Esc");
    assert!(has_value(&run.state("1"), "gallery.textBox", "Memory only"));
    run.hook("1", "key:X");
    run.hook("1", "key:Enter");
    let state = run.state("1");
    let details: Value = json::from_str(state["control_details"].as_str().unwrap()).unwrap();
    let edit = details
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "gallery.textBox")
        .unwrap();
    assert_eq!(edit["committed"], "Memory onlyX");
    // Tooltip-only text must remain out of the card. Keyboard focus schedules
    // the same delayed floating tooltip as pointer hover; leaving cancels it.
    run.hook("1", "click:gallery.hyperlink");
    run.hook("1", "key:Tab");
    let state = run.state("1");
    assert_eq!(state["focused"], "gallery.tooltip");
    assert_eq!(state["tooltip"], "");
    let started = Instant::now();
    loop {
        let state = run.state("1");
        if state["tooltip"] == "gallery.tooltip" {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "tooltip focus delay never fired"
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    run.hook("1", "key:Shift+Tab");
    assert_eq!(run.state("1")["tooltip"], "");
    assert_eq!(fs::read(path).unwrap(), before);
    run.close_main("1");
    run.exit();
}

#[test]
fn gallery_combo_wheel_scrolls_independently_and_mouse_tracks_and_commits_partial_rows() {
    let mut run =
        Run::start("settings:open:gallery+settings:click:gallery.combo+settings:ui-state");
    run.wait(|e| count(e, "settings_ui_state") == 1);
    let combo_state = |state: &Value| -> Value {
        let details: Value = json::from_str(state["control_details"].as_str().unwrap()).unwrap();
        details
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "gallery.combo")
            .unwrap()
            .clone()
    };
    let state = run.state("1");
    let initial = combo_state(&state);
    assert_eq!(initial["open"], true);
    let page_offset = state["scroll"].clone();
    let left = initial["popup_rect"][0].as_f64().unwrap();
    let top = initial["popup_rect"][1].as_f64().unwrap();
    let x = left + 20.;
    // Keep the pointer outside the popup: a wheel scroll alone must not move
    // its provisional highlight, nor the page behind the popup.
    run.hook("1", &format!("mouse-move:{},{}", left - 20., top + 40.));
    run.hook("1", &format!("wheel:{},{},-120", left - 20., top + 40.));
    let started = Instant::now();
    loop {
        let state = run.state("1");
        let combo = combo_state(&state);
        assert_eq!(state["scroll"], page_offset);
        assert_eq!(combo["highlighted"], initial["highlighted"]);
        if combo["scroll_offset"].as_f64().unwrap() == 96. {
            assert_eq!(combo["first_visible"], 3);
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "popup wheel never settled"
        );
    }
    run.hook("1", &format!("mouse-move:{x},{}", top + 40.));
    assert_eq!(combo_state(&run.state("1"))["highlighted"], 4);
    // A quarter notch gives a partial first row. With no further mouse move,
    // every animation tick must leave the highlight underneath the pointer.
    run.hook("1", &format!("wheel:{x},{},-30", top + 40.));
    let started = Instant::now();
    loop {
        let state = run.state("1");
        let combo = combo_state(&state);
        let offset = combo["scroll_offset"].as_f64().unwrap();
        assert_eq!(
            combo["highlighted"].as_u64().unwrap(),
            ((40. + offset) / 32.) as u64
        );
        assert_eq!(combo["selected"], 0);
        assert_eq!(state["scroll"], page_offset);
        if offset == 120. {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "popup smooth scroll never settled"
        );
    }
    let y = top + 4.;
    run.hook("1", &format!("mouse-move:{x},{y}"));
    assert_eq!(combo_state(&run.state("1"))["highlighted"], 3);
    // Click the partial row through real client messages, without physical input.
    let hwnd = run
        .events()
        .iter()
        .find(|e| e["event"] == "settings_window_created")
        .map(|e| HWND(e["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _))
        .unwrap();
    // SAFETY: isolated test child HWND; query DPI and post client mouse messages
    // only to that window in its DPI context, restoring our test thread's context
    // before assertions. No system DPI changes, cursor movement or global input.
    let click_dpi;
    unsafe {
        let previous = SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(hwnd));
        click_dpi = GetDpiForWindow(hwnd);
        let scale = f64::from(click_dpi) / 96.;
        let pixels_x = (x * scale).round() as u16;
        let pixels_y = (y * scale).round() as u16;
        let point = LPARAM((usize::from(pixels_x) | (usize::from(pixels_y) << 16)) as isize);
        let down = PostMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), point);
        let up = PostMessageW(hwnd, WM_LBUTTONUP, WPARAM(0), point);
        SetThreadDpiAwarenessContext(previous);
        down.unwrap();
        up.unwrap();
    }
    let started = Instant::now();
    let state = loop {
        let state = run.state("1");
        if combo_state(&state)["open"] == false {
            break state;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "popup click did not commit"
        );
    };
    let combo = combo_state(&state);
    assert_eq!(
        combo["selected"], 3,
        "click dpi={click_dpi}, DIP=({x},{y}), popup={}",
        combo["popup_rect"]
    );
    assert!(has_value(&state, "gallery.combo", "Blueberry"));
    run.close_main("1");
    run.exit();
}

#[test]
fn external_appearance_scale_font_and_language_refresh_the_tool() {
    let mut run = Run::start("settings:open:sidebar+settings:ui-state");
    run.wait(|e| count(e, "settings_ui_state") == 1);
    let initial_font = run.state("1")["font_generation"]
        .as_str()
        .unwrap()
        .parse::<u64>()
        .unwrap();
    run.hook("1", "set:Theme=\"dark\"");
    run.hook("1", "set:FontFamily=\"Arial\"");
    run.hook("1", "set:IconFontScale=\"2\"");
    run.hook("1", "set:Language=\"zh-Hans\"");
    run.wait(|e| {
        e.iter()
            .any(|e| e["event"] == "language_applied" && e["lang"] == "zh-Hans")
    });
    run.wait(|e| {
        e.iter()
            .any(|e| e["event"] == "font_applied" && e["family"] == "Arial")
    });
    let state = run.state("1");
    assert_eq!(state["window_title"], "设置");
    assert_eq!(state["language"], "zh-Hans");
    assert_eq!(state["scale_level"], "2");
    assert_eq!(state["theme"], "dark");
    assert!(
        state["font_generation"]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            > initial_font
    );
    run.hook("1", "close");
    run.wait(|e| count(e, "settings_window_closed") == 1);
    run.close_main("1");
    run.exit();
}

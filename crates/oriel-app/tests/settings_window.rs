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
    sync::{
        atomic::{AtomicU64, Ordering},
        RwLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::DataExchange::COPYDATASTRUCT,
    UI::HiDpi::{GetDpiForWindow, GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext},
    UI::Input::KeyboardAndMouse::IsWindowEnabled,
    UI::WindowsAndMessaging::{
        GetDlgItem, GetWindowThreadProcessId, IsWindow, IsWindowVisible, PostMessageW,
        SendMessageW, WM_CLOSE, WM_COPYDATA, WM_GETFONT, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_SETTEXT,
    },
};

// The exit budget and keyboard-only gallery need a Dev process to themselves.
// Take the guard before creating Run so its child is reaped before the guard is dropped.
static DEV_RUNS: RwLock<()> = RwLock::new(());

fn assert_licence_text(display: &str, source: &str) {
    // Each original line must consume at least one display line, even when
    // empty. Only continuations may start with extra indentation.
    let mut lines = display.split("\r\n");
    for (index, original) in source.split("\r\n").enumerate() {
        let mut remaining = original;
        let mut part = lines.next().expect("missing licence line");
        if part == original {
            continue;
        }
        // Numbered clauses in this licence wrap under the first word.
        let body = original.trim_start_matches(' ');
        let first_word = body
            .split_once(". ")
            .filter(|(number, _)| number.parse::<u32>().is_ok())
            .map_or(body, |(_, clause)| clause);
        let padding = " ".repeat(original.len() - first_word.len());
        while part != remaining {
            assert!(!part.is_empty(), "unexpected break on line {}", index + 1);
            remaining = remaining
                .strip_prefix(part)
                .unwrap_or_else(|| panic!("licence text changed on line {}", index + 1));
            part = lines
                .next()
                .expect("truncated licence text")
                .strip_prefix(&padding)
                .expect("wrong continuation indent");
        }
    }
    assert!(lines.next().is_none(), "extra licence text");
}

#[test]
fn licence_edit_is_prepared_hidden_and_reused_on_first_visit() {
    use windows::Win32::{
        Foundation::RECT,
        UI::{
            Controls::{EM_GETFIRSTVISIBLELINE, EM_GETSEL, EM_LINESCROLL, EM_SETSEL},
            WindowsAndMessaging::{
                GetGUIThreadInfo, GetWindowRect, GUITHREADINFO, WM_GETTEXT, WM_GETTEXTLENGTH,
            },
        },
    };
    let _guard = DEV_RUNS.read().unwrap_or_else(|e| e.into_inner());
    let mut run = Run::start("settings:open:general");
    let events = run.wait(|e| count(e, "opensource_text") > 0);
    let created = events
        .iter()
        .find(|e| e["event"] == "settings_window_created")
        .unwrap();
    let tool = HWND(created["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _);
    // A state request goes through the settings inbox after the text result.
    assert_eq!(run.state("1")["page"], "general");
    // SAFETY: query this private settings window and its own read-only EDIT.
    let edit = unsafe { GetDlgItem(tool, 319) }.expect("licence EDIT not prepared");
    let bounds = || {
        let mut rect = RECT::default();
        // SAFETY: the isolated Dev child owns this live EDIT.
        unsafe { GetWindowRect(edit, &mut rect) }.unwrap();
        rect
    };
    let hidden = bounds();
    assert!(hidden.right > hidden.left && hidden.bottom > hidden.top);
    // SAFETY: this test owns the isolated process and keeps its window alive.
    assert!(!unsafe { IsWindowVisible(edit) }.as_bool());
    run.hook("1", "click:nav.opensource");
    let events = run.wait(|e| {
        e.iter().any(|v| {
            v["event"] == "settings_page" && v["page"] == "opensource" && v["first"] == "1"
        })
    });
    assert_eq!(count(&events, "opensource_loaded"), 1);
    let first = events
        .iter()
        .find(|e| e["event"] == "settings_page" && e["page"] == "opensource")
        .unwrap();
    assert_eq!(first["license_moves"], "0");
    assert_eq!(first["license_text_ms"], "0.000");
    assert_eq!(first["license_show_ms"], "0.000");
    let events = run.wait(|e| count(e, "opensource_shown") == 1);
    let shown = events
        .iter()
        .find(|e| e["event"] == "opensource_shown")
        .unwrap();
    assert_eq!(shown["license_moves"], "0");
    assert_eq!(bounds(), hidden);
    run.hook("1", "key:Tab");
    assert_eq!(run.state("1")["focused"], "opensource.entry:0");
    run.hook("1", "key:Tab");
    let state = run.state("1");
    let source: Value = json::from_str(state["opensource"].as_str().unwrap()).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/licenses");
    let manifest = oriel_core::third_party::Manifest::load(&root).unwrap();
    assert_eq!(source["selected"], manifest.entries[0].component);
    let expected = manifest.text(&root, 0).unwrap();
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: scalar EDIT messages on the isolated process's child.
    let line = || unsafe { SendMessageW(edit, EM_GETFIRSTVISIBLELINE, WPARAM(0), LPARAM(0)).0 };
    // SAFETY: inspect and scroll the isolated EDIT via system messages.
    unsafe {
        assert_eq!(GetDlgItem(tool, 319).unwrap(), edit);
        assert!(IsWindowVisible(edit).as_bool());
        GetGUIThreadInfo(GetWindowThreadProcessId(tool, None), &mut info).unwrap();
        assert_eq!(info.hwndFocus, edit);
        // Display-only breaks and indents make the EDIT longer than the source.
        let length = SendMessageW(edit, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0)).0 as usize;
        let mut text = vec![0u16; length + 1];
        let n = SendMessageW(
            edit,
            WM_GETTEXT,
            WPARAM(text.len()),
            LPARAM(text.as_mut_ptr() as _),
        );
        assert_eq!(n.0 as usize, length);
        assert_licence_text(&String::from_utf16(&text[..length]).unwrap(), &expected);
        assert_eq!(line(), 0);
        SendMessageW(edit, EM_SETSEL, WPARAM(1), LPARAM(4));
        SendMessageW(edit, EM_LINESCROLL, WPARAM(0), LPARAM(3));
    }
    let scrolled = line();
    assert!(scrolled > 0);
    run.hook("1", "click:nav.general");
    let events = run.wait(|events| {
        events
            .iter()
            .any(|e| e["event"] == "settings_page" && e["page"] == "general" && e["first"] == "0")
    });
    let page = events
        .iter()
        .rev()
        .find(|e| e["event"] == "settings_page")
        .unwrap();
    assert!(page["hook_license_ms"].is_string());
    // SAFETY: check the same test-owned children after the navigation frame.
    unsafe {
        assert!(!IsWindowVisible(edit).as_bool());
        assert!(IsWindowVisible(GetDlgItem(tool, 310).unwrap()).as_bool());
    }
    run.hook("1", "click:nav.opensource");
    assert_eq!(run.state("1")["page"], "opensource");
    // SAFETY: same isolated EDIT, EM_GETSEL packs the small range into LRESULT.
    unsafe {
        assert!(IsWindowVisible(edit).as_bool());
        assert_eq!(
            SendMessageW(edit, EM_GETSEL, WPARAM(0), LPARAM(0)).0,
            1 | (4 << 16)
        );
    }
    assert_eq!(line(), scrolled);
    run.hook("1", "close");
    let events = run.wait(|e| count(e, "settings_window_closed") == 1);
    run.close_main("1");
    let exit_events = run.exit();
    let _ = events;
    assert!(exit_events.iter().any(|e| e["event"] == "shutdown_message"
        && e["target"] == "child"
        && e["id"] == "319"
        && e["msg"] == "0x0082"));
}

#[test]
fn settings_native_edits_reuse_handles_and_preserve_drafts() {
    let _guard = DEV_RUNS.read().unwrap_or_else(|e| e.into_inner());
    let mut run = Run::start("settings:open:general+settings:ui-state");
    let events = run.wait(|e| count(e, "settings_ui_state") > 0);
    let created = events
        .iter()
        .find(|e| e["event"] == "settings_window_created")
        .unwrap();
    let tool = HWND(created["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _);
    // SAFETY: read-only queries/messages on this isolated child's native EDIT.
    let (edit, font) = unsafe {
        let edit = GetDlgItem(tool, 310).unwrap();
        (edit, SendMessageW(edit, WM_GETFONT, WPARAM(0), LPARAM(0)))
    };
    run.hook("1", "set-control:general.tab1Behavior=2");
    let enabled_until = Instant::now() + Duration::from_secs(8);
    // SAFETY: read-only query of this private child's recorded left EDIT.
    while !unsafe { IsWindowEnabled(edit) }.as_bool() {
        assert!(
            Instant::now() < enabled_until,
            "left startup EDIT did not enable"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    run.hook("1", r#"set-control:general.tab1Path="invalid\u0000path""#);
    assert!(run.state("1")["controls"]
        .as_str()
        .unwrap()
        .contains("general.pathError"));
    let draft: Vec<_> = "M918 right draft".encode_utf16().chain(Some(0)).collect();
    // SAFETY: WM_SETTEXT is OS-marshalled to this child's right startup EDIT;
    // the UTF-16 buffer remains live through this synchronous message.
    unsafe {
        SendMessageW(
            GetDlgItem(tool, 311).unwrap(),
            WM_SETTEXT,
            WPARAM(0),
            LPARAM(draft.as_ptr() as isize),
        );
    }
    assert!(
        run.state("1")["control_details"]
            .as_str()
            .unwrap()
            .contains("M918 right draft"),
        "right startup draft was read from a non-EDIT control sharing its fallback ID"
    );
    run.hook("1", "open:sidebar");
    run.wait(|e| {
        e.iter()
            .rev()
            .any(|e| e["event"] == "settings_page" && e["page"] == "sidebar")
    });
    // SAFETY: the cached child should remain owned by this live tool, hidden.
    unsafe {
        assert!(
            IsWindow(edit).as_bool(),
            "General EDIT was destroyed on navigation"
        );
        assert!(!IsWindowVisible(edit).as_bool());
    }
    for _ in 0..2 {
        let before = count(&run.events(), "settings_window_open");
        run.hook("1", "open:general");
        let events = run.wait(|e| {
            count(e, "settings_window_open") > before
                && e.iter()
                    .rfind(|v| v["event"] == "settings_page")
                    .is_some_and(|v| v["page"] == "general" && v["first"] == "0")
        });
        let page = events
            .iter()
            .rev()
            .find(|v| v["event"] == "settings_page")
            .unwrap();
        for key in ["hook_edit_ms", "dispatch_ms", "title_ms"] {
            assert!(page[key].as_str().unwrap().parse::<f64>().unwrap() >= 0.);
        }
        // SAFETY: verify both HWND and selected GDI font are reused.
        unsafe {
            assert_eq!(GetDlgItem(tool, 310).unwrap(), edit);
            assert_eq!(SendMessageW(edit, WM_GETFONT, WPARAM(0), LPARAM(0)), font);
        }
    }
    run.hook("1", "open:appearance");
    run.hook("1", "set-control:appearance.tags=true");
    let red_until = Instant::now() + Duration::from_secs(8);
    let red = loop {
        // SAFETY: query only this test child's native tag-name EDIT.
        if let Ok(red) = unsafe { GetDlgItem(tool, 312) } {
            break red;
        }
        assert!(Instant::now() < red_until, "tag-name EDIT was not created");
        std::thread::sleep(Duration::from_millis(20));
    };
    let red_draft: Vec<_> = "M918 red draft".encode_utf16().chain(Some(0)).collect();
    // SAFETY: synchronous, OS-marshalled text to this child's cached EDIT.
    unsafe {
        SendMessageW(
            red,
            WM_SETTEXT,
            WPARAM(0),
            LPARAM(red_draft.as_ptr() as isize),
        );
    }
    assert!(
        run.state("1")["control_details"]
            .as_str()
            .unwrap()
            .contains("M918 red draft"),
        "tag draft lookup matched a non-EDIT fallback ID"
    );
    run.close_main("1");
    run.exit();
}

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
    let _guard = DEV_RUNS.read().unwrap_or_else(|e| e.into_inner());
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
    assert!(!run.events().iter().any(|e| window(e) == "2"
        && e["event"] == "shutdown_step"
        && matches!(
            e["step"].as_str(),
            Some("ole_process_exit" | "detach_target")
        )));
    let state = run.state("1");
    assert_eq!(state["open"], "true");
    assert_eq!(state["owner"], "1");
    run.close_main("1");
    let events = run.exit();
    assert_eq!(count(&events, "settings_window_closed"), 1);
}

#[test]
fn sidebar_toggle_persists_applies_to_both_mains_and_external_load_does_not_write() {
    let _guard = DEV_RUNS.read().unwrap_or_else(|e| e.into_inner());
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
    let _guard = DEV_RUNS.read().unwrap_or_else(|e| e.into_inner());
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
    assert_eq!(state["page"], "search");
    assert_eq!(state["focused"], "nav.search");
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
    let _guard = DEV_RUNS.write().unwrap_or_else(|e| e.into_inner());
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
    assert_eq!(count(&events, "settings_changed"), 0);
    let saved: Value =
        json::from_slice(&fs::read(run.root.join("OrielFolderDev/settings.json")).unwrap())
            .unwrap();
    for key in [
        "showHiddenFiles",
        "showFileExtensions",
        "millerColumnWidthsJson",
        "millerSortColumn",
        "millerSortAscending",
    ] {
        assert!(saved.get(key).is_none(), "unexpected preference {key}");
    }
    for step in [
        "settings_edit_drop",
        "settings_engine_drop",
        "settings_state_drop",
    ] {
        assert!(
            events
                .iter()
                .any(|e| e["event"] == "shutdown_step" && e["step"] == step),
            "{step}"
        );
    }
    assert!(
        t("exit_released") - t("close_requested") <= 200.,
        "close -> exit {} ms",
        t("exit_released") - t("close_requested")
    );
}

#[test]
fn default_startup_never_creates_a_settings_window_or_thread() {
    let _guard = DEV_RUNS.read().unwrap_or_else(|e| e.into_inner());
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
    use windows::Win32::{
        Foundation::{POINT, RECT},
        UI::WindowsAndMessaging::{
            GetCursorPos, GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
        },
    };
    let _guard = DEV_RUNS.write().unwrap_or_else(|e| e.into_inner());
    let mut run = Run::start("settings:open:gallery+settings:ui-state");
    let events = run.wait(|e| {
        e.iter()
            .any(|e| e["event"] == "settings_ui_state" && e["page"] == "gallery")
    });
    // Real pointer motion can replace a keyboard highlight or tooltip. Move
    // only our tool window, by the shorter horizontal distance out of hover.
    let tool = events
        .iter()
        .find(|e| e["event"] == "settings_window_created")
        .unwrap();
    let hwnd = HWND(tool["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _);
    let (mut rect, mut cursor, mut pid) = (RECT::default(), POINT::default(), 0);
    // SAFETY: stack outputs and a verified test child HWND. No input injection.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        assert_eq!(pid, run.child.id());
        GetWindowRect(hwnd, &mut rect).unwrap();
        // Fails while Windows is locked: then no pointer can reach the window.
        if GetCursorPos(&mut cursor).is_ok()
            && (rect.left..rect.right).contains(&cursor.x)
            && (rect.top..rect.bottom).contains(&cursor.y)
        {
            let x = if cursor.x - rect.left < rect.right - cursor.x {
                cursor.x + 1
            } else {
                cursor.x - (rect.right - rect.left)
            };
            SetWindowPos(
                hwnd,
                HWND::default(),
                x,
                rect.top,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .unwrap();
        }
    }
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
    let committed =
        |e: &&Value| e["event"] == "settings_control_changed" && e["id"] == "gallery.combo";
    let before_enter = run.events().iter().filter(committed).count();
    run.hook("1", "key:Enter");
    run.wait(|e| e.iter().filter(committed).count() > before_enter);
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
    let _guard = DEV_RUNS.read().unwrap_or_else(|e| e.into_inner());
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
    let _guard = DEV_RUNS.read().unwrap_or_else(|e| e.into_inner());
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

#[test]
fn whole_app_exit_commits_uncommitted_settings_edit_and_hides_without_destroy() {
    let _guard = DEV_RUNS.read().unwrap_or_else(|e| e.into_inner());
    let mut run = Run::start("settings:open:general+settings:ui-state");
    let events = run.wait(|e| count(e, "settings_ui_state") == 1);
    let first_tool = events
        .iter()
        .find(|e| e["event"] == "settings_window_created")
        .unwrap()["hwnd"]
        .as_str()
        .unwrap()
        .to_owned();
    // 1. Ordinary close of Settings alone still destroys the window (DestroyWindow).
    run.hook("1", "close");
    let after_solo = run.wait(|e| {
        count(e, "settings_window_closed") == 1
            && e.iter()
                .any(|v| v["event"] == "shutdown_destroy_begin" && v["hwnd"] == first_tool)
            && e.iter()
                .any(|v| v["event"] == "shutdown_step" && v["step"] == "settings_loop_done")
    });
    assert!(
        !after_solo
            .iter()
            .any(|v| v["event"] == "shutdown_step" && v["step"] == "tool_exit_hide"),
        "solo close must not use process-exit hide path"
    );

    // 2. Reopen Settings, type an uncommitted path into the left startup EDIT
    // without pressing Enter or blurring, then close the main window to exit.
    run.hook("1", "open:general");
    let events = run.wait(|e| count(e, "settings_window_created") == 2);
    let second_tool_str = events
        .iter()
        .rfind(|e| e["event"] == "settings_window_created")
        .unwrap()["hwnd"]
        .as_str()
        .unwrap()
        .to_owned();
    let second_tool = HWND(second_tool_str.parse::<isize>().unwrap() as _);
    run.hook("1", "set-control:general.tab1Behavior=2");
    run.wait(|e| {
        e.iter().any(|ev| {
            ev["event"] == "settings_control_changed" && ev["id"] == "general.tab1Behavior"
        })
    });
    let enabled_until = Instant::now() + Duration::from_secs(8);
    let edit = loop {
        // SAFETY: query our isolated Settings window's left startup EDIT (310).
        if let Ok(edit) = unsafe { GetDlgItem(second_tool, 310) } {
            if unsafe { IsWindowEnabled(edit) }.as_bool() {
                break edit;
            }
        }
        assert!(
            Instant::now() < enabled_until,
            "startup EDIT did not enable"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    let custom_dir = run.root.join("uncommitted-startup");
    fs::create_dir(&custom_dir).unwrap();
    let expected_path = custom_dir.to_string_lossy().into_owned();
    let wide: Vec<_> = expected_path.encode_utf16().chain(Some(0)).collect();
    // SAFETY: set text directly in our isolated child's EDIT without Enter/blur.
    unsafe {
        SendMessageW(edit, WM_SETTEXT, WPARAM(0), LPARAM(wide.as_ptr() as isize));
    }

    run.close_main("1");
    let events = run.exit();
    for step in ["tool_exit_commit", "tool_exit_hide", "tool_exit_loop_done"] {
        assert!(
            events
                .iter()
                .any(|e| e["event"] == "shutdown_step" && e["step"] == step),
            "missing {step}"
        );
    }
    assert!(
        !events
            .iter()
            .any(|e| e["event"] == "shutdown_destroy_begin" && e["hwnd"] == second_tool_str),
        "whole-app exit must hide settings instead of calling DestroyWindow"
    );
    let persisted: Value =
        json::from_slice(&fs::read(run.root.join("OrielFolderDev/settings.json")).unwrap())
            .unwrap();
    assert_eq!(persisted["Tab1StartupPath"], expected_path);
}

//! M9.10: isolated Dev processes; hooks post messages and never inject real input.
#![cfg(not(feature = "release"))]
#[path = "support/m99.rs"]
mod support;
use oriel_core::{
    config_backup as backup, ipc,
    json::{self, json, Value},
    named_workspaces::NamedWorkspaceStore,
    session::{Session, TabKind, TabRecord},
    view_mode::ViewMode,
};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use support::{count, number, object, Fixture, Run};
use windows::Win32::{
    Foundation::*, System::DataExchange::COPYDATASTRUCT, UI::WindowsAndMessaging::*,
};

#[test]
fn settings_theme_frame_precedes_its_page_model_refresh() {
    let f = Fixture::new();
    let mut run = f.start("settings:open:general", false);
    // Registration posts an asset notification that can refresh the page after first paint.
    let before = run.wait(|events| {
        count(events, "settings_window_open") > 0 && count(events, "settings_refresh") > 0
    });
    let refreshes = count(&before, "settings_refresh");
    run.hook("theme:set:dark");
    let events = run.wait(|events| {
        count(events, "settings_refresh") > refreshes
            && events[before.len()..]
                .iter()
                .any(|e| e["event"] == "accent_rebuilds" && e["target"] == "settings")
    });
    let changes = &events[before.len()..];
    let frame = changes
        .iter()
        .position(|e| e["event"] == "accent_rebuilds" && e["target"] == "settings")
        .unwrap();
    let refresh = changes
        .iter()
        .position(|e| e["event"] == "settings_refresh")
        .unwrap();
    assert!(
        frame < refresh,
        "settings rebuilt page before painting theme: {changes:?}"
    );
    run.close();
}

fn fixture() -> Fixture {
    let f = Fixture::new();
    NamedWorkspaceStore::new(&f.paths.data)
        .save(
            "Example",
            Session {
                active: 0,
                tabs: vec![TabRecord {
                    id: "example-tab".into(),
                    header: "Docs".into(),
                    path: Some(r"C:\Example\Docs".into()),
                    view: ViewMode::Details,
                    icon_size: 48,
                    kind: TabKind::Folder,
                }],
            },
        )
        .unwrap();
    f
}
fn start(f: &Fixture, ops: &str, failure: Option<&str>) -> Run {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let scope = format!("m910-{:x}-{serial:x}", std::process::id());
    assert!(scope.len() <= 32 && oriel_core::identity::valid_scope(&scope));
    let output = f.root.join(format!("backup-events-{serial}.jsonl"));
    let mut command = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"));
    command
        .env("ORIEL_NO_ONBOARDING", "1")
        .env("LOCALAPPDATA", &f.root)
        .env("USERPROFILE", &f.root)
        .env("ORIEL_INSTANCE_SCOPE", scope)
        .env("ORIEL_INDEX_ROOTS", &f.folder)
        .env_remove("ORIEL_CONFIG_BACKUP_FAIL")
        .arg(&f.folder)
        .arg("--out")
        .arg(&output)
        .arg("--test-hook")
        .arg(format!("ops=sys:hc:0+{ops}"))
        .args(["--exit-after-ms", "90000"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(failure) = failure {
        command.env("ORIEL_CONFIG_BACKUP_FAIL", failure);
    }
    let mut run = Run {
        child: command.spawn().unwrap(),
        output,
        paths: f.paths.clone(),
    };
    run.wait(|e| {
        count(e, "first_frame") > 0
            && e.iter()
                .any(|e| e["event"] == "settings_page" && e["page"] == "general")
    });
    run
}
fn send_to(run: &Run, no: &str, op: &str) {
    let hwnd = run
        .events()
        .iter()
        .find(|e| e["event"] == "window_created" && e["window"].as_str().unwrap_or("1") == no)
        .map(|e| HWND(e["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _))
        .unwrap();
    let text = if op.starts_with("settings:") {
        op.into()
    } else {
        format!("settings:run:{op}")
    };
    let bytes = ipc::encode(&text.encode_utf16().collect::<Vec<_>>()).unwrap();
    let data = COPYDATASTRUCT {
        dwData: ipc::COPYDATA_MAGIC,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as _,
    };
    // SAFETY: synchronous buffer copy into this fixture's own process/window.
    assert_eq!(
        unsafe {
            SendMessageW(
                hwnd,
                WM_COPYDATA,
                WPARAM(0),
                LPARAM(&data as *const _ as isize),
            )
        }
        .0,
        1
    );
}
fn event_to(run: &mut Run, no: &str, op: &str, event: &str) -> Value {
    let before = count(&run.events(), event);
    send_to(run, no, op);
    run.wait(|e| count(e, event) > before)
        .into_iter()
        .rev()
        .find(|e| e["event"] == event)
        .unwrap()
}
fn value(run: &mut Run, no: &str, key: &str) -> Value {
    let e = event_to(run, no, &format!("settings:get:{key}"), "settings_value");
    object(&e, "value")
}
fn operation(run: &mut Run, name: &str, path: &Path) -> Value {
    run.event(
        &format!("backup:{name}:{}", path.display()),
        &format!("config_{name}"),
    )
}
fn file_bytes(f: &Fixture) -> (Vec<u8>, Vec<u8>) {
    (
        fs::read(f.paths.settings()).unwrap(),
        fs::read(f.paths.data.join("named-workspaces.json")).unwrap(),
    )
}
fn safety_copies(f: &Fixture) -> usize {
    fs::read_dir(&f.root)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("OrielFolder-before-import-")
        })
        .count()
}
fn close(run: &mut Run) {
    for e in run
        .events()
        .iter()
        .filter(|e| e["event"] == "window_created")
    {
        let hwnd = HWND(e["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _);
        let mut pid = 0;
        // SAFETY: only close HWNDs that still belong to this isolated child.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == run.child.id() {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(2), LPARAM(0));
            }
        }
    }
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(status) = run.child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(Instant::now() < until, "backup fixture exit timeout");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn export_defaults_and_workspace_then_restore_live_in_two_windows() {
    let f = fixture();
    let path = f.root.join("configuration.json");
    let mut run = start(
        &f,
        &format!(
            "tab:window+settings:open:general+backup:export:{}",
            path.display()
        ),
        None,
    );
    run.wait(|e| count(e, "window_created") == 2);
    let exported = run
        .wait(|e| count(e, "config_export") > 0)
        .into_iter()
        .find(|e| e["event"] == "config_export")
        .unwrap();
    assert_eq!(exported["result"], "ok");
    let bytes = fs::read(&path).unwrap();
    let doc: Value = json::from_slice(&bytes).unwrap();
    assert_eq!(doc["format"], "OrielFolder Configuration");
    assert_eq!(doc["version"], 1);
    assert_eq!(doc["preferences"]["ShowFileExtensions"], true);
    assert_eq!(doc["workspaces"][0]["name"], "Example");
    backup::parse(&bytes).unwrap();
    for (key, v) in [
        ("Theme", json!("dark")),
        ("Language", json!("zh-Hans")),
        ("SidebarShowHome", json!(false)),
    ] {
        let before = count(&run.events(), "settings_changed");
        run.hook(&format!("settings:set:{key}={v}"));
        run.wait(|e| count(e, "settings_changed") > before);
    }
    for no in ["1", "2"] {
        assert_eq!(value(&mut run, no, "Theme"), "dark");
    }
    let imported = operation(&mut run, "import", &path);
    assert_eq!(imported["result"], "ok");
    let state = run.event("backup:state", "backup_state");
    let last = object(&state, "last");
    let safety = Path::new(last["safety"].as_str().unwrap());
    assert!(safety.exists());
    assert_eq!(
        safety.parent().unwrap().canonicalize().unwrap(),
        path.parent().unwrap().canonicalize().unwrap()
    );
    let safety_doc: Value = json::from_slice(&fs::read(safety).unwrap()).unwrap();
    assert_eq!(safety_doc["preferences"]["Theme"], "dark");
    run.wait(|e| {
        ["1", "2"].iter().all(|no| {
            e.iter().any(|e| {
                e["event"] == "settings_applied"
                    && e["window"].as_str().unwrap_or("1") == *no
                    && e["generation"] == imported["generation"]
            })
        })
    });
    for no in ["1", "2"] {
        assert_eq!(value(&mut run, no, "Theme"), "light");
        assert_eq!(value(&mut run, no, "Language"), "en");
        assert_eq!(value(&mut run, no, "SidebarShowHome"), true);
        assert_eq!(
            event_to(&mut run, no, "settings:state", "settings_state")["sidebar_home"],
            "true"
        );
    }
    let ui = run.state();
    assert_eq!(ui["backup_busy"], "false");
    assert_eq!(object(&ui, "backup")["last"]["result"], "ok");
    close(&mut run);
}

#[test]
fn invalid_files_and_oversize_input_do_not_write_safety_or_change_stores() {
    let f = fixture();
    let mut run = start(&f, "settings:open:general", None);
    let truncated = f.root.join("truncated.json");
    fs::write(&truncated, b"{\"format\":").unwrap();
    let invalid = f.root.join("autosave.json");
    let mut doc = backup::export_document(&Default::default(), &[]);
    doc["workspaces"] = json!([{"id":"_autosave"}]);
    fs::write(&invalid, json::to_vec(&doc).unwrap()).unwrap();
    let oversized = f.root.join("too-large.json");
    fs::File::create(&oversized)
        .unwrap()
        .set_len((backup::MAX_DOCUMENT_BYTES + 1) as u64)
        .unwrap();
    for path in [truncated, invalid, oversized] {
        let before = file_bytes(&f);
        let copies = safety_copies(&f);
        let changes = count(&run.events(), "settings_changed");
        assert_eq!(operation(&mut run, "import", &path)["result"], "invalid");
        assert_eq!(file_bytes(&f), before);
        assert_eq!(safety_copies(&f), copies);
        assert_eq!(count(&run.events(), "settings_changed"), changes);
    }
    close(&mut run);
}

#[test]
fn injected_settings_workspace_and_safety_failures_preserve_files_and_live_state() {
    for failure in ["settings", "workspaces", "safety"] {
        let f = fixture();
        let mut run = start(&f, "settings:open:general", Some(failure));
        let path = f.root.join("import.json");
        let workspaces = NamedWorkspaceStore::new(&f.paths.data)
            .snapshot_for_backup()
            .unwrap();
        let mut doc = backup::export_document(&Default::default(), &workspaces);
        doc["preferences"]["Theme"] = json!("dark");
        fs::write(&path, json::to_vec(&doc).unwrap()).unwrap();
        let before = file_bytes(&f);
        let changes = count(&run.events(), "settings_changed");
        let result = operation(&mut run, "import", &path);
        assert_eq!(result["result"], "failed");
        assert_eq!(file_bytes(&f), before);
        assert_eq!(count(&run.events(), "settings_changed"), changes);
        assert_eq!(value(&mut run, "1", "Theme"), "light");
        assert_eq!(
            result["kind"],
            if failure == "safety" {
                "safety_failed"
            } else {
                "write_failed"
            }
        );
        close(&mut run);
    }
}

#[test]
fn legacy_preview_reports_ignored_keys_and_import_applies_normalized_values() {
    let f = fixture();
    let mut run = start(&f, "settings:open:general", None);
    // Keep the import source under the existing hook allowlist even with an isolated profile.
    let input = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../build/m99-tests")
        .join(f.root.file_name().unwrap());
    fs::create_dir_all(&input).unwrap();
    let path = input.join("legacy.json");
    fs::write(
        &path,
        include_bytes!("../../oriel-core/tests/fixtures/legacy-config-span-v1.json"),
    )
    .unwrap();
    let before = file_bytes(&f);
    let preview = run.event(
        &format!("backup:import-preview:{}", path.display()),
        "backup_preview",
    );
    assert_eq!(preview["result"], "ok");
    assert_eq!(
        object(&preview, "ignored"),
        json!([
            "EnableCrashReporting",
            "EnableWasdNavigation",
            "ListShowDate",
            "ListShowSize",
            "ShowDeveloperMenu",
            "StartupBehavior",
            "ViewGroupBy"
        ])
    );
    assert!(!object(&preview, "adjusted").as_array().unwrap().is_empty());
    assert_eq!(file_bytes(&f), before);
    assert_eq!(safety_copies(&f), 0);
    assert_eq!(operation(&mut run, "import", &path)["result"], "ok");
    assert_eq!(value(&mut run, "1", "iconFontScale"), 2.5);
    assert_eq!(value(&mut run, "1", "density"), "4");
    assert_eq!(value(&mut run, "1", "listColumnWidth"), 500);
    assert_eq!(value(&mut run, "1", "millerSortColumn"), "Modified");
    close(&mut run);
}

#[test]
fn one_mib_import_reports_worker_and_ui_timings_without_a_ci_timing_assertion() {
    let f = fixture();
    let mut run = start(&f, "settings:open:general", None);
    let path = f.root.join("one-mib.json");
    let mut doc = backup::export_document(&Default::default(), &[]);
    let paths: Vec<_> = (0..4096)
        .map(|i| format!("C:\\Example\\{i}{}", "x".repeat(250)))
        .collect();
    doc["preferences"]["FavoritesOrderJson"] = json!(json::to_string(&paths).unwrap());
    let bytes = json::to_vec(&doc).unwrap();
    assert!(bytes.len() >= 1024 * 1024 && bytes.len() < backup::MAX_DOCUMENT_BYTES);
    fs::write(&path, bytes).unwrap();
    let e = operation(&mut run, "import", &path);
    assert_eq!(e["result"], "ok");
    println!(
        "M9.10 1MiB import: ms={}, parse_ms={}, safety_ms={}, apply_ms={}, ui_ms={}",
        number(&e, "ms"),
        number(&e, "parse_ms"),
        number(&e, "safety_ms"),
        number(&e, "apply_ms"),
        number(&e, "ui_ms")
    );
    let exported = operation(&mut run, "export", &f.root.join("one-mib-export.json"));
    assert_eq!(exported["result"], "ok");
    println!(
        "M9.10 1MiB export: ms={}, ui_ms={}",
        number(&exported, "ms"),
        number(&exported, "ui_ms")
    );
    close(&mut run);
}

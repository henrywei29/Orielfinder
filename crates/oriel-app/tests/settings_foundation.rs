//! Exercise the real Dev binary, its two UI threads, hook forwarding and sidebar state.
#![cfg(not(feature = "release"))]
use oriel_core::json::{self, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW, WM_CLOSE},
};

struct Run {
    child: Child,
    output: PathBuf,
}
impl Run {
    fn events(&self) -> Vec<Value> {
        fs::read_to_string(&self.output)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| json::from_str(line).ok())
            .collect()
    }
    fn close(&mut self) {
        for event in self
            .events()
            .iter()
            .filter(|e| e["event"] == "window_created")
        {
            let hwnd = HWND(event["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _);
            let mut owner = 0;
            // SAFETY: query then post only to windows still belonging to this test's child.
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut owner));
                if owner == self.child.id() {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(2), LPARAM(0));
                }
            }
        }
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        self.close();
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
fn fixture() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "m91-app-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).unwrap();
    root
}
#[test]
fn recent_home_two_windows_remove_clear_and_restart() {
    let root = fixture();
    let data = root.join("OrielFolderDev");
    let first = root.join("first");
    let second = root.join("second");
    for dir in [&data, &first, &second] {
        fs::create_dir(dir).unwrap();
    }
    let settings = data.join("settings.json");
    fs::write(
        &settings,
        json::to_vec(&json::json!({
            "RecentFoldersJson": [first, second]
        }))
        .unwrap(),
    )
    .unwrap();
    let zip = root.join("sample.zip");
    let mut empty_zip = [0u8; 22];
    empty_zip[..4].copy_from_slice(b"PK\x05\x06");
    fs::write(&zip, empty_zip).unwrap();
    let scope = format!("imp008-{}", std::process::id());
    assert!(oriel_core::identity::valid_scope(&scope));
    for (name, ops, windows, counts) in [
        (
            "edit.jsonl",
            "ops=tab:window+recent:add-zip+recent:open-first+recent:return+recent:remove-first+recent:clear",
            2,
            // Adding and then opening the ZIP refreshes its timestamp in both windows.
            &[2, 3, 3, 2, 0][..],
        ),
        ("restart.jsonl", "ops=recent:state", 1, &[0][..]),
    ] {
        let output = root.join(name);
        let child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
            .env("ORIEL_NO_ONBOARDING", "1")
            .env("LOCALAPPDATA", &root)
            .env("ORIEL_INSTANCE_SCOPE", &scope)
            .env_remove("ORIEL_RECENT_DIR")
            .env("ORIEL_INDEX_ROOTS", &first)
            .arg("::home::")
            .arg("--out")
            .arg(&output)
            .args(["--test-hook", ops, "--exit-after-ms", "20000"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut run = Run { child, output };
        let until = Instant::now() + Duration::from_secs(16);
        loop {
            let events = run.events();
            let observed = (1..=windows)
                .map(|window| {
                    events
                        .iter()
                        .filter(|e| {
                            e["event"] == "recent_home_cards"
                                && e["window"].as_str().unwrap_or("1") == window.to_string()
                        })
                        .map(|e| e["count"].as_str().unwrap().parse::<usize>().unwrap())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            let opened=events.iter().any(|e|e["event"]=="recent_archive_opened");
            if observed.iter().all(|v| v == counts) && (windows==1 || opened) {
                break;
            }
            assert!(Instant::now()<until,"{name} home counts {observed:?}, archive opened: {opened}");
            std::thread::sleep(Duration::from_millis(30));
        }
        run.close();
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = run.child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            assert!(Instant::now() < until, "isolated child did not close");
            std::thread::sleep(Duration::from_millis(20));
        }
        let saved: Value = json::from_slice(&fs::read(&settings).unwrap()).unwrap();
        assert_eq!(saved["RecentFoldersJson"], json::json!([]));
        assert_eq!(saved["RecentItemsJson"]["items"], json::json!([]));
        assert!(saved["RecentItemsJson"]["cleared"].as_u64().unwrap() > 0);
        assert!(first.is_dir() && second.is_dir() && zip.is_file());
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn two_windows_receive_one_change_and_secondary_sidebar_hides() {
    let root = fixture();
    let folder = root.join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("sample.txt"), b"M9.1").unwrap();
    let output = root.join("events.jsonl");
    let scope = format!("m91-{:x}", std::process::id());
    assert!(oriel_core::identity::valid_scope(&scope));
    let child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
        .env("ORIEL_NO_ONBOARDING", "1")
        .env("LOCALAPPDATA", &root)
        .env("ORIEL_INSTANCE_SCOPE", scope)
        .env("ORIEL_INDEX_ROOTS", &folder)
        .arg(&folder)
        .arg("--out")
        .arg(&output)
        .args([
            "--test-hook",
            "ops=tab:window+settings:set:SidebarShowHome=false+settings:state",
            "--exit-after-ms",
            "16000",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut run = Run { child, output };
    let until = Instant::now() + Duration::from_secs(14);
    let events = loop {
        let events = run.events();
        if events.iter().any(|e| {
            e["event"] == "settings_changed"
                && e["keys"] == "SidebarShowHome"
                && e["windows"] == "2"
        }) {
            break events;
        }
        assert!(
            Instant::now() < until,
            "two-window settings event missing: {events:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    let applied: Vec<_> = events
        .iter()
        .filter(|e| {
            e["event"] == "settings_applied"
                && e["keys"]
                    .as_str()
                    .is_some_and(|s| s.contains("SidebarShowHome"))
        })
        .collect();
    assert_eq!(applied.len(), 2, "{events:?}");
    assert!(applied.iter().all(|e| e["sidebar_home"] == "false"));
    assert!(applied.iter().any(|e| e["window"] == "2"));
    run.close();
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = run.child.try_wait().unwrap() {
            assert!(status.success(), "{status}");
            break;
        }
        assert!(Instant::now() < until, "isolated child did not close");
        std::thread::sleep(Duration::from_millis(10));
    }
    let settings: Value =
        json::from_slice(&fs::read(root.join("OrielFolderDev/settings.json")).unwrap()).unwrap();
    assert_eq!(settings["SidebarShowHome"], false);
    drop(run);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn sidebar_order_drag_sync_cancel_and_restart() {
    let root = fixture();
    let folder = root.join("folder");
    fs::create_dir(&folder).unwrap();
    let scope = format!("imp005-{:x}", std::process::id());
    assert!(oriel_core::identity::valid_scope(&scope));
    let launch = |name: &str, ops: &str| {
        let output = root.join(name);
        let child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
            .env("ORIEL_NO_ONBOARDING", "1")
            .env("LOCALAPPDATA", &root)
            .env("ORIEL_INSTANCE_SCOPE", &scope)
            .env("ORIEL_INDEX_ROOTS", &folder)
            .arg(&folder)
            .arg("--out")
            .arg(&output)
            .args(["--test-hook", ops, "--exit-after-ms", "20000"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Run { child, output }
    };
    let finish = |mut run: Run, ready: fn(&[Value]) -> bool| {
        let until = Instant::now() + Duration::from_secs(16);
        loop {
            if ready(&run.events()) {
                break;
            }
            assert!(Instant::now() < until, "sidebar event timeout");
            std::thread::sleep(Duration::from_millis(25));
        }
        run.close();
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = run.child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            assert!(Instant::now() < until, "child did not close");
            std::thread::sleep(Duration::from_millis(20));
        }
        run.events()
    };
    let events = finish(
        launch(
            "drag.jsonl",
            "ops=tab:window+side:drag_cancel:Red:Orange+side:drag_esc:Red:Orange+side:drag:labels:favorites+side:state",
        ),
        |events| {
            events.iter().any(|e| {
                e["event"] == "sidebar_order"
                    && e["window"] == "2"
                    && e["sections"]
                        .as_str()
                        .is_some_and(|v| v.starts_with("labels,favorites"))
            }) && events.iter().any(|e| e["event"] == "sidebar_state")
        },
    );
    assert!(events
        .iter()
        .any(|e| e["event"] == "sidebar_drag" && e["result"] == "cancelled"));
    assert!(events.iter().any(|e| e["event"] == "sidebar_drag"
        && e["result"] == "esc_cancelled"
        && e["owns_pointer"] == "false"
        && e["timer_stopped"] == "true"
        && e["clicked"] == "false"));
    let settings: Value =
        json::from_slice(&fs::read(root.join("OrielFolderDev/settings.json")).unwrap()).unwrap();
    let layout: Value = json::from_str(settings["SidebarLayoutJson"].as_str().unwrap()).unwrap();
    assert_eq!(layout[0]["section"], "labels");
    assert_eq!(layout[1]["section"], "favorites");
    // The two cancelled drags saved nothing about the labels.
    assert_eq!(layout[0]["entries"].as_array().unwrap().len(), 0);
    // Version 2.0.4 finds its own order untouched.
    for key in ["SidebarLabelOrderJson", "SidebarSectionOrderJson"] {
        assert_eq!(settings[key].as_str().unwrap_or("[]"), "[]", "{key}");
    }
    let restarted = finish(
        launch(
            "restart.jsonl",
            "ops=side:state+side:drag:Red:Orange+side:state",
        ),
        |events| {
            events
                .iter()
                .filter(|e| e["event"] == "sidebar_state")
                .count()
                >= 2
        },
    );
    let states: Vec<_> = restarted
        .iter()
        .filter(|e| e["event"] == "sidebar_state")
        .collect();
    let primary = events
        .iter()
        .find(|e| e["event"] == "sidebar_state")
        .unwrap();
    let secondary = events
        .iter()
        .rev()
        .find(|e| e["event"] == "sidebar_order" && e["window"] == "2")
        .unwrap();
    assert_eq!(primary["sections"], secondary["sections"]);
    assert_eq!(primary["sections"], states[0]["sections"]);
    assert_eq!(
        states[0]["labels"],
        "Red,Orange,Yellow,Green,Blue,Purple,Gray"
    );
    assert_eq!(
        states[1]["labels"],
        "Orange,Red,Yellow,Green,Blue,Purple,Gray"
    );
    fs::remove_dir_all(&root).unwrap();
    assert!(!root.exists());
}

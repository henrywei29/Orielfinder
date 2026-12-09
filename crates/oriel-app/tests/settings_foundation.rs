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

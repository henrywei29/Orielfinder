use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::{
    core::*,
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
};
struct Fixture {
    base: PathBuf,
    child: Option<Child>,
}
#[test]
fn fixtures_created_at_the_same_time_have_private_event_files() {
    let time = SystemTime::now();
    let first = Fixture::at(time);
    let second = Fixture::at(time);
    fs::write(first.base.join("events.jsonl"), b"first").unwrap();
    assert!(!second.base.join("events.jsonl").exists());
}
impl Fixture {
    fn new() -> Self {
        Self::at(SystemTime::now())
    }
    fn at(time: SystemTime) -> Self {
        static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let base = oriel_core::test_root::runs("m24").join(format!(
            "m24-{}-{}-{}",
            std::process::id(),
            time.duration_since(UNIX_EPOCH).unwrap().as_nanos(),
            NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&base).unwrap();
        fs::create_dir(base.join("folder")).unwrap();
        Self { base, child: None }
    }
    fn launch(&mut self, args: &[&str]) {
        let profile = self.base.join("profile");
        let data = profile.join(oriel_core::identity::CURRENT.data_dir_name);
        fs::create_dir_all(&data).unwrap();
        let settings = data.join("settings.json");
        if !settings.exists() {
            fs::write(&settings, br#"{"version":1,"MinimizeToTray":false}"#).unwrap();
        }
        self.child = Some(
            Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
                .env("ORIEL_NO_ONBOARDING", "1")
                .env("LOCALAPPDATA", &profile)
                .args(["--new-instance", "--out"])
                .arg(self.base.join("events.jsonl"))
                .args(args)
                .spawn()
                .unwrap(),
        );
    }
    fn text(&self) -> String {
        fs::read_to_string(self.base.join("events.jsonl")).unwrap_or_default()
    }
    fn wait(&mut self, predicate: impl Fn(&str) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let text = self.text();
            if predicate(&text) {
                return;
            }
            assert!(
                self.child.as_mut().unwrap().try_wait().unwrap().is_none(),
                "child exited: {text}"
            );
            assert!(Instant::now() < deadline, "event timed out: {text}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn hwnd(&self) -> HWND {
        self.find_hwnd().expect("test window missing")
    }
    fn find_hwnd(&self) -> Option<HWND> {
        let pid = self.child.as_ref().unwrap().id();
        let mut after = HWND::default();
        // SAFETY: read-only lookup of this fixture's own process, no input injection.
        unsafe {
            while let Ok(h) = FindWindowExW(
                HWND::default(),
                after,
                &HSTRING::from(oriel_core::identity::CURRENT.window_class),
                PCWSTR::null(),
            ) {
                let mut owner = 0;
                GetWindowThreadProcessId(h, Some(&mut owner));
                if owner == pid {
                    return Some(h);
                }
                after = h;
            }
        }
        None
    }
    fn navigate(&self, path: &Path) {
        let payload =
            oriel_core::ipc::encode(&path.to_string_lossy().encode_utf16().collect::<Vec<_>>())
                .unwrap();
        let cds = COPYDATASTRUCT {
            dwData: oriel_core::ipc::COPYDATA_MAGIC,
            cbData: payload.len() as u32,
            lpData: payload.as_ptr() as *mut _,
        };
        let mut reply = 0;
        // SAFETY: versioned normal IPC to the fixture's own child, bounded send.
        unsafe {
            assert_ne!(
                SendMessageTimeoutW(
                    self.hwnd(),
                    WM_COPYDATA,
                    WPARAM(0),
                    LPARAM((&cds as *const COPYDATASTRUCT) as isize),
                    SMTO_ABORTIFHUNG,
                    1000,
                    Some(&mut reply)
                )
                .0,
                0
            );
        }
    }
    fn close(&mut self) {
        if self.child.as_mut().unwrap().try_wait().unwrap().is_none() {
            if let Some(hwnd) = self.find_hwnd() {
                // SAFETY: normal close of only this fixture's child. An auto-exit
                // benchmark may already have destroyed HWND before process exit.
                unsafe {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(status) = self.child.as_mut().unwrap().try_wait().unwrap() {
                assert!(status.success(), "{}", self.text());
                return;
            }
            assert!(Instant::now() < deadline, "normal close timeout");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        // Limit cleanup to our own direct child of the fixture directory.
        if self.base.parent() == Some(oriel_core::test_root::runs("m24").as_path()) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }
}
#[test]
fn watcher_add_rename_delete_keeps_selection_and_navigation_stops_old_watcher() {
    let mut f = Fixture::new();
    let folder = f.base.join("folder");
    fs::write(folder.join("selected.txt"), b"x").unwrap();
    fs::write(folder.join("other.txt"), b"x").unwrap();
    f.launch(&[
        folder.to_str().unwrap(),
        "--test-hook",
        "select=selected.txt",
    ]);
    f.wait(|s| s.contains("\"event\":\"watcher_ready\""));
    fs::write(folder.join("added.txt"), b"x").unwrap();
    f.wait(|s| {
        s.lines().any(|l| {
            l.contains("\"event\":\"list_synced\"")
                && l.contains("\"added\":\"1\"")
                && l.contains("\"selected\":\"1\"")
        })
    });
    fs::rename(folder.join("selected.txt"), folder.join("renamed.txt")).unwrap();
    f.wait(|s| {
        s.lines()
            .any(|l| l.contains("\"renamed\":\"1\"") && l.contains("\"selected\":\"1\""))
    });
    fs::remove_file(folder.join("renamed.txt")).unwrap();
    f.wait(|s| {
        s.lines()
            .any(|l| l.contains("\"removed\":\"1\"") && l.contains("\"selected\":\"0\""))
    });
    let next = f.base.join("next");
    fs::create_dir(&next).unwrap();
    f.navigate(&next);
    f.wait(|s| {
        s.contains("\"event\":\"watcher_stopped\"")
            && s.matches("\"event\":\"watcher_ready\"").count() >= 2
    });
    f.close();
}
#[test]
fn continuous_writes_update_the_list_midway_and_keep_selection() {
    fn additions(events: &str) -> impl Iterator<Item = usize> + '_ {
        events
            .lines()
            .filter(|line| line.ends_with('}') && line.contains("\"event\":\"list_synced\""))
            .map(|line| {
                assert!(
                    line.contains("\"selected\":\"1\""),
                    "selection lost: {line}"
                );
                line.split_once("\"added\":\"")
                    .and_then(|(_, rest)| rest.split_once('"'))
                    .and_then(|(count, _)| count.parse::<usize>().ok())
                    .unwrap_or_else(|| panic!("invalid added count: {line}"))
            })
    }

    let mut f = Fixture::new();
    let folder = f.base.join("folder");
    fs::write(folder.join("selected.txt"), b"x").unwrap();
    f.launch(&[
        folder.to_str().unwrap(),
        "--test-hook",
        "select=selected.txt",
    ]);
    f.wait(|s| s.contains("\"event\":\"watcher_ready\""));

    let mut midway = 0;
    for i in 0..40 {
        std::thread::sleep(Duration::from_millis(100));
        let count = additions(&f.text()).filter(|&added| added > 0).count();
        midway = midway.max(count);
        fs::write(folder.join(format!("added-{i}.txt")), b"x").unwrap();
    }
    assert!(
        midway >= 2,
        "expected at least two list_synced events with additions and selected=1 before the last write, got {midway}"
    );
    f.wait(|s| additions(s).sum::<usize>() == 40);
    f.close();
}
#[test]
fn explicit_refresh_uses_f5_path_without_a_watcher() {
    let mut f = Fixture::new();
    let folder = f.base.join("folder");
    f.launch(&[
        folder.to_str().unwrap(),
        "--test-hook",
        "refresh_after_ms=2000;no_watch",
    ]);
    f.wait(|s| s.contains("\"event\":\"first_list_frame\""));
    fs::write(folder.join("external.txt"), b"x").unwrap();
    f.wait(|s| {
        s.contains("\"event\":\"folder_refresh_requested\"")
            && s.contains("\"explicit\":\"true\"")
            && s.lines()
                .any(|l| l.contains("\"event\":\"list_synced\"") && l.contains("\"entries\":\"1\""))
    });
    assert!(!f.text().contains("watcher_started"));
    f.close();
}
#[test]
fn navigation_bench_emits_cold_and_five_warm_samples_per_folder() {
    let mut f = Fixture::new();
    let a = f.base.join("folder");
    let b = f.base.join("second");
    fs::create_dir(&b).unwrap();
    fs::write(a.join("a.txt"), b"x").unwrap();
    let paths = format!("{};{}", a.display(), b.display());
    f.launch(&["--nav-bench", &paths]);
    f.wait(|s| s.matches("\"event\":\"nav_bench_summary\"").count() == 4);
    let s = f.text();
    assert_eq!(
        s.lines()
            .filter(|l| l.contains("\"event\":\"nav_bench\"") && l.contains("\"pass\":\"cold\""))
            .count(),
        2
    );
    assert_eq!(
        s.lines()
            .filter(|l| l.contains("\"event\":\"nav_bench\"") && l.contains("\"pass\":\"warm\""))
            .count(),
        10
    );
    for line in s.lines().filter(|l| l.contains("\"event\":\"nav_bench\"")) {
        assert!(
            line.contains("data_ms") && line.contains("frame_ms") && line.contains("from_cache")
        );
    }
    f.close();
}

#[test]
fn bench_parent_target_is_not_preloaded_before_its_cold_sample() {
    let mut f = Fixture::new();
    let a = f.base.join("folder");
    let paths = format!("{};{}", a.display(), f.base.display());
    f.launch(&["--nav-bench", &paths]);
    f.wait(|s| s.matches("\"event\":\"nav_bench_summary\"").count() == 4);
    let s = f.text();
    for line in s
        .lines()
        .filter(|l| l.contains("\"event\":\"nav_bench\"") && l.contains("\"pass\":\"cold\""))
    {
        assert!(
            line.contains("\"from_cache\":\"false\""),
            "cold directory was already visited: {line}"
        );
    }
    f.close();
}

#[test]
fn initial_error_page_commits_title_and_retry_recovers_created_folder() {
    let mut f = Fixture::new();
    let missing = f.base.join("missing");
    f.launch(&[
        missing.to_str().unwrap(),
        "--test-hook",
        "refresh_after_ms=2000",
    ]);
    f.wait(|s| s.contains("\"event\":\"folder_error_shown\"") && s.contains("FolderNotFound"));
    f.wait(|s| s.contains("\"event\":\"edit_ready\""));
    let hwnd = f.hwnd();
    let mut title = [0u16; 256];
    // SAFETY: read-only title query of this fixture's own child.
    let n = unsafe { GetWindowTextW(hwnd, &mut title) }.max(0) as usize;
    assert_eq!(
        String::from_utf16_lossy(&title[..n]),
        format!("missing - {}", oriel_core::identity::CURRENT.display_name)
    );
    assert!(!f.text().contains("watcher_started"));
    fs::create_dir(&missing).unwrap();
    fs::write(missing.join("recovered.txt"), b"x").unwrap();
    f.wait(|s| {
        s.contains("\"event\":\"folder_refresh_requested\"")
            && s.contains("\"event\":\"list_data_ready\"")
            && s.contains("\"entries\":\"1\"")
    });
    f.close();
}

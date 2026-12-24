#[path = "support/instance_scope.rs"]
mod instance_scope;
#[path = "support/isolated.rs"]
mod isolated;
use oriel_core::{identity::CURRENT, ipc};
use std::{
    fs,
    path::PathBuf,
    process::{Child, Command},
    sync::RwLock,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

// Only the update exit budget needs an isolated run. Take the guard before
// spawning children so they are reaped before the guard is released.
static DEV_RUNS: RwLock<()> = RwLock::new(());

struct BoundedChild(Child);
impl BoundedChild {
    fn id(&self) -> u32 {
        self.0.id()
    }
    fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(status) = self.0.try_wait()? {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                isolated::kill_dev(&mut self.0)?; // Only this test's own child, after its normal exit deadline.
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "GUI test child exceeded 20 s",
                ));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
impl Drop for BoundedChild {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_some() {
            return;
        }
        if let Some(hwnd) = window_for(self.0.id()) {
            // SAFETY: normal close of this guard's own subprocess only.
            unsafe {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if self.0.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = isolated::kill_dev(&mut self.0); // Panic/timeout cleanup cannot orphan a hung test child.
    }
}
use windows::{
    core::*,
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
};

fn temp(label: &str) -> PathBuf {
    static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = isolated::root(PathBuf::from(env!("CARGO_TARGET_TMPDIR"))).join(format!(
        "{label}-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    dir
}
fn ensure_no_tray(base: &std::path::Path) {
    let data = base.join(CURRENT.data_dir_name);
    let settings = data.join("settings.json");
    if !settings.exists() {
        fs::create_dir_all(&data).unwrap();
        fs::write(settings, br#"{"version":1,"MinimizeToTray":false}"#).unwrap();
    }
}
fn launch_in(scope: &str, base: &std::path::Path, extra: &[&str]) -> BoundedChild {
    fs::create_dir_all(base.join("index-root")).unwrap();
    ensure_no_tray(base);
    BoundedChild(
        Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
            .env("ORIEL_NO_ONBOARDING", "1")
            .env("LOCALAPPDATA", base)
            // No-target launches fall back to USERPROFILE when the fixture has no settings.
            .env("USERPROFILE", base)
            .env("ORIEL_INDEX_ROOTS", base.join("index-root"))
            .env("ORIEL_INSTANCE_SCOPE", scope)
            .arg("--out")
            .arg(base.join("perf.jsonl"))
            .args(extra)
            .spawn()
            .unwrap(),
    )
}
fn windows_for(pid: u32) -> Vec<HWND> {
    let class = HSTRING::from(CURRENT.window_class);
    let mut after = HWND::default();
    let mut found = Vec::new();
    // SAFETY: query only, enumerating matching top-level windows with valid strings.
    unsafe {
        while let Ok(hwnd) = FindWindowExW(HWND::default(), after, &class, PCWSTR::null()) {
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner == pid {
                found.push(hwnd);
            }
            after = hwnd;
        }
    }
    found
}
fn window_for(pid: u32) -> Option<HWND> {
    windows_for(pid).into_iter().next()
}
fn wait_until(mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}
fn perf(base: &std::path::Path) -> String {
    fs::read_to_string(base.join("perf.jsonl")).unwrap_or_default()
}
fn wait_event(base: &std::path::Path, event: &str) -> bool {
    wait_until(|| perf(base).contains(event))
}
fn close(hwnd: HWND) {
    // SAFETY: normal close of this test's own subprocess window.
    unsafe {
        let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}
/// The HWND a window reported in its `window_created` event (`window` = n ≥ 2).
fn created_hwnd(log: &str, window: Option<u32>) -> HWND {
    let line = log
        .lines()
        .filter(|l| l.contains(r#""event":"window_created""#))
        .find(|l| match window {
            Some(n) => l.contains(&format!(r#""window":"{n}""#)),
            None => !l.contains(r#""window":"#),
        })
        .unwrap_or_else(|| panic!("window_created missing: {log}"));
    let raw = line
        .split(r#""hwnd":""#)
        .nth(1)
        .and_then(|r| r.split('"').next())
        .and_then(|v| v.parse::<isize>().ok())
        .unwrap();
    HWND(raw as *mut _)
}

#[test]
fn network_close_releases_state_and_forwarding_before_process_rundown() {
    let _guard = DEV_RUNS.read().unwrap_or_else(|e| e.into_inner());
    let scope = instance_scope::new();
    let base = temp("network-release");
    fs::create_dir_all(base.join("index-root")).unwrap();
    fs::create_dir(base.join("folder")).unwrap();
    ensure_no_tray(&base);
    let launch = |output: &str, extra: &[&str]| {
        BoundedChild(
            Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
                .env("ORIEL_NO_ONBOARDING", "1")
                .env("LOCALAPPDATA", &base)
                .env("USERPROFILE", &base)
                .env("ORIEL_INDEX_ROOTS", base.join("index-root"))
                .env("ORIEL_INSTANCE_SCOPE", &scope)
                .arg(base.join("folder"))
                .arg("--out")
                .arg(base.join(output))
                .args(extra)
                .spawn()
                .unwrap(),
        )
    };
    let read = |name: &str| fs::read_to_string(base.join(name)).unwrap_or_default();
    let mut first = launch("first.jsonl", &["--test-hook", "ops=network:dialog:open"]);
    assert!(wait_until(|| read("first.jsonl")
        .lines()
        .any(|line| line.contains(r#""event":"network_dialog""#)
            && line.contains(r#"\"busy\":true"#))));
    let hwnd = created_hwnd(&read("first.jsonl"), None);
    close(hwnd);
    // Observe this test-owned HWND; no desktop enumeration or input injection.
    assert!(wait_until(|| !unsafe { IsWindow(hwnd) }.as_bool()));
    let mut second = launch("second.jsonl", &["--exit-after-ms", "350"]);
    assert!(wait_until(|| read("first.jsonl").contains("exit_released")));
    // The forwarding HWND must be destroyed, even if native process rundown continues.
    let class = HSTRING::from(oriel_core::identity::scoped(
        CURRENT.hub_class,
        Some(&scope),
    ));
    let mut after = HWND::default();
    // SAFETY: read-only message-window queries scoped to this test's subprocess.
    unsafe {
        while let Ok(hub) = FindWindowExW(HWND_MESSAGE, after, &class, PCWSTR::null()) {
            let mut pid = 0;
            GetWindowThreadProcessId(hub, Some(&mut pid));
            assert_ne!(
                pid,
                first.id(),
                "released process still owns a forwarding endpoint"
            );
            after = hub;
        }
    }
    let released_log = read("first.jsonl");
    // A worker may retain PerfWriter clones, but the physical file is closed now.
    use std::os::windows::fs::OpenOptionsExt;
    drop(
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(base.join("first.jsonl"))
            .unwrap(),
    );
    assert!(second.wait().unwrap().success());
    assert!(first.wait().unwrap().success());
    let first_log = read("first.jsonl");
    assert_eq!(
        first_log, released_log,
        "output changed after exit_released"
    );
    let second_log = read("second.jsonl");
    assert!(second_log.contains("first_frame"), "{second_log}");
    assert!(
        !second_log.contains("forwarded_to_existing"),
        "{second_log}"
    );
    assert!(!first_log.contains("forward_received"), "{first_log}");
    let time = |event: &str| {
        first_log
            .lines()
            .find(|line| line.contains(&format!(r#""event":"{event}""#)))
            .unwrap_or_else(|| panic!("{event} missing: {first_log}"))
            .split(r#""t_ms":"#)
            .nth(1)
            .unwrap()
            .split([',', '}'])
            .next()
            .unwrap()
            .parse::<f64>()
            .unwrap()
    };
    // Timing acceptance uses the optimized Dev build on the desktop, separately
    // from this parallel debug harness. This regression checks release ordering.
    assert!(
        time("exit_released") >= time("shutdown_done"),
        "{first_log}"
    );
    assert!(
        time("shutdown_done") >= time("close_requested"),
        "{first_log}"
    );
    assert!(first_log
        .lines()
        .last()
        .unwrap()
        .contains(r#""event":"exit_released""#));
    // The next instance reads and writes the very same settings/session file.
    let paths = oriel_core::paths::AppPaths::from_local_app_data(base);
    assert!(oriel_core::settings::Settings::load(&paths.settings()).is_ok());
    assert!(!second_log.contains("settings_save_error"), "{second_log}");
}

#[test]
fn second_instance_forwards_a_new_tab_only_to_primary_and_current_folder_query_reads_child() {
    let _guard = DEV_RUNS.read().unwrap_or_else(|e| e.into_inner());
    let scope = instance_scope::new();
    let launch = |base: &std::path::Path, extra: &[&str]| launch_in(&scope, base, extra);
    let a = temp("primary");
    let b = temp("secondary");
    let decoy = temp("bypass");
    let forwarded = a.join("中文 转发");
    fs::create_dir(&forwarded).unwrap();
    let mut first = launch(&a, &["--exit-after-ms", "9000"]);
    assert!(
        wait_event(&a, "edit_ready"),
        "primary did not start: {}",
        perf(&a)
    );
    // A newer bypass window must never receive the single-instance request.
    let mut other = launch(&decoy, &["--new-instance", "--exit-after-ms", "4500"]);
    assert!(wait_event(&decoy, "edit_ready"));
    let start = Instant::now();
    let status = launch(&b, &[forwarded.to_str().unwrap(), "--exit-after-ms", "500"])
        .wait()
        .unwrap();
    assert!(status.success());
    assert!(start.elapsed() < Duration::from_secs(3));
    let sent = fs::read_to_string(b.join("perf.jsonl")).unwrap();
    assert!(sent.contains("forwarded_to_existing"), "{sent}");
    // A folder from a second process opens a new tab (M5.3), not a navigation.
    assert!(wait_event(&a, "forward_tab"), "{}", perf(&a));
    assert!(perf(&a).contains("tab_open"));
    assert!(!perf(&decoy).contains("forward_received"));
    let perf = fs::read_to_string(a.join("perf.jsonl")).unwrap();
    assert!(perf.contains("中文 转发"), "{perf}");
    let hwnd = window_for(first.id()).unwrap();
    let expected_title = format!("中文 转发 - {}", CURRENT.display_name);
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let mut text = [0u16; 512];
        // SAFETY: read-only OS-marshalled title query of this test's subprocess.
        let count = unsafe { GetWindowTextW(hwnd, &mut text) }.max(0) as usize;
        if String::from_utf16_lossy(&text[..count]) == expected_title {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "committed folder title was not published"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let name = HSTRING::from(CURRENT.current_folder_message);
    // SAFETY: bounded queries to this test's own child process; output buffers live
    // through synchronous SendMessageTimeout, and WM_GETTEXT is OS-marshalled.
    unsafe {
        // Mid-edit address text must never be reported as the current folder;
        // no keyboard/mouse input is injected.
        let edit = FindWindowExW(hwnd, HWND::default(), w!("EDIT"), PCWSTR::null()).unwrap();
        let draft = HSTRING::from("C:\\an unfinished 中文 path");
        assert!(SetWindowTextW(edit, &draft).is_ok());
        let query = RegisterWindowMessageW(&name);
        let mut reply = 0;
        assert_ne!(
            SendMessageTimeoutW(
                hwnd,
                query,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                250,
                Some(&mut reply)
            )
            .0,
            0
        );
        let child = HWND(reply as *mut _);
        assert_eq!(GetParent(child).unwrap(), hwnd);
        let mut text = [0u16; 256];
        assert_ne!(
            SendMessageTimeoutW(
                child,
                WM_GETTEXT,
                WPARAM(text.len()),
                LPARAM(text.as_mut_ptr() as isize),
                SMTO_ABORTIFHUNG,
                250,
                Some(&mut reply)
            )
            .0,
            0
        );
        assert_eq!(
            String::from_utf16_lossy(&text[..reply]),
            ipc::normalize(&forwarded.to_string_lossy().replace('/', "\\"))
        );
        let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        if let Some(hwnd) = window_for(other.id()) {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    assert!(first.wait().unwrap().success());
    assert!(other.wait().unwrap().success());
}

/// `--new-window` from a second process adds a window to the existing process.
/// Closing the primary first transfers session ownership to the secondary, so
/// both save placement when they close. Closing the secondary first leaves the
/// primary as the only window that saves placement. Both orders exit with code 0.
fn new_window_then_close(primary_first: bool) {
    let _guard = DEV_RUNS.read().unwrap_or_else(|e| e.into_inner());
    let scope = instance_scope::new();
    let a = temp("nw-primary");
    let b = temp("nw-second");
    let mut first = launch_in(&scope, &a, &[]);
    assert!(
        wait_event(&a, "edit_ready"),
        "primary did not start: {}",
        perf(&a)
    );
    let status = launch_in(&scope, &b, &["--new-window"]).wait().unwrap();
    assert!(status.success());
    assert!(perf(&b).contains("forwarded_to_existing"), "{}", perf(&b));
    assert!(
        wait_until(|| windows_for(first.id()).len() == 2),
        "second window missing: {}",
        perf(&a)
    );
    assert!(wait_event(&a, r#""event":"window_new","#), "{}", perf(&a));
    let log = perf(&a);
    let primary = created_hwnd(&log, None);
    let secondary = created_hwnd(&log, Some(2));
    let (first_close, second_close) = if primary_first {
        (primary, secondary)
    } else {
        (secondary, primary)
    };
    close(first_close);
    assert!(wait_until(|| windows_for(first.id()).len() == 1));
    // The other window keeps running and keeps the process alive.
    std::thread::sleep(Duration::from_millis(300));
    assert!(first.0.try_wait().unwrap().is_none(), "{}", perf(&a));
    close(second_close);
    let status = first.wait().unwrap();
    let log = perf(&a);
    assert!(status.success(), "{status}: {log}");
    let saves: Vec<_> = log
        .lines()
        .filter(|line| line.contains(r#""event":"settings_saved","#))
        .collect();
    assert_eq!(saves.len(), 2, "{log}");
    let (primary_save, secondary_save) = if primary_first {
        (saves[0], saves[1])
    } else {
        (saves[1], saves[0])
    };
    // The primary's events omit the window field.
    assert!(!primary_save.contains(r#""window":"#), "{log}");
    assert!(primary_save.contains(r#""placement":"true""#), "{log}");
    assert!(secondary_save.contains(r#""window":"2""#), "{log}");

    let mut transfers = log
        .lines()
        .filter(|line| line.contains(r#""event":"session_owner","#));
    if primary_first {
        assert!(secondary_save.contains(r#""placement":"true""#), "{log}");
        let transfer = transfers
            .next()
            .unwrap_or_else(|| panic!("session_owner missing: {log}"));
        assert!(transfer.contains(r#""window":"2""#), "{log}");
        assert!(transfer.contains(r#""from":"1""#), "{log}");
    } else {
        assert!(secondary_save.contains(r#""placement":"false""#), "{log}");
    }
    assert!(transfers.next().is_none(), "{log}");
    assert!(log.contains("shutdown_done"));
}

#[test]
fn new_window_closing_primary_first_exits_zero() {
    new_window_then_close(true);
}

#[test]
fn new_window_closing_secondary_first_exits_zero() {
    new_window_then_close(false);
}

#[test]
fn clean_exit_releases_mutex_and_allows_immediate_new_primary() {
    let _guard = DEV_RUNS.read().unwrap_or_else(|e| e.into_inner());
    let scope = instance_scope::new();
    let base = temp("reacquire");
    fs::create_dir_all(base.join("index-root")).unwrap();
    let launch = |out: &str, extra: &[&str]| {
        BoundedChild(
            Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
                .env("ORIEL_NO_ONBOARDING", "1")
                .env("LOCALAPPDATA", &base)
                .env("USERPROFILE", &base)
                .env("ORIEL_INDEX_ROOTS", base.join("index-root"))
                .env("ORIEL_INSTANCE_SCOPE", &scope)
                .arg("--out")
                .arg(base.join(out))
                .args(extra)
                .spawn()
                .unwrap(),
        )
    };
    let mut first = launch("first.jsonl", &["--exit-after-first-frame"]);
    let first_status = first.wait().unwrap();
    assert_eq!(first_status.code(), Some(0));
    let first_perf = fs::read_to_string(base.join("first.jsonl")).unwrap();
    assert!(
        first_perf
            .lines()
            .last()
            .is_some_and(|line| line.contains(r#""event":"exit_released""#)),
        "{first_perf}"
    );
    let data = base.join(CURRENT.data_dir_name);
    let first_logs: Vec<_> = fs::read_dir(data.join("logs"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(first_logs.len(), 1, "{first_logs:?}");
    assert_eq!(
        fs::read_to_string(&first_logs[0]).unwrap().lines().last(),
        Some("clean_exit")
    );
    assert!(!data.join("dumps").exists());

    // Immediately start a second instance in the same scope: it must acquire
    // the single-instance mutex as a fresh primary and report no crash notice.
    let mut second = launch("second.jsonl", &["--exit-after-first-frame"]);
    let second_status = second.wait().unwrap();
    assert_eq!(second_status.code(), Some(0));
    let second_perf = fs::read_to_string(base.join("second.jsonl")).unwrap();
    assert!(
        second_perf.contains(r#""event":"first_frame""#),
        "{second_perf}"
    );
    assert!(
        !second_perf.contains(r#""event":"forwarded_to_existing""#),
        "{second_perf}"
    );
    assert!(
        !second_perf.contains(r#""event":"crash_notice""#),
        "{second_perf}"
    );
    assert!(
        second_perf
            .lines()
            .last()
            .is_some_and(|line| line.contains(r#""event":"exit_released""#)),
        "{second_perf}"
    );
    assert!(oriel_core::settings::Settings::load(&data.join("settings.json")).is_ok());
    assert!(!data.join("dumps").exists());
}

fn update_exit(hidden: bool) {
    use oriel_core::{
        identity::scoped,
        json::{self, Value},
    };
    let _guard = DEV_RUNS.write().unwrap_or_else(|e| e.into_inner());
    let scope = instance_scope::new();
    let base = temp("update");
    let data = base.join(CURRENT.data_dir_name);
    fs::create_dir(&data).unwrap();
    let settings = data.join("settings.json");
    fs::write(
        &settings,
        br#"{"version":1,"MinimizeToTray":true,"PersistentIndexEnabled":false}"#,
    )
    .unwrap();
    let mut child = launch_in(
        &scope,
        &base,
        &[base.to_str().unwrap(), "--exit-after-ms", "15000"],
    );
    assert!(wait_event(&base, "first_frame"));
    assert!(wait_event(&base, "hub_ready"));
    assert!(wait_event(&base, "tray_icon"));
    if hidden {
        close(window_for(child.id()).unwrap());
        assert!(wait_event(&base, "close_to_tray"));
    }
    let class = HSTRING::from(scoped(CURRENT.hub_class, Some(&scope)));
    // SAFETY: lookup scoped message window and verify the owner before posting parameterless messages.
    unsafe {
        let hub = FindWindowExW(HWND_MESSAGE, HWND::default(), &class, PCWSTR::null()).unwrap();
        let mut pid = 0;
        GetWindowThreadProcessId(hub, Some(&mut pid));
        assert_eq!(pid, child.id());
        let msg = RegisterWindowMessageW(&HSTRING::from(CURRENT.exit_for_update));
        assert_ne!(msg, 0);
        let _ = SendMessageW(hub, msg, WPARAM(0), LPARAM(0));
        PostMessageW(hub, msg, WPARAM(1), LPARAM(0)).unwrap();
        std::thread::sleep(Duration::from_millis(80));
        assert!(!perf(&base).contains("close_requested"));
        PostMessageW(hub, msg, WPARAM(0), LPARAM(0)).unwrap();
        let _ = PostMessageW(hub, msg, WPARAM(0), LPARAM(0));
    }
    assert!(
        wait_until(|| child.0.try_wait().unwrap().is_some()),
        "update exit timed out"
    );
    assert_eq!(child.wait().unwrap().code(), Some(0));
    let log = perf(&base);
    let events: Vec<Value> = log
        .lines()
        .filter_map(|line| json::from_str(line).ok())
        .collect();
    let time = |name: &str| {
        events.iter().rev().find(|e| e["event"] == name).unwrap()["t_ms"]
            .as_f64()
            .unwrap()
    };
    assert!(time("shutdown_done") <= time("exit_released"));
    assert!(time("exit_released") - time("close_requested") <= 200.);
    assert!(time("tray_removed") <= time("shutdown_done"));
    for on in ["true", "false"] {
        assert!(events
            .iter()
            .any(|e| e["event"] == "tray_icon" && e["on"] == on));
    }
    assert!(fs::read_dir(data.join("logs"))
        .unwrap()
        .flatten()
        .any(
            |e| fs::read_to_string(e.path()).is_ok_and(|s| s.lines().last() == Some("clean_exit"))
        ));
    let saved: Value = json::from_slice(&fs::read(settings).unwrap()).unwrap();
    assert!(saved["TabsJson"]
        .as_array()
        .is_some_and(|tabs| !tabs.is_empty()));
}
#[test]
fn update_exit_with_visible_main() {
    update_exit(false);
}
#[test]
fn update_exit_from_tray() {
    update_exit(true);
}

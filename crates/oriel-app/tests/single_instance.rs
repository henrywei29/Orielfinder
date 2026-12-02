use oriel_core::{identity::CURRENT, ipc};
use std::{
    fs,
    path::PathBuf,
    process::{Child, Command},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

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
                self.0.kill()?; // Only this test's own child, after its normal exit deadline.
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
        let _ = self.0.kill(); // Panic/timeout cleanup cannot orphan a hung test child.
    }
}
use windows::{
    core::*,
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
};

fn temp(label: &str) -> PathBuf {
    static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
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
/// A private instance scope per test: the test primary and its second
/// processes find each other and never the user's own running Dev instance.
fn scope(label: &str) -> String {
    format!(
        "t{}-{label}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_micros()
            % 1_000_000_000
    )
}
fn launch_in(scope: &str, base: &std::path::Path, extra: &[&str]) -> BoundedChild {
    BoundedChild(
        Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
            .env("LOCALAPPDATA", base)
            // No-target launches fall back to USERPROFILE when the fixture has no settings.
            .env("USERPROFILE", base)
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
fn second_instance_forwards_a_new_tab_only_to_primary_and_listary_reads_child() {
    let scope = scope("fwd");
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
    let name = HSTRING::from(CURRENT.registered_messages[0]);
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
    let scope = scope(if primary_first { "pf" } else { "sf" });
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

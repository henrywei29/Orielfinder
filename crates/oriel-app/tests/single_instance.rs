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
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "{label}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}
fn launch(base: &std::path::Path, extra: &[&str]) -> BoundedChild {
    BoundedChild(
        Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
            .env("LOCALAPPDATA", base)
            .arg("--out")
            .arg(base.join("perf.jsonl"))
            .args(extra)
            .spawn()
            .unwrap(),
    )
}
fn window_for(pid: u32) -> Option<HWND> {
    let class = HSTRING::from(CURRENT.window_class);
    let mut after = HWND::default();
    // SAFETY: query only, enumerating matching top-level windows with valid strings.
    unsafe {
        while let Ok(hwnd) = FindWindowExW(HWND::default(), after, &class, PCWSTR::null()) {
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner == pid {
                return Some(hwnd);
            }
            after = hwnd;
        }
    }
    None
}
fn wait_event(base: &std::path::Path, event: &str) -> bool {
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if fs::read_to_string(base.join("perf.jsonl"))
            .unwrap_or_default()
            .contains(event)
        {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn second_instance_forwards_only_to_primary_and_listary_reads_child() {
    if oriel_ui::window::instance::already_exists().expect("cannot safely probe identity mutex") {
        println!("SKIP: identity mutex already exists; never forward a test folder to the user's Dev window");
        return;
    }
    let a = temp("primary");
    let b = temp("secondary");
    let decoy = temp("bypass");
    let forwarded = a.join("中文 转发");
    fs::create_dir(&forwarded).unwrap();
    let mut first = launch(&a, &["--exit-after-ms", "7000"]);
    if !wait_event(&a, "edit_ready") {
        let status = first.wait().unwrap();
        let perf = fs::read_to_string(a.join("perf.jsonl")).unwrap_or_default();
        if status.success() && perf.contains("forwarded_to_existing") {
            println!("SKIP: another primary appeared during test setup");
            return;
        }
        panic!("primary did not start: {status}: {perf}");
    }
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
    assert!(wait_event(&a, "forwarded_path_applied"));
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
        // Forwarded activation enters edit mode. Mid-edit text must never be
        // reported as the current folder; no keyboard/mouse input is injected.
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

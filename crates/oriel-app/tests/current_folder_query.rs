//! Real Dev processes, using the compact file dialog's bounded current-folder query protocol.
#[path = "support/instance_scope.rs"]
mod instance_scope;
use oriel_core::{identity::CURRENT, ipc};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    core::*,
    Win32::{Foundation::*, System::DataExchange::COPYDATASTRUCT, UI::WindowsAndMessaging::*},
};

fn fixture() -> (PathBuf, String) {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let run = format!("current-folder-{}-{nanos}-{seq}", std::process::id());
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(run);
    fs::create_dir(&base).unwrap();
    for name in [
        "local",
        "profile",
        "index-root",
        "pane0",
        "pane1",
        "pane2",
        "pane3",
    ] {
        fs::create_dir(base.join(name)).unwrap();
    }
    let data = base.join("local").join(CURRENT.data_dir_name);
    fs::create_dir_all(&data).unwrap();
    fs::write(
        data.join("settings.json"),
        br#"{"version":1,"MinimizeToTray":false}"#,
    )
    .unwrap();
    (base, instance_scope::new())
}
fn command(base: &Path, scope: &str, output: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"));
    cmd.env("ORIEL_NO_ONBOARDING", "1")
        .env("LOCALAPPDATA", base.join("local"))
        .env("USERPROFILE", base.join("profile"))
        .env("ORIEL_INSTANCE_SCOPE", scope)
        .env("ORIEL_INDEX_ROOTS", base.join("index-root"))
        .env_remove("ORIEL_DEV_MULTI")
        .env_remove("ORIEL_DEV_SPLIT")
        .args(["--out"])
        .arg(base.join(output));
    cmd
}
fn log(base: &Path) -> String {
    fs::read_to_string(base.join("perf.jsonl")).unwrap_or_default()
}
// These diagnostics contain only strings; decode quoted fields without adding a test dependency.
fn field(line: &str, key: &str) -> Option<String> {
    let prefix = format!("\"{key}\":\"");
    let mut chars = line.split_once(&prefix)?.1.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => out.push(match chars.next()? {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                c => c,
            }),
            c => out.push(c),
        }
    }
    None
}
fn wait_until(mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(15);
    while !done() {
        assert!(
            Instant::now() < until,
            "Current-folder query fixture condition exceeded 15 s"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn created_windows(base: &Path) -> Vec<HWND> {
    log(base)
        .lines()
        .filter(|l| field(l, "event").as_deref() == Some("window_created"))
        .filter_map(|l| field(l, "hwnd")?.parse::<isize>().ok())
        .map(|raw| HWND(raw as *mut _))
        .collect()
}
fn close(hwnd: HWND) {
    // SAFETY: only a window reported by this test's isolated child is closed.
    let _ = unsafe { PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)) };
}
struct Process {
    child: Child,
    base: PathBuf,
}
impl Process {
    fn start(cmd: &mut Command, base: &Path) -> Self {
        Self {
            child: cmd.spawn().unwrap(),
            base: base.into(),
        }
    }
    fn ready(&self) -> HWND {
        wait_until(|| {
            log(&self.base).contains("\"event\":\"edit_ready\"")
                && !created_windows(&self.base).is_empty()
        });
        created_windows(&self.base)[0]
    }
    fn finish(&mut self) {
        wait_until(|| self.child.try_wait().unwrap().is_some());
        assert!(self.child.wait().unwrap().success());
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_some() {
            return;
        }
        for hwnd in created_windows(&self.base) {
            let mut pid = 0;
            // SAFETY: read-only HWND ownership query; reused handles are never closed.
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            if pid == self.child.id() {
                close(hwnd);
            }
        }
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = self.child.kill(); // Only this test's own hung child.
        let _ = self.child.wait();
    }
}

fn query(hwnd: HWND) -> Option<(HWND, String)> {
    let name = HSTRING::from(CURRENT.current_folder_message);
    // SAFETY: string lives through registration; the OS copies this identity message name.
    let msg = unsafe { RegisterWindowMessageW(&name) };
    assert_ne!(msg, 0);
    let mut result = 0;
    // SAFETY: the protocol query carries no pointers and is bounded to 250 ms.
    if unsafe {
        SendMessageTimeoutW(
            hwnd,
            msg,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            250,
            Some(&mut result),
        )
    }
    .0 == 0
        || result == 0
    {
        return None;
    }
    let child = HWND(result as *mut _);
    // SAFETY: read-only query of the text child returned by this test-owned main window.
    assert_eq!(unsafe { GetParent(child) }.unwrap(), hwnd);
    let mut text = [0u16; 32_768];
    // SAFETY: WM_GETTEXT is marshalled across processes; the output buffer lives through the bounded call.
    if unsafe {
        SendMessageTimeoutW(
            child,
            WM_GETTEXT,
            WPARAM(text.len()),
            LPARAM(text.as_mut_ptr() as isize),
            SMTO_ABORTIFHUNG,
            250,
            Some(&mut result),
        )
    }
    .0 == 0
        || result >= text.len()
    {
        return None;
    }
    Some((child, String::from_utf16_lossy(&text[..result])))
}
fn assert_path(hwnd: HWND, expected: &str) -> HWND {
    let mut reply = None;
    wait_until(|| {
        reply = query(hwnd);
        reply.as_ref().is_some_and(|(_, p)| p == expected)
    });
    reply.unwrap().0
}
fn normalized(path: &Path) -> String {
    ipc::normalize(&path.to_string_lossy().replace('/', "\\")).to_owned()
}
fn navigate(hwnd: HWND, path: &Path) {
    let bytes = ipc::encode(
        &path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let data = COPYDATASTRUCT {
        dwData: ipc::COPYDATA_MAGIC,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr().cast_mut().cast(),
    };
    let mut result = 0;
    // SAFETY: OS-marshalled COPYDATA points to live bounded storage, copied before returning.
    assert_ne!(
        unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_COPYDATA,
                WPARAM(0),
                LPARAM(&data as *const _ as isize),
                SMTO_ABORTIFHUNG,
                250,
                Some(&mut result),
            )
        }
        .0,
        0
    );
    assert_eq!(result, 1);
}
fn wait_active(base: &Path, event: &str, active: &str) {
    wait_until(|| {
        log(base)
            .lines()
            .rev()
            .find(|l| field(l, "event").as_deref() == Some(event))
            .is_some_and(|l| field(l, "active").as_deref() == Some(active))
    });
}
fn assert_perf(base: &Path, minimum: usize) {
    let log = log(base);
    let replies: Vec<_> = log
        .lines()
        .filter(|l| field(l, "event").as_deref() == Some("current_folder_reply"))
        .collect();
    assert!(
        replies.len() >= minimum,
        "missing deferred current-folder events"
    );
    // The strict <= 1000 us (1 ms) UI-thread budget is verified with the optimized
    // Dev build (tools/build-dev.ps1) on the normal desktop. This parallel debug
    // harness checks the caller's 250 ms timeout ceiling.
    for line in replies {
        let us: u64 = field(line, "us").unwrap().parse().unwrap();
        assert!(
            us <= 250_000,
            "Synchronous reply exceeded the caller's 250 ms timeout: {line}"
        );
        assert!(matches!(
            field(line, "empty").as_deref(),
            Some("true" | "false")
        ));
    }
}

#[test]
fn classic_split_answers_from_the_active_pane() {
    let (base, scope) = fixture();
    let mut cmd = command(&base, &scope, "perf.jsonl");
    cmd.arg(base.join("pane0"))
        .args([
            "--view",
            "details",
            "--test-hook",
            "ops=split:pane:right+split:pane:left",
        ])
        .env("ORIEL_DEV_SPLIT", "left");
    let mut app = Process::start(&mut cmd, &base);
    let hwnd = app.ready();
    let child = assert_path(hwnd, &normalized(&base.join("pane0")));
    wait_active(&base, "split_state", "Right");
    navigate(hwnd, &base.join("pane1"));
    assert_eq!(assert_path(hwnd, &normalized(&base.join("pane1"))), child);
    wait_active(&base, "split_state", "Left");
    assert_eq!(assert_path(hwnd, &normalized(&base.join("pane0"))), child);
    close(hwnd);
    app.finish();
    assert_perf(&base, 3);
}

#[test]
fn tiled_two_by_two_answers_each_explicitly_active_pane() {
    let (base, scope) = fixture();
    let mut cmd = command(&base, &scope, "perf.jsonl");
    cmd.arg(base.join("pane0"))
        .args([
            "--view",
            "details",
            "--test-hook",
            "ops=multi:pane:1+multi:pane:2+multi:pane:3+multi:pane:0",
        ])
        .env("ORIEL_DEV_MULTI", "4");
    let mut app = Process::start(&mut cmd, &base);
    let hwnd = app.ready();
    let child = assert_path(hwnd, &normalized(&base.join("pane0")));
    for pane in 1..=3 {
        wait_active(&base, "multi_state", &pane.to_string());
        navigate(hwnd, &base.join(format!("pane{pane}")));
        assert_eq!(
            assert_path(hwnd, &normalized(&base.join(format!("pane{pane}")))),
            child
        );
    }
    wait_active(&base, "multi_state", "0");
    assert_eq!(assert_path(hwnd, &normalized(&base.join("pane0"))), child);
    let log = log(&base);
    let state = log
        .lines()
        .rev()
        .find(|l| field(l, "event").as_deref() == Some("multi_state"))
        .unwrap();
    assert_eq!(field(state, "panes").as_deref(), Some("4"));
    assert_eq!(field(state, "arrangement").as_deref(), Some("grid"));
    let rects: Vec<Vec<f64>> = (0..4)
        .map(|i| {
            field(state, &format!("pane_{i}_rect"))
                .unwrap()
                .split(',')
                .map(|n| n.parse().unwrap())
                .collect()
        })
        .collect();
    assert_eq!(rects[0][0], rects[2][0]);
    assert_eq!(rects[1][0], rects[3][0]);
    assert_eq!(rects[0][1], rects[1][1]);
    assert_eq!(rects[2][1], rects[3][1]);
    assert!(rects[0][0] < rects[1][0] && rects[0][1] < rects[2][1]);
    close(hwnd);
    app.finish();
    assert_perf(&base, 5);
}

#[test]
fn second_main_window_owns_a_distinct_text_child_and_folder() {
    let (base, scope) = fixture();
    let mut cmd = command(&base, &scope, "perf.jsonl");
    cmd.arg(base.join("pane0")).args(["--view", "details"]);
    let mut app = Process::start(&mut cmd, &base);
    let primary = app.ready();
    let first_child = assert_path(primary, &normalized(&base.join("pane0")));
    let mut request = Process::start(
        command(&base, &scope, "new-window-request.jsonl").arg("--new-window"),
        &base,
    );
    request.finish();
    wait_until(|| created_windows(&base).len() == 2);
    let second = created_windows(&base)[1];
    // A new window starts on Home, which has no filesystem path.
    let second_child = assert_path(second, "");
    assert_ne!(first_child, second_child);
    navigate(second, &base.join("pane1"));
    assert_eq!(
        assert_path(second, &normalized(&base.join("pane1"))),
        second_child
    );
    assert_eq!(
        assert_path(primary, &normalized(&base.join("pane0"))),
        first_child
    );
    close(second);
    close(primary);
    app.finish();
    assert_perf(&base, 4);
}

#[test]
fn special_and_virtual_locations_reply_empty_and_dfm_stays_disabled() {
    let (base, scope) = fixture();
    let archive = base.join("empty.zip");
    fs::write(
        &archive,
        [
            0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ],
    )
    .unwrap();
    let hooks = format!("ops=dfm:state+vfs:nav:{}+vfs:state+vfs:nav:{}+vfs:state+vfs:nav:archive://{}/+vfs:state+vfs:fake:0,d=one+vfs:nav:devfake://one+vfs:state", oriel_core::location::HOME_ADDRESS, oriel_core::location::RECYCLE_BIN_ADDRESS, archive.display());
    let mut cmd = command(&base, &scope, "perf.jsonl");
    cmd.arg(base.join("pane0"))
        .args(["--view", "details", "--test-hook", &hooks]);
    let mut app = Process::start(&mut cmd, &base);
    let hwnd = app.ready();
    for provider in ["home", "recycle_bin", "archive", "devfake"] {
        wait_until(|| {
            log(&base)
                .lines()
                .rev()
                .find(|l| field(l, "event").as_deref() == Some("vfs_state"))
                .is_some_and(|l| field(l, "provider").as_deref() == Some(provider))
        });
        let log = log(&base);
        let state = log
            .lines()
            .rev()
            .find(|l| field(l, "event").as_deref() == Some("vfs_state"))
            .unwrap();
        assert_eq!(
            field(state, "error").as_deref(),
            Some(""),
            "fixture navigation failed: {state}"
        );
        assert_path(hwnd, "");
    }
    close(hwnd);
    app.finish();
    assert_perf(&base, 4);
    let log = log(&base);
    let state = log
        .lines()
        .find(|l| field(l, "event").as_deref() == Some("dfm_state"))
        .unwrap();
    for (key, expected) in [
        ("allowed", "false"),
        ("status", "disabled"),
        ("exe_name", CURRENT.exe_name),
        ("is_default", "false"),
        ("leftovers", "0"),
        ("has_leftovers", "false"),
    ] {
        assert_eq!(field(state, key).as_deref(), Some(expected));
    }
}

//! Private M9.9 child processes in the shared test tree. No real input/registry.
#![allow(dead_code)]
#[path = "isolated.rs"]
mod isolated;
use oriel_core::{
    ipc,
    json::{self, json, Value},
    paths::AppPaths,
};
use std::{
    fs,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*, System::DataExchange::COPYDATASTRUCT, UI::WindowsAndMessaging::*,
};

static NEXT: AtomicU64 = AtomicU64::new(0);

/// Programs with different scopes know nothing of each other.
pub fn new_scope() -> String {
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    // At most 29 ASCII characters, even for u32::MAX PID / u64::MAX serial.
    let scope = format!("m99-{:x}-{serial:x}", std::process::id());
    assert!(
        oriel_core::identity::valid_scope(&scope),
        "invalid M9.9 test instance scope: {scope}"
    );
    scope
}

pub struct Fixture {
    _guard: oriel_core::test_root::TestDir,
    pub root: PathBuf,
    pub folder: PathBuf,
    pub paths: AppPaths,
}
impl Fixture {
    pub fn new() -> Self {
        let parent = isolated::root(oriel_core::test_root::runs("m99-tests"));
        let guard = oriel_core::test_root::TestDir::under(&parent, "m99");
        let root = guard.path().to_owned();
        let folder = root.join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("sample.txt"), b"M9.9").unwrap();
        let paths = AppPaths::from_local_app_data(&root);
        fs::create_dir(&paths.data).unwrap();
        fs::write(paths.settings(), json!({"version":1,"Language":"en","Theme":"light","MinimizeToTray":false,"RestoreTabsOnStartup":false,"PersistentIndexEnabled":false,"ShowGitIntegration":false,"DefaultPreviewEnabled":false,"showThumbnails":false}).to_string()).unwrap();
        Self {
            _guard: guard,
            root,
            folder,
            paths,
        }
    }
    pub fn start(&self, ops: &str, no_git: bool) -> Run {
        self.start_options(&new_scope(), ops, no_git, true)
    }
    /// For a test that has to talk to this one program without a window.
    pub fn start_in_scope(&self, scope: &str, ops: &str) -> Run {
        self.start_options(scope, ops, false, true)
    }
    /// M9.11: fresh profiles must exercise the real first-run trigger.
    pub fn start_onboarding(&self, ops: &str) -> Run {
        self.start_options(&new_scope(), ops, false, false)
    }
    fn start_options(
        &self,
        scope: &str,
        ops: &str,
        no_git: bool,
        suppress_onboarding: bool,
    ) -> Run {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let output = self.root.join(format!("events-{serial}.jsonl"));
        let mut command = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"));
        command
            .env("LOCALAPPDATA", &self.root)
            .env("USERPROFILE", &self.root)
            .env("ORIEL_INSTANCE_SCOPE", scope)
            .env("ORIEL_INDEX_ROOTS", &self.folder)
            .arg(&self.folder)
            .arg("--out")
            .arg(&output)
            .arg("--test-hook")
            .arg(format!("ops=sys:hc:0+{ops}"))
            .args(["--exit-after-ms", "90000"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if suppress_onboarding {
            command.env("ORIEL_NO_ONBOARDING", "1");
        } else {
            command
                .env_remove("ORIEL_NO_ONBOARDING")
                .env("ORIEL_TEST_CANCEL_BACKUP_PICKER", "1");
        }
        if no_git {
            // M8.9 discovery searches PATH and these three roots. Override the
            // existing inputs and the native 64-bit ProgramFiles alias in this
            // child; do not add another discovery path to production.
            command
                .env("PATH", &self.folder)
                .env("ProgramFiles", &self.folder)
                .env("ProgramW6432", &self.folder)
                .env("ProgramFiles(x86)", &self.folder);
        }
        let child = command.spawn().unwrap();
        let mut run = Run {
            child,
            output,
            paths: self.paths.clone(),
        };
        run.wait(|e| count(e, "first_frame") > 0 && count(e, "crash_check") > 0);
        run
    }
}

pub struct Run {
    pub child: Child,
    pub output: PathBuf,
    pub paths: AppPaths,
}
pub fn count(events: &[Value], name: &str) -> usize {
    events.iter().filter(|e| e["event"] == name).count()
}
pub fn number(event: &Value, field: &str) -> f64 {
    event[field]
        .as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| event[field].as_f64())
        .unwrap()
}
pub fn object(event: &Value, field: &str) -> Value {
    event[field]
        .as_str()
        .map_or_else(|| event[field].clone(), |s| json::from_str(s).unwrap())
}
impl Run {
    pub fn events(&self) -> Vec<Value> {
        fs::read_to_string(&self.output)
            .unwrap_or_default()
            .lines()
            .filter_map(|s| json::from_str(s).ok())
            .collect()
    }
    pub fn wait(&mut self, ready: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let deadline = Instant::now() + Duration::from_secs(25);
        loop {
            let events = self.events();
            if ready(&events) {
                return events;
            }
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "child exited early: {}",
                self.output.display()
            );
            assert!(
                Instant::now() < deadline,
                "timeout: {}; last events {:?}",
                self.output.display(),
                &events[events.len().saturating_sub(8)..]
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    pub fn hwnd(&self) -> HWND {
        self.events()
            .iter()
            .find(|e| e["event"] == "window_created" && e.get("window").is_none_or(|v| v == "1"))
            .map(|e| HWND(e["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _))
            .unwrap()
    }
    pub fn hook(&self, op: &str) {
        let forwarded = if op.starts_with("settings:") {
            op.into()
        } else {
            format!("settings:run:{op}")
        };
        let bytes = ipc::encode(&forwarded.encode_utf16().collect::<Vec<_>>()).unwrap();
        let data = COPYDATASTRUCT {
            dwData: ipc::COPYDATA_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as _,
        };
        // SAFETY: synchronous copy into this isolated child's own HWND; no input injection.
        assert_eq!(
            unsafe {
                SendMessageW(
                    self.hwnd(),
                    WM_COPYDATA,
                    WPARAM(0),
                    LPARAM(&data as *const _ as isize),
                )
            }
            .0,
            1
        );
    }
    pub fn event(&mut self, op: &str, name: &str) -> Value {
        let before = count(&self.events(), name);
        self.hook(op);
        self.wait(|e| count(e, name) > before)
            .into_iter()
            .rev()
            .find(|e| e["event"] == name)
            .unwrap()
    }
    pub fn state(&mut self) -> Value {
        self.event("settings:ui-state", "settings_ui_state")
    }
    pub fn log_path(&self) -> PathBuf {
        let suffix = format!("-{}.log", self.child.id());
        fs::read_dir(self.paths.logs())
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.to_string_lossy().ends_with(&suffix))
            .unwrap()
    }
    pub fn close(&mut self) -> Vec<Value> {
        if self.child.try_wait().unwrap().is_none() {
            // SAFETY: close only this child-owned main HWND, bypassing tray.
            unsafe {
                let _ = PostMessageW(self.hwnd(), WM_CLOSE, WPARAM(2), LPARAM(0));
            }
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "exit: {status}");
                return self.events();
            }
            assert!(
                Instant::now() < deadline,
                "exit timeout: {}",
                self.output.display()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        if self.child.try_wait().is_ok_and(|s| s.is_none())
            && isolated::kill_dev(&mut self.child).is_ok()
        {
            let _ = self.child.wait();
        }
    }
}

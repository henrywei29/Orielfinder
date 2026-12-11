//! Reusable UIA smoke harness (real interactive desktop only).
//!
//! To add a case: create its data/settings in Fixture before launch; use
//! wait_element/find_entry followed by Invoke/Toggle/Select/Value patterns;
//! observe UIA, isolated settings.json or existing diagnostic events as barriers.
//! Never use action hooks, SendInput, PostMessage input or coordinates. Keep
//! each wait bounded, log its step time, and close through UIA before exit_ok.
//! COM unsafe wrappers live in window/uia/client_* and are test-only #[path]
//! modules, so none of this client is linked into OrielFolderDev.
#![allow(dead_code)]
#[path = "../../../oriel-ui/src/window/uia/client_test.rs"]
pub mod client;
#[path = "m99.rs"]
mod process;
pub use client::{Client, Item, Watch};
pub use process::{Fixture, Run};
use std::{
    fs,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::UI::Accessibility::*;

pub fn profile_root(fixture: &Fixture) -> std::path::PathBuf {
    // m99 keeps ../../ in its absolute fixture path. PDF snapshot directories
    // deliberately reject ParentDir, so pass the actual directory to the app.
    fixture.root.canonicalize().unwrap()
}

pub struct Smoke {
    pub watch: Watch,
    pub client: Client,
    pub run: Run,
}
impl Smoke {
    pub fn launch(fixture: &Fixture) -> Self {
        // Both acceptance tools use English skeletons/catalog lookups. Set the
        // private profile explicitly, independent of the shared fixture default.
        let mut settings: oriel_core::json::Value =
            oriel_core::json::from_slice(&fs::read(fixture.paths.settings()).unwrap()).unwrap();
        settings["Language"] = oriel_core::json::Value::from("en");
        fs::write(
            fixture.paths.settings(),
            oriel_core::json::to_vec(&settings).unwrap(),
        )
        .unwrap();
        let scope = format!(
            "m915-{:x}-{:x}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos() as u64
        );
        assert!(oriel_core::identity::valid_scope(&scope));
        let output = fixture.root.join("uia-smoke-events.jsonl");
        let profile = profile_root(fixture);
        let child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
            .env("LOCALAPPDATA", &profile)
            .env("USERPROFILE", &profile)
            .env("ORIEL_INSTANCE_SCOPE", scope)
            .env("ORIEL_INDEX_ROOTS", &fixture.folder)
            .env("ORIEL_NO_ONBOARDING", "1")
            .arg(&fixture.folder)
            .arg("--out")
            .arg(&output)
            .args(["--test-hook", "ops=uia:state"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut run = Run {
            child,
            output,
            paths: fixture.paths.clone(),
        };
        run.wait(|events| events.iter().any(|e| e["event"] == "first_frame"));
        let client = Client::new(run.hwnd().0 as isize, run.child.id()).unwrap();
        client.timeouts(1500).unwrap();
        let watch = client.watch(&client.root()).unwrap();
        Self { watch, client, run }
    }
    pub fn wait<T>(&self, description: &str, probe: impl FnMut() -> Option<T>) -> T {
        self.wait_on(&self.watch, description, probe)
    }
    pub fn wait_on<T>(
        &self,
        watch: &Watch,
        description: &str,
        mut probe: impl FnMut() -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(value) = probe() {
                return value;
            }
            assert!(
                Instant::now() < deadline,
                "UIA smoke timeout: {description}; events={}",
                self.run.output.display()
            );
            watch.wait(Duration::from_millis(100));
        }
    }
    pub fn wait_element(&self, root: &Item, kind: UIA_CONTROLTYPE_ID, name: Option<&str>) -> Item {
        self.wait(&format!("element kind={} name={name:?}", kind.0), || {
            self.client.find(root, kind, name).ok()
        })
    }
    pub fn wait_toggle(&self, root: &Item, name: &str) -> Item {
        self.wait(&format!("TogglePattern Name={name:?}"), || {
            self.client.find_toggle(root, name).ok().flatten()
        })
    }
    pub fn wait_window(&self, name: &str) -> Item {
        self.wait(name, || {
            self.client
                .windows(self.run.child.id())
                .ok()?
                .into_iter()
                .find(|w| w.name().ok().as_deref() == Some(name))
        })
    }
    pub fn find_entry(&self, name: &str) -> Item {
        self.wait(name, || {
            [
                UIA_DataItemControlTypeId,
                UIA_ListItemControlTypeId,
                UIA_TreeItemControlTypeId,
            ]
            .into_iter()
            .find_map(|ty| self.client.find(&self.client.root(), ty, Some(name)).ok())
        })
    }
    pub fn invoke(&self, element: &Item) {
        element.invoke().unwrap();
    }
    pub fn toggle(&self, element: &Item) {
        element.toggle().unwrap();
    }
    pub fn select(&self, element: &Item) {
        element.select().unwrap();
    }
    pub fn close(&self, window: &Item) {
        if window.close().is_err() {
            let close = ["Close", "关闭", "Close tab"]
                .into_iter()
                .find_map(|name| {
                    self.client
                        .find(window, UIA_ButtonControlTypeId, Some(name))
                        .ok()
                })
                .expect("window needs a UIA Close pattern/button");
            self.invoke(&close);
        }
    }
    pub fn setting(&self, name: &str) -> Option<bool> {
        let text = fs::read_to_string(self.run.paths.settings()).ok()?;
        let json: oriel_core::json::Value = oriel_core::json::from_str(&text).ok()?;
        json[name].as_bool()
    }
    pub fn exit_ok(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = self.run.child.try_wait().unwrap() {
                assert!(status.success(), "UIA close exit: {status}");
                return;
            }
            assert!(
                Instant::now() < deadline,
                "UIA close did not exit: {}",
                self.run.output.display()
            );
            self.watch.wait(Duration::from_millis(100));
        }
    }
}
pub fn step(number: usize, started: Instant) {
    eprintln!(
        "smoke step {number} ok {} ms",
        started.elapsed().as_millis()
    );
}

//! Real Dev processes with private settings, instance scope and small index root.
#![cfg(not(feature = "release"))]
use oriel_core::json::{self, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
struct Run {
    child: Child,
    output: PathBuf,
    root: PathBuf,
}
impl Run {
    fn events(&self) -> Vec<Value> {
        fs::read_to_string(&self.output)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| json::from_str(line).ok())
            .collect()
    }
    fn start(settings: Value, ops: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "m95-{}-{}-{serial}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let folder = root.join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("sample.cs"), b"class Example {}").unwrap();
        let data = root.join("OrielFolderDev");
        fs::create_dir(&data).unwrap();
        fs::write(data.join("settings.json"), json::to_vec(&settings).unwrap()).unwrap();
        let output = root.join("appearance-events.jsonl");
        let child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
            .env("ORIEL_NO_ONBOARDING", "1")
            .env("LOCALAPPDATA", &root)
            .env("USERPROFILE", &root)
            .env("ORIEL_INDEX_ROOTS", &folder)
            .env(
                "ORIEL_INSTANCE_SCOPE",
                format!("m95-{:x}-{serial:x}", std::process::id()),
            )
            .arg(&folder)
            .arg("--out")
            .arg(&output)
            .arg("--test-hook")
            .arg(format!("ops={ops}"))
            .args(["--exit-after-ms", "150000"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self {
            child,
            output,
            root,
        }
    }
    fn wait(&mut self, predicate: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let until = Instant::now() + Duration::from_secs(130);
        loop {
            let events = self.events();
            if predicate(&events) {
                return events;
            }
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "Dev exited; profile={}",
                self.root.display()
            );
            assert!(
                Instant::now() < until,
                "appearance timed out; profile={} events={events:?}",
                self.root.display()
            );
            std::thread::sleep(Duration::from_millis(40));
        }
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}
fn defaults() -> Value {
    json::json!({"version":1,"Language":"en","FontFamily":"Segoe UI Variable","IconPack":"system","MinimizeToTray":false,"RestoreTabsOnStartup":false,"ShowGitIntegration":false,"PersistentIndexEnabled":false,"DefaultViewMode":1})
}
fn window(e: &Value) -> &str {
    e["window"].as_str().unwrap_or("1")
}
#[test]
fn defaults_emit_no_font_or_icon_asset_events_and_bundled_startup_is_deferred() {
    for bundled in [false, true] {
        let mut settings = defaults();
        if bundled {
            settings["FontFamily"] = "Noto Sans SC".into();
            settings["IconPack"] = "remix".into();
        }
        let mut run = Run::start(settings, "appearance:state");
        let events = run.wait(|events| {
            events.iter().any(|e| {
                e["event"] == "appearance_state"
                    && (!bundled || e["font"] == "Noto Sans SC" && e["icon_pack"] == "remix")
            })
        });
        let first = events
            .iter()
            .position(|e| e["event"] == "first_frame")
            .expect("first frame");
        assert!(!events[..first].iter().any(|e| matches!(
            e["event"].as_str(),
            Some("font_applied" | "font_loaded" | "iconpack_loaded")
        )));
        if !bundled {
            assert!(!events.iter().any(|e| matches!(
                e["event"].as_str(),
                Some("font_applied" | "font_loaded" | "iconpack_loaded")
            )))
        }
        assert!(!events
            .iter()
            .any(|e| e["event"] == "appearance_asset_error"));
    }
}
#[test]
fn fonts_scale_density_width_icons_and_product_switch_live_in_two_windows() {
    let mut settings = defaults();
    settings["CustomSidebarWidth"] = json::json!(333);
    let steps = [
        "tab:window",
        "font:set:Noto Sans SC",
        "appearance:state",
        "font:set:Inter",
        "appearance:state",
        "lang:set:zh-Hans",
        "appearance:state",
        "scale:set:2.5",
        "appearance:state",
        "density:set:3.5",
        "appearance:state",
        "listwidth:set:480",
        "appearance:state",
        "iconpack:set:remix",
        "appearance:state",
        "iconpack:set:phosphor",
        "appearance:state",
        "iconpack:set:tabler",
        "appearance:state",
        "iconpack:set:system",
        "appearance:state",
        "producticon:set:classic",
        "appearance:state",
        "producticon:set:blue",
        "appearance:state",
    ];
    let mut run = Run::start(settings, &steps.join("+"));
    let events = run.wait(|events| {
        ["1", "2"].iter().all(|no| {
            events
                .iter()
                .rfind(|e| e["event"] == "appearance_state" && window(e) == *no)
                .is_some_and(|e| {
                    e["product_icon"] == "blue"
                        && e["icon_pack"] == "system"
                        && e["list_width"] == "480"
                        && events.iter().any(|p| {
                            p["event"] == "appearance_state"
                                && window(p) == *no
                                && p["product_icon"] == "classic"
                        })
                })
        })
    });
    for no in ["1", "2"] {
        let own: Vec<_> = events.iter().filter(|e| window(e) == no).collect();
        for family in ["Noto Sans SC", "Inter"] {
            assert!(
                own.iter()
                    .any(|e| e["event"] == "font_applied" && e["family"] == family),
                "{no}: {family}"
            );
        }
        for pack in ["remix", "phosphor", "tabler"] {
            assert!(
                own.iter()
                    .any(|e| e["event"] == "iconpack_loaded" && e["pack"] == pack),
                "{no}: {pack}"
            );
        }
        assert!(own.iter().any(|e| e["event"] == "appearance_state"
            && e["scale"] == "2.5"
            && e["sidebar_width"] == "218"
            && e["custom_sidebar"] == "false"));
        assert!(own.iter().any(|e| e["event"] == "appearance_state"
            && e["density"] == "3.5"
            && e["list_width"] == "480"));
        assert!(own.iter().any(|e| e["event"] == "appearance_state"
            && e["font"] == "Inter"
            && e["lang"] == "zh-Hans"
            && e["font_fallback"]
                .as_str()
                .is_some_and(|s| s.contains("Noto Sans SC"))));
        assert!(own.iter().any(|e| e["event"] == "scale_applied"));
    }
    assert!(!events
        .iter()
        .any(|e| e["event"] == "appearance_asset_error"));
    // Appearance notifications precede the asynchronous save. Check the same
    // snapshot that contains the later width change and final icon selection.
    let path = run.root.join("OrielFolderDev/settings.json");
    run.wait(|_| {
        let Ok(persisted) = json::from_slice::<Value>(&fs::read(&path).unwrap_or_default()) else {
            return false;
        };
        if persisted["listColumnWidth"] != 480 || persisted["ProductIcon"] != "blue" {
            return false;
        }
        assert!(persisted.get("CustomSidebarWidth").is_none());
        true
    });
}

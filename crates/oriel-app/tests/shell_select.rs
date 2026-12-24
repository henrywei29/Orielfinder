//! Isolated Dev processes. Observe the real selection using read-only test hooks.
#![cfg(not(feature = "release"))]
#[path = "../../oriel-shell/src/folder_window/test_client.rs"]
mod client;
#[path = "support/instance_scope.rs"]
mod instance_scope;
#[path = "support/m99.rs"]
mod support;

use oriel_core::paths::AppPaths;
use std::{
    fs,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
use support::{count, object, Run};

#[derive(Clone, Copy, PartialEq)]
enum Launch {
    Cold,
    Forward,
    Reuse,
    Disabled,
}

fn exercise(launch_kind: Launch) {
    let warm = matches!(launch_kind, Launch::Forward | Launch::Reuse);
    let reuse = launch_kind == Launch::Reuse;
    let enabled = launch_kind != Launch::Disabled;
    let scope = instance_scope::new();
    let base =
        Path::new(&env!("CARGO_TARGET_TMPDIR").replace('/', "\\")).join(format!("select-{scope}"));
    for dir in ["profile", "index", "start", "target"] {
        fs::create_dir_all(base.join(dir)).unwrap();
    }
    let paths = AppPaths::from_local_app_data(base.join("local"));
    fs::create_dir_all(&paths.data).unwrap();
    fs::write(paths.settings(), br#"{"version":1,"MinimizeToTray":false,"RestoreTabsOnStartup":false,"PersistentIndexEnabled":false,"showThumbnails":false}"#).unwrap();
    let folder = base.join("target");
    let name = "中文 空格 &.txt";
    fs::write(folder.join(name), []).unwrap();
    fs::write(folder.join("a.txt"), []).unwrap();
    let launch = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"));
        cmd.env("LOCALAPPDATA", base.join("local"))
            .env("USERPROFILE", base.join("profile"))
            .env("ORIEL_INDEX_ROOTS", base.join("index"))
            .env("ORIEL_INSTANCE_SCOPE", &scope)
            .env("ORIEL_NO_ONBOARDING", "1")
            .env_remove("ORIEL_DEV_MULTI")
            .env_remove("ORIEL_DEV_SPLIT")
            .env_remove("ORIEL_SHELL_SELECT")
            .env("TEMP", &base)
            .env("TMP", &base)
            .args(["--exit-after-ms", "60000"]);
        if enabled {
            cmd.env("ORIEL_SHELL_SELECT", "1");
        }
        cmd
    };
    let output = base.join("events.jsonl");
    let mut primary = launch();
    primary.arg("--out").arg(&output);
    if reuse {
        // Display the target without registering a cold-start listener for it.
        primary.arg("--select").arg(folder.join("a.txt"));
    } else if warm {
        primary.arg(base.join("start"));
    } else {
        primary.arg(&folder);
    }
    let child = primary.spawn().unwrap();
    let mut run = Run {
        child,
        output,
        paths,
    };
    let out = base.join("forward.jsonl");
    let sender = warm.then(|| {
        run.wait(|e| count(e, "edit_ready") > 0 && count(e, "first_list_frame") > 0);
        if reuse {
            let tabs = run.event("tab:state", "tab_state");
            assert_eq!(tabs["count"], "1");
            assert_eq!(tabs["headers"], "target");
        }
        // Look up the view on this test STA while the sender is still starting.
        launch()
            .arg("--out")
            .arg(&out)
            .arg(&folder)
            .spawn()
            .unwrap()
    });
    if !enabled {
        run.wait(|e| count(e, "first_list_frame") > 0);
    }
    client::on_sta(|| {
        let view = client::find(&folder, Duration::from_secs(if enabled { 5 } else { 1 }));
        if enabled {
            let view = view.expect("registered folder window");
            if reuse {
                // Document has been requested. Force selection beyond the initial wait.
                std::thread::sleep(Duration::from_millis(120));
            }
            client::select(&view, &folder, name, 0x1d);
        } else {
            assert!(view.is_none());
        }
    });
    if let Some(mut sender) = sender {
        assert!(sender.wait().unwrap().success());
        assert!(fs::read_to_string(out)
            .unwrap()
            .contains("forwarded_to_existing"));
    }
    if enabled {
        run.wait(|e| {
            count(e, "edit_ready") > 0
                && e.iter().any(|v| {
                    v["event"] == "shell_select" && v["step"] == "selected" && v["count"] == "1"
                })
        });
        let start = Instant::now();
        loop {
            let state = object(&run.event("group:state", "group_state"), "data");
            if state["selection"] == 1 && state["focused_name"] == name {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(8), "{state}");
            std::thread::sleep(Duration::from_millis(40));
        }
        let tabs = run.event("tab:state", "tab_state");
        assert_eq!(
            tabs["count"],
            if launch_kind == Launch::Forward {
                "2"
            } else {
                "1"
            }
        );
        assert_eq!(
            tabs["headers"]
                .as_str()
                .unwrap()
                .split('|')
                .filter(|h| *h == "target")
                .count(),
            1
        );
    }
    let events = run.close();
    if reuse {
        let mut contacts = events
            .iter()
            .filter(|e| e["event"] == "shell_select" && e["step"] == "contacted");
        assert!(contacts.next().unwrap()["ms"]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .is_ok());
        assert!(contacts.next().is_none());
        assert!(!events
            .iter()
            .any(|e| e["event"] == "shell_select" && e["step"] == "late"));
    }
    if !enabled {
        assert_eq!(count(&events, "shell_select"), 0);
    }
}

#[test]
fn bug069_cold_folder() {
    exercise(Launch::Cold);
}
#[test]
fn bug069_forwarded_folder() {
    exercise(Launch::Forward);
}
#[test]
fn bug069_forwarded_folder_reuses_open_tab_after_document() {
    exercise(Launch::Reuse);
}
#[test]
fn bug069_disabled_by_default() {
    exercise(Launch::Disabled);
}

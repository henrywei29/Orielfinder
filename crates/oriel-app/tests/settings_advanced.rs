#![cfg(not(feature = "release"))]
#[path = "support/m99.rs"]
mod support;
use oriel_core::json::{self, Value};
use std::fs;
use support::*;

#[test]
fn advanced_dev_controls_discovery_and_owner_folder_tabs() {
    let f = Fixture::new();
    let mut run = f.start("settings:open:advanced", false);
    let events = run.wait(|e| count(e, "advanced_git") == 1);
    let git = events
        .iter()
        .find(|e| e["event"] == "advanced_git")
        .unwrap();
    assert!(matches!(git["state"].as_str(), Some("found" | "not_found")));
    let frame = events.iter().find(|e| e["event"] == "first_frame").unwrap();
    assert!(number(git, "t_ms") > number(frame, "t_ms"));
    let state = run.state();
    assert_eq!(state["page"], "advanced");
    let advanced = object(&state, "advanced");
    assert_eq!(advanced["default_fm"]["enabled"], false);
    assert!(!advanced["default_fm"]["reason"]
        .as_str()
        .unwrap()
        .is_empty());
    assert_eq!(advanced["thumbs_isolated"]["enabled"], false);
    assert!(!advanced["thumbs_isolated"]["reason"]
        .as_str()
        .unwrap()
        .is_empty());
    let details = object(&state, "control_details");
    let details = details.as_array().unwrap();
    assert!(details.iter().all(|c| !matches!(
        c["id"].as_str(),
        Some("advanced.defaultFM" | "advanced.archiveAssoc" | "advanced.fileDialog")
    )));
    for (id, enabled) in [
        ("advanced.explorerTakeover", true),
        ("advanced.explorerTakeover.openDefaults", false),
        ("advanced.explorerTakeover.repair", false),
        ("advanced.explorerTakeover.exportSet", false),
        ("advanced.explorerTakeover.exportRestore", false),
    ] {
        assert_eq!(
            details.iter().find(|c| c["id"] == id).unwrap()["enabled"],
            enabled,
            "{id}"
        );
    }
    let before = run.event("tab:state", "tab_state");
    let initial = number(&before, "count");
    for (target, path) in [
        ("logs", f.paths.logs()),
        ("dumps", f.paths.dumps()),
        ("data", f.paths.data.clone()),
    ] {
        let opened = run.event(
            &format!("settings:click:advanced.{target}.open"),
            "advanced_open",
        );
        assert_eq!(opened["target"], target);
        run.wait(|e| {
            e.iter().any(|e| {
                e["event"] == "forwarded_path_applied"
                    && e["path"] == path.to_string_lossy().as_ref()
            })
        });
        assert!(path.is_dir());
    }
    let tabs = run.event("tab:state", "tab_state");
    assert_eq!(number(&tabs, "count"), initial + 3.);
    run.close();
}

#[test]
fn git_missing_disables_the_toggle_without_a_second_search_implementation() {
    let f = Fixture::new();
    let mut run = f.start("settings:open:advanced", true);
    run.wait(|e| {
        e.iter()
            .any(|e| e["event"] == "advanced_git" && e["state"] == "not_found")
    });
    let state = run.state();
    assert_eq!(object(&state, "advanced")["git"]["state"], "not_found");
    let details = object(&state, "control_details");
    let git = details
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "advanced.git")
        .unwrap();
    assert_eq!(git["enabled"], false);
    let changes = count(&run.events(), "settings_control_changed");
    run.hook("settings:click:advanced.git");
    run.state();
    assert_eq!(count(&run.events(), "settings_control_changed"), changes);
    run.close();
}

#[test]
fn advanced_existing_keys_persist_and_disabled_actions_do_nothing() {
    let f = Fixture::new();
    let mut run = f.start("settings:open:advanced", true);
    run.wait(|e| count(e, "advanced_git") == 1);
    for (id, key, value) in [
        ("terminal", "DefaultTerminal", Value::from("cmd")),
        ("hex", "ShowHexPreview", Value::from(true)),
        ("hash", "ShowFileHash", Value::from(true)),
    ] {
        let changed = run.event(
            &format!("settings:set-control:advanced.{id}={value}"),
            "settings_control_changed",
        );
        assert_eq!(changed["key"], key);
        run.wait(|_| {
            json::from_slice::<Value>(&fs::read(f.paths.settings()).unwrap_or_default())
                .is_ok_and(|v| v[key] == value)
        });
    }
    let before = count(&run.events(), "settings_control_changed");
    for id in [
        "explorerTakeover.openDefaults",
        "explorerTakeover.repair",
        "explorerTakeover.exportSet",
        "explorerTakeover.exportRestore",
        "thumbsIsolated",
    ] {
        run.hook(&format!("settings:click:advanced.{id}"));
    }
    run.state();
    assert_eq!(count(&run.events(), "settings_control_changed"), before);
    run.close();
}

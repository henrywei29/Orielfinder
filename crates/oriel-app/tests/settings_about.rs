//! M9.9 round 2: isolated processes, local data and worker-backed About/licences.
#![cfg(not(feature = "release"))]
#[path = "support/m99.rs"]
mod support;
use oriel_core::{
    build_info,
    json::{self, Value},
    third_party::Manifest,
};
use std::{fs, path::PathBuf};
use support::*;

#[test]
fn about_stamp_blue_icon_and_atomic_onboarding_preference() {
    let f = Fixture::new();
    let mut run = f.start("settings:open:about", false);
    let events = run.wait(|e| count(e, "about_icon") == 1);
    let frame = events.iter().find(|e| e["event"] == "first_frame").unwrap();
    let icon = events.iter().find(|e| e["event"] == "about_icon").unwrap();
    assert!(number(icon, "t_ms") > number(frame, "t_ms"));
    let state = run.state();
    let about = object(&state, "about");
    assert_eq!(state["page"], "about");
    assert_eq!(about["version"], build_info::VERSION);
    assert_eq!(about["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(about["hash"], build_info::HASH);
    assert_eq!(about["dev"], true);
    assert_eq!(about["icon_ready"], true);
    let details = object(&state, "control_details");
    assert_eq!(
        details
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "about.replay")
            .unwrap()["enabled"],
        true
    );
    run.hook("settings:click:about.onboardingDisabled");
    run.wait(|_| {
        json::from_slice::<Value>(&fs::read(f.paths.settings()).unwrap_or_default())
            .is_ok_and(|v| v["OnboardingDisabled"] == true && v["OnboardingCompleted"] == true)
    });
    let about = object(&run.state(), "about");
    assert_eq!(about["onboarding_disabled"], true);
    assert_eq!(about["onboarding_completed"], true);
    run.hook("settings:click:about.onboardingDisabled");
    run.wait(|_| {
        json::from_slice::<Value>(&fs::read(f.paths.settings()).unwrap_or_default())
            .is_ok_and(|v| v["OnboardingDisabled"] == false && v["OnboardingCompleted"] == true)
    });
    run.close();
}

#[test]
fn open_source_count_matches_reviewed_inventory_and_pdfium_text_is_loaded() {
    let expected =
        Manifest::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/licenses"))
            .unwrap();
    let f = Fixture::new();
    let mut run = f.start("settings:open:opensource", false);
    let events =
        run.wait(|e| count(e, "opensource_loaded") == 1 && count(e, "opensource_text") > 0);
    let loaded = events
        .iter()
        .find(|e| e["event"] == "opensource_loaded")
        .unwrap();
    let frame = events.iter().find(|e| e["event"] == "first_frame").unwrap();
    assert!(number(loaded, "t_ms") > number(frame, "t_ms"));
    let source = object(&run.state(), "opensource");
    assert_eq!(source["loaded"], true);
    assert_eq!(
        source["count"].as_u64(),
        Some(expected.entries.len() as u64)
    );
    assert_eq!(source["crates"].as_u64(), Some(expected.crates() as u64));
    assert!(expected.crates() >= 150);
    let text = run.event("settings:click:opensource.entry:PDFium", "opensource_text");
    assert!(number(&text, "len") > 1000.);
    let source = object(&run.state(), "opensource");
    assert_eq!(source["selected"], "PDFium");
    assert!(source["text_len"].as_u64().unwrap() > 1000);
    let index = expected
        .entries
        .iter()
        .position(|e| e.component == "UnRAR")
        .unwrap();
    run.event(
        &format!("settings:click:opensource.entry:{index}"),
        "opensource_text",
    );
    assert_eq!(object(&run.state(), "opensource")["selected"], "UnRAR");
    run.close();
}

#[test]
fn about_licenses_opens_a_new_owner_tab_and_leaves_data_intact() {
    let f = Fixture::new();
    let mut run = f.start("settings:open:about", false);
    run.wait(|e| count(e, "about_icon") == 1);
    let before = number(&run.event("tab:state", "tab_state"), "count");
    let expected = PathBuf::from(env!("CARGO_BIN_EXE_OrielFolderDev"))
        .parent()
        .unwrap()
        .join("Licenses");
    let event = run.event("settings:click:about.licenses", "advanced_open");
    assert_eq!(event["target"], "licenses");
    run.wait(|e| {
        e.iter().any(|e| {
            e["event"] == "forwarded_path_applied"
                && e["path"].as_str().map(std::path::Path::new) == Some(expected.as_path())
        })
    });
    assert_eq!(
        number(&run.event("tab:state", "tab_state"), "count"),
        before + 1.
    );
    assert!(f.folder.join("sample.txt").is_file());
    run.close();
}

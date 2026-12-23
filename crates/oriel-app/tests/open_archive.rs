//! Private Dev instances, observing navigation and presentation without user input.
#![cfg(not(feature = "release"))]
#[path = "support/instance_scope.rs"]
mod instance_scope;
#[path = "support/m99.rs"]
mod support;

use oriel_core::{json::Value, paths::AppPaths, test_root::ROOT};
use std::{fs, path::Path, process::Command};
use support::{count, Run};

fn command(base: &Path, scope: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"));
    cmd.env("LOCALAPPDATA", base.join("local"))
        .env("USERPROFILE", base.join("profile"))
        .env("ORIEL_INDEX_ROOTS", base.join("index"))
        .env("ORIEL_INSTANCE_SCOPE", scope)
        .env("ORIEL_NO_ONBOARDING", "1")
        .env_remove("ORIEL_DEV_MULTI")
        .env_remove("ORIEL_DEV_SPLIT")
        .env("TEMP", base)
        .env("TMP", base)
        .args(["--exit-after-ms", "60000"]);
    cmd
}

fn first_path(events: &[Value]) -> Option<&str> {
    events.iter().find(|e| e["event"] == "nav_location")?["path"].as_str()
}

fn check_recent(run: &Run, file: &Path) {
    let settings: Value =
        oriel_core::json::from_slice(&fs::read(run.paths.settings()).unwrap()).unwrap();
    let first = &settings["RecentItemsJson"]["items"][0];
    assert_eq!(first["path"].as_str().map(Path::new), Some(file));
    assert_eq!(first["is_dir"], false);
}

fn launch(sample: &str, name: &str, select: bool) -> (Run, String, std::path::PathBuf) {
    let scope = instance_scope::new();
    let base = Path::new(&env!("CARGO_TARGET_TMPDIR").replace('/', "\\")).join(format!(
        "archive-{scope}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    for dir in ["profile", "index", "files"] {
        fs::create_dir_all(base.join(dir)).unwrap();
    }
    let paths = AppPaths::from_local_app_data(base.join("local"));
    fs::create_dir_all(&paths.data).unwrap();
    fs::write(paths.settings(), br#"{"version":1,"MinimizeToTray":false,"PersistentIndexEnabled":false,"showThumbnails":false}"#).unwrap();
    let file = base.join("files").join(name);
    fs::copy(Path::new(ROOT).join("fixtures").join(sample), &file).unwrap();
    let output = base.join("events.jsonl");
    let mut cmd = command(&base, &scope);
    cmd.arg("--out").arg(&output);
    if select {
        cmd.arg("--select");
    }
    let child = cmd.arg(&file).spawn().unwrap();
    let mut run = Run {
        child,
        output,
        paths,
    };
    run.wait(|e| {
        count(e, "edit_ready") > 0
            && count(e, "first_list_frame") + count(e, "load_error_shown") > 0
    });
    (run, scope, file)
}

#[test]
fn cold_archive_opens_directly() {
    let (mut run, _, file) = launch("m8-zip/nested.zip", "中文 空格, & 50%.ZIP", false);
    let expected = format!("archive://{}", file.display());
    assert_eq!(first_path(&run.events()), Some(expected.as_str()));
    run.close();
    check_recent(&run, &file);
}

#[test]
fn another_instance_opens_archive_in_new_tab() {
    let (mut run, scope, file) = launch("m8-zip/zip64-sample.zip", "sample.zip", true);
    let base = run.output.parent().unwrap();
    let output = base.join("forward.jsonl");
    let status = command(base, &scope)
        .arg("--out")
        .arg(&output)
        .arg(&file)
        .status()
        .unwrap();
    assert!(status.success());
    assert!(fs::read_to_string(output)
        .unwrap()
        .contains("forwarded_to_existing"));
    let events = run.wait(|e| {
        count(e, "forward_tab") > 0
            && (count(e, "nav_location") >= 2 || count(e, "folder_error_shown") > 0)
    });
    let last = events
        .iter()
        .rev()
        .find(|e| e["event"] == "nav_location")
        .unwrap();
    assert_eq!(last["path"], format!("archive://{}", file.display()));
    assert_eq!(count(&events, "tab_open"), 1);
    run.close();
    check_recent(&run, &file);
}

#[test]
fn encrypted_headers_show_password_page() {
    let (mut run, _, _) = launch("m8-rar/enc-solid-headers.rar", "locked.rar", false);
    assert!(run
        .events()
        .iter()
        .any(|e| e["event"] == "folder_error_shown" && e["kind"] == "ArchiveEncrypted"));
    run.close();
}

#[test]
fn corrupt_archive_shows_error() {
    let (mut run, _, _) = launch("m8-zip/corrupt.zip", "bad.zip", false);
    assert!(run
        .events()
        .iter()
        .any(|e| e["event"] == "folder_error_shown" && e["kind"] == "ArchiveCorrupt"));
    run.close();
}

#[test]
fn select_stays_in_parent() {
    let (mut run, _, file) = launch("m8-zip/nested.zip", "select.zip", true);
    let events = run.close();
    assert_eq!(first_path(&events).map(Path::new), file.parent());
    assert_eq!(count(&events, "archive_list"), 0);
}

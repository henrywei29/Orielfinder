#[path = "support/instance_scope.rs"]
mod instance_scope;
use oriel_core::{connections, json, paths::AppPaths, view_mode::ViewMode};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn register_from(start_at_home: bool) {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../build/m87-tmp")
        .join(format!(
            "r3-bookmark-{}-{}-{}",
            std::process::id(),
            start_at_home,
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    let folder = base.join("folder");
    fs::create_dir_all(&folder).unwrap();
    let output = base.join("events.jsonl");
    let hooks = if start_at_home {
        vec![
            r"network:dialog:register=\\localhost",
            r"network:dialog:register=\\LOCALHOST",
            "network:state",
            "remote:state",
            "session:state",
        ]
    } else {
        vec![
            "network:dialog:open",
            r"network:dialog:path=\\localhost",
            "network:dialog:register",
            "network:dialog:open",
            r"network:dialog:path=\\LOCALHOST",
            "network:dialog:register",
            "network:state",
            "remote:state",
            "session:state",
        ]
    }
    .join("+");
    let mut child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
        .env("ORIEL_NO_ONBOARDING", "1")
        .env("LOCALAPPDATA", &base)
        .env("APPDATA", base.join("roaming"))
        .env("USERPROFILE", &base)
        .env("ORIEL_INSTANCE_SCOPE", instance_scope::new())
        .env("ORIEL_INDEX_ROOTS", &folder)
        .arg(if start_at_home {
            PathBuf::from("::home::")
        } else {
            folder
        })
        .args(["--new-instance", "--view", "details", "--test-hook"])
        .arg(format!("ops={hooks}"))
        .arg("--out")
        .arg(&output)
        .args([
            "--exit-after-ms",
            if start_at_home { "8500" } else { "14500" },
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(40);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill(); // Only this test's own overdue subprocess.
            let _ = child.wait();
            panic!("bookmark hook test timed out: {}", base.display());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let text = fs::read_to_string(output).unwrap();
    assert!(status.success(), "{text}");
    let events: Vec<json::Value> = text
        .lines()
        .map(|line| json::from_str(line).unwrap())
        .collect();
    let bookmarks: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "network_bookmark")
        .collect();
    assert_eq!(bookmarks.len(), 2, "{text}");
    assert!(bookmarks.iter().all(|e| e["result"] == "ok"), "{text}");
    assert!(
        !events.iter().any(|e| e["event"] == "remote_error"),
        "{text}"
    );
    if start_at_home {
        // Open and Submit share a UI turn, so even instant enumeration cannot
        // turn this regression into a test of the completed-search path.
        assert!(
            events
                .iter()
                .filter(|e| e["event"] == "network_dialog"
                    && e["t_ms"].as_f64().unwrap() < bookmarks[0]["t_ms"].as_f64().unwrap())
                .any(
                    |e| json::from_str::<json::Value>(e["state"].as_str().unwrap())
                        .is_ok_and(|state| state["busy"] == true)
                ),
            "{text}"
        );
    }

    let paths = AppPaths::from_local_app_data(&base);
    let saved = connections::decode(&fs::read(paths.connections()).unwrap()).unwrap();
    assert_eq!(
        saved.len(),
        1,
        "case-insensitive registration must deduplicate"
    );
    assert_eq!(saved[0].protocol, connections::Protocol::Smb);
    assert_eq!(saved[0].port, 445);
    assert!(saved[0].display_name.eq_ignore_ascii_case("localhost"));
    assert!(saved[0]
        .unc_path
        .as_deref()
        .is_some_and(|p| p.eq_ignore_ascii_case(r"\\localhost")));
    assert!(!paths.credentials().exists());
    assert!(!paths.data.join("connections.json").exists());

    let state = events
        .iter()
        .rfind(|e| e["event"] == "remote_state")
        .unwrap();
    let rows: json::Value = json::from_str(state["connections"].as_str().unwrap()).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(state["last_error"], "");
    assert!(state["location"]
        .as_str()
        .unwrap()
        .eq_ignore_ascii_case(r"\\localhost"));
    let network = events
        .iter()
        .rfind(|e| e["event"] == "sidebar_network_rows")
        .unwrap();
    let rows: json::Value = json::from_str(network["rows"].as_str().unwrap()).unwrap();
    assert_eq!(
        rows.as_array()
            .unwrap()
            .iter()
            .filter(|row| row["path"]
                .as_str()
                .is_some_and(|p| p.eq_ignore_ascii_case(r"\\localhost")))
            .count(),
        1
    );
    if start_at_home {
        let state = events
            .iter()
            .rfind(|e| e["event"] == "session_state")
            .unwrap();
        assert_eq!(
            state["tab_0_view"],
            ViewMode::MillerColumns.value().to_string(),
            "{text}"
        );
    }
}

#[test]
fn dialog_registration_from_folder_persists_and_deduplicates_server_bookmarks() {
    register_from(false);
}

#[test]
fn busy_dialog_registration_from_home_persists_and_navigates_to_miller() {
    register_from(true);
}

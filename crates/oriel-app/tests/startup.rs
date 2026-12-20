#[path = "support/instance_scope.rs"]
mod instance_scope;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn run(extra: &[&str]) -> (Output, PathBuf, Duration) {
    run_prepared(extra, |_| ())
}

fn run_prepared<T>(
    extra: &[&str],
    prepare: impl FnOnce(&PathBuf) -> T,
) -> (Output, PathBuf, Duration) {
    // Parallel tests can read the same 100 ns clock value: add a per-process counter.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "app-{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&base).unwrap();
    let folder = base.join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("中文 😀.txt"), b"text").unwrap();
    let _fixture = prepare(&base);
    let started = Instant::now();
    let mut command = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"));
    command
        .env("ORIEL_NO_ONBOARDING", "1")
        .env("LOCALAPPDATA", &base)
        .env("ORIEL_INSTANCE_SCOPE", instance_scope::new())
        .env("ORIEL_INDEX_ROOTS", &folder)
        .arg("--new-instance")
        .args(["--out"])
        .arg(base.join("startup.jsonl"));
    if extra.contains(&"--scroll-bench") {
        command.args(["--scroll-bench"]).arg(&folder);
        command.args(extra.iter().filter(|&&arg| arg != "--scroll-bench"));
    } else if extra.contains(&"--nav-bench") {
        command.arg("--nav-bench").arg(&folder);
        command.args(extra.iter().filter(|&&arg| arg != "--nav-bench"));
    } else {
        command.arg(&folder).args(extra);
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Every GUI subprocess is isolated above and bounded, including crash tests.
    // A failed/hung test must never leave cargo waiting on output indefinitely.
    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill(); // Only this test's own explicitly spawned child.
            panic!(
                "GUI test exceeded 20 s; PID {}; evidence: {}",
                child.id(),
                base.display()
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let output = child.wait_with_output().unwrap();
    (output, base, started.elapsed())
}

#[test]
fn navigation_and_details_scroll_benches_read_checkbox_mode_from_isolated_settings() {
    use oriel_core::{
        identity::CURRENT,
        json::{self, json, Value},
    };
    for extra in [
        vec!["--nav-bench", "--view", "details"],
        vec![
            "--scroll-bench",
            "--scroll-frames",
            "4",
            "--view",
            "details",
        ],
    ] {
        let scroll = extra.contains(&"--scroll-bench");
        let (output, base, _) = run_prepared(&extra, |base| {
            let data = base.join(CURRENT.data_dir_name);
            fs::create_dir(&data).unwrap();
            fs::write(data.join("settings.json"), json!({"version":1,"ShowCheckboxes":true,"MinimizeToTray":false,"PersistentIndexEnabled":false,"ShowGitIntegration":false,"DefaultPreviewEnabled":false}).to_string()).unwrap();
        });
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let events: Vec<Value> = fs::read_to_string(base.join("startup.jsonl"))
            .unwrap()
            .lines()
            .filter_map(|line| json::from_str(line).ok())
            .collect();
        let event = if scroll {
            "scroll_bench_started"
        } else {
            "nav_bench"
        };
        let samples: Vec<_> = events.iter().filter(|e| e["event"] == event).collect();
        assert!(!samples.is_empty(), "{events:?}");
        assert!(
            samples.iter().all(|e| e["checkboxes"] == "true"),
            "{samples:?}"
        );
    }
}

#[test]
fn process_exit_does_not_budget_a_wait_for_icon_workers() {
    let (output, base, _) = run(&["--exit-after-first-frame"]);
    assert!(output.status.success());
    let perf = fs::read_to_string(base.join("startup.jsonl")).unwrap();
    let events: Vec<oriel_core::json::Value> = perf
        .lines()
        .filter_map(|line| oriel_core::json::from_str(line).ok())
        .collect();
    let icon = events
        .iter()
        .find(|e| e["event"] == "shutdown_icon_stop")
        .unwrap_or_else(|| panic!("missing icon stop policy: {perf}"));
    assert_eq!(icon["exiting"], "true");
    assert_eq!(icon["budget_ms"], "0");
    let has_step = |step: &str| {
        events
            .iter()
            .any(|e| e["event"] == "shutdown_step" && e["step"] == step)
    };
    assert!(
        has_step("watcher_no_wait"),
        "exit still requests a watcher acknowledgement"
    );
    assert!(has_step("ole_process_exit"));
    for msg in ["0x0002", "0x0082"] {
        assert!(
            events.iter().any(|e| e["event"] == "shutdown_message"
                && e["target"] == "root"
                && e["msg"] == msg),
            "{msg}"
        );
    }
    if events.iter().any(|e| e["event"] == "first_gpu_frame") {
        let position = |name: &str| events.iter().position(|e| e["step"] == name).unwrap();
        assert!(position("detach_target") < position("destroy_window"));
        assert!(
            has_step("gfx_d3d_background_exit"),
            "default exit should detach D3D release to background: {perf}"
        );
        let start = events
            .iter()
            .position(|e| e["event"] == "gpu_exit_release_start")
            .unwrap_or_else(|| panic!("missing gpu_exit_release_start: {perf}"));
        let end = events
            .iter()
            .position(|e| e["event"] == "gpu_exit_release_end")
            .unwrap_or_else(|| panic!("missing gpu_exit_release_end: {perf}"));
        assert!(start < end, "{perf}");
        let wait = events
            .iter()
            .find(|e| e["event"] == "shutdown_wait_gpu_release")
            .unwrap_or_else(|| panic!("missing shutdown_wait_gpu_release: {perf}"));
        assert_eq!(wait["timed_out"], "false", "{wait}");
        assert_eq!(wait["remaining"], "0", "{wait}");
    }
    for step in [
        "shutdown_ole",
        "shutdown_pdf",
        "shutdown_office",
        "shutdown_tray",
        "shutdown_diagnostics",
    ] {
        assert!(
            events.iter().any(|e| e["event"] == step),
            "missing {step}: {perf}"
        );
    }
}

#[test]
fn appearance_assets_start_after_keyboard_readiness() {
    let (output, base, _) = run(&["--exit-after-first-frame"]);
    assert!(output.status.success());
    let perf = fs::read_to_string(base.join("startup.jsonl")).unwrap();
    let position = |name: &str| {
        perf.find(&format!("\"event\":\"{name}\""))
            .unwrap_or_else(|| panic!("missing {name}: {perf}"))
    };
    assert!(position("window_shown") < position("post_first_frame"));
    assert!(position("first_frame") < position("post_first_frame_navigation"));
    assert!(position("post_first_frame_navigation") < position("edit_ready"));
    assert!(position("edit_ready") < position("appearance_state"));
    assert!(position("edit_ready") < position("post_first_frame_assets"));
}

#[test]
fn startup_path_edit_application_does_not_reload_the_current_folder() {
    let (output, base, _) = run(&["--exit-after-first-frame"]);
    assert!(output.status.success());
    let perf = fs::read_to_string(base.join("startup.jsonl")).unwrap();
    assert!(
        perf.contains("\"event\":\"forwarded_path_applied\""),
        "{perf}"
    );
    assert_eq!(
        perf.matches("\"event\":\"folder_load_requested\"").count(),
        1,
        "{perf}"
    );
    assert_eq!(
        perf.matches("\"event\":\"list_data_ready\"").count(),
        1,
        "{perf}"
    );
}

#[test]
fn ready_listing_is_presented_in_the_software_first_frame_before_gpu_init() {
    let (output, base, _) = run(&["--exit-after-first-frame"]);
    assert!(output.status.success());
    let perf = fs::read_to_string(base.join("startup.jsonl")).unwrap();
    let stamp = |event: &str| {
        let line = perf
            .lines()
            .find(|line| line.contains(&format!("\"event\":\"{event}\"")))
            .unwrap_or_else(|| panic!("missing {event}: {perf}"));
        line.split("\"t_ms\":")
            .nth(1)
            .unwrap()
            .split([',', '}'])
            .next()
            .unwrap()
            .parse::<f64>()
            .unwrap()
    };
    assert!(
        stamp("list_data_ready") < stamp("first_frame"),
        "local fixture was not ready: {perf}"
    );
    assert_eq!(
        stamp("first_frame"),
        stamp("first_list_frame"),
        "listing missed the first paint: {perf}"
    );
    assert!(
        stamp("first_list_frame") <= stamp("gpu_init_started"),
        "{perf}"
    );
}

#[test]
fn auto_exit_waits_for_list_and_gpu_frame_or_reported_failure() {
    let (output, base, _) = run(&["--exit-after-first-frame"]);
    assert!(output.status.success());
    let perf = fs::read_to_string(base.join("startup.jsonl")).unwrap();
    let list = perf.find("\"event\":\"first_list_frame\"").unwrap();
    let gpu = perf
        .find("\"event\":\"first_gpu_frame\"")
        .or_else(|| perf.find("\"event\":\"gpu_unavailable\""))
        .unwrap_or_else(|| panic!("closed before GPU completion: {perf}"));
    let close = perf.find("\"event\":\"close_requested\"").unwrap();
    assert!(list < close && gpu < close, "{perf}");
}

#[test]
fn scroll_bench_waits_for_gpu_and_emits_exactly_one_completed_report() {
    let (output, base, elapsed) = run(&["--scroll-bench", "--scroll-frames", "4"]);
    assert!(output.status.success(), "{:?}", output.stderr);
    assert!(elapsed < Duration::from_secs(20));
    let perf = fs::read_to_string(base.join("startup.jsonl")).unwrap();
    assert_eq!(
        perf.matches("\"event\":\"scroll_bench\"").count(),
        1,
        "{perf}"
    );
    assert!(perf.contains("\"frames\":\"4\""), "{perf}");
    let gpu = perf
        .find("\"event\":\"gpu_ready\"")
        .or_else(|| perf.find("\"event\":\"gpu_unavailable\""))
        .unwrap();
    let started = perf.find("\"event\":\"scroll_bench_started\"").unwrap();
    let report = perf.find("\"event\":\"scroll_bench\"").unwrap();
    assert!(gpu < started && started < report, "{perf}");
    assert!(
        report < perf.find("\"event\":\"close_requested\"").unwrap(),
        "{perf}"
    );
}

#[test]
fn scroll_bench_runs_hook_ops_before_its_report() {
    let (output, base, _) = run(&[
        "--scroll-bench",
        "--scroll-frames",
        "4",
        "--test-hook",
        "ops=preview:state",
    ]);
    assert!(output.status.success(), "{:?}", output.stderr);
    let perf = fs::read_to_string(base.join("startup.jsonl")).unwrap();
    let started = perf.find("\"event\":\"scroll_bench_started\"").unwrap();
    let hook = perf
        .find("\"event\":\"test_ops_step\"")
        .unwrap_or_else(|| panic!("hook did not run: {perf}"));
    let report = perf.find("\"event\":\"scroll_bench\"").unwrap();
    assert!(started < hook && hook < report, "{perf}");
    assert!(perf.contains("\"event\":\"preview_state\""), "{perf}");
}

#[test]
fn unreadable_settings_and_failed_corrupt_backup_do_not_stop_startup_or_save() {
    use std::os::windows::fs::OpenOptionsExt;
    for corrupt in [false, true] {
        let (output, base, _) = run_prepared(&["--exit-after-ms", "0"], |base| {
            let data = base.join("OrielFolderDev");
            fs::create_dir_all(&data).unwrap();
            let path = data.join("settings.json");
            if corrupt {
                fs::write(&path, "corrupt settings must survive").unwrap();
                Some(
                    fs::OpenOptions::new()
                        .read(true)
                        .share_mode(3)
                        .open(path)
                        .unwrap(),
                )
            } else {
                fs::create_dir(&path).unwrap();
                fs::write(path.join("keep"), "preserve").unwrap();
                None
            }
        });
        assert!(output.status.success(), "{corrupt}: {:?}", output.stderr);
        let data = base.join("OrielFolderDev");
        let perf = fs::read_to_string(base.join("startup.jsonl")).unwrap();
        assert!(perf.contains("first_frame"));
        assert!(!perf.contains("settings_saved"));
        assert!(!data.join("settings.json.tmp").exists());
        if corrupt {
            assert_eq!(
                fs::read_to_string(data.join("settings.json")).unwrap(),
                "corrupt settings must survive"
            );
        } else {
            assert_eq!(
                fs::read_to_string(data.join("settings.json/keep")).unwrap(),
                "preserve"
            );
        }
        let logs = fs::read_dir(data.join("logs"))
            .unwrap()
            .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
            .collect::<String>();
        assert!(
            logs.contains("WARN") && logs.contains("saving disabled"),
            "{logs}"
        );
    }
}

#[test]
fn dev_panic_and_access_violation_flush_log_and_write_one_dump() {
    for kind in ["panic", "av"] {
        let (output, base, _) = run(&["--crash-test", kind, "--exit-after-ms", "150"]);
        assert!(!output.status.success(), "{kind} did not crash");
        let dumps: Vec<_> = fs::read_dir(base.join("OrielFolderDev/dumps"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(dumps.len(), 1, "{kind}: {dumps:?}");
        let data = fs::read(&dumps[0]).unwrap();
        assert!(data.starts_with(b"MDMP"), "not a minidump");
        let logs = fs::read_dir(base.join("OrielFolderDev/logs"))
            .unwrap()
            .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
            .collect::<String>();
        assert!(
            logs.contains(if kind == "panic" {
                "panic"
            } else {
                "unhandled exception"
            }),
            "{logs}"
        );
    }
}

#[test]
fn startup_emits_process_origin_main_entry_and_flushed_dev_log() {
    let (output, base, _) = run(&["--exit-after-ms", "0"]);
    assert!(output.status.success(), "{:?}", output.stderr);
    let perf = fs::read_to_string(base.join("startup.jsonl")).unwrap();
    let lines: Vec<_> = perf.lines().collect();
    assert!(lines.len() >= 5, "{perf}");
    if perf.contains("gpu_worker_start") && !perf.contains("gpu_worker_end") {
        assert!(
            perf.contains("gfx_factory_process_exit"),
            "software shutdown tried to release its factory during driver startup"
        );
    }
    assert_eq!(lines[0], "{\"event\":\"process_start\",\"t_ms\":0.000}");
    assert!(lines[1].starts_with("{\"event\":\"main_entered\",\"t_ms\":"));
    for event in [
        "window_created",
        "first_frame",
        "close_requested",
        "shutdown_done",
    ] {
        assert!(perf.contains(&format!("\"event\":\"{event}\"")), "{perf}");
    }
    let logs: Vec<_> = fs::read_dir(base.join("OrielFolderDev/logs"))
        .unwrap()
        .collect();
    assert_eq!(logs.len(), 1);
    let log = fs::read_to_string(logs[0].as_ref().unwrap().path()).unwrap();
    assert!(log.contains("INFO"));
    assert!(log.contains("shutdown"));
    assert!(!base.join("OrielFolder").exists());
    assert!(!base.join("OrielFolderDev/dumps").exists());
}

#[test]
fn exit_after_ms_waits_and_first_frame_option_is_accepted() {
    let (output, _, elapsed) = run(&["--exit-after-ms", "40"]);
    assert!(output.status.success());
    assert!(elapsed >= Duration::from_millis(40));
    let (output, base, _) = run(&["--exit-after-first-frame"]);
    assert!(output.status.success());
    let perf = fs::read_to_string(base.join("startup.jsonl")).unwrap();
    let mut previous = 0;
    for event in [
        "process_start",
        "main_entered",
        "window_created",
        "ui_ready",
        "first_frame",
        "first_list_frame",
        "working_set",
        "close_requested",
        "shutdown_done",
    ] {
        let position = perf
            .find(&format!("\"event\":\"{event}\""))
            .unwrap_or_else(|| panic!("missing {event}: {perf}"));
        assert!(position >= previous, "out-of-order {event}: {perf}");
        previous = position;
    }
    // Enumeration races window creation and may finish before first_frame/EDIT.
    assert!(
        perf.find("\"event\":\"folder_load_requested\"").unwrap()
            < perf.find("\"event\":\"window_created\"").unwrap()
    );
    assert!(
        perf.find("\"event\":\"list_data_ready\"").unwrap()
            < perf.find("\"event\":\"first_list_frame\"").unwrap()
    );
    if perf.contains("\"event\":\"first_gpu_frame\"") {
        assert!(
            perf.find("\"event\":\"gpu_ready\"").unwrap()
                < perf.find("\"event\":\"first_gpu_frame\"").unwrap()
        );
    }
}

#[test]
fn malformed_cli_exits_two_and_writes_file_diagnostics() {
    let (output, base, _) = run(&["--unknown"]);
    assert_eq!(output.status.code(), Some(2));
    let perf = fs::read_to_string(base.join("startup.jsonl")).unwrap();
    assert!(perf.contains("cli_error"));
    assert!(perf.contains("--unknown"));
    let logs: Vec<_> = fs::read_dir(base.join("OrielFolderDev/logs"))
        .unwrap()
        .collect();
    let log = fs::read_to_string(logs[0].as_ref().unwrap().path()).unwrap();
    assert!(log.contains("ERROR") && log.contains("--unknown"));
}

#[test]
fn clean_exit_writes_marker_exit_released_settings_and_removes_tray() {
    use oriel_core::{identity::CURRENT, json::json};
    let (output, base, _) = run_prepared(&["--exit-after-ms", "600"], |base| {
        let data = base.join(CURRENT.data_dir_name);
        fs::create_dir(&data).unwrap();
        fs::write(
            data.join("settings.json"),
            json!({
                "version": 1,
                "MinimizeToTray": true,
                "lastFolder": base.to_string_lossy(),
                "PersistentIndexEnabled": false,
                "ShowGitIntegration": false,
                "DefaultPreviewEnabled": false
            })
            .to_string(),
        )
        .unwrap();
    });
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let perf = fs::read_to_string(base.join("startup.jsonl")).unwrap();
    let last_line = perf.lines().last().unwrap_or("");
    assert!(
        last_line.contains(r#""event":"exit_released""#),
        "expected exit_released last: {perf}"
    );
    let shutdown_pos = perf
        .find(r#""event":"shutdown_done""#)
        .unwrap_or_else(|| panic!("missing shutdown_done: {perf}"));
    let exit_pos = perf
        .find(r#""event":"exit_released""#)
        .unwrap_or_else(|| panic!("missing exit_released: {perf}"));
    assert!(shutdown_pos < exit_pos, "{perf}");
    if perf.contains(r#""event":"tray_icon","t_ms":"#) && perf.contains(r#""on":"true""#) {
        let removed_pos = perf
            .find(r#""event":"tray_removed""#)
            .unwrap_or_else(|| panic!("tray icon added without tray_removed: {perf}"));
        assert!(
            perf.contains(r#""on":"false""#) && removed_pos < shutdown_pos,
            "tray icon must be removed before shutdown_done: {perf}"
        );
    }
    let data = base.join(CURRENT.data_dir_name);
    let (settings, warning) = oriel_core::settings::Settings::load(&data.join("settings.json"))
        .expect("saved settings must load cleanly");
    assert!(warning.is_none(), "{warning:?}");
    // The default startup mode clears the previous folder on close.
    assert!(settings.string_value("lastFolder").is_none());
    assert!(!data.join("settings.json.tmp").exists());
    let logs: Vec<_> = fs::read_dir(data.join("logs"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(logs.len(), 1, "{logs:?}");
    let log = fs::read_to_string(&logs[0]).unwrap();
    assert_eq!(log.lines().last(), Some("clean_exit"), "{log}");
    assert!(!data.join("dumps").exists());
}

#[test]
fn exit_d3d_release_switch_drops_device_and_emits_timing_step() {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "app-exit-d3d-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&base).unwrap();
    let folder = base.join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("sample.txt"), b"text").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
        .env("ORIEL_NO_ONBOARDING", "1")
        .env("LOCALAPPDATA", &base)
        .env("ORIEL_INSTANCE_SCOPE", instance_scope::new())
        .env("ORIEL_INDEX_ROOTS", &folder)
        .env("ORIEL_DEV_EXIT_D3D", "release")
        .arg("--new-instance")
        .args(["--out"])
        .arg(base.join("startup.jsonl"))
        .arg(&folder)
        .arg("--exit-after-first-frame")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!(
                "GUI test exceeded 20 s; PID {}; evidence: {}",
                child.id(),
                base.display()
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let perf = fs::read_to_string(base.join("startup.jsonl")).unwrap();
    let events: Vec<oriel_core::json::Value> = perf
        .lines()
        .filter_map(|line| oriel_core::json::from_str(line).ok())
        .collect();
    let find_step = |step: &str| {
        events
            .iter()
            .find(|e| e["event"] == "shutdown_step" && e["step"] == step)
    };
    assert!(
        find_step("gfx_d3d_process_exit").is_none(),
        "release mode must not forget D3D device: {perf}"
    );
    assert!(
        find_step("gfx_factory_process_exit").is_none(),
        "release mode must not forget factory: {perf}"
    );
    let expected = if events.iter().any(|e| e["event"] == "first_gpu_frame") {
        "gfx_d3d_release_exit"
    } else {
        "gfx_factory_release_exit"
    };
    let step = find_step(expected).unwrap_or_else(|| panic!("missing {expected}: {perf}"));
    assert!(
        step["ms"]
            .as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .is_some(),
        "missing ms timing on {expected}: {step}"
    );
    assert!(
        perf.lines()
            .last()
            .is_some_and(|line| line.contains(r#""event":"exit_released""#)),
        "{perf}"
    );
}

#[test]
fn minimize_to_tray_defaults_to_true_and_hides_last_window_on_close() {
    use oriel_core::{
        identity::CURRENT,
        settings::{Settings, SettingsStore},
    };
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{IsWindowVisible, PostMessageW, WM_CLOSE},
    };

    let defaults = Settings::default();
    assert_eq!(defaults.get_bool("MinimizeToTray"), Some(true));
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "app-default-tray-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&base).unwrap();
    let store = SettingsStore::new(&defaults, base.join("unused-settings.json"));
    assert!(store.minimize_to_tray());

    let folder = base.join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("sample.txt"), b"tray").unwrap();
    let perf_path = base.join("startup.jsonl");
    let mut child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
        .env("ORIEL_NO_ONBOARDING", "1")
        .env("LOCALAPPDATA", &base)
        .env("ORIEL_INSTANCE_SCOPE", instance_scope::new())
        .env("ORIEL_INDEX_ROOTS", &folder)
        .arg("--new-instance")
        .args(["--out"])
        .arg(&perf_path)
        .arg(&folder)
        .args(["--exit-after-ms", "30000"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let read_perf = || fs::read_to_string(&perf_path).unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs(12);
    while !read_perf().contains(r#""event":"tray_icon""#)
        && !read_perf().contains(r#""event":"tray_add_failed""#)
    {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("tray init timed out: {}", read_perf());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let perf = read_perf();
    let hwnd = perf
        .lines()
        .find(|line| line.contains(r#""event":"window_created""#))
        .and_then(|line| line.split(r#""hwnd":""#).nth(1))
        .and_then(|rest| rest.split('"').next())
        .and_then(|raw| raw.parse::<isize>().ok())
        .map(|raw| HWND(raw as *mut _))
        .unwrap_or_else(|| panic!("missing window_created: {perf}"));
    if perf.contains(r#""on":"true""#) {
        // SAFETY: send ordinary WM_CLOSE (not CLOSE_FORCED) to our isolated child HWND.
        unsafe {
            PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
        }
        let hide_deadline = Instant::now() + Duration::from_secs(8);
        while !read_perf().contains(r#""event":"close_to_tray""#) {
            if Instant::now() >= hide_deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!(
                    "default MinimizeToTray did not hide on close: {}",
                    read_perf()
                );
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(150));
        assert!(
            child.try_wait().unwrap().is_none(),
            "process exited instead of minimizing to tray"
        );
        // SAFETY: read-only visibility query on our isolated child HWND.
        assert!(!unsafe { IsWindowVisible(hwnd) }.as_bool());
        // Now force real exit so the test cleans up cleanly.
        // SAFETY: CLOSE_FORCED (2) exits our isolated child cleanly.
        unsafe {
            PostMessageW(hwnd, WM_CLOSE, WPARAM(2), LPARAM(0)).unwrap();
        }
    } else {
        // SAFETY: headless environment where Shell_NotifyIcon failed; close cleanly.
        unsafe {
            PostMessageW(hwnd, WM_CLOSE, WPARAM(2), LPARAM(0)).unwrap();
        }
    }
    let exit_deadline = Instant::now() + Duration::from_secs(12);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= exit_deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("isolated tray child did not exit cleanly: {}", read_perf());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.code(), Some(0));
    let data = base.join(CURRENT.data_dir_name);
    let log = fs::read_dir(data.join("logs"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(
        fs::read_to_string(log).unwrap().lines().last(),
        Some("clean_exit")
    );
}

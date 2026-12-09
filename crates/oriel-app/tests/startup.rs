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
        .env("ORIEL_INSTANCE_SCOPE", base.file_name().unwrap())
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

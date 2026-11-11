use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn run(extra: &[&str]) -> (Output, PathBuf, Duration) {
    run_prepared(extra, |_| ())
}

fn run_prepared<T>(
    extra: &[&str],
    prepare: impl FnOnce(&PathBuf) -> T,
) -> (Output, PathBuf, Duration) {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "app-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&base).unwrap();
    let _fixture = prepare(&base);
    let started = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
        .env("LOCALAPPDATA", &base)
        .arg("--new-instance")
        .args(["--out"])
        .arg(base.join("startup.jsonl"))
        .args(extra)
        .output()
        .unwrap();
    (output, base, started.elapsed())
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
    let gpu_event = if perf.contains("\"event\":\"gpu_unavailable\"") {
        "gpu_unavailable"
    } else {
        "first_gpu_frame"
    };
    for event in [
        "process_start",
        "main_entered",
        "window_created",
        "ui_ready",
        "first_frame",
        "edit_ready",
        gpu_event,
        "close_requested",
        "shutdown_done",
    ] {
        let position = perf
            .find(&format!("\"event\":\"{event}\""))
            .unwrap_or_else(|| panic!("missing {event}: {perf}"));
        assert!(position >= previous, "out-of-order {event}: {perf}");
        previous = position;
    }
    if gpu_event == "first_gpu_frame" {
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

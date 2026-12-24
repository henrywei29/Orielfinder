use std::{
    ffi::OsString,
    path::PathBuf,
    time::{Duration, UNIX_EPOCH},
};

use oriel_core::{
    cli::Cli,
    identity,
    log::{files_to_delete, log_filename, LogFile},
    paths::AppPaths,
    perf::event_line,
};

static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn parse(args: &[&str]) -> Result<Cli, String> {
    Cli::parse(args.iter().map(OsString::from))
}

#[test]
fn identities_match_the_decision_table() {
    for (id, name) in [
        (&identity::DEV, "OrielFolderDev"),
        (&identity::RELEASE, "OrielFolder"),
    ] {
        assert_eq!(id.exe_name, format!("{name}.exe"));
        assert_eq!(id.data_dir_name, name);
        assert_eq!(id.mutex_name, format!("Local\\{name}.SingleInstance.v1"));
        assert_eq!(id.window_class, format!("{name}.Main"));
        assert_eq!(
            id.current_folder_message,
            format!("{name}.GetCurrentFolder.v1")
        );
        assert!(!id
            .current_folder_message
            .to_ascii_lowercase()
            .contains(concat!("list", "ary")));
    }
    assert_eq!(
        identity::CURRENT.data_dir_name,
        if cfg!(feature = "release") {
            "OrielFolder"
        } else {
            "OrielFolderDev"
        }
    );
}

#[test]
fn cli_parses_optional_folder_and_all_options() {
    assert_eq!(parse(&[]).unwrap(), Cli::default());
    assert_eq!(
        parse(&[
            "D:\\中文 空格",
            "--out",
            "D:\\out file.jsonl",
            "--exit-after-ms",
            "0",
            "--exit-after-first-frame"
        ])
        .unwrap(),
        Cli {
            folder: Some(PathBuf::from("D:\\中文 空格")),
            // A missing absolute folder keeps the cold-start error page (M5.3).
            launch: oriel_core::launch::Launch::Missing(PathBuf::from("D:\\中文 空格")),
            out: Some(PathBuf::from("D:\\out file.jsonl")),
            exit_after_ms: Some(0),
            exit_after_first_frame: true,
            mica: false,
            ..Cli::default()
        }
    );
    assert_eq!(
        parse(&["--exit-after-ms", "18446744073709551615", "folder"])
            .unwrap()
            .exit_after_ms,
        Some(u64::MAX)
    );
}

#[test]
fn cli_rejects_unknown_flags_missing_values_and_extra_folders() {
    for args in [
        vec!["--unknown"],
        vec!["-x"],
        vec!["--out"],
        vec!["--out", "--exit-after-first-frame"],
        vec!["--exit-after-ms"],
        vec!["--exit-after-ms", "-1"],
        vec!["--exit-after-ms", "abc"],
        vec!["--exit-after-ms", "18446744073709551616"],
    ] {
        assert!(!parse(&args).unwrap_err().is_empty(), "{args:?}");
    }
    assert!(parse(&["--unknown"]).unwrap_err().contains("--unknown"));
    assert!(parse(&["--out"]).unwrap_err().contains("--out"));
    // M5.3 (01 rule 4): several tokens are a launch line, not an error; none
    // of these exists, so there is no target.
    let cli = parse(&["a", "b"]).unwrap();
    assert_eq!(cli.folder, None);
    assert_eq!(cli.launch, oriel_core::launch::Launch::None);
}

#[cfg(not(feature = "release"))]
#[test]
fn preview_test_ops_preserve_ctrl_navigation_chords() {
    let cli = parse(&[
        "--test-hook",
        "ops=preview:wait+preview:key:ctrl+home+preview:key:Ctrl+End+preview:state",
    ])
    .unwrap();
    assert_eq!(
        cli.test_hook.unwrap().ops,
        [
            "preview:wait",
            "preview:key:ctrl+home",
            "preview:key:Ctrl+End",
            "preview:state"
        ]
    );
}

#[test]
fn cli_preserves_non_unicode_windows_paths() {
    use std::os::windows::ffi::OsStringExt;
    let path = OsString::from_wide(&[0x0044, 0x003a, 0x005c, 0xd800]);
    let cli = Cli::parse([path.clone(), "--out".into(), path.clone()]).unwrap();
    assert_eq!(cli.folder, Some(PathBuf::from(&path)));
    assert_eq!(cli.out, Some(PathBuf::from(path)));
}

#[test]
fn scroll_bench_requires_evidence_and_accepts_bounded_frame_count() {
    let cli = parse(&[
        "--scroll-bench",
        "D:\\folder",
        "--out",
        "D:\\perf.jsonl",
        "--scroll-frames",
        "10",
    ])
    .unwrap();
    assert!(cli.scroll_bench);
    assert_eq!(cli.folder, Some(PathBuf::from("D:\\folder")));
    assert_eq!(cli.scroll_frames, Some(10));
    for args in [
        vec!["--scroll-bench"],
        vec!["--scroll-bench", "D:\\folder"],
        vec!["--scroll-frames", "10"],
        vec![
            "--scroll-bench",
            "D:\\folder",
            "--out",
            "D:\\perf.jsonl",
            "--exit-after-first-frame",
        ],
        vec![
            "--scroll-bench",
            "D:\\folder",
            "--out",
            "D:\\perf.jsonl",
            "--scroll-frames",
            "0",
        ],
    ] {
        assert!(parse(&args).is_err(), "{args:?}");
    }
}

#[test]
#[cfg(not(feature = "release"))]
fn hold_bench_has_defaults_and_runs_in_its_own_instance() {
    let cli = parse(&["--hold-bench", "D:\\folder", "--out", "D:\\out.jsonl"]).unwrap();
    let hold = cli.hold_bench.unwrap();
    assert_eq!((hold.steps, hold.interval_ms), (300, 33));
    assert_eq!(cli.folder, Some(PathBuf::from("D:\\folder")));
    assert!(cli.new_instance);

    let cli = parse(&[
        "--hold-steps",
        "1",
        "--hold-bench",
        "D:\\folder",
        "--out",
        "D:\\out.jsonl",
        "--hold-interval-ms",
        "60",
        "--view",
        "list",
    ])
    .unwrap();
    let hold = cli.hold_bench.unwrap();
    assert_eq!((hold.steps, hold.interval_ms), (1, 60));
    assert_eq!(cli.view, Some(oriel_core::view_mode::ViewMode::List));
}

#[test]
#[cfg(not(feature = "release"))]
fn hold_bench_requires_evidence_and_exclusive_folder_and_timing_options() {
    let base = ["--hold-bench", "D:\\folder", "--out", "D:\\out.jsonl"];
    for suffix in [
        &["--hold-steps", "0"][..],
        &["--hold-interval-ms", "0"],
        &["--hold-interval-ms", "2147483648"],
        &["--scroll-bench", "D:\\other"],
        &["--exit-after-first-frame"],
        &["--exit-after-ms", "5"],
        &["D:\\other"],
        &["--select", "D:\\other"],
    ] {
        assert!(parse(&[&base[..], suffix].concat()).is_err(), "{suffix:?}");
    }
    assert!(parse(&base[..2]).is_err());
    assert!(parse(&["--hold-steps", "1"]).is_err());
    assert!(parse(&["--hold-interval-ms", "33"]).is_err());
}

#[test]
#[cfg(feature = "release")]
fn release_rejects_hold_bench_flags() {
    assert!(parse(&["--hold-bench", "D:\\folder", "--out", "D:\\out.jsonl"]).is_err());
    assert!(parse(&["--hold-steps", "1"]).is_err());
    assert!(parse(&["--hold-interval-ms", "33"]).is_err());
}

#[test]
fn scroll_speed_is_positive_finite_and_requires_the_benchmark() {
    let cli = parse(&[
        "--scroll-bench",
        "D:\\folder",
        "--out",
        "D:\\out.jsonl",
        "--scroll-speed",
        "60000",
    ])
    .unwrap();
    assert_eq!(cli.scroll_speed, Some(60000.0));
    for value in ["0", "-1", "NaN", "inf", "oops"] {
        assert!(parse(&[
            "--scroll-bench",
            "D:\\folder",
            "--out",
            "D:\\out.jsonl",
            "--scroll-speed",
            value
        ])
        .is_err());
    }
    assert!(parse(&["--scroll-speed", "6000"]).is_err());
}

#[test]
fn paths_are_identity_scoped_and_lazy() {
    let base = PathBuf::from("D:/not-created-by-this-test");
    let paths = AppPaths::from_local_app_data(&base);
    assert_eq!(paths.data, base.join(identity::CURRENT.data_dir_name));
    assert_eq!(paths.logs(), paths.data.join("logs"));
    assert_eq!(paths.dumps(), paths.data.join("dumps"));
    assert_eq!(paths.settings(), paths.data.join("settings.json"));
    assert!(!paths.data.exists());
}

#[test]
fn retention_keeps_exactly_seven_days_and_rejects_older_files() {
    let day = 86400;
    let now = UNIX_EPOCH + Duration::from_secs(10 * day);
    let files = [
        ("old", 3 * day - 1),
        ("boundary", 3 * day),
        ("new", 9 * day),
        ("future", 11 * day),
    ]
    .map(|(path, secs)| LogFile {
        path: path.into(),
        modified: UNIX_EPOCH + Duration::from_secs(secs),
    });
    assert_eq!(files_to_delete(&files, now), vec![PathBuf::from("old")]);
    assert!(files_to_delete(&[], now).is_empty());
}

#[test]
fn retention_limits_to_fifty_newest_as_well_as_seven_days() {
    let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
    let mut files: Vec<_> = (0..53)
        .rev()
        .map(|n| LogFile {
            path: format!("{n:02}").into(),
            modified: now - Duration::from_secs(n),
        })
        .collect();
    files.push(LogFile {
        path: "expired".into(),
        modified: UNIX_EPOCH,
    });
    let mut deleted = files_to_delete(&files, now);
    deleted.sort();
    assert_eq!(deleted, ["50", "51", "52", "expired"].map(PathBuf::from));
}

#[test]
fn retention_is_deterministic_for_equal_timestamps() {
    let files: Vec<_> = (0..51)
        .rev()
        .map(|n| LogFile {
            path: format!("{n:02}").into(),
            modified: UNIX_EPOCH,
        })
        .collect();
    assert_eq!(
        files_to_delete(&files, UNIX_EPOCH),
        vec![PathBuf::from("50")]
    );
}

#[test]
fn filenames_use_utc_calendar_dates_including_leap_days() {
    assert_eq!(log_filename(0, 42), "19700101-000000-42.log");
    assert_eq!(log_filename(951_827_696, 123), "20000229-123456-123.log");
    assert_eq!(log_filename(1_789_171_199, 7), "20260911-235959-7.log");
}

#[test]
fn json_escapes_event_keys_values_and_every_control_character() {
    assert_eq!(
        event_line("process_start", Duration::ZERO, &[]),
        "{\"event\":\"process_start\",\"t_ms\":0.000}\n"
    );
    assert_eq!(event_line("\"\\\n", Duration::from_micros(1234), &[("k\t", "中文\r\n\u{8}\u{c}\\\"\u{0}\u{1f}")]), "{\"event\":\"\\\"\\\\\\n\",\"t_ms\":1.234,\"k\\t\":\"中文\\r\\n\\b\\f\\\\\\\"\\u0000\\u001f\"}\n");
    for c in '\u{0}'..='\u{1f}' {
        let line = event_line(&c.to_string(), Duration::ZERO, &[]);
        assert_eq!(line.lines().count(), 1);
        assert!(!line[..line.len() - 1].chars().any(|c| c < ' '));
    }
}

#[test]
fn buffered_log_and_perf_flush_to_lazy_override_directories() {
    use oriel_core::{
        log::Logger,
        perf::{PerfWriter, ProcessClock},
    };
    use std::{fs, time::SystemTime};

    let clock = ProcessClock::new().unwrap();
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "core-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    fs::create_dir(&base).unwrap();
    let paths = AppPaths::from_local_app_data(base);
    assert!(!paths.data.exists());
    let mut log = Logger::open(&paths, clock).unwrap();
    assert!(paths.logs().is_dir());
    assert!(!paths.dumps().exists());
    log.info("started").unwrap();
    log.warn("warning").unwrap();
    log.error("failure").unwrap();
    log.flush().unwrap();
    let text = fs::read_to_string(log.path()).unwrap();
    for level in ["INFO", "WARN", "ERROR"] {
        assert!(text.contains(level));
    }
    assert!(text
        .lines()
        .all(|line| line.starts_with('[') && line.contains(" ms]")));
    let out = paths.data.join("perf.jsonl");
    let mut perf = PerfWriter::create(&out).unwrap();
    perf.event_at("process_start", Duration::ZERO, &[]).unwrap();
    perf.event_at("main_entered", clock.elapsed(), &[("folder", "D:\\中文")])
        .unwrap();
    perf.flush().unwrap();
    let lines = fs::read_to_string(out).unwrap();
    assert_eq!(lines.lines().count(), 2);
    assert!(lines.starts_with("{\"event\":\"process_start\",\"t_ms\":0.000}\n"));
    assert!(clock.elapsed() >= Duration::ZERO);
    assert_eq!(paths.ensure_dumps().unwrap(), paths.dumps());
    assert!(paths.dumps().is_dir());
}

#[test]
fn log_rotation_keeps_fifty_including_active_log_after_clock_moves_back() {
    use oriel_core::{log::Logger, perf::ProcessClock};
    use std::{fs, time::SystemTime};

    let now = SystemTime::now();
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "rotation-{}-{}-{}",
        std::process::id(),
        now.duration_since(UNIX_EPOCH).unwrap().as_nanos(),
        NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    fs::create_dir(&base).unwrap();
    let paths = AppPaths::from_local_app_data(base);
    let dir = paths.ensure_logs().unwrap();
    for pid in 0..50 {
        let file = fs::File::create(dir.join(log_filename(1_789_171_199, pid))).unwrap();
        file.set_modified(now + Duration::from_secs(86400)).unwrap();
    }
    let unrelated = dir.join("notes.log");
    fs::write(&unrelated, "preserve unrelated files").unwrap();
    let mut log = Logger::open(&paths, ProcessClock::new().unwrap()).unwrap();
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 52); // opening must not scan/delete
    log.run_retention().unwrap();
    log.info("still open").unwrap();
    log.flush().unwrap();
    assert!(log.path().exists());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 51); // 50 launch logs + notes.log
    assert_eq!(
        fs::read_to_string(unrelated).unwrap(),
        "preserve unrelated files"
    );
}

#[test]
fn mica_is_opt_in() {
    assert!(!parse(&[]).unwrap().mica);
    assert!(parse(&["--mica"]).unwrap().mica);
}

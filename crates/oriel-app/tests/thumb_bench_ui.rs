//! Real UI path, isolated data and synthetic BMPs; no input injection.
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
fn value<'a>(line: &'a str, key: &str) -> &'a str {
    let prefix = format!("\"{key}\":\"");
    let start = line.find(&prefix).unwrap() + prefix.len();
    line[start..].split('"').next().unwrap()
}
fn bmp() -> Vec<u8> {
    let mut bytes = vec![128; 102];
    bytes[..54].fill(0);
    bytes[..2].copy_from_slice(b"BM");
    bytes[2..6].copy_from_slice(&102u32.to_le_bytes());
    bytes[10..14].copy_from_slice(&54u32.to_le_bytes());
    bytes[14..18].copy_from_slice(&40u32.to_le_bytes());
    bytes[18..22].copy_from_slice(&4i32.to_le_bytes());
    bytes[22..26].copy_from_slice(&4i32.to_le_bytes());
    bytes[26..28].copy_from_slice(&1u16.to_le_bytes());
    bytes[28..30].copy_from_slice(&24u16.to_le_bytes());
    bytes
}
fn run(folder: &Path, profile: &Path, out: &Path) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
        .env("ORIEL_NO_ONBOARDING", "1")
        .env("LOCALAPPDATA", profile)
        .args(["--new-instance", "--thumb-bench-ui"])
        .arg(folder)
        .arg("--out")
        .arg(out)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("owned thumbnail bench child timed out: {}", out.display());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let text = fs::read_to_string(out).unwrap();
    assert!(status.success(), "{text}");
    text
}
#[test]
fn real_presented_thumbnail_bench_opens_twice_counts_sources_and_never_saves_settings() {
    static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "thumb-ui-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    fs::create_dir(&base).unwrap();
    let folder = base.join("photos");
    fs::create_dir(&folder).unwrap();
    for n in 0..40 {
        fs::write(folder.join(format!("{n:02}.bmp")), bmp()).unwrap();
    }
    let profile = base.join("profile");
    let paths = oriel_core::paths::AppPaths::from_local_app_data(&profile);
    fs::create_dir_all(&paths.data).unwrap();
    let mut settings = oriel_core::settings::Settings::default();
    settings.set_number("viewMode", 1.0);
    settings.set_number("iconSize", 2.0);
    settings.save(&paths.settings()).unwrap();
    let original = fs::read(paths.settings()).unwrap();
    for pass in 0..2 {
        let text = run(&folder, &profile, &base.join(format!("{pass}.jsonl")));
        let records: Vec<_> = text
            .lines()
            .filter(|l| l.contains("\"event\":\"thumb_bench_ui\""))
            .collect();
        assert_eq!(records.len(), 2, "{text}");
        assert_eq!(value(records[0], "phase"), "cold");
        assert_eq!(value(records[1], "phase"), "warm-memory");
        for line in &records {
            assert_eq!(value(line, "timeout"), "false");
            assert_eq!(value(line, "view"), "3");
            let visible: usize = value(line, "visible").parse().unwrap();
            assert!(visible > 0 && visible <= 40, "{line}");
            assert_eq!(value(line, "bitmaps").parse::<usize>().unwrap(), visible);
            assert_eq!(value(line, "none"), "0");
            let nav: f64 = value(line, "nav_to_ready_ms").parse().unwrap();
            let batch: f64 = value(line, "batch_to_ready_ms").parse().unwrap();
            assert!(nav >= batch && batch >= 0.0);
            let w: u32 = value(line, "client_w").parse().unwrap();
            let h: u32 = value(line, "client_h").parse().unwrap();
            assert!(w > 0 && w <= 1920 && h > 0 && h <= 1080);
        }
        let visible = value(records[1], "visible");
        assert!(
            records[1].contains(&format!("\\\"Memory\\\":{visible}")),
            "{}",
            records[1]
        );
        if pass == 1 {
            let visible = value(records[0], "visible");
            assert!(
                records[0].contains(&format!("\\\"Disk\\\":{visible}")),
                "{}",
                records[0]
            );
        }
        assert!(!text.contains("\"event\":\"settings_saved\""));
        assert!(text.contains("\"event\":\"shutdown_services\""));
        assert_eq!(fs::read(paths.settings()).unwrap(), original);
    }
}

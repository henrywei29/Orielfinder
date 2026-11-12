use oriel_core::{
    cli::Cli,
    crash_files, ipc,
    settings::{Placement, Settings},
};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

fn temp() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "m14-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn forwarding_payload_validates_version_size_and_nuls_preserving_utf16() {
    for path in [
        vec![],
        "D:\\中文 空格".encode_utf16().collect(),
        vec![68, 58, 92, 0xd800],
    ] {
        let encoded = ipc::encode(&path).unwrap();
        assert_eq!(ipc::decode(&encoded).unwrap(), path);
        let mut bad = encoded.clone();
        bad[0] = 2;
        assert!(ipc::decode(&bad).is_err());
        assert!(ipc::decode(&encoded[..encoded.len() - 1]).is_err());
    }
    assert!(ipc::encode(&[65, 0, 66]).is_err());
    assert!(ipc::decode(&[1, 0, 65, 0]).is_err());
    assert!(ipc::decode(&[1, 0, 0, 0, 0, 0]).is_err());
    assert!(ipc::decode(&vec![0; 70000]).is_err());
}

#[test]
fn listary_normalization_matches_legacy_local_unc_and_rejections() {
    for path in [
        "C:\\",
        "D:/a b",
        "é:\\folder",
        "\\\\server\\share",
        "\\\\server\\share\\folder",
    ] {
        assert_eq!(ipc::normalize(path), path);
    }
    for path in [
        "",
        "relative",
        "C:",
        "C:folder",
        "C:\\a:b",
        "C:\\a\n",
        "C:\\a\0b",
        "C:\\a\r",
        "C:\\a\"",
        "C:\\a<",
        "C:\\a>",
        "C:\\a|",
        "::{guid}",
        "\\\\server",
        "\\\\server\\",
        "\\\\.\\share",
        "\\\\?\\C:\\",
        "\\\\server\\share:a",
    ] {
        assert_eq!(ipc::normalize(path), "", "{path:?}");
    }
}

#[test]
fn cli_new_instance_and_dev_crash_triggers() {
    let parse = |args: &[&str]| Cli::parse(args.iter().map(Into::into));
    assert!(parse(&["--new-instance"]).unwrap().new_instance);
    assert!(!parse(&[]).unwrap().new_instance);
    for kind in ["panic", "av"] {
        assert_eq!(
            parse(&["--crash-test", kind])
                .unwrap()
                .crash_test
                .as_deref(),
            Some(kind)
        );
    }
    assert!(parse(&["--crash-test"]).is_err());
    assert!(parse(&["--crash-test", "other"]).is_err());
}

#[test]
fn settings_round_trip_preserves_unknown_keys_and_migrates() {
    let dir = temp();
    let file = dir.join("settings.json");
    fs::write(
        &file,
        r#"{"future":{"keep":[1,2]},"placement":{"future":"keep"}}"#,
    )
    .unwrap();
    let (mut settings, warning) = Settings::load(&file).unwrap();
    assert!(warning.is_none());
    let placement = Placement {
        x: -100.0,
        y: 45.0,
        width: 800.0,
        height: 600.0,
        maximized: true,
    };
    settings.set_placement(placement);
    settings.save(&file).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(value["version"], 1);
    assert_eq!(value["future"]["keep"], serde_json::json!([1, 2]));
    assert_eq!(value["placement"]["future"], "keep");
    assert_eq!(
        Settings::load(&file).unwrap().0.placement(),
        Some(placement)
    );
    assert!(!dir.join("settings.json.tmp").exists());
    settings.save(&file).unwrap(); // existing target takes ReplaceFileW path
    fs::write(&file, r#"{"version":0,"keep":true}"#).unwrap();
    let (mut settings, _) = Settings::load(&file).unwrap();
    settings.set_placement(placement);
    settings.save(&file).unwrap();
    assert!(fs::read_to_string(file).unwrap().contains("\"keep\":true"));
}

#[test]
fn browse_settings_round_trip_with_unknown_keys_and_wrong_types() {
    let dir = temp();
    let file = dir.join("settings.json");
    fs::write(
        &file,
        r#"{"future":{"keep":true},"showHiddenFiles":"yes","lastFolder":7}"#,
    )
    .unwrap();
    let (mut settings, _) = Settings::load(&file).unwrap();
    // Wrong JSON types read as absent instead of failing startup.
    assert_eq!(settings.bool_value("showHiddenFiles"), None);
    assert_eq!(settings.string_value("lastFolder"), None);
    settings.set_bool("showHiddenFiles", true);
    settings.set_bool("showFileExtensions", false);
    settings.set_string("lastFolder", "D:\\资料\\子文件夹");
    settings.set_string("detailsSortColumn", "Size");
    settings.set_bool("detailsSortAscending", false);
    settings.save(&file).unwrap();
    let (loaded, _) = Settings::load(&file).unwrap();
    assert_eq!(loaded.bool_value("showHiddenFiles"), Some(true));
    assert_eq!(loaded.bool_value("showFileExtensions"), Some(false));
    assert_eq!(
        loaded.string_value("lastFolder"),
        Some("D:\\资料\\子文件夹")
    );
    assert_eq!(loaded.string_value("detailsSortColumn"), Some("Size"));
    assert_eq!(loaded.bool_value("detailsSortAscending"), Some(false));
    let value: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(value["future"]["keep"], true);
}

#[test]
fn corrupt_settings_are_preserved_and_missing_settings_are_lazy() {
    let dir = temp();
    let file = dir.join("settings.json");
    assert!(Settings::load(&file).unwrap().0.placement().is_none());
    assert!(!file.exists());
    for content in ["bad json", "[]", "{\"version\":\"bad\"}"] {
        fs::write(&file, content).unwrap();
        let (settings, warning) = Settings::load(&file).unwrap();
        assert!(warning.is_some());
        assert!(settings.placement().is_none());
        assert!(!file.exists());
        assert!(fs::read_dir(&dir)
            .unwrap()
            .any(|e| fs::read_to_string(e.unwrap().path()).unwrap() == content));
    }
}

#[test]
fn settings_save_cannot_truncate_another_active_save_or_modify_published_json() {
    let dir = temp();
    let path = dir.join("settings.json");
    fs::write(&path, r#"{"version":1,"original":true}"#).unwrap();
    let temp = dir.join("settings.json.tmp");
    let active = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .unwrap();
    fs::write(&temp, "in-progress").unwrap();
    let (mut settings, _) = Settings::load(&path).unwrap();
    assert!(
        settings.save(&path).is_err(),
        "must not reuse another writer's live temp file"
    );
    assert_eq!(fs::read_to_string(&temp).unwrap(), "in-progress");
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        r#"{"version":1,"original":true}"#
    );
    drop(active);
    settings.save(&path).unwrap();
    assert!(serde_json::from_slice::<serde_json::Value>(&fs::read(path).unwrap()).is_ok());
}

#[test]
fn failed_settings_read_uses_defaults_and_disables_save_for_the_session() {
    let (mut settings, warning) = Settings::from_load_result(Err(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "read denied",
    )));
    assert!(warning.unwrap().contains("read denied"));
    assert!(settings.placement().is_none());
    assert!(!settings.can_save());
    let dir = temp();
    let path = dir.join("settings.json");
    fs::write(&path, "preserve unreadable data").unwrap();
    assert!(settings.save(&path).is_err());
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "preserve unreadable data"
    );
    assert!(!dir.join("settings.json.tmp").exists());
    let (settings, warning) = Settings::from_load_result(Settings::load(&dir.join("missing.json")));
    assert!(settings.can_save());
    assert!(warning.is_none());
}

#[test]
fn placement_clamps_offscreen_oversize_and_invalid_rectangles() {
    let p = Placement {
        x: -9000.0,
        y: 9000.0,
        width: 3000.0,
        height: 2000.0,
        maximized: true,
    };
    let p = p.clamp([0.0, 0.0, 1280.0, 720.0]);
    assert_eq!([p.x, p.y, p.width, p.height], [0.0, 0.0, 1280.0, 720.0]);
    assert!(p.maximized);
    let p = Placement {
        x: f64::NAN,
        y: 0.0,
        width: -1.0,
        height: f64::INFINITY,
        maximized: false,
    }
    .clamp([-1280.0, 0.0, 0.0, 720.0]);
    assert!(p.x.is_finite() && p.width > 0.0 && p.height <= 720.0);
}

#[test]
fn dump_retention_only_removes_exact_owned_pattern_and_keeps_ten_newest() {
    let dir = temp();
    assert_eq!(crash_files::dump_filename(0, 42), "19700101-000000-42.dmp");
    for name in ["20261111-123456-42.dmp", "19700101-000000-0.dmp"] {
        assert!(crash_files::is_dump_filename(name));
    }
    for name in [
        "notes.dmp",
        "20261111-123456-x.dmp",
        "20261111-123456-42.dmp.bak",
        "2026111-123456-42.dmp",
    ] {
        assert!(!crash_files::is_dump_filename(name));
    }
    for i in 0..12 {
        let f = fs::File::create(dir.join(crash_files::dump_filename(i, 42))).unwrap();
        f.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(i))
            .unwrap();
    }
    fs::write(dir.join("legacy.dmp"), "keep").unwrap();
    fs::create_dir(dir.join("20261111-123456-99.dmp")).unwrap();
    crash_files::retain_dumps(&dir).unwrap();
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 12);
    assert!(!dir.join(crash_files::dump_filename(0, 42)).exists());
    assert!(dir.join(crash_files::dump_filename(11, 42)).exists());
    assert_eq!(fs::read_to_string(dir.join("legacy.dmp")).unwrap(), "keep");
}

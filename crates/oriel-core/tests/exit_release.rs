use oriel_core::{
    log::Logger,
    paths::AppPaths,
    perf::{PerfWriter, ProcessClock},
    settings::{Settings, SettingsStore},
    tags::{FolderTagColor, FolderTagStore},
};
use std::{
    fs::{self, OpenOptions},
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn fixture(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../build/m87-tmp")
        .join(format!(
            "r2-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn diagnostics_close_flushes_and_closes_all_clones_before_late_worker_output() {
    let base = fixture("diagnostics-close");
    let mut log = Logger::open(
        &AppPaths::from_local_app_data(base.clone()),
        ProcessClock::new().unwrap(),
    )
    .unwrap();
    let mut worker_log = log.clone();
    log.info("saved before release").unwrap();
    log.close().unwrap();
    let before = fs::read(log.path()).unwrap();
    worker_log.info("late worker").unwrap();
    worker_log.flush().unwrap();
    worker_log.run_retention().unwrap();
    assert_eq!(fs::read(log.path()).unwrap(), before);
    let _exclusive_log = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(log.path())
        .unwrap();

    let file = base.join("perf.jsonl");
    let mut perf = PerfWriter::create(&file).unwrap();
    let mut worker_perf = perf.clone();
    perf.event_at("shutdown_done", Duration::from_millis(1), &[])
        .unwrap();
    perf.close(Some(("exit_released", Duration::from_millis(2))))
        .unwrap();
    let before = fs::read_to_string(&file).unwrap();
    std::thread::spawn(move || {
        worker_perf
            .event_at("late_worker", Duration::from_millis(3), &[])
            .unwrap();
        worker_perf.flush().unwrap();
    })
    .join()
    .unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    assert_eq!(before.lines().count(), 2);
    assert!(before.lines().last().unwrap().contains("exit_released"));
    let _exclusive_perf = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(file)
        .unwrap();
}

#[test]
fn state_close_preserves_final_values_and_refuses_late_saves_and_lazy_recovery() {
    let base = fixture("state-close");
    let file = base.join("settings.json");
    let mut settings = Settings::default();
    settings.set_string("lastFolder", "D:\\saved");
    let store = SettingsStore::new(&settings, file.clone());
    let worker = store.clone();
    // A not-yet-started named-workspace read must not rename a bad file after release.
    let named = base.join("named-workspaces.json");
    fs::write(&named, b"preserve damaged data").unwrap();
    store.close().unwrap();
    let before = fs::read(&file).unwrap();
    assert_eq!(
        Settings::load(&file).unwrap().0.string_value("lastFolder"),
        Some("D:\\saved")
    );
    settings.set_string("lastFolder", "D:\\late");
    assert!(worker.save_merged(&mut settings, &[]).is_err());
    assert!(worker.save_search_pick("late", "D:\\late").is_err());
    assert!(worker.set_zip_legacy_code_page(936).is_err());
    assert!(worker.named_workspaces().list().is_empty());
    assert_eq!(fs::read(named).unwrap(), b"preserve damaged data");
    assert_eq!(fs::read(&file).unwrap(), before);
    let _exclusive = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(file)
        .unwrap();

    let file = base.join("tags.json");
    let tags = FolderTagStore::load(file.clone());
    tags.set_name(FolderTagColor::Red, "saved").unwrap();
    tags.close();
    let before = fs::read(&file).unwrap();
    assert!(tags.set_name(FolderTagColor::Red, "late").is_err());
    assert_eq!(fs::read(&file).unwrap(), before);
    let _exclusive_tags = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(file)
        .unwrap();
}

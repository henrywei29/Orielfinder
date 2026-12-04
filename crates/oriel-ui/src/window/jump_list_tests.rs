use super::jump_list::*;
use std::{
    collections::HashSet,
    path::PathBuf,
    time::{Duration, Instant},
};

#[test]
fn jump_list_rejects_virtual_locations_before_probing_the_filesystem() {
    let excluded = [
        r"archive://D:\a.zip/sub",
        "ftp://host/",
        "ftps://host/",
        "sftp://host/",
        r"\\server",
        r"\\wsl$",
        r"\\wsl.localhost",
        "labels://Red",
        "devfake://one",
    ];
    let folders = excluded
        .into_iter()
        .chain([r"D:\folder", r"\\server\share\folder"]);
    let model = model(
        folders.map(PathBuf::from),
        &HashSet::new(),
        "",
        "New window",
        |path| {
            assert_eq!(
                path,
                std::path::Path::new(r"D:\folder"),
                "virtual paths must never be probed"
            );
            true
        },
    );
    assert_eq!(
        model
            .items
            .iter()
            .filter_map(|item| item.path.as_deref())
            .collect::<Vec<_>>(),
        [r"D:\folder", r"\\server\share\folder"]
    );
}

#[test]
fn jump_list_caps_after_filtering_missing_and_removed_folders() {
    let removed = HashSet::from([path_key(r"D:\removed")]);
    let unc = r"\\server\share\folder";
    let folders = [r"D:\missing", r"d:\REMOVED", unc, r"D:\a folder\"]
        .into_iter()
        .map(PathBuf::from)
        .chain((0..15).map(|i| PathBuf::from(format!(r"D:\recent\{i}"))));
    let model = model(
        folders,
        &removed,
        r#" --dev-scope demo --dev-localappdata "D:\a profile""#,
        "New window",
        |path| {
            assert_ne!(path.as_os_str(), unc, "UNC folders must never be probed");
            path.as_os_str() != r"D:\missing"
        },
    );
    assert_eq!(model.items.len(), 10);
    assert_eq!(model.items[0].title, "folder");
    assert_eq!(model.items[0].path.as_deref(), Some(unc));
    assert_eq!(model.items[1].title, "a folder");
    assert_eq!(
        model.items[1].args,
        r#"--dev-scope demo --dev-localappdata "D:\a profile" "D:\a folder\""#
    );
    assert_eq!(model.items[9].path.as_deref(), Some(r"D:\recent\7"));
    assert_eq!(model.task.title, "New window");
    assert_eq!(
        model.task.args,
        r#"--dev-scope demo --dev-localappdata "D:\a profile" --new-window"#
    );
    let empty = self::model([], &removed, "", "New window", |_| false);
    assert!(empty.items.is_empty());
    assert_eq!(empty.task.args, "--new-window");
}

#[test]
fn rebuild_clock_honors_initial_delay_quiet_period_and_maximum_delay() {
    let start = Instant::now();
    let at = |sec| start + Duration::from_secs(sec);
    let mut clock = Coalescer::new(start);
    clock.wake(at(3));
    assert_eq!(clock.deadline(), Some(at(5)));
    assert!(!clock.take_due(at(4)));
    assert!(clock.take_due(at(5)));
    assert_eq!(clock.deadline(), None);
    clock.wake(at(6));
    clock.wake(at(8));
    assert_eq!(clock.deadline(), Some(at(11)));
    clock.wake(at(10));
    clock.wake(at(12));
    clock.wake(at(14));
    clock.wake(at(15));
    assert_eq!(clock.deadline(), Some(at(16)));
    assert!(clock.take_due(at(16)));
    clock.now(at(17));
    assert!(clock.take_due(at(17)));
    clock.wake(at(18));
    assert_eq!(clock.deadline(), Some(at(21)));
}

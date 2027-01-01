use super::*;
use oriel_core::test_root::TestDir;
use serde_json::json;

#[test]
fn browser_file_clock_tolerance_is_two_seconds() {
    use std::{fs::FileTimes, os::windows::fs::FileTimesExt, time::Duration};
    let dir = TestDir::new("downloads", "clock");
    let path = dir.path().join("item");
    let rule = Rule::new("portal.test", vec![dir.path().into()], true).unwrap();
    let base = now_ms() - 5000;
    let row =
        json!({"host":"portal.test","browser":"edge","path":path,"size":0,"start":base,"end":base});
    let report = Report::parse(&row).unwrap();
    fs::write(&path, []).unwrap();
    fs::write(
        dir.path().join("item:Zone.Identifier"),
        b"[ZoneTransfer]\nZoneId=3",
    )
    .unwrap();
    let time = |ms| UNIX_EPOCH + Duration::from_millis(ms);
    for (modified, created, valid) in [
        (base - 2000, base, true),
        (base + 2000, base + 2000, true),
        (base - 2001, base, false),
        (base + 2001, base, false),
        (base, base + 2001, false),
    ] {
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(
                FileTimes::new()
                    .set_created(time(created))
                    .set_modified(time(modified)),
            )
            .unwrap();
        assert_eq!(report.checked(dir.path(), &rule).is_ok(), valid);
    }
}

#[test]
fn partial_never_published_and_full_inbox_refuses() {
    let dir = TestDir::new("downloads", "inbox");
    let paths = AppPaths::from_local_app_data(dir.path());
    fs::create_dir_all(paths.download_inbox()).unwrap();
    let tmp = paths.download_inbox().join("partial.tmp");
    fs::write(&tmp, b"{").unwrap();
    assert!(reports(&paths).unwrap().is_empty());
    for n in 0..500 {
        fs::write(paths.download_inbox().join(format!("{n}.json")), b"{").unwrap();
    }
    assert!(publish(&paths, "example", &json!({})).is_err());
    assert_eq!(reports(&paths).unwrap().len(), 500);
}

#[test]
fn only_local_normal_paths_and_valid_times() {
    for path in [
        r"\\host\share\item",
        r"D:\in\..\out",
        r"D:\in\file:ads",
        r"D:\in\item. ",
        r"D:\in\NUL.txt",
    ] {
        assert!(!valid_path(Path::new(path)));
    }
    let now = now_ms();
    let mut row = json!({"host":"portal.test","browser":"edge","path":r"D:\in\item","size":0,"start":now,"end":now});
    assert!(Report::parse(&row).is_some());
    row["start"] = json!(now + 1);
    assert!(Report::parse(&row).is_none());
    row["start"] = json!(now - WEEK - 1);
    row["end"] = row["start"].clone();
    assert!(Report::parse(&row).is_none());
}

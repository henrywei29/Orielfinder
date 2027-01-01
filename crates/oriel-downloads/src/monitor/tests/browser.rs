use super::*;
use crate::browser::{now_ms, reports, Report};
use serde_json::json;

fn submit(f: &Fixture, file: &Path, host: &str, rule: &Rule) -> PathBuf {
    let value = json!({"host":host,"size":3,"browser":"edge","start":now_ms()-3000,"end":now_ms(),"path":file});
    Report::parse(&value)
        .unwrap()
        .submit(&f.paths, &f.root, rule)
        .unwrap();
    reports(&f.paths)
        .unwrap()
        .into_iter()
        .find(|p| crate::browser::read(p).is_ok_and(|row| row == value))
        .unwrap()
}

#[test]
fn browser_busy_file_is_retained_and_retried_without_notification() {
    let f = Fixture::new();
    let monitor = f.start();
    let file = f.write("busy.bin");
    mark(&file, "unknown.test");
    let row = submit(&f, &file, "portal.test", &rules().entries()[0]);
    let lock = File::options().append(true).open(&file).unwrap();
    monitor.inbox().unwrap();
    monitor.wait_for(|_| true);
    assert!(row.exists());
    drop(lock);
    let item = monitor.next();
    assert_eq!(item.path, file);
    monitor.acknowledge(item.id).unwrap();
    assert!(!row.exists());
}

#[test]
fn browser_busy_receipt_stops_after_three_retries_but_survives() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let monitor = f.start();
    let file = f.write("held.bin");
    mark(&file, "unknown.test");
    let row = submit(&f, &file, "portal.test", &rules().entries()[0]);
    let lock = File::options().read(true).share_mode(0).open(&row).unwrap();
    monitor.inbox().unwrap();
    assert_eq!(monitor.status().unwrap().inbox_retry, Some(2));
    for expected in [Some(1), Some(0), None] {
        monitor.wait_for(|s| s.inbox_retry == expected);
    }
    drop(lock);
    assert!(row.exists());
    monitor.inbox().unwrap();
    let item = monitor.next();
    monitor.acknowledge(item.id).unwrap();
    assert!(!row.exists());
    assert!(monitor.status().unwrap().inbox_retry.is_none());
}

#[test]
fn browser_only_removes_stale_temporary_files() {
    let f = Fixture::new();
    let monitor = f.start();
    let dir = f.paths.download_inbox();
    fs::create_dir_all(&dir).unwrap();
    for name in ["old.tmp", "fresh.tmp", "other.bin"] {
        let file = File::create(dir.join(name)).unwrap();
        if name != "fresh.tmp" {
            file.set_modified(UNIX_EPOCH).unwrap();
        }
    }
    monitor.inbox().unwrap();
    monitor.wait_for(|_| true);
    assert!(!dir.join("old.tmp").exists());
    assert!(dir.join("fresh.tmp").exists());
    assert!(dir.join("other.bin").exists());
}

#[test]
fn browser_after_skip_and_restart_but_not_after_undo() {
    let f = Fixture::new();
    let monitor = f.start();
    let file = f.write("plain.bin");
    mark(&file, "unknown.test");
    monitor.rescan_and_expect_empty();
    monitor.shutdown().unwrap();
    let rule = &rules().entries()[0].clone();
    submit(&f, &file, "portal.test", rule);
    let monitor = f.start();
    let item = monitor.next();
    assert_eq!(item.site, "portal.test");
    monitor.acknowledge(item.id).unwrap();
    submit(&f, &file, "portal.test", rule);
    monitor.inbox().unwrap();
    monitor.rescan_and_expect_empty();
    assert!(reports(&f.paths).unwrap().is_empty());

    let restored = f.marked("restored.bin");
    let id = crate::file_id(&File::open(&restored).unwrap()).unwrap();
    monitor.mark_handled(id).unwrap();
    submit(&f, &restored, "portal.test", rule);
    monitor.inbox().unwrap();
    monitor.rescan_and_expect_empty();
}

#[test]
fn browser_before_watcher_duplicate_and_file_source_wins() {
    let f = Fixture::new();
    let monitor = f.start();
    let second = Rule::new("other.test", vec![f.root.join("other")], true).unwrap();
    let mut both = rules();
    both.add(second.clone()).unwrap();
    monitor.set_rules(both).unwrap();
    let file = f.marked("before.bin");
    let report = submit(&f, &file, "other.test", &second);
    let duplicate = report.with_file_name(format!(
        "{}-2.json",
        report.file_stem().unwrap().to_string_lossy()
    ));
    fs::copy(report, duplicate).unwrap();
    monitor.inbox().unwrap();
    let item = monitor.next();
    assert_eq!(item.site, "portal.test");
    monitor.acknowledge(item.id).unwrap();
    monitor.rescan_and_expect_empty();
    submit(&f, &file, "other.test", &second);
    monitor.inbox().unwrap();
    monitor.rescan_and_expect_empty();
    assert!(reports(&f.paths).unwrap().is_empty());
}

#[test]
fn browser_refuses_outside_replacement_size_old_unmarked_and_broken() {
    let f = Fixture::new();
    let old = f.write("old.bin");
    mark(&old, "unknown.test");
    let monitor = f.start();
    let rule = rules().entries()[0].clone();
    let outside = f._guard.path().join("outside");
    fs::write(&outside, b"one").unwrap();
    mark(&outside, "unknown.test");
    let value = json!({"host":"portal.test","size":3,"browser":"edge","start":now_ms()-3000,"end":now_ms(),"path":outside});
    assert!(Report::parse(&value)
        .unwrap()
        .submit(&f.paths, &f.root, &rule)
        .is_err());
    submit(&f, &old, "portal.test", &rule);
    let sub = f.root.join("sub");
    fs::create_dir(&sub).unwrap();
    for name in ["unmarked", "replaced", "size", "time", "outside"] {
        let path = sub.join(name);
        fs::write(&path, b"one").unwrap();
        mark(&path, "unknown.test");
        let row = submit(&f, &path, "portal.test", &rule);
        let mut msg = crate::browser::read(&row).unwrap();
        match name {
            "unmarked" => fs::write(sub.join("unmarked:Zone.Identifier"), b"").unwrap(),
            "replaced" => {
                fs::rename(&path, sub.join("away")).unwrap();
                fs::write(&path, b"one").unwrap();
                mark(&path, "unknown.test");
                msg["end"] = json!(now_ms());
            }
            "size" => msg["size"] = json!(4),
            "time" => {
                File::options()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(UNIX_EPOCH)
                    .unwrap();
            }
            "outside" => msg["path"] = json!(outside),
            _ => {}
        }
        fs::write(&row, msg.to_string()).unwrap();
        assert!(
            Report::parse(&msg)
                .unwrap()
                .download(&f.root, &rules(), &row)
                .is_err(),
            "unexpected {name}"
        );
    }
    fs::write(f.paths.download_inbox().join("broken.json"), b"{").unwrap();
    monitor.inbox().unwrap();
    monitor.rescan_and_expect_empty();
    assert!(reports(&f.paths).unwrap().is_empty());
    assert!(outside.exists());
}

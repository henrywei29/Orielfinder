use oriel_ops::action_log::{read_newest, ActionLog, LogEntry, LogEvent, Timestamp};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Barrier,
    },
    thread,
    time::{Duration, Instant},
};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let p = std::env::var_os("ORIEL_TEST_TMP")
            .map(PathBuf::from)
            .inspect(|p| {
                assert!(
                    p.starts_with(r"D:\codex\m4-tests")
                        || p.starts_with(
                            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                                .parent()
                                .unwrap()
                                .parent()
                                .unwrap()
                                .join("build/m86-tmp")
                        ),
                    "ORIEL_TEST_TMP must stay under D:/codex/m4-tests or workspace build/m86-tmp"
                )
            })
            .unwrap_or_else(|| PathBuf::from(r"D:\codex\m4-tests"))
            .join(format!(
                "oriel-log-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn path(&self) -> PathBuf {
        self.0.join("ActionLogV2/action_log.json")
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn entry(n: usize) -> LogEntry {
    LogEntry {
        timestamp: Timestamp::parse("2026-11-14T10:20:30.123+08:00").unwrap(),
        operation: "Rename".into(),
        sources: vec![format!("old-{n}")],
        destination: Some(format!("new-{n}")),
        success: n.is_multiple_of(2),
        error: (!n.is_multiple_of(2)).then(|| "error".into()),
        description: n.to_string(),
        item_count: 1,
    }
}
fn log(path: PathBuf) -> (ActionLog, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel();
    (
        ActionLog::new(path, move || {
            let _ = tx.send(());
        }),
        rx,
    )
}
fn requested(log: &ActionLog, wake: &mpsc::Receiver<()>, n: usize) -> Vec<LogEntry> {
    log.request(n);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        wake.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if let Some(event) = log.take_results().into_iter().next() {
            match event {
                LogEvent::Entries(entries) => return entries,
                LogEvent::Failed(e) => panic!("{e}"),
            }
        }
    }
}

#[test]
fn timestamp_round_trip_offsets_calendar_and_day_numbers() {
    for s in [
        "2026-11-14T10:20:30.123+08:00",
        "2000-02-29T00:00:00.000-05:30",
        "2024-12-31T23:59:59.999+00:00",
        "0001-01-01T00:00:00.000+00:00",
    ] {
        let stamp = Timestamp::parse(s).unwrap();
        assert_eq!(stamp.to_string(), s);
        assert_eq!(stamp.to_string().parse::<Timestamp>().unwrap(), stamp);
    }
    for s in [
        "2023-02-29T00:00:00.000+00:00",
        "2024-04-31T00:00:00.000+00:00",
        "2026-11-14T24:00:00.000+00:00",
        "2026-11-14T10:20:30.123+24:00",
        "éééé-11-14T10:20:30.123+08:00",
        "",
        "2026-00-14T10:20:30.123+08:00",
    ] {
        assert!(Timestamp::parse(s).is_err(), "{s}");
    }
    let day = |s| Timestamp::parse(s).unwrap().day_number();
    assert_eq!(
        day("2024-03-01T00:00:00.000+08:00") - day("2024-02-28T23:00:00.000-08:00"),
        2
    );
    assert_eq!(
        day("2027-01-01T00:00:00.000+08:00") - day("2026-12-31T23:00:00.000+08:00"),
        1
    );
    let now = Timestamp::now();
    assert_eq!(Timestamp::parse(&now.to_string()).unwrap(), now);
}

#[test]
fn timestamp_accepts_iso8601_variable_fraction_and_utc_designator() {
    for (input, canonical) in [
        ("2026-11-14T10:20:30+08:00", "2026-11-14T10:20:30.000+08:00"),
        (
            "2026-11-14T10:20:30.1-05:30",
            "2026-11-14T10:20:30.100-05:30",
        ),
        (
            "2026-11-14T10:20:30.1234567+08:00",
            "2026-11-14T10:20:30.123+08:00",
        ),
        (
            "2026-11-14T10:20:30.123456789Z",
            "2026-11-14T10:20:30.123+00:00",
        ),
        ("2026-11-14T10:20:30Z", "2026-11-14T10:20:30.000+00:00"),
    ] {
        let stamp = Timestamp::parse(input).unwrap();
        assert_eq!(stamp.to_string(), canonical);
        assert_eq!(Timestamp::parse(canonical).unwrap(), stamp);
    }
    assert!(Timestamp::parse("2026-11-14T10:20:30.+08:00").is_err());
}

#[test]
fn missing_file_and_construction_are_lazy() {
    let tmp = Temp::new();
    let path = tmp.path();
    let (log, wake) = log(path.clone());
    assert!(!path.parent().unwrap().exists());
    assert!(read_newest(&path, 100).unwrap().is_empty());
    assert!(requested(&log, &wake, 100).is_empty());
    assert!(!path.parent().unwrap().exists());
    assert!(log.shutdown(Duration::from_secs(2)));
}

#[test]
fn append_request_order_legacy_keys_and_clear() {
    let tmp = Temp::new();
    let path = tmp.path();
    let (log, wake) = log(path.clone());
    log.append(entry(0));
    log.append(entry(1));
    assert_eq!(requested(&log, &wake, 1), vec![entry(1)]);
    assert_eq!(read_newest(&path, 10).unwrap(), vec![entry(1), entry(0)]);
    assert!(read_newest(&path, 0).unwrap().is_empty());
    let bytes = fs::read(&path).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains('\n'));
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    let keys: HashSet<_> = json[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "Timestamp",
            "OperationType",
            "SourcePaths",
            "DestinationPath",
            "Success",
            "ErrorMessage",
            "Description",
            "ItemCount"
        ]
        .into_iter()
        .collect()
    );
    log.clear();
    assert!(requested(&log, &wake, 100).is_empty());
    log.append(entry(2));
    assert_eq!(requested(&log, &wake, 100), vec![entry(2)]);
    assert!(log.shutdown(Duration::from_secs(2)));
}

#[test]
fn cap_drops_oldest_fifo() {
    let tmp = Temp::new();
    let path = tmp.path();
    let (log, wake) = log(path.clone());
    for n in 0..1010 {
        log.append(entry(n));
    }
    let entries = requested(&log, &wake, 2000);
    assert_eq!(entries.len(), 1000);
    assert_eq!(entries[0], entry(1009));
    assert_eq!(entries[999], entry(10));
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(path).unwrap())
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1000
    );
    assert!(log.shutdown(Duration::from_secs(2)));
}

#[test]
fn malformed_json_and_non_arrays_are_preserved_before_append() {
    for corrupt in [b"{broken".as_slice(), b"{}".as_slice()] {
        let tmp = Temp::new();
        let path = tmp.path();
        fs::create_dir(path.parent().unwrap()).unwrap();
        fs::write(&path, corrupt).unwrap();
        let (log, wake) = log(path.clone());
        log.append(entry(7));
        assert_eq!(requested(&log, &wake, 100), vec![entry(7)]);
        let backup = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .find(|f| {
                f.file_name()
                    .to_string_lossy()
                    .starts_with("action_log.json.corrupt-")
            })
            .unwrap();
        assert_eq!(fs::read(backup.path()).unwrap(), corrupt);
        assert!(log.shutdown(Duration::from_secs(2)));
    }
}

#[test]
fn unknown_fields_ignored_required_and_wrong_types_skipped() {
    let tmp = Temp::new();
    let path = tmp.path();
    fs::create_dir(path.parent().unwrap()).unwrap();
    let mut good = json!({"Timestamp":"2026-11-14T10:20:30.123+08:00", "OperationType":"Rename", "SourcePaths":["old-0"], "DestinationPath":"new-0", "Success":true, "ErrorMessage":null, "Description":"0", "ItemCount":1, "FutureField":42});
    let mut rows = vec![good.clone(), json!(null)];
    for key in [
        "Timestamp",
        "OperationType",
        "SourcePaths",
        "DestinationPath",
        "Success",
        "ErrorMessage",
        "Description",
        "ItemCount",
    ] {
        let mut missing = good.clone();
        missing.as_object_mut().unwrap().remove(key);
        rows.push(missing);
    }
    good["ItemCount"] = json!(-1);
    rows.push(good);
    fs::write(&path, serde_json::to_vec(&rows).unwrap()).unwrap();
    assert_eq!(read_newest(&path, 100).unwrap(), vec![entry(0)]);
}

#[test]
fn independent_writers_do_not_lose_any_of_six_hundred_entries() {
    let tmp = Temp::new();
    let path = tmp.path();
    let start = Arc::new(Barrier::new(3));
    let writers: Vec<_> = (0..2)
        .map(|writer| {
            let path = path.clone();
            let start = start.clone();
            thread::spawn(move || {
                let (log, wake) = log(path);
                start.wait();
                for n in 0..300 {
                    log.append(entry(writer * 300 + n));
                }
                requested(&log, &wake, 1000);
                assert!(log.shutdown(Duration::from_secs(5)));
            })
        })
        .collect();
    start.wait();
    for writer in writers {
        writer.join().unwrap();
    }
    let entries = read_newest(&path, 1000).unwrap();
    assert_eq!(entries.len(), 600);
    assert_eq!(
        entries
            .iter()
            .map(|e| &e.description)
            .collect::<HashSet<_>>()
            .len(),
        600
    );
    let json: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(json.as_array().unwrap().len(), 600);
}

#[test]
fn shutdown_flushes_queued_writes_and_drop_does_not_wait() {
    let tmp = Temp::new();
    let path = tmp.path();
    let (log, _) = log(path.clone());
    for n in 0..100 {
        log.append(entry(n));
    }
    assert!(log.shutdown(Duration::from_secs(5)));
    assert_eq!(read_newest(&path, 1000).unwrap().len(), 100);
    let tmp2 = Temp::new();
    let (wake_tx, wake_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let log = ActionLog::new(tmp2.path(), move || {
        wake_tx.send(()).unwrap();
        release_rx.recv().unwrap();
    });
    log.request(1);
    wake_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(!log.shutdown(Duration::ZERO));
    let start = Instant::now();
    drop(log);
    assert!(start.elapsed() < Duration::from_millis(100));
    release_tx.send(()).unwrap();
}

#[test]
fn io_failures_arrive_as_events_after_wake() {
    let tmp = Temp::new();
    let path = tmp.0.join("not-a-folder/action_log.json");
    fs::write(tmp.0.join("not-a-folder"), b"file").unwrap();
    let (log, wake) = log(path);
    log.append(entry(0));
    wake.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(
        log.take_results().as_slice(),
        [LogEvent::Failed(_)]
    ));
    assert!(log.shutdown(Duration::from_secs(2)));
}

#[test]
fn commands_after_shutdown_never_wait_for_a_blocked_worker_wake() {
    let tmp = Temp::new();
    let (wake_tx, wake_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let first = std::sync::atomic::AtomicBool::new(true);
    let log = Arc::new(ActionLog::new(tmp.path(), move || {
        if first.swap(false, Ordering::Relaxed) {
            wake_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        }
    }));
    log.request(1);
    wake_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(!log.shutdown(Duration::ZERO));
    let other = log.clone();
    let (done_tx, done_rx) = mpsc::channel();
    let caller = thread::spawn(move || {
        other.append(entry(1));
        other.clear();
        other.request(100);
        done_tx.send(()).unwrap();
    });
    let completed = done_rx.recv_timeout(Duration::from_millis(500)).is_ok();
    // Release and join even on failure so a regression cannot strand test threads.
    release_tx.send(()).unwrap();
    caller.join().unwrap();
    assert!(log.shutdown(Duration::from_secs(2)));
    assert!(completed, "closed handle blocked on worker wake");
    assert!(!tmp.path().exists());
}

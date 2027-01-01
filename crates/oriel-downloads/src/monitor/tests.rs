mod browser;
use super::*;
use crate::{preview, read_source, Rule};
use oriel_core::test_root::TestDir;
use std::{
    fs::{File, FileTimes},
    io::Write,
    time::UNIX_EPOCH,
};

const LIMIT: Duration = Duration::from_secs(16);

fn rules() -> Rules {
    let mut rules = Rules::default();
    rules
        .add(Rule::new("portal.test", vec![r"D:\one".into()], true).unwrap())
        .unwrap();
    rules
}

struct Fixture {
    _guard: TestDir,
    paths: AppPaths,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let guard = TestDir::new("downloads", "watch");
        let root = guard.path().join("in");
        fs::create_dir(&root).unwrap();
        let paths = AppPaths::from_local_app_data(guard.path());
        Self {
            _guard: guard,
            root,
            paths,
        }
    }

    fn start(&self) -> Monitor {
        let monitor = Monitor::start(self.root.clone(), self.paths.clone(), rules()).unwrap();
        monitor.wait_for(|status| status.ready);
        monitor
    }

    fn write(&self, name: &str) -> PathBuf {
        let file = self.root.join(name);
        fs::write(&file, b"one").unwrap();
        file
    }

    fn marked(&self, name: &str) -> PathBuf {
        let file = self.write(name);
        mark(&file, "portal.test");
        file
    }
}

fn mark(path: &Path, host: &str) {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let text = [
        "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https:",
        "//",
        host,
        "\r\nHostUrl=https:",
        "//cdn.test\r\n",
    ]
    .concat();
    fs::write(stream, text).unwrap();
}

impl Monitor {
    fn wait_for(&self, predicate: impl Fn(&Status) -> bool) {
        let until = Instant::now() + LIMIT;
        loop {
            let (tx, rx) = mpsc::channel();
            self.tx.send(Command::Observe(tx)).unwrap();
            let status = rx
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .unwrap();
            if predicate(&status) {
                return;
            }
            assert!(Instant::now() < until, "condition timed out");
            // Back off between observations. Only the predicate can complete this wait.
            thread::park_timeout(Duration::from_millis(20));
        }
    }

    fn next(&self) -> Download {
        self.downloads.recv_timeout(LIMIT).unwrap()
    }

    fn rescan_and_expect_empty(&self) {
        self.tx.send(Command::Watch(WatchEvent::Reload)).unwrap();
        self.wait_for(|s| s.pending == 0);
        assert!(self.downloads.try_recv().is_err());
    }
}

#[test]
fn changing_size_or_only_modified_time_restarts_stability_wait() {
    let f = Fixture::new();
    let file = f.write("one.bin");
    let mut candidate = Candidate::new();
    let stamp = || files::inspect(&file).unwrap().unwrap();
    assert!(!candidate.stable(stamp()));
    candidate.since -= STABLE;
    assert!(candidate.stable(stamp()));
    File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_times(FileTimes::new().set_modified(UNIX_EPOCH))
        .unwrap();
    assert!(!candidate.stable(stamp()));
    candidate.since -= STABLE;
    let mut changed = stamp();
    changed.size += 1;
    assert!(!candidate.stable(changed));
}

#[test]
fn watcher_waits_for_late_mark_after_final_rename_and_growth() {
    let f = Fixture::new();
    let monitor = f.start();
    let temp = f.write("a.crdownload");
    let file = f.root.join("a.bin");
    fs::rename(temp, &file).unwrap();
    monitor.wait_for(|s| s.waiting_mark);
    assert!(monitor.downloads.try_recv().is_err());
    let mut writer = File::options().append(true).open(&file).unwrap();
    for size in 4..=6 {
        writer.write_all(b"x").unwrap();
        writer.flush().unwrap();
        monitor.wait_for(|s| s.size == Some(size));
    }
    drop(writer);
    monitor.wait_for(|s| s.waiting_mark);
    mark(&file, "a.portal.test");
    let item = monitor.next();
    assert_eq!(item.path, file);
    assert_eq!(item.size, 6);
    assert!(item.marked);
    assert_eq!(item.site, "a.portal.test");
    assert_eq!(item.rule.host(), "portal.test");
    monitor.shutdown().unwrap();
}

#[test]
fn built_in_mark_never_waits_for_a_browser_site() {
    let f = Fixture::new();
    let monitor = f.start();
    let path = f.write("builtin.txt");
    let mut stream = path.into_os_string();
    stream.push(":Zone.Identifier");
    fs::write(stream, "[ZoneTransfer]\nZoneId=3\nOrielDownload=1\0").unwrap();
    let start = Instant::now();
    monitor.rescan_and_expect_empty();
    assert!(start.elapsed() < MARK_TIMEOUT);
    assert_eq!(monitor.status().unwrap().timeouts, 0);
}

#[test]
fn no_mark_times_out_and_cancelled_or_nested_files_never_arrive() {
    let f = Fixture::new();
    let monitor = f.start();
    let file = f.write("a.bin");
    assert!(!read_source(&file).unwrap().marked);
    mark(&f.write("unmatched.txt"), "other.test");
    let cancelled = f.marked("b.part");
    fs::create_dir(f.root.join("sub")).unwrap();
    f.marked("sub/c.bin");
    f.marked("d.tmp");
    f.marked("e.download");
    f.marked("f.crdownload");
    monitor.wait_for(|s| s.waiting_mark);
    fs::remove_file(cancelled).unwrap();
    monitor.wait_for(|s| s.pending == 0);
    assert!(file.exists());
    assert!(monitor.downloads.try_recv().is_err());
    assert!(preview(&f.root, &rules()).unwrap().is_empty());
    // A later rescan must not turn a timed-out file into a new download.
    monitor.rescan_and_expect_empty();
    assert_eq!(monitor.status().unwrap().timeouts, 1);
    mark(&file, "portal.test");
    monitor.rescan_and_expect_empty();
    monitor.shutdown().unwrap();
    f.start().rescan_and_expect_empty();
}

#[test]
fn rescan_during_directory_outage_recovers_on_return() {
    let f = Fixture::new();
    let monitor = f.start();
    let away = f.root.with_file_name("away");
    fs::rename(&f.root, &away).unwrap();
    monitor.tx.send(Command::Watch(WatchEvent::Reload)).unwrap();
    monitor.wait_for(|s| !s.ready);
    fs::rename(&away, &f.root).unwrap();
    let path = f.marked("returned.bin");
    assert_eq!(monitor.next().path, path);
    monitor.shutdown().unwrap();
}

#[test]
fn old_files_only_in_preview_and_server_modified_time_does_not_hide_new_files() {
    let f = Fixture::new();
    let old = f.marked("old.bin");
    assert_eq!(preview(&f.root, &rules()).unwrap()[0].path, old);
    assert!(!f.paths.download_state().exists());
    let monitor = f.start();
    let file = f.marked("new.bin");
    File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_times(FileTimes::new().set_modified(UNIX_EPOCH))
        .unwrap();
    assert_eq!(monitor.next().path, file);
    monitor.rescan_and_expect_empty();
    assert_eq!(preview(&f.root, &rules()).unwrap().len(), 2);
}

#[test]
fn burst_rename_overflow_and_interruption_keep_identity() {
    let f = Fixture::new();
    let monitor = f.start();
    for i in 0..24 {
        f.marked(&format!("{i}.bin"));
    }
    let ids: std::collections::HashSet<_> = (0..24).map(|_| monitor.next().id).collect();
    assert_eq!(ids.len(), 24);
    fs::rename(f.root.join("0.bin"), f.root.join("z.bin")).unwrap();
    monitor.rescan_and_expect_empty();
    monitor
        .tx
        .send(Command::Watch(WatchEvent::Failed {
            error: oriel_fs::FsError::from_win32(5, false),
            abandoned: true,
        }))
        .unwrap();
    monitor.wait_for(|s| !s.ready);
    let missed = f.marked("missed.bin");
    assert_eq!(monitor.next().path, missed);
    monitor.rescan_and_expect_empty();
    monitor.shutdown().unwrap();
}

#[test]
fn restart_replays_only_unconfirmed_and_offline_arrivals() {
    let f = Fixture::new();
    let monitor = f.start();
    f.marked("one.bin");
    let first = monitor.next();
    monitor.acknowledge(first.id).unwrap();
    let pending = f.marked("two.bin");
    assert_eq!(monitor.next().path, pending);
    monitor.shutdown().unwrap();
    fs::rename(first.path, f.root.join("other.bin")).unwrap();
    let missed = f.marked("three.bin");
    let monitor = f.start();
    let mut paths = [monitor.next().path, monitor.next().path];
    paths.sort();
    assert_eq!(paths, [missed, pending]);
    monitor.rescan_and_expect_empty();
}

#[test]
fn broken_state_reactivates_without_processing_existing_files() {
    let f = Fixture::new();
    f.start().shutdown().unwrap();
    f.marked("old.bin");
    fs::write(f.paths.download_state(), b"{").unwrap();
    let monitor = f.start();
    monitor.rescan_and_expect_empty();
    let new = f.marked("new.bin");
    assert_eq!(monitor.next().path, new);
}

#[test]
fn direct_file_or_incomplete_marks_cannot_route() {
    let f = Fixture::new();
    let monitor = f.start();
    let path = f.write("a.bin");
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let host = [
        "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https:",
        "//portal.test/file",
    ]
    .concat();
    fs::write(&stream, host).unwrap();
    let source = read_source(&path).unwrap();
    assert!(source.marked && !source.has_referrer);
    assert!(preview(&f.root, &rules()).unwrap().is_empty());
    fs::write(
        &stream,
        ["[ZoneTransfer]\nReferrerUrl=https:", "//portal.test"].concat(),
    )
    .unwrap();
    assert!(preview(&f.root, &rules()).unwrap().is_empty());
    monitor.rescan_and_expect_empty();
}

#[test]
fn pause_and_live_rules_resume_with_catch_up() {
    let f = Fixture::new();
    let monitor = f.start();
    monitor.set_rules(Rules::default()).unwrap();
    monitor.set_paused(true).unwrap();
    let file = f.marked("one.bin");
    monitor.rescan_and_expect_empty();
    monitor.set_rules(rules()).unwrap();
    monitor.rescan_and_expect_empty();
    monitor.set_paused(false).unwrap();
    assert_eq!(monitor.next().path, file);
    monitor.shutdown().unwrap();
}

#[test]
fn adding_or_enabling_rules_does_not_collect_finished_files() {
    let f = Fixture::new();
    let monitor = f.start();
    monitor.set_rules(Rules::default()).unwrap();
    f.marked("one.bin");
    monitor.rescan_and_expect_empty();
    let mut disabled = Rules::default();
    disabled
        .add(Rule::new("portal.test", vec![r"D:\one".into()], false).unwrap())
        .unwrap();
    monitor.set_rules(disabled).unwrap();
    f.marked("two.bin");
    monitor.rescan_and_expect_empty();
    monitor.set_rules(rules()).unwrap();
    monitor.rescan_and_expect_empty();
    monitor.shutdown().unwrap();
    let monitor = f.start();
    monitor.rescan_and_expect_empty();
    assert_eq!(preview(&f.root, &rules()).unwrap().len(), 2);
    let new = f.marked("new.bin");
    assert_eq!(monitor.next().path, new);
}

#[test]
fn mark_timeout_allows_ten_seconds_after_stabilizing() {
    assert_eq!(MARK_TIMEOUT, Duration::from_secs(10));
}

fn block_save(f: &Fixture) -> File {
    use std::os::windows::fs::OpenOptionsExt;
    File::options()
        .read(true)
        .share_mode(windows::Win32::Storage::FileSystem::FILE_SHARE_READ.0)
        .open(f.paths.download_state())
        .unwrap()
}

#[test]
fn save_failure_blocks_delivery_until_state_can_be_written() {
    let f = Fixture::new();
    let monitor = f.start();
    let lock = block_save(&f);
    let path = f.marked("one.bin");
    monitor.wait_for(|s| s.save_failed);
    assert!(monitor.downloads.try_recv().is_err());
    drop(lock);
    assert_eq!(monitor.next().path, path);
    assert!(!monitor.status().unwrap().save_failed);
    let lock = block_save(&f);
    let second = f.marked("two.bin");
    monitor.wait_for(|s| s.save_failed);
    assert!(monitor.downloads.try_recv().is_err());
    let renamed = f.root.join("updated.bin");
    fs::rename(second, &renamed).unwrap();
    drop(lock);
    assert_eq!(monitor.next().path, renamed);
    monitor.shutdown().unwrap();
}

#[test]
fn failed_ack_is_retried_even_while_idle() {
    let f = Fixture::new();
    let monitor = f.start();
    f.marked("one.bin");
    let id = monitor.next().id;
    let lock = block_save(&f);
    assert!(monitor.acknowledge(id).is_err());
    assert!(monitor.status().unwrap().save_failed);
    drop(lock);
    monitor.wait_for(|s| !s.save_failed);
    monitor.shutdown().unwrap();
    f.start().rescan_and_expect_empty();
}

#[test]
fn unmatched_file_stays_skipped_when_saving_fails_and_rules_change() {
    let f = Fixture::new();
    let monitor = f.start();
    monitor.set_rules(Rules::default()).unwrap();
    let lock = block_save(&f);
    f.marked("old.bin");
    monitor.wait_for(|s| s.save_failed);
    f.marked("during-outage.bin");
    monitor.tx.send(Command::Watch(WatchEvent::Reload)).unwrap();
    monitor.wait_for(|s| s.pending == 0);
    monitor.set_rules(rules()).unwrap();
    drop(lock);
    monitor.wait_for(|s| !s.save_failed);
    monitor.rescan_and_expect_empty();
    monitor.shutdown().unwrap();
    f.start().rescan_and_expect_empty();
}

#[test]
fn pre_registered_identity_is_skipped_after_final_rename_and_restart() {
    let f = Fixture::new();
    let monitor = f.start();
    let temp = f.marked("undo.tmp");
    let id = crate::file_id(&File::open(&temp).unwrap()).unwrap();
    assert!(monitor.acknowledge(id).is_err());
    monitor.mark_handled(id).unwrap();
    fs::rename(temp, f.root.join("undo.bin")).unwrap();
    monitor.rescan_and_expect_empty();
    monitor.shutdown().unwrap();
    f.start().rescan_and_expect_empty();
}

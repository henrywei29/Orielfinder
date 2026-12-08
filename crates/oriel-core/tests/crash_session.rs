use oriel_core::crash_session::{dump_belongs_to_session, has_clean_exit, session_file, Reason};
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn marker_must_be_the_last_complete_line() {
    for tail in [b"clean_exit\n".as_slice(), b"work\r\nclean_exit\r\n"] {
        assert!(has_clean_exit(Some(tail)));
    }
    for tail in [
        b"".as_slice(),
        b"clean_ex",
        b"clean_exit",
        b"clean_exit\ngarbage\n",
        b"work\nclean_exit\npartial",
        b"work\nnot_clean_exit\n",
    ] {
        assert!(!has_clean_exit(Some(tail)), "{tail:?}");
    }
    assert!(!has_clean_exit(None));
}

#[test]
fn legacy_marker_is_accepted_only_in_the_last_five_complete_lines() {
    assert!(has_clean_exit(Some(
        b"[01:02:03.000] [Shutdown] clean exit\n"
    )));
    assert!(has_clean_exit(Some(b"[Shutdown] clean exit\na\nb\nc\nd\n")));
    assert!(!has_clean_exit(Some(
        b"[Shutdown] clean exit\na\nb\nc\nd\ne\n"
    )));
    assert!(!has_clean_exit(Some(b"[Shutdown] clean exit")));
}

#[test]
fn filename_start_round_trips_and_rejects_unrelated_or_invalid_files() {
    for seconds in [0, 951_782_400, 1_797_120_123] {
        let name = oriel_core::log::log_filename(seconds, 42);
        let session = session_file(&name, ".log").unwrap();
        assert_eq!(session.pid, 42);
        assert_eq!(session.started, UNIX_EPOCH + Duration::from_secs(seconds));
    }
    for name in [
        "unrelated.log",
        "20260230-123456-42.log",
        "20261201-240000-42.log",
        "20261201-120000-0.log",
    ] {
        assert!(session_file(name, ".log").is_none());
    }
}

#[test]
fn dump_is_newer_and_belongs_to_the_previous_process_so_it_cannot_be_announced_twice() {
    let session = session_file("20261208-120000-42.log", ".log").unwrap();
    let later = session.started + Duration::from_secs(1);
    assert!(dump_belongs_to_session(
        session,
        "20261208-120001-42.dmp",
        later
    ));
    assert!(!dump_belongs_to_session(
        session,
        "20261208-120001-42.dmp",
        session.started
    ));
    assert!(!dump_belongs_to_session(
        session,
        "20261208-120001-99.dmp",
        later
    ));
    assert!(!dump_belongs_to_session(
        session,
        "20261208-120001-42.dmp.partial",
        later
    ));
    assert_eq!(Reason::decide(true, false), None);
    assert_eq!(Reason::decide(false, false), Some(Reason::NoMarker));
    assert_eq!(Reason::decide(true, true), Some(Reason::Dump));
    assert_eq!(Reason::decide(false, true), Some(Reason::Dump));
}

#[test]
fn own_log_and_live_pids_are_excluded() {
    use oriel_core::crash_session::eligible;
    assert!(!eligible(42, 42, false));
    assert!(!eligible(43, 42, true));
    assert!(eligible(43, 42, false));
}

#[test]
fn filesystem_check_skips_live_and_forwarding_logs_and_is_idempotent_for_same_second_launches() {
    use oriel_core::{crash_session::inspect_previous, paths::AppPaths};
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::SystemTime,
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../build/m99-core-tests");
    fs::create_dir_all(&base).unwrap();
    let root = base.join(format!(
        "{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).unwrap();
    let paths = AppPaths::from_local_app_data(root);
    let logs = paths.ensure_logs().unwrap();
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 60;
    let prior_pid = std::process::id() + 1;
    let live_pid = prior_pid + 1;
    let successor_pid = live_pid + 1;
    let own = logs.join(oriel_core::log::log_filename(
        seconds + 3,
        std::process::id(),
    ));
    fs::write(&own, b"own log\n").unwrap();
    assert!(inspect_previous(&paths, &own, |_| false).unwrap().is_none());
    let prior = logs.join(oriel_core::log::log_filename(seconds, prior_pid));
    fs::write(&prior, b"interrupted\n").unwrap();
    let live = logs.join(oriel_core::log::log_filename(seconds + 2, live_pid));
    fs::write(live, b"still running\n").unwrap();
    let notice = inspect_previous(&paths, &own, |pid| pid == live_pid)
        .unwrap()
        .unwrap();
    assert_eq!(notice.log, prior);
    assert_eq!(notice.reason, Reason::NoMarker);
    fs::write(&prior, b"clean_exit\n").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&prior)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap();
    let dumps = paths.ensure_dumps().unwrap();
    let dump = dumps.join(oriel_core::crash_files::dump_filename(
        seconds + 1,
        prior_pid,
    ));
    fs::write(&dump, b"test-owned dump").unwrap();
    assert_eq!(
        inspect_previous(&paths, &own, |pid| pid == live_pid)
            .unwrap()
            .unwrap()
            .reason,
        Reason::Dump
    );
    // A clean successor within that same filename second must not reannounce it.
    let successor = logs.join(oriel_core::log::log_filename(seconds, successor_pid));
    fs::write(&successor, b"clean_exit\n").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(successor)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(seconds + 1))
        .unwrap();
    let forwarding = logs.join(oriel_core::log::log_filename(
        seconds + 2,
        successor_pid + 1,
    ));
    fs::write(
        forwarding,
        b"[1 ms] INFO forwarded_to_existing\nclean_exit\n",
    )
    .unwrap();
    assert!(inspect_previous(&paths, &own, |pid| pid == live_pid)
        .unwrap()
        .is_none());
}

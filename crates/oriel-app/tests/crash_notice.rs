#![cfg(not(feature = "release"))]
#[path = "support/m99.rs"]
mod support;
use std::{
    fs,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use support::*;

#[test]
fn killed_session_keeps_startup_evidence_without_a_clean_marker() {
    let f = Fixture::new();
    let mut run = f.start("stall:state", false);
    let path = run.log_path();
    run.child.kill().unwrap();
    assert!(!run.child.wait().unwrap().success());
    let text = fs::read_to_string(path).unwrap();
    assert!(!text.is_empty());
    assert!(text.contains("main entered"));
    assert!(!text.contains("clean_exit"));
}

#[test]
fn unclean_then_notice_after_first_frame_then_clean_restart_is_quiet() {
    let f = Fixture::new();
    let mut one = f.start("crash:simulate-unclean", false);
    one.wait(|e| count(e, "crash_simulate_unclean") == 1);
    let first_log = one.log_path();
    one.close();
    assert_ne!(
        fs::read_to_string(first_log).unwrap().lines().last(),
        Some("clean_exit")
    );
    let mut two = f.start("stall:state", false);
    let events = two.wait(|e| count(e, "crash_notice") == 1);
    let notice = events
        .iter()
        .find(|e| e["event"] == "crash_notice")
        .unwrap();
    let frame = events.iter().find(|e| e["event"] == "first_frame").unwrap();
    assert_eq!(notice["reason"], "no_marker");
    assert!(number(notice, "t_ms") > number(frame, "t_ms"));
    two.close();
    let mut three = f.start("stall:state", false);
    assert_eq!(count(&three.close(), "crash_notice"), 0);
}

#[test]
fn previous_session_is_inspected_before_age_retention_can_remove_it() {
    let f = Fixture::new();
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 8 * 86400;
    let old = f
        .paths
        .ensure_logs()
        .unwrap()
        .join(oriel_core::log::log_filename(seconds, u32::MAX - 1));
    fs::write(&old, b"interrupted old session\n").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap();
    let mut run = f.start("stall:state", false);
    let events = run.wait(|e| count(e, "crash_notice") == 1);
    let notice = events
        .iter()
        .find(|e| e["event"] == "crash_notice")
        .unwrap();
    assert_eq!(notice["reason"], "no_marker");
    assert_eq!(notice["log"], old.to_string_lossy().as_ref());
    run.close();
}

#[test]
fn clean_restart_has_no_notice() {
    let f = Fixture::new();
    let mut one = f.start("stall:state", false);
    let log = one.log_path();
    one.close();
    assert_eq!(
        fs::read_to_string(log).unwrap().lines().last(),
        Some("clean_exit")
    );
    let mut two = f.start("stall:state", false);
    assert_eq!(count(&two.close(), "crash_notice"), 0);
}

#[test]
fn newer_dump_after_clean_log_is_announced_once_and_action_opens_a_tab() {
    let f = Fixture::new();
    let mut one = f.start("stall:state", false);
    one.close();
    let dir = f.paths.ensure_dumps().unwrap();
    let name = oriel_core::crash_files::dump_filename(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
        one.child.id(),
    );
    let dump = dir.join(name);
    fs::write(&dump, b"test-owned fake minidump").unwrap();
    let mut two = f.start("stall:state", false);
    let events = two.wait(|e| count(e, "crash_notice") == 1);
    let notice = events
        .iter()
        .find(|e| e["event"] == "crash_notice")
        .unwrap();
    assert_eq!(notice["reason"], "dump");
    assert_eq!(notice["dump"], dump.to_string_lossy().as_ref());
    let open = two.event("crash:open", "advanced_open");
    assert_eq!(open["target"], "crash_notice");
    two.wait(|e| {
        e.iter().any(|e| {
            e["event"] == "forwarded_path_applied" && e["path"] == dir.to_string_lossy().as_ref()
        })
    });
    let state = two.event("tab:state", "tab_state");
    assert_eq!(state["count"], "2");
    two.close();
    let mut three = f.start("stall:state", false);
    assert_eq!(count(&three.close(), "crash_notice"), 0);
}

#[test]
fn watchdog_threshold_and_exit_marker() {
    let f = Fixture::new();
    let mut run = f.start("stall:state", false);
    let state = run.event("stall:state", "stall_state");
    assert_eq!(state["running"], "true");
    assert_eq!(state["monitored"], "1");
    run.wait(|e| count(e, "gpu_ready") + count(e, "gpu_unavailable") > 0);
    // Wait through several watchdog ticks with no new startup reports.
    let mut previous = run.event("stall:state", "stall_state");
    let quiet = std::time::Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(250));
        let next = run.event("stall:state", "stall_state");
        if next["stalls"] == previous["stalls"]
            && number(&next, "ticks") >= number(&previous, "ticks") + 2.
        {
            break;
        }
        assert!(
            quiet.elapsed() < Duration::from_secs(10),
            "startup never settled"
        );
        previous = next;
    }
    // stall_block is emitted *after* the sleep. Snapshot before dispatch.
    let startup = run.events();
    let start = startup.len();
    let log = run.log_path();
    let stalls = |s: &str| s.lines().filter(|line| line.contains("ui_stall")).count();
    let initial = count(&startup, "ui_stall");
    run.hook("stall:block:250");
    run.wait(|e| count(&e[start..], "ui_stall") >= 1 && count(&e[start..], "stall_block") >= 1);
    std::thread::sleep(Duration::from_millis(150));
    let events = run.events();
    let events = &events[start..];
    assert_eq!(count(events, "ui_stall"), 1);
    assert!(
        number(
            events.iter().find(|e| e["event"] == "ui_stall").unwrap(),
            "ms"
        ) >= 150.
    );
    run.event("stall:block:100", "stall_block");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(count(&run.events()[start..], "ui_stall"), 1);
    let events = run.close();
    let close = events
        .iter()
        .filter(|e| e["event"] == "close_requested")
        .map(|e| number(e, "t_ms"))
        .reduce(f64::min)
        .unwrap();
    let exit = events
        .iter()
        .find(|e| e["event"] == "exit_released")
        .unwrap();
    assert!(number(exit, "t_ms") - close <= 200., "{events:?}");
    let text = fs::read_to_string(log).unwrap();
    assert_eq!(text.lines().last(), Some("clean_exit"));
    assert_eq!(stalls(&text), initial + 1);
}

//! M9.13: the window animation clock. Isolated Dev process, posted hooks only.
//! Frame CPU budgets (p99 ≤ 4 ms) are measured on the optimized Dev build by the
//! step's perf script; this debug-build test checks presence, idle and switch.
#![cfg(not(feature = "release"))]
#[path = "support/m99.rs"]
mod support;
use oriel_core::json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use support::*;

const ANIMATIONS: [&str; 5] = ["toast", "button", "home", "shelf", "miller"];

fn state(run: &mut Run) -> Value {
    run.event("anim:state", "anim_state")
}
fn ticks(run: &mut Run) -> f64 {
    number(&state(run), "ticks")
}
/// Waits until no animation runs and the frame timer is off.
fn settle(run: &mut Run) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let s = state(run);
        if s["running"] == "" && s["armed"] == "0" && s["miller_scroll"] == "0" {
            return s;
        }
        assert!(Instant::now() < deadline, "clock never settled: {s:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}
fn frames(run: &Run, name: &str) -> usize {
    run.events()
        .iter()
        .filter(|e| e["event"] == "anim_frame" && e["name"] == name)
        .count()
}
fn local(path: &Path) -> PathBuf {
    fs::canonicalize(path)
        .unwrap()
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .into()
}
fn wait_path(run: &mut Run, path: &Path) {
    run.wait(|e| {
        e.iter()
            .rev()
            .find(|e| e["event"] == "nav_location")
            .is_some_and(|e| e["path"].as_str() == path.to_str())
    });
}

/// Runs every animation once: Miller entrance (+ A3 scroll), toast, toolbar /
/// tab hover fades, Home card shadow, Shelf open / close.
fn exercise(run: &mut Run, folder: &Path, depth: &mut usize) {
    *depth += 1;
    let mut parent = folder.to_path_buf();
    for i in 0..*depth - 1 {
        parent = parent.join(format!("d{i}"));
    }
    if *depth > 1 {
        run.hook(&format!("nav:go:{}", parent.display()));
        wait_path(run, &parent);
        settle(run);
    }
    // One level deeper in Miller (the default view): A1 / A2 entrance + A3.
    let child = parent.join(format!("d{}", *depth - 1));
    run.hook(&format!("nav:go:{}", child.display()));
    wait_path(run, &child);
    settle(run);
    run.hook("anim:demo:toast");
    std::thread::sleep(Duration::from_millis(1300));
    settle(run);
    run.hook(&format!(
        "anim:demo:button:{}",
        oriel_ui::command_bar::BarHit::DirectIcons as usize
    ));
    std::thread::sleep(Duration::from_millis(250));
    run.hook("anim:demo:button:none");
    run.hook("anim:demo:tab:new");
    std::thread::sleep(Duration::from_millis(250));
    run.hook("anim:demo:tab:none");
    settle(run);
    run.hook("shelf:toggle");
    std::thread::sleep(Duration::from_millis(400));
    run.hook("shelf:toggle");
    std::thread::sleep(Duration::from_millis(400));
    settle(run);
    run.hook("anim:demo:open-home");
    std::thread::sleep(Duration::from_millis(700));
    run.hook("anim:demo:home:0");
    std::thread::sleep(Duration::from_millis(250));
    run.hook("anim:demo:home:none");
    std::thread::sleep(Duration::from_millis(250));
    settle(run);
}

fn fixture() -> (Fixture, PathBuf) {
    let f = Fixture::new();
    let folder = local(&f.folder);
    let mut path = folder.clone();
    for i in 0..4 {
        path = path.join(format!("d{i}"));
        fs::create_dir(&path).unwrap();
        fs::write(path.join("file.txt"), b"M9.13").unwrap();
    }
    (f, folder)
}

#[test]
fn idle_window_never_ticks_the_clock() {
    let (f, _) = fixture();
    let mut run = f.start("anim:state", false);
    let before = settle(&mut run);
    assert_eq!(before["ticks"], "0", "nothing animates at startup");
    std::thread::sleep(Duration::from_secs(10));
    let after = state(&mut run);
    assert_eq!(after["ticks"], "0", "idle 10 s: zero clock ticks");
    assert_eq!(after["armed"], "0");
    assert_eq!(count(&run.events(), "anim_frame"), 0);
}

#[test]
fn completed_miller_animation_stops_frames_and_clock_ticks() {
    let (f, folder) = fixture();
    let mut run = f.start("anim:state", false);
    settle(&mut run);
    let child = folder.join("d0");
    run.hook(&format!("nav:go:{}", child.display()));
    wait_path(&mut run, &child);
    run.wait(|events| {
        events
            .iter()
            .any(|e| e["event"] == "anim_frame" && e["name"] == "miller")
    });
    let settled = settle(&mut run);
    let before = count(&run.events(), "anim_frame");
    std::thread::sleep(Duration::from_millis(500));
    let after = state(&mut run);
    assert_eq!(after["armed"], "0");
    assert_eq!(after["ticks"], settled["ticks"]);
    assert_eq!(count(&run.events(), "anim_frame"), before);
    run.close();
}

/// Requires a real high-refresh display with working DXGI vblank. GPU presence
/// alone does not distinguish 60 Hz, remote sessions or unavailable vblank;
/// sandbox/debug scheduling also changes presented intervals. Keep this out of
/// automated acceptance and run it on the coordinator's desktop when measuring.
#[test]
#[ignore = "measurement: requires a high-refresh desktop and working vblank; sandbox timing is unreliable"]
fn miller_frame_intervals_follow_a_high_refresh_display() {
    let (f, folder) = fixture();
    let mut run = f.start("anim:state", false);
    run.wait(|events| count(events, "first_gpu_frame") > 0 || count(events, "gpu_unavailable") > 0);
    settle(&mut run);
    let child = folder.join("d0");
    run.hook(&format!("nav:go:{}", child.display()));
    wait_path(&mut run, &child);
    settle(&mut run);
    let events = run.events();
    let times: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "anim_frame" && e["name"] == "miller")
        .map(|e| number(e, "t_ms"))
        .collect();
    let mut intervals: Vec<_> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert!(!intervals.is_empty(), "no Miller frame intervals");
    intervals.sort_by(f64::total_cmp);
    let median = intervals[intervals.len() / 2];
    eprintln!("Miller median frame interval: {median:.3} ms");
    if count(&events, "first_gpu_frame") > 0 {
        assert!(median < 12.0, "requires high-refresh vblank: {median} ms");
    } else {
        eprintln!("Software renderer: 16 ms fallback; no high-refresh assertion");
    }
    run.close();
}

#[test]
fn every_animation_runs_on_the_clock_and_both_switches_make_them_instant() {
    let (f, folder) = fixture();
    let mut run = f.start("anim:state", false);
    settle(&mut run);
    let mut depth = 0;
    exercise(&mut run, &folder, &mut depth);
    for name in ANIMATIONS {
        assert!(frames(&run, name) > 0, "{name}: no clock frame");
    }
    // A3 / A4 smooth scrolling depends on overflow (unit-tested in views::miller).
    // Debug build: a loose sanity ceiling only (the budget is measured optimized).
    for e in run.events().iter().filter(|e| e["event"] == "anim_frame") {
        assert!(number(e, "cpu_us") < 250_000.0, "{e:?}");
    }
    let busy_ticks = ticks(&mut run);
    assert!(busy_ticks > 0.0);

    // 1) The AnimationsEnabled setting (single write path + broadcast).
    let switched = run.event("anim:set:0", "anim_switch");
    assert_eq!(switched["enabled"], "0");
    assert_eq!(switched["setting"], "0");
    let before = count(&run.events(), "anim_frame");
    let ticks_before = ticks(&mut run);
    exercise(&mut run, &folder, &mut depth);
    assert_eq!(
        count(&run.events(), "anim_frame"),
        before,
        "setting off: zero animation frames"
    );
    assert_eq!(
        ticks(&mut run),
        ticks_before,
        "setting off: zero clock ticks"
    );

    // 2) Windows "show animations" off (simulated system notification).
    let on = run.event("anim:set:1", "anim_switch");
    assert_eq!(on["enabled"], "1");
    let system = run.event("sys:anim:0", "anim_switch");
    assert_eq!(system["enabled"], "0");
    assert_eq!(system["setting"], "1");
    let before = count(&run.events(), "anim_frame");
    exercise(&mut run, &folder, &mut depth);
    assert_eq!(
        count(&run.events(), "anim_frame"),
        before,
        "Windows animations off: zero animation frames"
    );
    let on = run.event("sys:anim:1", "anim_switch");
    assert_eq!(on["enabled"], "1");
}

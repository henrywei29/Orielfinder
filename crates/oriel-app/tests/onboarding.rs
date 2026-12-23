//! M9.11 Round 2: real isolated Dev windows; IPC/CLI only, no real input.
#![cfg(not(feature = "release"))]
#[path = "support/m99.rs"]
mod support;
use oriel_core::json::{self, Value};
use std::{
    fs,
    time::{Duration, Instant},
};
use support::*;
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::{IsWindow, PostMessageW, WM_CLOSE},
};

fn set(f: &Fixture, key: &str, value: Value) {
    let mut settings: Value = json::from_slice(&fs::read(f.paths.settings()).unwrap()).unwrap();
    settings[key] = value;
    fs::write(f.paths.settings(), json::to_vec(&settings).unwrap()).unwrap();
}

fn disk(f: &Fixture) -> Value {
    json::from_slice(&fs::read(f.paths.settings()).unwrap()).unwrap()
}
fn completion_saved(f: &Fixture) -> bool {
    // While the writer replaces settings, the path can briefly be missing or locked.
    match fs::read(f.paths.settings()) {
        Ok(bytes) => json::from_slice::<Value>(&bytes).unwrap()["OnboardingCompleted"] == true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) if e.raw_os_error() == Some(32) => false, // ERROR_SHARING_VIOLATION
        Err(e) => panic!("reading onboarding settings: {e}"),
    }
}
fn state(run: &mut Run) -> Value {
    object(&run.event("onboarding:state", "onboarding_state"), "data")
}
fn opened(run: &mut Run) -> Vec<Value> {
    run.wait(|e| count(e, "onboarding_open") > 0)
}
fn disable_motion(run: &mut Run) {
    // CLI ops run at the pane driver's cadence, so do not assume its sys:anim:0
    // has executed merely because the fresh-profile popup has appeared.
    run.hook("sys:anim:0");
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let s = state(run);
        if s["anim"] == false && s["timer_running"] == false {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "motion override not applied: {s}"
        );
    }
}
fn page(run: &mut Run, expected: usize) -> Value {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let s = state(run);
        if s["page"] == expected && s["transitioning"] == false {
            return s;
        }
        assert!(Instant::now() < deadline, "page {expected}: {s}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
fn idle_without_open(run: &mut Run) {
    let until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < until {
        assert_eq!(count(&run.events(), "onboarding_open"), 0);
        assert!(run.child.try_wait().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn first_run_follows_first_frame_owns_thread_and_persists_then_restart_stays_closed() {
    let f = Fixture::new();
    let mut run = f.start_onboarding("");
    let events = opened(&mut run);
    let frame_index = events
        .iter()
        .position(|e| e["event"] == "first_frame")
        .unwrap();
    let open_index = events
        .iter()
        .position(|e| e["event"] == "onboarding_open")
        .unwrap();
    let open = &events[open_index];
    assert!(open_index > frame_index);
    assert!(number(open, "t_ms") > number(&events[frame_index], "t_ms"));
    let request_index = events
        .iter()
        .position(|e| e["event"] == "onboarding_request")
        .unwrap();
    let shown_index = events
        .iter()
        .position(|e| e["event"] == "window_shown")
        .unwrap();
    assert!(request_index > shown_index);
    let trace = run.wait(|e| count(e, "gpu_device_start") > 0);
    let gpu = trace
        .iter()
        .find(|e| e["event"] == "gpu_device_start")
        .unwrap();
    let renderer = trace
        .iter()
        .find(|e| e["event"] == "onboarding_init" && e["step"] == "text_engine_ready")
        .unwrap();
    assert!(
        number(gpu, "t_ms") >= number(renderer, "t_ms") || gpu["onboarding_timeout"] == "true",
        "GPU started while the first-run renderer was initializing"
    );
    if let Some(edit_index) = events.iter().position(|e| e["event"] == "edit_ready") {
        assert!(
            request_index < edit_index,
            "first-run request waited for edit startup"
        );
    }
    assert_eq!(open["reason"], "first_run");
    assert_eq!(open["thread_id_differs_from_main"], "true");
    assert_eq!(number(open, "prepared_pages"), 1.);
    run.wait(|_| completion_saved(&f));
    let s = state(&mut run);
    assert_eq!(s["thread_id_differs_from_main"], true);
    assert_eq!(s["owner"], 0);
    println!(
        "onboarding_first_run first_frame_ms={:.3} open_ms={:.3}",
        number(&events[frame_index], "t_ms"),
        number(open, "ms")
    );
    run.event("onboarding:key:Esc", "onboarding_finish");
    run.close();
    let mut restarted = f.start_onboarding("");
    idle_without_open(&mut restarted);
    let first_frame = restarted
        .events()
        .into_iter()
        .find(|e| e["event"] == "first_frame")
        .unwrap();
    assert!(number(&first_frame, "t_ms").is_finite());
    println!(
        "onboarding_completed first_frame_ms={:.3}",
        number(&first_frame, "t_ms")
    );
    restarted.close();
}

#[test]
fn keyboard_walk_back_boundary_and_right_on_last_finish() {
    let f = Fixture::new();
    let mut run = f.start_onboarding("sys:anim:0");
    opened(&mut run);
    disable_motion(&mut run);
    run.hook("onboarding:key:Left");
    assert_eq!(page(&mut run, 0)["page"], 0);
    assert_eq!(count(&run.events(), "onboarding_page"), 0);
    for expected in 1..6 {
        run.hook("onboarding:key:Right");
        page(&mut run, expected);
    }
    run.hook("onboarding:key:Left");
    page(&mut run, 4);
    run.hook("onboarding:key:Right");
    page(&mut run, 5);
    let done = run.event("onboarding:key:Right", "onboarding_finish");
    assert_eq!(done["via"], "done");
    run.close();
}

#[test]
fn enter_on_last_finishes_and_escape_closes_and_sets_flags() {
    let f = Fixture::new();
    let mut run = f.start_onboarding("sys:anim:0");
    opened(&mut run);
    disable_motion(&mut run);
    let hwnd = HWND(state(&mut run)["hwnd"].as_i64().unwrap() as isize as _);
    let done = run.event("onboarding:key:Esc", "onboarding_finish");
    assert_eq!(done["via"], "esc");
    run.wait(|_| completion_saved(&f));
    // SAFETY: read-only liveness query of this child's recorded tool HWND.
    run.wait(|_| !unsafe { IsWindow(hwnd) }.as_bool());
    assert_eq!(state(&mut run)["open"], false);
    run.event("onboarding:open", "onboarding_open");
    run.hook("onboarding:click:dot.5");
    page(&mut run, 5);
    assert_eq!(
        run.event("onboarding:key:Enter", "onboarding_finish")["via"],
        "done"
    );
    run.close();
}

#[test]
fn theme_cards_write_disk_and_apply_palette_to_main_and_onboarding() {
    let f = Fixture::new();
    let mut run = f.start_onboarding("sys:anim:0");
    opened(&mut run);
    disable_motion(&mut run);
    run.hook("onboarding:click:dot.4");
    page(&mut run, 4);
    for theme in ["dark", "light"] {
        let before = count(&run.events(), "theme_applied");
        run.hook(&format!("onboarding:click:theme.{theme}"));
        let events = run.wait(|e| {
            count(e, "theme_applied") > before
                && e.iter()
                    .rev()
                    .find(|e| e["event"] == "theme_applied")
                    .is_some_and(|e| e["theme"] == theme && number(e, "windows") >= 2.)
        });
        assert_eq!(disk(&f)["Theme"], theme);
        let s = state(&mut run);
        assert_eq!(s["theme"], theme);
        assert_eq!(s["palette"], theme);
        assert!(events.iter().any(|e| e["event"] == "theme_applied"));
    }
    run.close();
}

#[test]
fn disabled_profile_stays_closed_but_about_replay_preserves_flags() {
    let f = Fixture::new();
    // This is the coupled state produced by SettingsStore::set_onboarding_disabled.
    set(&f, "OnboardingDisabled", true.into());
    set(&f, "OnboardingCompleted", true.into());
    let mut run = f.start_onboarding("settings:open:about");
    run.wait(|e| {
        e.iter()
            .any(|e| e["event"] == "settings_page" && e["page"] == "about")
    });
    idle_without_open(&mut run);
    let open = run.event("settings:click:about.replay", "onboarding_open");
    assert_eq!(open["reason"], "replay");
    assert_eq!(disk(&f)["OnboardingDisabled"], true);
    assert_eq!(disk(&f)["OnboardingCompleted"], true);
    run.close();
}

#[test]
fn suppression_is_explicit_and_only_primary_main_can_auto_open() {
    let f = Fixture::new();
    let mut suppressed = f.start("", false);
    idle_without_open(&mut suppressed);
    assert_ne!(disk(&f)["OnboardingCompleted"], true);
    suppressed.close();
    // These are the existing CLI tab hooks, exercising Ctrl+N and the real
    // MoveToNewWindow transfer path (the same snapshot startup as a tear-off).
    let mut run = f.start_onboarding("sys:anim:0+tab:window+tab:new+tab:movewin:0");
    opened(&mut run);
    run.wait(|e| count(e, "window_created") >= 3);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(count(&run.events(), "onboarding_open"), 1);
    for event in run
        .events()
        .iter()
        .filter(|e| e["event"] == "window_created")
    {
        let hwnd = HWND(event["hwnd"].as_str().unwrap().parse::<isize>().unwrap() as _);
        if hwnd != run.hwnd() {
            // SAFETY: close only secondary main HWNDs recorded by this child.
            unsafe {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(2), LPARAM(0));
            }
        }
    }
    run.close();
}

#[test]
fn imp014_reduced_motion_is_instant_and_dev_takeover_is_disabled() {
    let f = Fixture::new();
    let mut run = f.start_onboarding("sys:anim:0");
    opened(&mut run);
    disable_motion(&mut run);
    run.hook("onboarding:click:dot.4");
    let s = page(&mut run, 4);
    assert_eq!(s["timer_running"], false);
    assert_eq!(s["demo_running"], false);
    assert_eq!(s["dfm_enabled"], false);
    assert_eq!(s["dfm_checked"], false);
    // The state hook can run before paint reports this sole navigation.
    let transition = run
        .wait(|e| count(e, "onboarding_transition") > 0)
        .into_iter()
        .rev()
        .find(|e| e["event"] == "onboarding_transition")
        .unwrap();
    assert!(number(&transition, "frames") <= 1.);
    run.event("onboarding:click:defaultFM", "onboarding_hook_rejected");
    assert_eq!(state(&mut run)["dfm_checked"], false);
    run.close();
    assert_ne!(disk(&f)["ExplorerTakeover"], true);
}

#[test]
fn disabling_motion_mid_demo_snaps_and_hc_uses_the_broadcast_palette() {
    let f = Fixture::new();
    let mut run = f.start_onboarding("sys:anim:1");
    opened(&mut run);
    run.hook("onboarding:click:dot.1");
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let s = state(&mut run);
        if s["page"] == 1 && s["demo_running"] == true {
            break;
        }
        assert!(Instant::now() < deadline, "no demo start: {s}");
    }
    run.hook("sys:anim:0");
    loop {
        let s = state(&mut run);
        if s["anim"] == false
            && s["timer_running"] == false
            && s["demo_running"] == false
            && s["transitioning"] == false
        {
            break;
        }
        assert!(Instant::now() < deadline, "motion did not settle: {s}");
    }
    // Paint reports each demo once, possibly after the stopped state above.
    let events = run.wait(|events| {
        events
            .iter()
            .any(|e| e["event"] == "onboarding_anim" && e["page"] == "1" && e["settled"] == "true")
    });
    let reports = count(&events, "onboarding_anim");
    assert_eq!(reports, 2); // Welcome and page 1, with no duplicate reports.
    run.hook("sys:anim:1");
    std::thread::sleep(Duration::from_millis(120));
    let s = state(&mut run);
    assert_eq!(s["anim"], true);
    assert_eq!(s["timer_running"], false);
    assert_eq!(s["demo_running"], false);
    assert_eq!(count(&run.events(), "onboarding_anim"), reports);
    run.hook("sys:hc:1");
    loop {
        let s = state(&mut run);
        if s["high_contrast"] == true {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "HC palette did not reach onboarding: {s}"
        );
    }
    // Application switch is independent of the system override.
    run.hook("onboarding:click:dot.4");
    run.hook("settings:set:AnimationsEnabled=false");
    let s = page(&mut run, 4);
    assert_eq!(s["anim"], false);
    assert_eq!(s["demo_running"], false);
    assert_eq!(s["timer_running"], false);
    run.close();
}

#[test]
fn every_demo_settles_stops_timer_and_restarts_on_reentry() {
    let f = Fixture::new();
    let mut run = f.start_onboarding("");
    opened(&mut run);
    run.hook("sys:anim:1");
    // Enter welcome again so this test does not depend on Windows' initial switch.
    run.hook("onboarding:click:dot.1");
    page(&mut run, 1);
    for expected in 0..6 {
        let before = count(&run.events(), "onboarding_anim");
        run.hook(&format!("onboarding:click:dot.{expected}"));
        page(&mut run, expected);
        let events = run.wait(|e| {
            count(e, "onboarding_anim") > before
                && e.iter()
                    .rev()
                    .find(|e| e["event"] == "onboarding_anim")
                    .is_some_and(|e| number(e, "page") == expected as f64 && e["settled"] == "true")
        });
        let sample = events
            .iter()
            .rev()
            .find(|e| e["event"] == "onboarding_anim")
            .unwrap();
        assert!(number(sample, "frames") > 1.);
        println!(
            "onboarding_anim page={expected} frames={} max_ms={} p95_ms={}",
            sample["frames"], sample["max_ms"], sample["p95_ms"]
        );
        let s = state(&mut run);
        assert_eq!(s["timer_running"], false);
        assert_eq!(s["demo_running"], false);
    }
    // Re-enter page 0 after it has previously settled.
    run.hook("onboarding:click:dot.0");
    let s = state(&mut run);
    assert_eq!(s["demo_running"], true);
    assert_eq!(s["timer_running"], true);
    run.close();
}

#[test]
fn hook_driver_cli_reaches_state_and_rejects_malformed_op() {
    let f = Fixture::new();
    set(&f, "OnboardingCompleted", true.into());
    let mut run = f.start_onboarding("onboarding:state+onboarding:bad");
    let events =
        run.wait(|e| count(e, "onboarding_state") > 0 && count(e, "onboarding_hook_rejected") > 0);
    let state = events
        .iter()
        .find(|e| e["event"] == "onboarding_state")
        .unwrap();
    assert_eq!(object(state, "data")["open"], false);
    run.close();
}

#[test]
fn hook_driver_ipc_reaches_state_and_rejects_malformed_op() {
    let f = Fixture::new();
    set(&f, "OnboardingCompleted", true.into());
    let mut run = f.start_onboarding("");
    let state = run.event("onboarding:state", "onboarding_state");
    assert_eq!(object(&state, "data")["open"], false);
    run.event("onboarding:bad", "onboarding_hook_rejected");
    run.close();
}

fn legacy_page(f: &Fixture, present: bool) -> Run {
    let packages = f.root.join("Packages");
    fs::create_dir_all(packages.join("OrielFolder.Desktop_decoy")).unwrap();
    fs::write(packages.join("LocalDevelopment.OrielFolderDev_file"), []).unwrap();
    if present {
        fs::create_dir(packages.join("LocalDevelopment.OrielFolderDev_test")).unwrap();
    }
    let mut run = f.start_onboarding("onboarding:state");
    opened(&mut run);
    disable_motion(&mut run);
    run.wait(|e| count(e, "onboarding_legacy_checked") == 1);
    // First-run completion is persisted independently of any import.
    run.wait(|_| completion_saved(f));
    run.hook("onboarding:click:dot.5");
    let s = page(&mut run, 5);
    let button = s["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == "legacyImport");
    assert_eq!(button.is_some(), present);
    if let Some(button) = button {
        assert_eq!(button["name"], "Import settings from the previous version…");
    }
    run
}

#[test]
fn legacy_import_is_scoped_to_matching_package_directories() {
    for present in [false, true] {
        let f = Fixture::new();
        legacy_page(&f, present).close();
    }
}

#[test]
fn legacy_import_is_scoped_and_requests_import_picker() {
    let f = Fixture::new();
    let mut run = legacy_page(&f, true);
    let settings = run.paths.settings();
    let before = fs::read(&settings).unwrap();
    let changes = count(&run.events(), "settings_changed");
    run.hook("onboarding:click:legacyImport");
    run.wait(|e| {
        count(e, "settings_window_open") == 1
            && e.iter()
                .any(|v| v["event"] == "settings_page" && v["page"] == "general")
            && count(e, "backup_import_picker_show") == 1
    });
    // The Settings thread processes this query after the picker lease is released.
    let ui = run.state();
    assert_eq!(ui["backup_busy"], "false");
    assert!(object(&ui, "backup")["last"].is_null());
    let events = run.events();
    assert_eq!(count(&events, "config_import"), 0);
    assert_eq!(count(&events, "settings_changed"), changes);
    assert_eq!(fs::read(settings).unwrap(), before);
    assert_eq!(count(&run.close(), "backup_import_picker_show"), 1);
}

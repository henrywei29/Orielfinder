//! Real desktop acceptance: cargo test -p oriel-app --test uia -- --ignored --nocapture
//! No Narrator, SendInput or unrelated HWNDs. The UIA client keeps elements alive
//! while the isolated Dev child closes. Timing is logged, not asserted in debug.
#![cfg(not(feature = "release"))]
#[path = "../../oriel-ui/src/window/uia/client_test.rs"]
mod client;
#[path = "support/m99.rs"]
mod support;
use std::{
    fs,
    time::{Duration, Instant},
};
use support::*;
use windows::Win32::UI::Accessibility::*;

#[test]
#[ignore = "requires a real interactive Windows desktop and cross-process UIA; coordinator acceptance"]
fn uia_content_selection_all_views_and_exit_with_live_client() {
    let fixture = Fixture::new(); // pid + nanos + atomic counter, create_dir
    fs::write(fixture.folder.join("m914-alpha"), b"alpha").unwrap();
    fs::write(fixture.folder.join("m914-beta"), b"beta").unwrap();
    let mut run = fixture.start("uia:state", false);
    let before = run.event("uia:state", "uia_state");
    if before["root"] == "0" {
        assert_eq!(before["dll_loaded"], "0");
    } else {
        eprintln!("M9.14 ambient UIA client present before test client: {before}");
    }
    let client = client::Client::new(run.hwnd().0 as isize, run.child.id()).unwrap();
    let mut retained = Vec::new();
    for (view, key) in [
        ("details", "Ctrl+2"),
        ("list", "Ctrl+3"),
        ("icon", "Ctrl+4"),
        ("miller", "Ctrl+1"),
    ] {
        run.hook(&format!("key:{key}"));
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let state = run.event("checkbox:state", "checkbox_state");
            if state["view"] == view {
                break;
            }
            assert!(Instant::now() < deadline, "view did not switch: {state:?}");
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        let (first, second) = loop {
            if let (Ok(first), Ok(second)) = (client.item("m914-alpha"), client.item("m914-beta")) {
                break (first, second);
            }
            assert!(Instant::now() < deadline, "UIA items unavailable in {view}");
            std::thread::sleep(Duration::from_millis(30));
        };
        assert_eq!(first.name().unwrap(), "m914-alpha");
        let _initial_selected = first.selected().unwrap();
        first.select().unwrap();
        assert!(first.selected().unwrap());
        assert!(!second.selected().unwrap());
        let first_state = run.event("checkbox:state", "checkbox_state");
        second.select().unwrap();
        assert!(second.selected().unwrap());
        assert!(!first.selected().unwrap());
        let second_state = run.event("checkbox:state", "checkbox_state");
        assert_eq!(second_state["checked"], "1");
        assert_ne!(
            first_state["focus"], second_state["focus"],
            "app selection model did not change in {view}"
        );
        let state = run.event("uia:state", "uia_state");
        assert_eq!(state["root"], "1");
        assert_eq!(state["dll_loaded"], "1");
        assert_eq!(
            state["hop_timeouts"], "0",
            "cross-thread hop timed out: {state:?}"
        );
        assert_eq!(
            state["raise_hops"], "0",
            "UIA attempted a cross-thread state hop during event raise: {state:?}"
        );
        retained.push(first);
        retained.push(second);
    }
    // Chrome checks use app events as barriers. No extra polling sleeps.
    run.event("uia:dump", "uia_dump");
    let tab = client.control(UIA_TabItemControlTypeId).unwrap();
    assert!(!tab.name().unwrap().is_empty());
    assert!(tab.selected().unwrap());
    let toolbar = client.control(UIA_ToolBarControlTypeId).unwrap();
    let first = toolbar.control(&client, UIA_ButtonControlTypeId).unwrap();
    assert_eq!(first.name().unwrap(), "Cut");
    let button = client.item("Miller columns").unwrap();
    assert!(!button.accelerator().unwrap().is_empty());
    let tree = client.control(UIA_TreeControlTypeId).unwrap();
    client.control(UIA_StatusBarControlTypeId).unwrap();
    client.control(UIA_SplitButtonControlTypeId).unwrap();
    run.hook("key:Ctrl+2");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let state = run.event("checkbox:state", "checkbox_state");
        if state["view"] == "details" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "view setup did not reach details"
        );
    }
    let before = run.event("checkbox:state", "checkbox_state")["view"]
        .as_str()
        .unwrap()
        .to_owned();
    button.toggle().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let state = run.event("checkbox:state", "checkbox_state");
        if state["view"] != before {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "toolbar toggle did not reach existing view command"
        );
    }
    let group = tree.expandable_child(&client).unwrap();
    let was_expanded = group.expanded().unwrap();
    group.expand(!was_expanded).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        run.event("uia:dump", "uia_dump");
        if group.expanded().unwrap() != was_expanded {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "sidebar group expansion did not reach its existing state"
        );
    }
    run.hook("key:Ctrl+K");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        run.event("uia:dump", "uia_dump");
        if let Ok(palette) = client.find(
            &client.root(),
            UIA_WindowControlTypeId,
            Some("Command palette"),
        ) {
            assert!(!palette
                .control(&client, UIA_ListControlTypeId)
                .unwrap()
                .name()
                .unwrap()
                .is_empty());
            break;
        }
        if let Ok(palette) = client.find(&client.root(), UIA_WindowControlTypeId, Some("命令面板"))
        {
            palette.control(&client, UIA_ListControlTypeId).unwrap();
            break;
        }
        assert!(Instant::now() < deadline, "palette UIA list unavailable");
    }
    run.hook("key:Esc");
    let text = "m915 notification acceptance";
    run.hook(&format!("toast:test:{text}"));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        run.event("uia:state", "uia_state");
        if client.notifications().iter().any(|s| s == text) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "notification text never reached child-scoped UIA handler"
        );
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.events() == 0 {
        assert!(
            Instant::now() < deadline,
            "no selected event reached the child-scoped UIA listener"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let started = Instant::now();
    let events = run.close(); // checks exit code 0, client and retained elements still alive
    eprintln!(
        "M9.14 close_to_exit_us={} (debug; coordinator measures optimized <=200 ms)",
        started.elapsed().as_micros()
    );
    let first_frame = events.iter().find(|e| e["event"] == "first_frame").unwrap();
    if let Some(first_root) = events
        .iter()
        .find(|e| e["event"] == "uia_state" && e["root"] == "1")
    {
        assert!(
            number(first_root, "t_ms") > number(first_frame, "t_ms"),
            "first UIA root state must follow first_frame: {first_root}; {first_frame}"
        );
    }
    drop(retained);
    drop(client);
}

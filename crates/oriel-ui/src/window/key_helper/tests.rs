use super::*;

fn fake(hwnd: usize, message: u32, time: u32) -> MSG {
    MSG {
        hwnd: HWND(hwnd as _),
        message,
        time,
        ..Default::default()
    }
}

fn receiver() -> Receiver {
    Receiver {
        hwnd: HWND(1 as _),
        ..Default::default()
    }
}

#[test]
fn a_half_gesture_cannot_cross_the_timeout_or_the_next_heartbeat() {
    use super::super::search_window::double_ctrl::{DoubleCtrl, Input::*};
    let mut r = receiver();
    let mut gesture = DoubleCtrl::default();
    let beat = |r: &mut Receiver, gesture: &mut DoubleCtrl, at| {
        let msg = fake(1, CHANNEL.heartbeat, at);
        if r.receive(Action::Ctrl, &msg, at.into(), 500) == Change::Online {
            *gesture = DoubleCtrl::default();
        }
    };
    gesture.input(CtrlDown, 10, 500);
    gesture.input(CtrlUp, 20, 500);
    beat(&mut r, &mut gesture, 100);
    assert!(!gesture.is_waiting());
    assert!(r.skip_raw_input(3099, 3101));
    assert!(!r.skip_raw_input(3100, 3101));
    gesture.input(CtrlDown, 3100, 500);
    assert!(!gesture.input(CtrlUp, 3110, 500));
    beat(&mut r, &mut gesture, 3150);
    assert!(!gesture.is_waiting());
}

#[test]
fn an_action_at_the_deadline_cannot_revive_the_helper() {
    let mut r = receiver();
    let beat = fake(1, CHANNEL.heartbeat, 100);
    assert_eq!(r.receive(Action::Ctrl, &beat, 100, 500), Change::Online);
    let ctrl = fake(1, CHANNEL.message(Action::Ctrl), 3100);
    assert_eq!(r.receive(Action::Ctrl, &ctrl, 3100, 500), Change::Ignore);
    assert!(r.local(Action::Ctrl, 3100, 500));
}

#[test]
fn win_e_hook_switches_once_and_never_clears_a_new_heartbeat() {
    let deadline = AtomicU64::new(3100);
    assert_eq!(win_e_source_at(&deadline, || 3099), WinESource::Helper);
    let renewed = win_e_source_at(&deadline, || {
        deadline.store(6100, Ordering::Release);
        3100
    });
    assert_eq!(renewed, WinESource::Helper);
    assert_eq!(win_e_source_at(&deadline, || 6100), WinESource::Handoff);
    assert_eq!(win_e_source_at(&deadline, || panic!()), WinESource::Local);
}

#[test]
fn first_heartbeat_does_not_drop_an_already_intercepted_win_e() {
    let mut r = receiver();
    let beat = fake(1, CHANNEL.heartbeat, 100);
    assert_eq!(r.receive(Action::WinE, &beat, 100, 500), Change::Online);
    // The hook swallowed E before the hub processed the heartbeat.
    assert!(r.local(Action::WinE, 110, 500));
    let duplicate = fake(1, CHANNEL.message(Action::WinE), 120);
    assert_eq!(
        r.receive(Action::WinE, &duplicate, 120, 500),
        Change::Ignore
    );
}

#[test]
fn win_e_actions_do_not_extend_liveness_or_repeat_on_local_fallback() {
    let mut r = receiver();
    let beat = fake(1, CHANNEL.heartbeat, 10);
    assert_eq!(r.receive(Action::WinE, &beat, 10, 500), Change::Online);
    let win = fake(1, CHANNEL.message(Action::WinE), 3000);
    assert_eq!(r.receive(Action::WinE, &win, 3000, 500), Change::Activate);
    assert!(!r.local(Action::WinE, 3010, 500));
    assert!(r.local(Action::WinE, 3501, 500));
    assert!(r.local(Action::WinE, 3502, 500));
}

#[test]
fn lost_helper_falls_back_and_recovers_without_duplicate_actions() {
    let mut r = receiver();
    let ctrl = CHANNEL.message(Action::Ctrl);
    let beat = CHANNEL.heartbeat;
    assert!(r.local(Action::Ctrl, 100, 500));
    assert_eq!(
        r.receive(Action::Ctrl, &fake(1, beat, 110), 110, 500),
        Change::Online
    );
    assert!(!r.local(Action::Ctrl, 120, 500));
    assert_eq!(
        r.receive(Action::Ctrl, &fake(1, ctrl, 140), 140, 500),
        Change::Ignore
    );
    assert_eq!(
        r.receive(Action::Ctrl, &fake(1, ctrl, 750), 750, 500),
        Change::Activate
    );
    assert_eq!(
        r.receive(Action::Ctrl, &fake(1, beat, 900), 900, 500),
        Change::Ignore
    );
    assert!(r.local(Action::Ctrl, 5000, 500));
    assert_eq!(
        r.receive(Action::Ctrl, &fake(1, ctrl, 5010), 5010, 500),
        Change::Ignore
    );
    assert_eq!(
        r.receive(Action::Ctrl, &fake(1, beat, 5100), 5100, 500),
        Change::Online
    );
    assert!(!r.local(Action::Ctrl, 6000, 500));
}

#[test]
fn reject_parameters_wrong_window_wrong_action_and_stale_queue() {
    let mut r = receiver();
    let beat = CHANNEL.heartbeat;
    let win = CHANNEL.message(Action::WinE);
    for msg in [
        fake(2, beat, 100),
        MSG {
            wParam: WPARAM(1),
            ..fake(1, beat, 100)
        },
        MSG {
            lParam: LPARAM(1),
            ..fake(1, beat, 100)
        },
        fake(1, beat, 200),
        fake(1, win, 100),
    ] {
        assert_eq!(r.receive(Action::WinE, &msg, 100, 500), Change::Ignore);
        assert_eq!(r.until, 0);
    }
    assert_eq!(
        r.receive(Action::WinE, &fake(1, beat, 100), 5000, 500),
        Change::Ignore
    );
    assert_eq!(
        r.receive(Action::WinE, &fake(1, beat, 5000), 5000, 500),
        Change::Online
    );
    for msg in [
        fake(1, win, 4999),
        fake(1, CHANNEL.message(Action::Ctrl), 5050),
        MSG {
            wParam: WPARAM(1),
            ..fake(1, win, 5050)
        },
        MSG {
            lParam: LPARAM(-1),
            ..fake(1, win, 5050)
        },
    ] {
        assert_eq!(r.receive(Action::WinE, &msg, 5050, 500), Change::Ignore);
    }
}

#[test]
fn rate_limit_allows_two_distinct_gestures_and_handles_tick_wrap() {
    let mut r = receiver();
    let start = u32::MAX as u64 - 100;
    let mut send = |id, after| {
        let now = start + after;
        r.receive(Action::Ctrl, &fake(1, id, now as u32), now, 500)
    };
    let ctrl = CHANNEL.message(Action::Ctrl);
    assert_eq!(send(CHANNEL.heartbeat, 0), Change::Online);
    assert_eq!(send(ctrl, 10), Change::Activate);
    assert_eq!(send(ctrl, 20), Change::Ignore);
    assert_eq!(send(ctrl, 240), Change::Activate);
}

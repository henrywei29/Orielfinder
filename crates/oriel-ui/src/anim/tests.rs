use super::*;

fn close(a: f32, b: f32, tolerance: f32) -> bool {
    (a - b).abs() <= tolerance
}

#[test]
fn easing_curves_match_golden_values() {
    assert_eq!(ease(Easing::Linear, 0.3), 0.3);
    assert!(close(ease(Easing::CubicIn, 0.5), 0.125, 1e-6));
    assert!(close(ease(Easing::CubicOut, 0.5), 0.875, 1e-6));
    assert!(close(ease(Easing::CubicInOut, 0.25), 0.0625, 1e-6));
    assert!(close(ease(Easing::CubicInOut, 0.75), 0.9375, 1e-6));
    // cubic-bezier(0,0,0.2,1) (A2) and CSS `ease` (0.25,0.1,0.25,1), solved in f64.
    assert!(close(ease(Easing::DECELERATE, 0.25), 0.577_573, 1e-4));
    assert!(close(ease(Easing::DECELERATE, 0.5), 0.839_245, 1e-4));
    assert!(close(
        ease(Easing::Bezier(0.25, 0.1, 0.25, 1.0), 0.5),
        0.802_403,
        1e-4
    ));
    for e in [
        Easing::Linear,
        Easing::CubicIn,
        Easing::CubicOut,
        Easing::CubicInOut,
        Easing::DECELERATE,
    ] {
        assert_eq!(ease(e, 0.0), 0.0, "{e:?}");
        assert!(close(ease(e, 1.0), 1.0, 1e-6), "{e:?}");
        assert!(close(ease(e, -1.0), 0.0, 1e-6) && close(ease(e, 2.0), 1.0, 1e-6));
        let mut last = 0.0;
        for i in 1..=100 {
            let v = ease(e, i as f32 / 100.0);
            assert!(v + 1e-5 >= last, "{e:?} not monotonic at {i}");
            last = v;
        }
    }
    assert_eq!(ease(Easing::CubicOut, f32::NAN), 1.0);
}

#[test]
fn springs_match_golden_values() {
    let under = Spring::MILLER;
    assert_eq!(under.residual(0.0), 1.0);
    assert!(close(under.residual(10.0), 0.605_275, 1e-4));
    assert!(close(under.residual(20.0), 0.197_639, 1e-4));
    assert!(close(under.residual(40.0), -0.009_576, 1e-4));
    // Under-damped: a small overshoot (about 1.1 % of 30 px = 0.33 px).
    let minimum = (1..2000)
        .map(|i| under.residual(i as f32 * 0.1))
        .fold(f32::MAX, f32::min);
    assert!(minimum < 0.0 && minimum > -0.012, "{minimum}");
    let critical = Spring {
        damping: 1.0,
        period_ms: 50.0,
    };
    assert!(close(critical.residual(10.0), 0.642_260, 1e-4));
    assert!(close(critical.residual(20.0), 0.284_584, 1e-4));
    assert!((1..2000).all(|i| critical.residual(i as f32 * 0.1) >= 0.0));
    let over = Spring {
        damping: 2.0,
        period_ms: 50.0,
    };
    assert!(over.residual(10.0) > critical.residual(10.0));
    assert!(!under.settled(10.0, 0.001));
    assert!(under.settled(200.0, 0.001));
}

#[test]
fn scalar_retargets_from_current_value_and_cancel_jumps() {
    let mut s = Scalar::at(0.0);
    s.set(1.0, 0.0, 150.0, Easing::CubicOut, true);
    assert!(s.running(10.0));
    assert!(close(s.value(75.0), 0.875, 1e-5));
    // Retarget mid-way: no jump.
    let mid = s.value(75.0);
    s.set(0.0, 75.0, 150.0, Easing::CubicOut, true);
    assert!(close(s.value(75.0), mid, 1e-6));
    assert_eq!(s.value(225.0), 0.0);
    assert!(!s.running(225.0));
    // Same target while running: unchanged.
    s.set(1.0, 300.0, 150.0, Easing::Linear, true);
    s.set(1.0, 350.0, 150.0, Easing::Linear, true);
    assert!(close(s.value(375.0), 0.5, 1e-5));
    // Cancel = jump to the target.
    s.finish();
    assert_eq!(s.value(376.0), 1.0);
    assert!(!s.running(376.0));
    // Switch off: no animation at all.
    s.set(0.0, 400.0, 150.0, Easing::CubicOut, false);
    assert_eq!(s.value(400.0), 0.0);
    assert!(!s.running(400.0));
}

#[test]
fn hover_fade_crosses_and_stops() {
    let mut f = HoverFade::<u8>::default();
    f.set(Some(1), 0.0, true);
    assert!(f.animating(1.0));
    assert!(close(f.alpha(1, 75.0), 0.875, 1e-5));
    f.set(Some(2), 75.0, true);
    // Old key fades out from where it was, new key fades in.
    assert!(close(f.alpha(1, 75.0), 0.875, 1e-5));
    assert_eq!(f.alpha(2, 75.0), 0.0);
    assert!(f.alpha(1, 150.0) < 0.875 && f.alpha(2, 150.0) > 0.0);
    assert!(!f.tick(300.0));
    assert_eq!(f.alpha(1, 300.0), 0.0);
    assert_eq!(f.alpha(2, 300.0), 1.0);
    // Back to the fading key continues from its current opacity.
    f.set(None, 400.0, true);
    f.set(Some(2), 450.0, true);
    assert!(f.alpha(2, 450.0) > 0.0 && f.alpha(2, 450.0) < 1.0);
    f.finish();
    assert_eq!(f.alpha(2, 451.0), 1.0);
    assert!(!f.animating(451.0));
    // Switch off: instant.
    f.set(Some(3), 500.0, false);
    assert_eq!(f.alpha(3, 500.0), 1.0);
    assert_eq!(f.alpha(2, 500.0), 0.0);
    assert!(!f.animating(500.0));
}

/// A cached drawing keyed by the fingerprint is redrawn on every fade step
/// (the sidebar panel cache only showed the fade after the mouse left).
#[test]
fn hover_fade_fingerprint_changes_on_every_step() {
    let mut f = HoverFade::<u8>::default();
    let idle = f.fingerprint(0.0);
    f.set(Some(1), 0.0, true);
    let start = f.fingerprint(0.0);
    assert_ne!(idle, start, "the hover key itself");
    assert_ne!(start, f.fingerprint(30.0), "mid fade-in");
    assert_ne!(f.fingerprint(30.0), f.fingerprint(60.0));
    assert_eq!(f.fingerprint(200.0), f.fingerprint(300.0), "settled");
    f.set(None, 300.0, true);
    assert_ne!(f.fingerprint(300.0), f.fingerprint(350.0), "mid fade-out");
}

#[test]
fn clock_arms_only_while_running_and_counts_ticks() {
    let mut c = Clock::default();
    assert_eq!(c.sync(&[]), TimerChange::Keep);
    assert!(!c.tick(), "idle: no tick");
    assert_eq!(c.ticks(), 0);
    assert_eq!(c.sync(&["toast", "toast"]), TimerChange::Arm);
    assert_eq!(c.running(), ["toast"]);
    assert_eq!(c.sync(&["toast", "shelf"]), TimerChange::Keep);
    assert!(c.tick() && c.tick());
    assert_eq!(c.ticks(), 2);
    assert_eq!(c.sync(&[]), TimerChange::Kill);
    assert!(!c.armed());
    assert!(!c.tick());
    assert_eq!(c.ticks(), 2);
    assert_eq!(c.sync(&[]), TimerChange::Keep);
    c.sync(&["home"]);
    c.disarm();
    assert_eq!(c.sync(&["home"]), TimerChange::Arm);
}

#[test]
fn switch_is_per_thread() {
    assert!(enabled());
    set_enabled(false);
    assert!(!enabled());
    std::thread::spawn(|| assert!(enabled())).join().unwrap();
    set_enabled(true);
}

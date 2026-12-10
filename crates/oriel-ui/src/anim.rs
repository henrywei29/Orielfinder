//! M9.13 animation primitives (12 §动画总表 A1–A21): time-based easing curves,
//! springs, a retargetable scalar tween, a hover fade and the per-window clock
//! bookkeeping. Pure: no Win32, no allocation per frame, injected time (ms).
//!
//! The switch (`AnimationsEnabled` setting, Windows "show animations",
//! `sys:anim` / `anim:set` hooks) is resolved by the window and published per UI
//! thread with [`set_enabled`]; components ask [`enabled`] when an animation
//! starts and jump to the end state when it is off. Cancel = jump to the target.
use std::{cell::Cell, sync::OnceLock, time::Instant};

thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(true) };
}
/// Effective switch for this UI thread (default on until the window resolves it).
pub fn enabled() -> bool {
    ENABLED.with(Cell::get)
}
pub fn set_enabled(on: bool) {
    ENABLED.with(|v| v.set(on));
}

/// Monotonic process time in milliseconds (one time base for every animation).
pub fn now_ms() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

/// Easing curves of the legacy table (CubicEase, cubic-bezier, linear).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    Linear,
    CubicIn,
    CubicOut,
    CubicInOut,
    /// CSS / Composition `cubic-bezier(x1, y1, x2, y2)`.
    Bezier(f32, f32, f32, f32),
}
impl Easing {
    /// A2 Miller fade: `cubic-bezier(0, 0, 0.2, 1)`.
    pub const DECELERATE: Self = Self::Bezier(0.0, 0.0, 0.2, 1.0);
}
/// Eased progress for `t` in 0..=1 (clamped).
pub fn ease(easing: Easing, t: f32) -> f32 {
    let t = if t.is_nan() { 1.0 } else { t.clamp(0.0, 1.0) };
    match easing {
        Easing::Linear => t,
        Easing::CubicIn => t * t * t,
        Easing::CubicOut => 1.0 - (1.0 - t).powi(3),
        Easing::CubicInOut => {
            if t < 0.5 {
                4.0 * t * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
            }
        }
        Easing::Bezier(x1, y1, x2, y2) => cubic_bezier(x1, y1, x2, y2, t),
    }
}
fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let (x1, x2) = (x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0));
    let curve = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let slope = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * a + 6.0 * u * t * (b - a) + 3.0 * t * t * (1.0 - b)
    };
    // Newton first, bisection fallback: x(t) is monotonic for x1, x2 in 0..=1.
    let mut t = x;
    for _ in 0..8 {
        let error = curve(x1, x2, t) - x;
        if error.abs() < 1e-6 {
            return curve(y1, y2, t);
        }
        let d = slope(x1, x2, t);
        if d.abs() < 1e-6 {
            break;
        }
        t = (t - error / d).clamp(0.0, 1.0);
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    t = x;
    for _ in 0..40 {
        let v = curve(x1, x2, t);
        if (v - x).abs() < 1e-6 {
            break;
        }
        if v < x {
            lo = t;
        } else {
            hi = t;
        }
        t = (lo + hi) * 0.5;
    }
    curve(y1, y2, t)
}

/// Composition-style spring: `period_ms` is the undamped oscillation period
/// (ω₀ = 2π / period), `damping` the ratio ζ (1 = critical, < 1 = under-damped).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub damping: f32,
    pub period_ms: f32,
}
impl Spring {
    /// A1 Miller new column: period 50 ms, damping 0.82.
    pub const MILLER: Self = Self {
        damping: 0.82,
        period_ms: 50.0,
    };
    /// Remaining fraction of the initial displacement at `t_ms` (1 → 0; an
    /// under-damped spring briefly crosses below 0).
    pub fn residual(self, t_ms: f32) -> f32 {
        if t_ms <= 0.0 {
            return 1.0;
        }
        let t = t_ms / 1000.0;
        let w0 = std::f32::consts::TAU / (self.period_ms.max(1.0) / 1000.0);
        let z = self.damping.max(0.0);
        if (z - 1.0).abs() < 1e-4 {
            (1.0 + w0 * t) * (-w0 * t).exp()
        } else if z < 1.0 {
            let k = (1.0 - z * z).sqrt();
            let wd = w0 * k;
            (-z * w0 * t).exp() * ((wd * t).cos() + z / k * (wd * t).sin())
        } else {
            let k = (z * z - 1.0).sqrt();
            let (r1, r2) = (-w0 * (z - k), -w0 * (z + k));
            (r2 * (r1 * t).exp() - r1 * (r2 * t).exp()) / (r2 - r1)
        }
    }
    /// At rest: the envelope is below `epsilon` of the initial displacement.
    pub fn settled(self, t_ms: f32, epsilon: f32) -> bool {
        let t = t_ms / 1000.0;
        let w0 = std::f32::consts::TAU / (self.period_ms.max(1.0) / 1000.0);
        let z = self.damping.clamp(0.05, 1.0);
        // Envelope of the under-damped / critical response (upper bound).
        let envelope = (-z * w0 * t).exp() * (1.0 + w0 * t);
        t_ms > 0.0 && envelope < epsilon
    }
}

/// A retargetable scalar: a new target starts from the current value (no jump),
/// like the legacy `From`-less Composition / XAML animations.
#[derive(Clone, Copy, Debug)]
pub struct Scalar {
    from: f32,
    to: f32,
    start: f64,
    duration: f32,
    easing: Easing,
}
impl Default for Scalar {
    fn default() -> Self {
        Self::at(0.0)
    }
}
impl Scalar {
    pub const fn at(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: f64::NEG_INFINITY,
            duration: 0.0,
            easing: Easing::Linear,
        }
    }
    pub fn target(&self) -> f32 {
        self.to
    }
    pub fn value(&self, now: f64) -> f32 {
        if self.duration <= 0.0 {
            return self.to;
        }
        let t = ((now - self.start) / f64::from(self.duration)) as f32;
        if t >= 1.0 {
            return self.to;
        }
        self.from + (self.to - self.from) * ease(self.easing, t)
    }
    pub fn running(&self, now: f64) -> bool {
        self.duration > 0.0 && now - self.start < f64::from(self.duration)
    }
    /// Animates toward `to`; `animate = false` (switch off) jumps at once.
    pub fn set(&mut self, to: f32, now: f64, duration_ms: f32, easing: Easing, animate: bool) {
        if !animate || duration_ms <= 0.0 {
            *self = Self::at(to);
            return;
        }
        if to == self.to && self.running(now) {
            return;
        }
        let from = self.value(now);
        *self = Self {
            from,
            to,
            start: now,
            duration: duration_ms,
            easing,
        };
        if (from - to).abs() <= f32::EPSILON {
            *self = Self::at(to);
        }
    }
    /// Cancel: jump to the target and stop.
    pub fn finish(&mut self) {
        *self = Self::at(self.to);
    }
    /// At rest (no animation state left to finalize).
    pub fn settled(&self) -> bool {
        self.duration <= 0.0
    }
    /// Writes the final state once the time is up.
    pub fn tick(&mut self, now: f64) {
        if !self.settled() && !self.running(now) {
            self.finish();
        }
    }
}

/// A15 `UnifiedButton` hover overlay: the hovered key fades in, the previous
/// one fades out (150 ms cubic ease-out both ways). Press stays instant.
#[derive(Clone, Copy, Debug)]
pub struct HoverFade<K: Copy + PartialEq> {
    current: Option<(K, Scalar)>,
    leaving: Option<(K, Scalar)>,
}
impl<K: Copy + PartialEq> Default for HoverFade<K> {
    fn default() -> Self {
        Self {
            current: None,
            leaving: None,
        }
    }
}
pub const HOVER_FADE_MS: f32 = 150.0;
/// `HoverFade::fingerprint`: (current, leaving) keys with quantized opacity.
pub type FadeFingerprint<K> = (Option<(K, u8)>, Option<(K, u8)>);
impl<K: Copy + PartialEq> HoverFade<K> {
    pub fn set(&mut self, key: Option<K>, now: f64, animate: bool) {
        if self.current.map(|c| c.0) == key {
            return;
        }
        let old = self.current.take();
        let start_for = |k: K, leaving: &Option<(K, Scalar)>| {
            // Re-entering the key that is still fading out continues from there.
            leaving
                .filter(|l| l.0 == k)
                .map_or(Scalar::at(0.0), |l| l.1)
        };
        if let Some(k) = key {
            let mut s = start_for(k, &self.leaving);
            s.set(1.0, now, HOVER_FADE_MS, Easing::CubicOut, animate);
            self.current = Some((k, s));
        }
        self.leaving = old.map(|(k, mut s)| {
            s.set(0.0, now, HOVER_FADE_MS, Easing::CubicOut, animate);
            (k, s)
        });
        if self
            .leaving
            .is_some_and(|l| Some(l.0) == key || !l.1.running(now))
        {
            self.leaving = None;
        }
    }
    /// What a cached drawing of these overlays depends on at `now`: both keys
    /// and their opacities quantized to 1/255 (equal fingerprints draw alike).
    pub fn fingerprint(&self, now: f64) -> FadeFingerprint<K> {
        let q = |s: &Scalar| (s.value(now).clamp(0.0, 1.0) * 255.0).round() as u8;
        (
            self.current.map(|c| (c.0, q(&c.1))),
            self.leaving.map(|l| (l.0, q(&l.1))),
        )
    }
    /// Overlay opacity 0..=1 of `key` at `now`.
    pub fn alpha(&self, key: K, now: f64) -> f32 {
        if let Some((_, s)) = self.current.filter(|c| c.0 == key) {
            return s.value(now);
        }
        self.leaving
            .filter(|l| l.0 == key)
            .map_or(0.0, |l| l.1.value(now))
    }
    pub fn animating(&self, now: f64) -> bool {
        self.current.is_some_and(|c| c.1.running(now))
            || self.leaving.is_some_and(|l| l.1.running(now))
    }
    /// Unfinished fade state: the clock must deliver (at least) one more frame,
    /// the one that writes the end state.
    pub fn active(&self) -> bool {
        self.current.is_some_and(|c| !c.1.settled()) || self.leaving.is_some()
    }
    /// Writes finished fades' end state; true while frames are still needed.
    pub fn tick(&mut self, now: f64) -> bool {
        if let Some(c) = &mut self.current {
            c.1.tick(now);
        }
        if self.leaving.is_some_and(|l| !l.1.running(now)) {
            self.leaving = None;
        }
        self.active()
    }
    /// Cancel: every fade jumps to its end.
    pub fn finish(&mut self) {
        self.leaving = None;
        if let Some(c) = &mut self.current {
            c.1.finish();
        }
    }
}

/// Per-window clock bookkeeping: which named animations run, whether the frame
/// timer is armed and how many frames it delivered. The window arms its frame
/// timer only while [`Clock::sync`] reports something running.
#[derive(Debug, Default)]
pub struct Clock {
    running: Vec<&'static str>,
    armed: bool,
    ticks: u64,
    frames: u64,
}
/// What the window must do with its frame timer after [`Clock::sync`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerChange {
    Arm,
    Kill,
    Keep,
}
impl Clock {
    /// Publishes the animations running now; arms / kills the frame timer on
    /// the idle ↔ busy edges only.
    pub fn sync(&mut self, running: &[&'static str]) -> TimerChange {
        self.running.clear();
        for name in running {
            if !self.running.contains(name) {
                self.running.push(name);
            }
        }
        match (self.running.is_empty(), self.armed) {
            (false, false) => {
                self.armed = true;
                TimerChange::Arm
            }
            (true, true) => {
                self.armed = false;
                TimerChange::Kill
            }
            _ => TimerChange::Keep,
        }
    }
    /// One frame-timer tick; ignored (false) when the timer should not run.
    pub fn tick(&mut self) -> bool {
        if !self.armed {
            return false;
        }
        self.ticks += 1;
        true
    }
    /// A painted animation frame (perf `anim_frame`).
    pub fn painted(&mut self) {
        self.frames += 1;
    }
    /// The timer failed to arm or was killed elsewhere.
    pub fn disarm(&mut self) {
        self.armed = false;
    }
    pub fn armed(&self) -> bool {
        self.armed
    }
    pub fn ticks(&self) -> u64 {
        self.ticks
    }
    pub fn frames(&self) -> u64 {
        self.frames
    }
    pub fn running(&self) -> &[&'static str] {
        &self.running
    }
}

#[cfg(test)]
mod tests;

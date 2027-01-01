use std::ops::Range;
pub fn keep_visible(offset: f32, height: f32, row: f32, index: usize, count: usize) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let top = index.min(count - 1) as f32 * row;
    let value = if top < offset || height < row {
        top
    } else if top + row > offset + height {
        top + row - height
    } else {
        offset
    };
    value.clamp(0.0, (count as f32 * row - height).max(0.0))
}
pub fn visible_range(offset: f32, height: f32, row: f32, count: usize) -> Range<usize> {
    let start = ((offset.max(0.0) / row).floor() as usize).min(count);
    if height <= 0.0 {
        return start..start;
    }
    let end = (((offset.max(0.0) + height) / row).ceil() as usize).min(count);
    start..end.max(start)
}
pub fn wheel_target(target: f32, delta: i16, lines: u32, row: f32, page: f32, maximum: f32) -> f32 {
    let amount = if lines == u32::MAX {
        page
    } else {
        lines as f32 * row
    };
    (target - delta as f32 / 120.0 * amount).clamp(0.0, maximum.max(0.0))
}
/// A wheel delta that is not whole notches (precision touchpad, free-spinning
/// wheel): such devices send many small deltas.
pub fn precise(delta: i16) -> bool {
    delta % 120 != 0
}
// M9.13 wheel feedback: the user's 30 fps video showed near-zero displacement
// between notches spaced 110–150 ms apart. Restarting a 120 ms cubic-out made
// each notch surge, stop, then surge again. Keep that curve for Miller alignment,
// but use a longer, cadence-adaptive Hermite curve for whole wheel notches.
const ALIGN_MS: f64 = 120.0;
const FIRST_WHEEL_MS: f64 = 180.0;
const WHEEL_IDLE_MS: f64 = 300.0;
const WHEEL_MIN_MS: f64 = 120.0;
const WHEEL_MAX_MS: f64 = 280.0;
const WHEEL_BRAKE_MIN_MS: f64 = 60.0;

#[derive(Default, Debug)]
pub struct Axis {
    pub position: f32,
    pub target: f32,
    from: f32,
    started: f64,
    duration: f64,
    tangent: f64,
    last_wheel: Option<f64>,
}
impl Axis {
    pub fn shift(&mut self, delta: f32, maximum: f32) {
        self.position += delta;
        self.target += delta;
        self.from += delta;
        self.clamp(maximum);
    }
    pub fn jump(&mut self, value: f32, maximum: f32) {
        self.position = value.clamp(0.0, maximum.max(0.0));
        self.target = self.position;
        self.from = self.position;
        self.started = f64::NEG_INFINITY;
        self.tangent = 0.0;
        self.last_wheel = None;
    }
    pub fn retarget(&mut self, target: f32, now_ms: f64) {
        self.from = self.position;
        self.target = target;
        self.started = now_ms;
        self.duration = ALIGN_MS;
        // m0 = 3*dist and m1 = 0 reproduce the old cubic-out exactly.
        self.tangent = 3.0 * f64::from(target - self.from);
    }
    /// Whole notches carry the sampled velocity into a monotone Hermite curve.
    /// Precise deltas still shift the running curve immediately, without restart.
    pub fn wheel(&mut self, target: f32, delta: i16, now_ms: f64, maximum: f32) {
        if precise(delta) {
            self.shift(target - self.target, maximum);
        } else {
            self.tick(now_ms);
            let (_, velocity) = self.sample(now_ms);
            let dist = f64::from(target) - f64::from(self.position);
            let interval = self.last_wheel.map(|last| now_ms - last);
            let mut duration = match interval {
                Some(dt) if dt <= WHEEL_IDLE_MS => (2.0 * dt).clamp(WHEEL_MIN_MS, WHEEL_MAX_MS),
                _ => FIRST_WHEEL_MS,
            };
            let tangent = if velocity * dist > 0.0 {
                // Signed distances work in either direction. Shorten first to
                // preserve velocity without overshoot; the 60 ms floor bounds
                // the duration even for a tiny remaining distance at high speed.
                if velocity.abs() * duration > 3.0 * dist.abs() {
                    duration = (3.0 * dist / velocity).max(WHEEL_BRAKE_MIN_MS);
                }
                dist.signum()
                    * (velocity.abs() * duration).clamp(2.0 * dist.abs(), 3.0 * dist.abs())
            } else {
                2.0 * dist
            };
            self.from = self.position;
            self.target = target;
            self.started = now_ms;
            self.duration = duration;
            self.tangent = tangent;
            self.last_wheel = Some(now_ms);
        }
    }
    /// M9.13 A3 / A4: smooth scroll to `target`, timed from the first tick
    /// (callers that have no clock at hand, e.g. Miller alignment).
    pub fn retarget_deferred(&mut self, target: f32, maximum: f32) {
        self.retarget(target.clamp(0.0, maximum.max(0.0)), f64::NAN);
    }
    /// Cubic Hermite with m1=0: p=p0+h10*m0+h01*(p1-p0).
    /// The derivative divided by D is velocity in px/ms. Using relative
    /// coordinates and f64 arithmetic avoids cancellation near either endpoint.
    fn sample(&self, now_ms: f64) -> (f32, f64) {
        let dist = f64::from(self.target) - f64::from(self.from);
        if self.duration <= 0.0 || dist == 0.0 {
            return (self.target, 0.0);
        }
        let t = ((now_ms - self.started) / self.duration).clamp(0.0, 1.0);
        if t >= 1.0 {
            return (self.target, 0.0);
        }
        let h10 = t * (1.0 - t) * (1.0 - t);
        let h01 = t * t * (3.0 - 2.0 * t);
        let position = f64::from(self.from) + h10 * self.tangent + h01 * dist;
        let velocity = ((1.0 - t) * (1.0 - 3.0 * t) * self.tangent + 6.0 * t * (1.0 - t) * dist)
            / self.duration;
        (position as f32, velocity)
    }
    pub fn tick(&mut self, now_ms: f64) -> bool {
        if self.started.is_nan() {
            self.started = now_ms;
        }
        self.position = self.sample(now_ms).0;
        let active = now_ms - self.started < self.duration && self.from != self.target;
        if !active {
            self.position = self.target;
        }
        active
    }
    pub fn clamp(&mut self, maximum: f32) {
        let maximum = maximum.max(0.0);
        let old_target = self.target;
        let old_from = self.from;
        let old_position = self.position;
        self.position = self.position.clamp(0.0, maximum);
        self.target = self.target.clamp(0.0, maximum);
        self.from = self.from.clamp(0.0, maximum);
        if self.target != old_target || self.from != old_from || self.position != old_position {
            // A smaller extent invalidates the old curve. Restart at the visible
            // position with zero velocity, timed from the next tick (no clock here).
            self.from = self.position;
            self.tangent = 0.0;
            self.started = f64::NAN;
        }
    }
}

pub(crate) fn bar_thickness(scale: f32) -> f32 {
    (14.0 * scale).round()
}

pub(crate) enum BarPress {
    Grab(f32),
    Page(f32),
}

/// The body excludes the header and both tracks. Keep the corner out of both bars.
pub(crate) fn list_bars(
    rect: [f32; 4],
    body: [f32; 4],
    content: [f32; 2],
    offset: [f32; 2],
    scale: f32,
) -> impl Iterator<Item = Bar> {
    [false, true].into_iter().filter_map(move |horizontal| {
        let axis = usize::from(!horizontal);
        let viewport = (body[axis + 2] - body[axis]).max(0.0);
        if content[axis] <= viewport {
            return None;
        }
        let track = if horizontal {
            [body[0], body[3], body[2], rect[3]]
        } else {
            [body[2], body[1], rect[2], body[3]]
        };
        Some(Bar::new(
            track,
            horizontal,
            viewport,
            content[axis],
            offset[axis],
            24.0 * scale,
        ))
    })
}

#[derive(Clone, Copy, Debug)]
pub struct Bar {
    pub track: [f32; 4],
    pub thumb: [f32; 4],
    pub horizontal: bool,
}
pub fn contains(r: [f32; 4], x: f32, y: f32) -> bool {
    x >= r[0] && x < r[2] && y >= r[1] && y < r[3]
}
impl Bar {
    pub(crate) fn press(&self, x: f32, y: f32) -> Option<BarPress> {
        if !contains(self.track, x, y) {
            return None;
        }
        let axis = usize::from(!self.horizontal);
        let distance = [x, y][axis] - self.thumb[axis];
        if contains(self.thumb, x, y) {
            Some(BarPress::Grab(distance))
        } else {
            Some(BarPress::Page(distance.signum()))
        }
    }
    pub(crate) fn draw(
        &self,
        frame: &oriel_render::Frame<'_>,
        palette: &crate::theme::Palette,
        scale: f32,
    ) {
        frame.fill(self.track.map(|v| v / scale), palette.bg_layer2.rgb);
        frame.fill(self.thumb.map(|v| v / scale), palette.scrollbar_thumb.rgb);
    }

    pub fn new(
        track: [f32; 4],
        horizontal: bool,
        viewport: f32,
        content: f32,
        offset: f32,
        minimum: f32,
    ) -> Self {
        let a = usize::from(!horizontal);
        let length = (track[a + 2] - track[a]).max(0.0);
        let thumb_length = (length * viewport / content.max(1.0))
            .max(minimum)
            .min(length);
        let travel = length - thumb_length;
        let start = track[a] + travel * offset / (content - viewport).max(1.0);
        let mut thumb = track;
        thumb[a] = start;
        thumb[a + 2] = start + thumb_length;
        Self {
            track,
            thumb,
            horizontal,
        }
    }
    pub fn drag_offset(&self, pointer: f32, grab: f32, maximum: f32) -> f32 {
        let a = usize::from(!self.horizontal);
        let travel =
            (self.track[a + 2] - self.track[a] - (self.thumb[a + 2] - self.thumb[a])).max(1.0);
        ((pointer - grab - self.track[a]) / travel * maximum).clamp(0.0, maximum.max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuous_notches_have_no_stop_go_displacement_troughs() {
        let intervals = [110.0, 150.0, 125.0, 140.0, 115.0, 150.0, 130.0, 145.0];
        let mut inputs = vec![0.0];
        for interval in intervals {
            inputs.push(inputs.last().unwrap() + interval);
        }
        let last = *inputs.last().unwrap();
        let mut axis = Axis::default();
        let mut next = 0;
        let mut previous = 0.0;
        let mut displacements = Vec::new();
        // Eight 240 Hz samples per 33.33 ms window; omit only the final decay
        // after the last input, which must eventually slow to zero.
        for frame in 0..=(last * 240.0 / 1000.0) as usize {
            let now = frame as f64 * 1000.0 / 240.0;
            while next < inputs.len() && inputs[next] <= now {
                axis.tick(inputs[next]);
                axis.wheel(axis.target + 84.0, -120, inputs[next], 10000.0);
                next += 1;
            }
            axis.tick(now);
            if frame > 0 && frame % 8 == 0 {
                displacements.push(axis.position - previous);
                previous = axis.position;
            }
        }
        displacements.sort_by(f32::total_cmp);
        let minimum = displacements[0];
        let median = displacements[displacements.len() / 2];
        eprintln!("33 ms displacement minimum {minimum}, median {median}");
        assert!(
            minimum >= median * 0.35,
            "33 ms displacement minimum {minimum}, median {median}"
        );
    }

    #[test]
    fn single_notch_is_monotone_and_finishes_exactly_at_180_ms() {
        for (start, target, delta) in [(0.0, 84.0, -120), (300.0, 216.0, 120)] {
            let mut axis = Axis::default();
            axis.jump(start, 1000.0);
            axis.wheel(target, delta, 0.0, 1000.0);
            let direction = (target - start).signum();
            let mut previous = start;
            for frame in 1..=43 {
                assert!(axis.tick(frame as f64 * 1000.0 / 240.0));
                assert!((axis.position - previous) * direction >= 0.0);
                assert!((target - axis.position) * direction >= 0.0);
                previous = axis.position;
            }
            assert!(!axis.tick(180.0));
            assert_eq!(axis.position, target);
            assert!(!axis.tick(1000.0));
        }
    }

    #[test]
    fn notch_retarget_samples_position_and_keeps_same_direction_velocity() {
        for direction in [-1.0, 1.0] {
            let mut axis = Axis::default();
            let mut probe = Axis::default();
            axis.jump(2000.0, 10000.0);
            probe.jump(2000.0, 10000.0);
            let delta = if direction > 0.0 { -120 } else { 120 };
            axis.wheel(2000.0 + direction * 84.0, delta, 0.0, 10000.0);
            probe.wheel(2000.0 + direction * 84.0, delta, 0.0, 10000.0);
            let mut now = 0.0;
            for interval in [110.0, 150.0, 125.0, 140.0, 115.0] {
                now += interval;
                probe.tick(now - 0.1);
                let before = probe.position;
                probe.tick(now);
                let at_input = probe.position;
                let old_speed = (at_input - before) * direction / 0.1;
                let old_velocity = probe.sample(now).1.abs();
                let target = axis.target + direction * 84.0;
                // No tick on axis: wheel itself must sample the old curve.
                axis.wheel(target, delta, now, 10000.0);
                assert!((axis.position - at_input).abs() < 0.001);
                let new_velocity = axis.sample(now).1.abs();
                let minimum_start = 2.0 * f64::from((target - at_input).abs()) / axis.duration;
                assert!(new_velocity >= old_velocity * 0.99);
                assert!(
                    (new_velocity - old_velocity).abs()
                        <= (minimum_start - old_velocity).max(0.0) + 0.00001
                );
                axis.tick(now + 0.1);
                let new_speed = (axis.position - at_input) * direction / 0.1;
                assert!(new_speed >= old_speed * 0.99, "{old_speed} -> {new_speed}");
                probe.wheel(target, delta, now, 10000.0);
            }
        }
    }

    #[test]
    fn reversing_notches_turn_immediately_without_overshoot() {
        let mut axis = Axis::default();
        axis.jump(300.0, 1000.0);
        axis.wheel(384.0, -120, 0.0, 1000.0);
        axis.tick(40.0);
        let mut previous = axis.position;
        axis.wheel(216.0, 120, 40.0, 1000.0);
        for frame in 1..=100 {
            axis.tick(40.0 + frame as f64 * 1000.0 / 240.0);
            assert!(axis.position <= previous && axis.position >= 216.0);
            previous = axis.position;
        }
        assert_eq!(axis.position, 216.0);
    }

    #[test]
    fn alignment_curves_match_120_ms_cubic_out() {
        for deferred in [false, true] {
            for target in [10.0, 300.0] {
                let mut axis = Axis::default();
                axis.jump(100.0, 1000.0);
                if deferred {
                    axis.retarget_deferred(target, 1000.0);
                    axis.tick(50.0);
                } else {
                    axis.retarget(target, 50.0);
                }
                for elapsed in [0.0, 4.0, 30.0, 60.0, 90.0, 115.0, 120.0] {
                    axis.tick(50.0 + elapsed);
                    let t = (elapsed / 120.0) as f32;
                    let expected = 100.0 + (target - 100.0) * (1.0 - (1.0 - t).powi(3));
                    assert!((axis.position - expected).abs() < 0.01);
                }
            }
        }
    }

    #[test]
    fn clamped_curve_stays_monotone_and_jump_stops_it() {
        let mut axis = Axis::default();
        axis.wheel(500.0, -120, 0.0, 1000.0);
        axis.tick(30.0);
        axis.clamp(200.0);
        let mut previous = axis.position;
        for frame in 0..=100 {
            axis.tick(30.0 + frame as f64 * 1000.0 / 240.0);
            assert!(axis.position >= previous && axis.position <= 200.0);
            previous = axis.position;
        }
        assert_eq!(axis.position, 200.0);
        axis.wheel(100.0, 120, 500.0, 1000.0);
        axis.jump(50.0, 1000.0);
        assert!(!axis.tick(510.0));
        assert_eq!(axis.position, 50.0);
    }

    #[test]
    fn wheel_duration_tracks_notch_cadence_but_not_precise_input() {
        let mut axis = Axis::default();
        let mut now = 0.0;
        axis.wheel(84.0, -120, now, 10000.0);
        assert_eq!(axis.duration, 180.0);
        for (interval, expected) in [
            (110.0, 220.0),
            (150.0, 280.0),
            (125.0, 250.0),
            (300.0, 280.0),
            (301.0, 180.0),
        ] {
            now += interval;
            axis.wheel(axis.target + 84.0, -120, now, 10000.0);
            assert_eq!(axis.duration, expected);
        }
        axis.wheel(axis.target + 10.0, -12, now + 290.0, 10000.0);
        axis.wheel(axis.target + 84.0, -120, now + 310.0, 10000.0);
        assert_eq!(
            axis.duration, 180.0,
            "precise input does not set notch cadence"
        );
        axis.wheel(axis.target + 84.0, -120, now + 315.0, 10000.0);
        assert_eq!(axis.duration, 120.0);
    }

    #[test]
    fn precise_shift_clipping_only_the_start_keeps_the_curve_monotone() {
        let mut axis = Axis::default();
        axis.jump(100.0, 1000.0);
        axis.wheel(200.0, -120, 0.0, 1000.0);
        axis.tick(30.0);
        axis.wheel(50.0, 30, 30.0, 1000.0);
        assert_eq!(axis.position, 0.0);
        assert_eq!(axis.target, 50.0);
        let mut previous = axis.position;
        for frame in 0..=100 {
            axis.tick(30.0 + frame as f64 * 1000.0 / 240.0);
            assert!(axis.position >= previous && axis.position <= 50.0);
            previous = axis.position;
        }
        assert_eq!(axis.position, 50.0);
    }

    #[test]
    fn fast_curve_shortens_duration_and_bounds_tangent_in_both_directions() {
        for direction in [-1.0, 1.0] {
            for remaining in [500.0, 10.0] {
                let mut axis = Axis::default();
                axis.jump(2000.0, 10000.0);
                axis.retarget(2000.0 + direction * 1000.0, 0.0);
                axis.tick(10.0);
                let old_velocity = axis.sample(10.0).1;
                let target = axis.position + direction * remaining;
                axis.wheel(target, -120, 10.0, 10000.0);
                assert!((60.0..180.0).contains(&axis.duration));
                let dist = f64::from(target) - f64::from(axis.from);
                let ratio = axis.tangent / dist;
                assert!((2.0..=3.0).contains(&ratio));
                if remaining == 500.0 {
                    let new_velocity = axis.sample(10.0).1;
                    assert!((new_velocity - old_velocity).abs() < 0.00001);
                } else {
                    assert_eq!(axis.duration, 60.0);
                }
                let mut previous = axis.position;
                for frame in 1..=50 {
                    axis.tick(10.0 + frame as f64 * 1000.0 / 240.0);
                    assert!((axis.position - previous) * direction >= 0.0);
                    assert!((target - axis.position) * direction >= 0.0);
                    previous = axis.position;
                }
                assert_eq!(axis.position, target);
            }
        }
    }

    #[test]
    fn notches_ease_and_precise_deltas_move_at_once() {
        assert!(!precise(120) && !precise(-240) && !precise(0));
        assert!(precise(30) && precise(-8) && precise(121));
        let mut a = Axis::default();
        // A first whole notch eases over 180 ms.
        a.wheel(100.0, -120, 0.0, 1000.0);
        assert_eq!(a.position, 0.0);
        assert!(a.tick(60.0));
        assert!(a.position > 50.0 && a.position < 100.0);
        assert!(!a.tick(180.0));
        assert_eq!(a.position, 100.0);
        // A touchpad delta lands at once: no new ease, no frame needed.
        a.wheel(110.0, -12, 200.0, 1000.0);
        assert_eq!((a.position, a.target), (110.0, 110.0));
        assert!(!a.tick(201.0));
        assert_eq!(a.position, 110.0);
        // During a notch ease it shifts the whole ease (no restart, no jump to the end).
        a.wheel(210.0, -120, 600.0, 1000.0);
        a.tick(630.0);
        let before = a.position;
        a.wheel(220.0, -12, 630.0, 1000.0);
        assert_eq!(a.position, before + 10.0);
        assert_eq!(a.target, 220.0);
        assert!(a.tick(660.0));
        assert!(
            !a.tick(780.0),
            "precise input keeps the original ease deadline"
        );
        assert_eq!(a.position, 220.0);
        // Clamped like every wheel target.
        a.jump(995.0, 1000.0);
        a.wheel(1010.0, -30, 800.0, 1000.0);
        assert_eq!(a.position, 1000.0);
    }
}

//! Finite demo timelines. The owning window supplies timer 49's monotonic clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Group {
    Still,
    Icon,
    Title,
    Subtitle,
    Column(u8),
    Rest,
    DraggedTab,
    FollowingTab,
    Detached,
    Shelf,
    Option(u8),
    Shortcut(u8),
}
impl Group {
    pub const COUNT: usize = 19;

    pub fn index(self) -> usize {
        match self {
            Self::Still => 0,
            Self::Icon => 1,
            Self::Title => 2,
            Self::Subtitle => 3,
            Self::Column(i) => 4 + usize::from(i),
            Self::Rest => 7,
            Self::DraggedTab => 8,
            Self::Detached => 9,
            Self::Shelf => 10,
            Self::Option(i) => 11 + usize::from(i),
            Self::Shortcut(i) => 14 + usize::from(i),
            Self::FollowingTab => 18,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Motion {
    pub offset: [f32; 2],
    pub opacity: f32,
    pub scale: f32,
    pub angle: f32,
}
impl Default for Motion {
    fn default() -> Self {
        Self {
            offset: [0.; 2],
            opacity: 1.,
            scale: 1.,
            angle: 0.,
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct Demo {
    pub elapsed: u64,
    pub running: bool,
    started: u64,
    duration: u64,
}
impl Default for Demo {
    fn default() -> Self {
        Self {
            elapsed: u64::MAX,
            running: false,
            started: 0,
            duration: 0,
        }
    }
}
impl Demo {
    pub fn enter(page: usize, now: u64, enabled: bool) -> Self {
        let duration = [1100, 1900, 1600, 950, 700, 800][page];
        Self {
            elapsed: if enabled { 0 } else { duration },
            running: enabled,
            started: now,
            duration,
        }
    }
    pub fn reenter(&mut self, page: usize, now: u64, enabled: bool, visible: bool) {
        // Reversing a fade must not reopen the gap while the tabs are still visible.
        if page == 2 && enabled && visible {
            return;
        }
        *self = Self::enter(page, now, enabled);
    }
    /// Keep a running demo at its first frame (start = `now`); used while the
    /// window is still on the software target right after it opens.
    pub fn rebase(&mut self, now: u64) {
        if self.running {
            self.started = now;
            self.elapsed = 0;
        }
    }
    pub fn tick(&mut self, now: u64, enabled: bool) {
        if !self.running {
            return;
        }
        self.elapsed = if enabled {
            now.saturating_sub(self.started).min(self.duration)
        } else {
            self.duration
        };
        self.running = self.elapsed < self.duration;
    }
    pub fn motion(&self, group: Group) -> Motion {
        let progress =
            |delay, duration| (self.elapsed.saturating_sub(delay) as f32 / duration as f32).min(1.);
        let slide = |t: f32, offset: [f32; 2]| {
            let t = bezier(t, [0., 0., 0.58, 1.]);
            Motion {
                offset: offset.map(|v| v * (1. - t)),
                opacity: t,
                ..Default::default()
            }
        };
        match group {
            // The scene derives the following tab's offset from the two tab positions.
            Group::Still | Group::FollowingTab => Motion::default(),
            Group::Icon => {
                let t = progress(0, 800);
                if t >= 1. {
                    return Motion::default();
                }
                let (a, b, t) = if t <= 0.6 {
                    ([0.5, -12.], [1.05, 2.], t / 0.6)
                } else {
                    ([1.05, 2.], [1., 0.], (t - 0.6) / 0.4)
                };
                let t = bezier(t, [0., 0., 0.58, 1.]);
                let v: [f32; 2] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
                Motion {
                    scale: v[0],
                    angle: v[1],
                    // CSS omits opacity at 60%, so fade spans the full 800ms.
                    opacity: bezier(progress(0, 800), [0., 0., 0.58, 1.]),
                    ..Default::default()
                }
            }
            Group::Title => slide(progress(300, 600), [0., 20.]),
            Group::Subtitle => slide(progress(500, 600), [0., 20.]),
            Group::Column(i) => slide(progress(200 + u64::from(i) * 400, 500), [-12., 0.]),
            Group::Rest => slide(progress(1400, 500), [0., 20.]),
            Group::DraggedTab => {
                let t = progress(300, 1200);
                let (a, b, t) = if t <= 0.3 {
                    ([0., 0.], [180., -10.], t / 0.3)
                } else if t <= 0.6 {
                    ([180., -10.], [340., 20.], (t - 0.3) / 0.3)
                } else {
                    ([340., 20.], [340., 20.], (t - 0.6) / 0.4)
                };
                let t = bezier(t, [0.42, 0., 0.58, 1.]);
                let v: [f32; 2] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
                let fade_t = progress(300, 1200);
                // Opacity has keyframes only at 0/60/100%, independent of the
                // position keyframe at 30%.
                let opacity = if fade_t <= 0.6 {
                    1. - 0.4 * bezier(fade_t / 0.6, [0.42, 0., 0.58, 1.])
                } else {
                    0.6 * (1. - bezier((fade_t - 0.6) / 0.4, [0.42, 0., 0.58, 1.]))
                };
                Motion {
                    offset: [v[0], v[1]],
                    opacity,
                    ..Default::default()
                }
            }
            Group::Detached => {
                let t = bezier(progress(900, 700), [0., 0., 0.58, 1.]);
                Motion {
                    offset: [-80. * (1. - t), -40. * (1. - t)],
                    scale: 0.92 + 0.08 * t,
                    opacity: t,
                    ..Default::default()
                }
            }
            Group::Shelf => {
                let t = progress(400, 550);
                let (x, alpha) = if t <= 0.6 {
                    let v = bezier(t / 0.6, [0.2, 0.9, 0.3, 1.]);
                    (1. - 1.06 * v, v)
                } else {
                    (
                        -0.06 * (1. - bezier((t - 0.6) / 0.4, [0.2, 0.9, 0.3, 1.])),
                        1.,
                    )
                };
                // Shelf X is a fraction of its cached panel width.
                Motion {
                    offset: [x, 0.],
                    opacity: alpha,
                    ..Default::default()
                }
            }
            Group::Option(i) | Group::Shortcut(i) => {
                slide(progress(100 + u64::from(i) * 100, 400), [0., 20.])
            }
        }
    }
}

fn bezier(x: f32, [x1, y1, x2, y2]: [f32; 4]) -> f32 {
    if x <= 0. || x >= 1. {
        return x.clamp(0., 1.);
    }
    let curve =
        |t: f32, a, b| 3. * (1_f32 - t).powi(2) * t * a + 3. * (1. - t) * t * t * b + t.powi(3);
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..20 {
        let mid = (lo + hi) * 0.5;
        if curve(mid, x1, x2) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    curve((lo + hi) * 0.5, y1, y2)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn near(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 0.002, "{actual} != {expected}");
    }
    #[test]
    fn welcome_keyframes_and_delayed_texts_settle_once() {
        let mut d = Demo::enter(0, 100, true);
        let first = d.motion(Group::Icon);
        near(first.scale, 0.5);
        near(first.angle, -12.);
        near(first.opacity, 0.);
        near(d.motion(Group::Title).offset[1], 20.);
        d.tick(580, true);
        near(d.motion(Group::Icon).scale, 1.05);
        near(d.motion(Group::Icon).angle, 2.);
        near(d.motion(Group::Subtitle).opacity, 0.);
        d.tick(900, true);
        near(d.motion(Group::Icon).scale, 1.);
        assert!(d.running);
        d.tick(1200, true);
        assert!(!d.running);
        assert_eq!(d.motion(Group::Title), Motion::default());
        assert_eq!(d.motion(Group::Subtitle), Motion::default());
    }
    #[test]
    fn cascades_stagger_then_every_demo_has_a_finite_end() {
        let mut d = Demo::enter(1, 0, true);
        d.tick(700, true);
        near(d.motion(Group::Column(0)).opacity, 1.);
        assert!(d.motion(Group::Column(1)).opacity > 0.);
        near(d.motion(Group::Column(2)).opacity, 0.);
        near(d.motion(Group::Rest).offset[1], 20.);
        for page in 0..6 {
            let mut d = Demo::enter(page, 0, true);
            assert!(d.running);
            d.tick(2000, true);
            assert!(!d.running, "page={page}");
            let settled = d.elapsed;
            d.tick(9000, true);
            assert_eq!(d.elapsed, settled);
        }
    }
    #[test]
    fn tear_off_and_shelf_overshoot_match_legacy_keyframes() {
        let mut d = Demo::enter(2, 0, true);
        near(d.motion(Group::DraggedTab).opacity, 1.);
        near(d.motion(Group::Detached).scale, 0.92);
        assert_eq!(d.motion(Group::Detached).offset, [-80., -40.]);
        d.tick(1020, true);
        let tab = d.motion(Group::DraggedTab);
        near(tab.offset[0], 340.);
        near(tab.offset[1], 20.);
        near(tab.opacity, 0.6);
        d.tick(1600, true);
        near(d.motion(Group::DraggedTab).opacity, 0.);
        assert_eq!(d.motion(Group::Detached), Motion::default());
        let mut shelf = Demo::enter(3, 0, true);
        near(shelf.motion(Group::Shelf).offset[0], 1.);
        shelf.tick(730, true);
        near(shelf.motion(Group::Shelf).offset[0], -0.06);
        shelf.tick(950, true);
        assert_eq!(shelf.motion(Group::Shelf), Motion::default());
    }
    #[test]
    fn quick_return_preserves_visible_tabs_until_the_page_is_hidden() {
        let mut demo = Demo::enter(2, 0, true);
        demo.tick(1250, true);
        demo.reenter(2, 1250, true, true);
        near(demo.motion(Group::Detached).opacity, 0.68464);
        demo.tick(1600, true);
        demo.reenter(2, 1650, true, true);
        assert!(!demo.running);
        demo.reenter(2, 2200, true, false);
        assert_eq!(demo.motion(Group::DraggedTab), Motion::default());
        near(demo.motion(Group::Detached).opacity, 0.);
        demo.reenter(2, 2300, false, true);
        assert_eq!(demo.motion(Group::Detached), Motion::default());
    }
    #[test]
    fn other_pages_still_replay_on_quick_return() {
        for page in [0, 1, 3, 4, 5] {
            let mut demo = Demo::enter(page, 0, true);
            demo.tick(500, true);
            demo.reenter(page, 500, true, true);
            assert_eq!(demo.elapsed, 0);
        }
    }
    #[test]
    fn motion_off_snaps_and_enabling_waits_for_reentry() {
        for page in 0..6 {
            let mut d = Demo::enter(page, 100, false);
            assert!(!d.running);
            let settled = d.elapsed;
            d.tick(110, true);
            assert!(!d.running);
            assert_eq!(d.elapsed, settled);
            d = Demo::enter(page, 200, true);
            assert!(d.running);
            d.tick(201, false);
            assert!(!d.running);
            d.tick(202, true);
            assert!(!d.running);
        }
    }
    #[test]
    fn rebase_holds_a_running_demo_at_its_first_frame_and_ignores_settled_ones() {
        let mut d = Demo::enter(0, 0, true);
        d.tick(120, true);
        d.rebase(300);
        assert_eq!(d.elapsed, 0);
        d.tick(500, true);
        assert_eq!(d.elapsed, 200);
        assert!(d.running);
        let mut settled = Demo::enter(0, 0, false);
        let end = settled.elapsed;
        settled.rebase(900);
        assert_eq!(settled.elapsed, end);
        assert!(!settled.running);
    }
    #[test]
    fn theme_options_and_four_shortcut_rows_stagger_by_one_tenth_second() {
        let mut d = Demo::enter(4, 0, true);
        d.tick(150, true);
        assert!(d.motion(Group::Option(0)).opacity > d.motion(Group::Option(1)).opacity);
        near(d.motion(Group::Option(2)).opacity, 0.);
        let mut d = Demo::enter(5, 0, true);
        d.tick(800, true);
        assert!(!d.running);
        assert_eq!(d.motion(Group::Shortcut(3)), Motion::default());
    }
    #[test]
    fn legacy_ease_out_and_ease_in_out_are_preserved_between_keyframes() {
        let mut welcome = Demo::enter(0, 0, true);
        welcome.tick(600, true);
        near(welcome.motion(Group::Title).opacity, 0.68464);
        let mut welcome = Demo::enter(0, 0, true);
        welcome.tick(480, true);
        near(welcome.motion(Group::Icon).opacity, 0.78514);
        let mut tabs = Demo::enter(2, 0, true);
        tabs.tick(480, true);
        near(tabs.motion(Group::DraggedTab).offset[0], 90.);
        tabs.tick(1250, true);
        near(tabs.motion(Group::Detached).opacity, 0.68464);
    }
}

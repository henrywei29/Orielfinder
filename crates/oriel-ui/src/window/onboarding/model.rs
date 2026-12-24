use super::super::registry::Kind;

pub(super) const PAGES: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Next,
    Back,
    Jump(usize),
    Escape,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    None,
    Page { from: usize, to: usize },
    Finish,
}
#[derive(Default)]
pub(super) struct Navigation {
    pub page: usize,
}
impl Navigation {
    pub fn apply(&mut self, action: Action) -> Outcome {
        let to = match action {
            Action::Escape => return Outcome::Finish,
            Action::Next if self.page == PAGES - 1 => return Outcome::Finish,
            Action::Next => self.page + 1,
            Action::Back => self.page.saturating_sub(1),
            Action::Jump(to) => to.min(PAGES - 1),
        };
        if to == self.page {
            return Outcome::None;
        }
        let from = std::mem::replace(&mut self.page, to);
        Outcome::Page { from, to }
    }
}
pub(super) fn should_open(primary: bool, kind: Kind, completed: bool, disabled: bool) -> bool {
    primary && kind == Kind::Main && !completed && !disabled
}
pub(super) fn default_fm_enabled() -> bool {
    cfg!(feature = "release") && oriel_core::identity::CURRENT.allows_default_associations
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Pose {
    pub x: f32,
    pub opacity: f32,
}
pub(super) struct Transition {
    pub poses: [Pose; PAGES],
    pub running: bool,
    from: [Pose; PAGES],
    to: usize,
    started: u64,
    direction: f32,
}
impl Default for Transition {
    fn default() -> Self {
        let mut poses = [Pose::default(); PAGES];
        poses[0].opacity = 1.;
        Self {
            poses,
            running: false,
            from: poses,
            to: 0,
            started: 0,
            direction: 1.,
        }
    }
}
impl Transition {
    pub fn navigate(&mut self, from: usize, to: usize, now: u64, anim: bool) {
        self.tick(now, anim);
        self.to = to.min(PAGES - 1);
        // A rapid jump may interrupt a two-page blend. Retain the most visible
        // outgoing page and the new target; a third page must never be drawn.
        let outgoing = self
            .poses
            .iter()
            .enumerate()
            .filter(|(i, p)| *i != self.to && p.opacity > 0.)
            .max_by(|(_, a), (_, b)| a.opacity.total_cmp(&b.opacity))
            .map(|(i, _)| i);
        for (i, pose) in self.poses.iter_mut().enumerate() {
            if i != self.to && Some(i) != outgoing {
                pose.opacity = 0.;
            }
        }
        self.direction = if to > from { 1. } else { -1. };
        if self.poses[self.to].opacity <= 0. {
            self.poses[self.to].x = 80. * self.direction;
        }
        self.from = self.poses;
        self.started = now;
        self.running = true;
        if !anim {
            self.tick(now, false);
        }
    }
    /// Returns true exactly once when the current transition settles.
    pub fn tick(&mut self, now: u64, anim: bool) -> bool {
        if !self.running {
            return false;
        }
        let t = if anim {
            (now.saturating_sub(self.started) as f32 / 450.).min(1.)
        } else {
            1.
        };
        if t >= 1. {
            self.poses = [Pose::default(); PAGES];
            self.poses[self.to].opacity = 1.;
            self.running = false;
            return true;
        }
        let ease = css_ease(t);
        for (i, pose) in self.poses.iter_mut().enumerate() {
            let target = if i == self.to {
                Pose { x: 0., opacity: 1. }
            } else {
                Pose {
                    x: -80. * self.direction,
                    opacity: 0.,
                }
            };
            let start = self.from[i];
            *pose = Pose {
                x: start.x + (target.x - start.x) * ease,
                opacity: start.opacity + (target.opacity - start.opacity) * ease,
            };
        }
        false
    }
}

/// CSS ease = cubic-bezier(.25, .1, .25, 1). Invert its X with a bounded search.
fn css_ease(x: f32) -> f32 {
    let curve = |t: f32, a: f32, b: f32| {
        3. * (1. - t).powi(2) * t * a + 3. * (1. - t) * t * t * b + t.powi(3)
    };
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..16 {
        let mid = (lo + hi) * 0.5;
        if curve(mid, 0.25, 0.25) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    curve((lo + hi) * 0.5, 0.1, 1.)
}

pub(super) fn shortcut_keys(bindings: &crate::command::Bindings, ids: &[&str]) -> String {
    ids.iter()
        .flat_map(|id| bindings.keys(id))
        .map(|key| key.to_string())
        .collect::<Vec<_>>()
        .join(" / ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::registry::ToolKind;

    #[test]
    fn rapid_jumps_never_leave_more_than_two_visible_pages() {
        let mut t = Transition::default();
        for (from, to, now) in [(0, 1, 0), (1, 3, 100), (3, 5, 200), (5, 0, 300)] {
            t.navigate(from, to, now, true);
            t.tick(now + 30, true);
            assert!(t.poses.iter().filter(|p| p.opacity > 0.).count() <= 2);
        }
    }

    #[test]
    fn navigation_next_back_jump_clamps_and_finishes() {
        let mut n = Navigation::default();
        assert_eq!(n.apply(Action::Back), Outcome::None);
        assert_eq!(n.apply(Action::Next), Outcome::Page { from: 0, to: 1 });
        assert_eq!(n.apply(Action::Back), Outcome::Page { from: 1, to: 0 });
        assert_eq!(
            n.apply(Action::Jump(usize::MAX)),
            Outcome::Page { from: 0, to: 5 }
        );
        assert_eq!(n.apply(Action::Jump(5)), Outcome::None);
        assert_eq!(n.apply(Action::Next), Outcome::Finish);
        assert_eq!(n.page, PAGES - 1);
        assert_eq!(n.apply(Action::Escape), Outcome::Finish);
    }

    #[test]
    fn first_run_requires_primary_main_and_both_flags_clear() {
        for primary in [false, true] {
            for kind in [
                Kind::Main,
                Kind::Tool(ToolKind::Settings),
                Kind::Tool(ToolKind::ActionLog),
                Kind::Tool(ToolKind::Onboarding),
            ] {
                for completed in [false, true] {
                    for disabled in [false, true] {
                        assert_eq!(
                            should_open(primary, kind, completed, disabled),
                            primary && kind == Kind::Main && !completed && !disabled
                        );
                    }
                }
            }
        }
    }

    #[test]
    #[cfg(not(feature = "release"))]
    fn dev_default_file_manager_is_unreachable() {
        assert!(!default_fm_enabled());
    }

    #[test]
    fn transition_moves_eighty_dip_in_both_directions_and_finishes_at_450_ms() {
        let mut t = Transition::default();
        t.navigate(0, 1, 100, true);
        assert!(t.running);
        assert_eq!(
            t.poses[1],
            Pose {
                x: 80.,
                opacity: 0.
            }
        );
        t.tick(325, true);
        assert!(t.poses[0].x < 0. && t.poses[1].x > 0.);
        assert!(t.tick(550, true));
        assert!(!t.running);
        assert_eq!(t.poses[1], Pose { x: 0., opacity: 1. });
        t.navigate(1, 0, 600, true);
        assert_eq!(t.poses[0].x, -80.);
        t.tick(1050, true);
        assert_eq!(t.poses[0], Pose { x: 0., opacity: 1. });
    }

    #[test]
    fn transition_retarget_preserves_visible_poses_and_off_settles_without_a_timer() {
        let mut t = Transition::default();
        t.navigate(0, 1, 0, true);
        t.tick(170, true);
        let poses = t.poses;
        t.navigate(1, 0, 170, true);
        assert_eq!(t.poses, poses);
        t.tick(620, true);
        assert!(!t.running);
        assert_eq!(t.poses[0].opacity, 1.);
        t.navigate(0, 5, 700, false);
        assert!(!t.running);
        assert_eq!(t.poses[5].opacity, 1.);
        t.navigate(5, 3, 800, true);
        assert!(t.tick(801, false));
        assert!(!t.running);
        assert_eq!(t.poses[3].opacity, 1.);
    }

    #[test]
    fn shortcuts_use_overrides_and_show_explicit_unbound() {
        use crate::command::Bindings;
        let bindings = Bindings::from_json(r#"{"version":1,"overrides":[{"command":"span.tab.new","keys":["Ctrl+Alt+T"]},{"command":"span.edit.rename","keys":[]},{"command":"span.navigate.forward","keys":["Alt+N"]}]}"#).unwrap();
        assert_eq!(shortcut_keys(&bindings, &["span.tab.new"]), "Ctrl+Alt+T");
        assert_eq!(shortcut_keys(&bindings, &["span.edit.rename"]), "");
        assert_eq!(
            shortcut_keys(&bindings, &["span.navigate.back", "span.navigate.forward"]),
            "Alt+Left / Alt+N"
        );
    }
}

//! Keep only the disposition of the current E press. A Win release may go to
//! another desktop (lock screen, elevation, sleep), so never latch a Win key.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Keys {
    #[default]
    Idle,
    Passed,
    Swallowed,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Modifiers {
    pub left_win: bool,
    pub right_win: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Keys {
    pub fn e_down(&mut self, held: Modifiers, post: impl FnOnce() -> bool) -> bool {
        // Recheck even on repeats: we could have missed BOTH releases.
        if !(held.left_win || held.right_win) || held.ctrl || held.alt || held.shift {
            *self = Self::Passed;
            return false;
        }
        if *self == Self::Idle {
            *self = if post() {
                Self::Swallowed
            } else {
                Self::Passed
            };
        }
        *self == Self::Swallowed
    }

    pub fn e_up(&mut self) -> bool {
        std::mem::take(self) == Self::Swallowed
    }
}

// This tag lets the hook recognize keystrokes we send ourselves.
pub(super) const MASK_TAG: usize = u32::from_be_bytes(*b"OREL") as usize;

pub(super) fn is_candidate(vk: u32, extra: usize, live: bool) -> bool {
    live && extra != MASK_TAG && vk == u32::from(b'E')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win() -> Modifiers {
        Modifiers {
            left_win: true,
            ..Default::default()
        }
    }

    #[test]
    fn either_win_opens_the_registered_action() {
        for left in [true, false] {
            let held = Modifiers {
                left_win: left,
                right_win: !left,
                ..Default::default()
            };
            let mut posted = false;
            let swallowed = Keys::default().e_down(held, || {
                posted = true;
                true
            });
            assert!(posted && swallowed);
        }
    }

    #[test]
    fn each_extra_modifier_passes_the_entire_press() {
        for held in [
            Modifiers {
                ctrl: true,
                ..win()
            },
            Modifiers { alt: true, ..win() },
            Modifiers {
                shift: true,
                ..win()
            },
        ] {
            let mut keys = Keys::default();
            assert!(!keys.e_down(held, || panic!()));
            assert!(!keys.e_down(win(), || panic!()));
            assert!(!keys.e_up());
        }
    }

    #[test]
    fn repeats_post_once_and_release_rearms() {
        let mut keys = Keys::default();
        assert!(keys.e_down(win(), || true));
        assert!(keys.e_down(win(), || panic!()));
        assert!(keys.e_up());
        assert!(!keys.e_up());
        assert!(keys.e_down(win(), || true));
    }

    #[test]
    fn plain_e_survives_missed_releases_on_another_desktop() {
        let mut keys = Keys::default();
        for missed_e_up in [false, true] {
            assert!(keys.e_down(win(), || true));
            if !missed_e_up {
                assert!(keys.e_up());
            }
            // No Win-up notification. Only the current snapshot is trustworthy.
            assert!(!keys.e_down(Modifiers::default(), || panic!()));
            assert!(!keys.e_up());
        }
    }

    #[test]
    fn failed_post_leaves_the_press_and_repeats_to_windows() {
        let mut keys = Keys::default();
        assert!(!keys.e_down(win(), || false));
        assert!(!keys.e_down(win(), || panic!()));
        assert!(!keys.e_up());
    }

    #[test]
    fn exit_other_keys_and_our_own_input_bypass_the_shortcut() {
        assert!(is_candidate(0x45, 0, true));
        assert!(!is_candidate(0x45, 0, false));
        assert!(!is_candidate(0x45, MASK_TAG, true));
        assert!(!is_candidate(0xff, MASK_TAG, true));
        for vk in 0..=255 {
            if vk != 0x45 {
                assert!(!is_candidate(vk, 0, true));
            }
        }
    }
}

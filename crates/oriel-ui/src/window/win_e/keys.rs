//! Keep only the disposition of the current E press. A Win release may go to
//! another desktop (lock screen, elevation, sleep), so never latch a Win key.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Keys {
    #[default]
    Idle,
    // The other hook may have swallowed the original E-down. Until we
    // see a new Win press or E-up, a Win+E could still be a repeat.
    Handoff,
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
    pub fn win_down(&mut self) {
        if *self == Self::Handoff {
            *self = Self::Idle;
        }
    }

    pub fn e_down(&mut self, held: Modifiers, post: impl FnOnce() -> bool) -> bool {
        // Recheck even on repeats: we could have missed BOTH releases.
        if !(held.left_win || held.right_win) || held.ctrl || held.alt || held.shift {
            *self = Self::Passed;
            return false;
        }
        if *self == Self::Handoff {
            *self = Self::Swallowed;
        } else if *self == Self::Idle {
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

pub(crate) fn mask_start_menu() {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    // PowerToys HotkeyManager uses a single unmapped key-up. No Ctrl gesture
    // and no matching release to lose if the foreground changes.
    let mask = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0xff),
                dwFlags: KEYEVENTF_KEYUP,
                dwExtraInfo: MASK_TAG,
                ..Default::default()
            },
        },
    };
    // SAFETY: Windows copies this one stack input during the call.
    unsafe { SendInput(&[mask], size_of::<INPUT>() as i32) };
}

pub(super) fn is_candidate(vk: u32, extra: usize, live: bool) -> bool {
    live && extra != MASK_TAG && vk == u32::from(b'E')
}

pub(super) fn is_win_down(vk: u32, up: bool) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LWIN, VK_RWIN};
    !up && (vk == u32::from(VK_LWIN.0) || vk == u32::from(VK_RWIN.0))
}

pub(super) fn modifiers() -> Modifiers {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    // E itself has not yet changed asynchronous state. Only query OTHER keys.
    // SAFETY: no pointers. A missing/inaccessible Win key reads as up.
    let down = |vk: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(vk.0)) } < 0;
    Modifiers {
        left_win: down(VK_LWIN),
        right_win: down(VK_RWIN),
        ctrl: down(VK_CONTROL),
        alt: down(VK_MENU),
        shift: down(VK_SHIFT),
    }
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
    fn holding_win_e_across_a_handoff_does_not_open_twice() {
        let mut first = Keys::Idle;
        assert!(first.e_down(win(), || true));
        // The first hook swallowed E, so the next one never saw the down.
        let mut next = Keys::Handoff;
        assert!(next.e_down(win(), || panic!("auto-repeat opened a second window")));
        assert!(next.e_up());
        assert!(next.e_down(win(), || true));
    }

    #[test]
    fn handoff_preserves_plain_e_and_a_fresh_win_press() {
        let mut keys = Keys::Handoff;
        assert!(!keys.e_down(Modifiers::default(), || panic!()));
        assert!(!keys.e_up());
        for vk in [0x5b, 0x5c] {
            assert!(is_win_down(vk, false));
            assert!(!is_win_down(vk, true));
            let mut keys = Keys::Handoff;
            keys.win_down();
            let mut posted = false;
            assert!(keys.e_down(win(), || {
                posted = true;
                true
            }));
            assert!(posted);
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

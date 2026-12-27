//! Recognizes Ctrl pressed twice. It only learns whether a key is Ctrl, never which other
//! key was pressed, and it keeps nothing after the gesture.

/// Everything there is to know about an input. Other keys and mouse buttons look the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::window) enum Input {
    CtrlDown,
    CtrlUp,
    /// Any other key or a mouse button was pressed.
    Other,
}

/// Times are those of the messages, in milliseconds that start again at 0 after 49 days.
#[derive(Debug, Default)]
pub(in crate::window) struct DoubleCtrl {
    step: Step,
    /// A held key sends "down" again and again.
    is_down: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Step {
    #[default]
    Idle,
    FirstDown {
        at: u32,
    },
    FirstUp {
        down_at: u32,
    },
    SecondDown {
        at: u32,
    },
}

impl DoubleCtrl {
    /// True when Ctrl comes up for the second time. Only then is it certain that this
    /// was not the beginning of Ctrl+C, and the window opens without a key held down.
    ///
    /// `limit` is the longest time between the two presses, and for each of them.
    pub fn input(&mut self, input: Input, at: u32, limit: u32) -> bool {
        let in_time = |since: u32| at.wrapping_sub(since) <= limit;
        match input {
            Input::Other => self.step = Step::Idle,
            Input::CtrlDown if self.is_down => {}
            Input::CtrlDown => {
                self.is_down = true;
                self.step = match self.step {
                    Step::FirstUp { down_at } if in_time(down_at) => Step::SecondDown { at },
                    _ => Step::FirstDown { at },
                };
            }
            Input::CtrlUp => {
                self.is_down = false;
                let before = std::mem::take(&mut self.step);
                match before {
                    Step::FirstDown { at: down_at } if in_time(down_at) => {
                        self.step = Step::FirstUp { down_at };
                    }
                    Step::SecondDown { at: down_at } => return in_time(down_at),
                    _ => {}
                }
            }
        }
        false
    }

    /// Whether the next input could still belong to the gesture.
    pub fn is_waiting(&self) -> bool {
        self.step != Step::Idle
    }

    /// Too much time has passed without any input.
    pub fn expire(&mut self) {
        self.step = Step::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::{Input::*, *};

    const LIMIT: u32 = 500;

    /// How often the gesture was recognized.
    fn recognized(inputs: &[(Input, u32)]) -> usize {
        recognized_by(&mut DoubleCtrl::default(), inputs)
    }

    fn recognized_by(gesture: &mut DoubleCtrl, inputs: &[(Input, u32)]) -> usize {
        inputs
            .iter()
            .filter(|&&(input, at)| gesture.input(input, at, LIMIT))
            .count()
    }

    /// Ctrl pressed and released again and again, 100 ms each.
    fn presses(count: u32) -> Vec<(Input, u32)> {
        (0..count)
            .flat_map(|n| [(CtrlDown, n * 200), (CtrlUp, n * 200 + 100)])
            .collect()
    }

    #[test]
    fn it_happens_when_the_second_press_ends() {
        let mut gesture = DoubleCtrl::default();
        assert_eq!(recognized_by(&mut gesture, &presses(2)[..3]), 0);
        assert!(gesture.input(CtrlUp, 300, LIMIT));
        assert!(!gesture.is_waiting());
    }

    #[test]
    fn every_two_presses_count_once() {
        assert_eq!(
            [1, 2, 3, 4, 5].map(|n| recognized(&presses(n))),
            [0, 1, 1, 2, 2]
        );
    }

    #[test]
    fn copying_twice_is_not_the_gesture() {
        let copy_twice = [
            (CtrlDown, 0),
            (Other, 50),
            (CtrlUp, 100),
            (CtrlDown, 200),
            (Other, 250),
            (CtrlUp, 300),
        ];
        assert_eq!(recognized(&copy_twice), 0);
    }

    #[test]
    fn ctrl_and_then_a_shortcut_is_not_the_gesture() {
        let ctrl_then_copy = [
            (CtrlDown, 0),
            (CtrlUp, 80),
            (CtrlDown, 200),
            (Other, 260),
            (CtrlUp, 320),
        ];
        assert_eq!(recognized(&ctrl_then_copy), 0);
    }

    #[test]
    fn ctrl_plus_a_digit_is_never_half_of_double_ctrl() {
        // Ctrl+digit first, then a plain Ctrl tap within the double-click time.
        let digit_then_ctrl = [
            (CtrlDown, 0),
            (Other, 30),
            (CtrlUp, 60),
            (CtrlDown, 140),
            (CtrlUp, 190),
        ];
        assert_eq!(recognized(&digit_then_ctrl), 0);

        // Plain Ctrl tap first, then Ctrl+digit within the double-click time.
        let ctrl_then_digit = [
            (CtrlDown, 0),
            (CtrlUp, 50),
            (CtrlDown, 130),
            (Other, 160),
            (CtrlUp, 200),
        ];
        assert_eq!(recognized(&ctrl_then_digit), 0);
    }

    #[test]
    fn a_key_or_a_click_between_the_presses_starts_again() {
        let mut inputs = presses(2);
        inputs.insert(2, (Other, 150));
        assert_eq!(recognized(&inputs), 0);
        // The second press was a first one, so one more is enough.
        inputs.extend([(CtrlDown, 400), (CtrlUp, 450)]);
        assert_eq!(recognized(&inputs), 1);
    }

    #[test]
    fn the_second_press_has_to_follow_in_time() {
        let second_at = |at| {
            let inputs = [
                (CtrlDown, 0),
                (CtrlUp, 60),
                (CtrlDown, at),
                (CtrlUp, at + 60),
            ];
            recognized(&inputs)
        };
        assert_eq!(second_at(LIMIT), 1);
        assert_eq!(second_at(LIMIT + 1), 0);
    }

    #[test]
    fn a_long_press_does_not_count() {
        let long_first = [(CtrlDown, 0), (CtrlUp, 501), (CtrlDown, 502), (CtrlUp, 560)];
        let long_second = [(CtrlDown, 0), (CtrlUp, 60), (CtrlDown, 200), (CtrlUp, 701)];
        assert_eq!(recognized(&long_first), 0);
        assert_eq!(recognized(&long_second), 0);
    }

    #[test]
    fn a_held_key_is_one_press() {
        let held = [(CtrlDown, 0), (CtrlDown, 30), (CtrlDown, 60), (CtrlUp, 90)];
        assert_eq!(recognized(&held), 0);
        // Still held after another key: this is no new press either.
        let held_after_copying = [
            (CtrlDown, 0),
            (Other, 40),
            (CtrlDown, 80),
            (CtrlUp, 120),
            (CtrlDown, 200),
            (CtrlUp, 260),
        ];
        assert_eq!(recognized(&held_after_copying), 0);
    }

    #[test]
    fn the_clock_may_start_again_at_zero() {
        let start = u32::MAX - 100;
        let inputs: Vec<_> = presses(2)
            .into_iter()
            .map(|(input, at)| (input, start.wrapping_add(at)))
            .collect();
        assert_eq!(recognized(&inputs), 1);
    }

    #[test]
    fn after_it_has_expired_two_presses_are_needed_again() {
        let mut gesture = DoubleCtrl::default();
        assert_eq!(recognized_by(&mut gesture, &presses(1)), 0);
        assert!(gesture.is_waiting());
        gesture.expire();
        assert!(!gesture.is_waiting());
        assert_eq!(recognized_by(&mut gesture, &presses(1)), 0);
        gesture.expire();
        assert_eq!(recognized_by(&mut gesture, &presses(2)), 1);
    }
}

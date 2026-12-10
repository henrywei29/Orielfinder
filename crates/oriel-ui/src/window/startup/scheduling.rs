#[derive(Clone, Copy)]
pub(super) enum Queue {
    Input,
    Timer,
}

/// Finish a dispatched turn without painting between pending input messages.
pub(super) fn finish_turn<M>(
    frame: bool,
    timer: bool,
    mut next: impl FnMut(Queue) -> Option<M>,
    mut dispatch: impl FnMut(&M) -> bool,
    paint: impl FnOnce(),
) -> bool {
    if frame {
        while let Some(msg) = next(Queue::Input) {
            if !dispatch(&msg) {
                return false;
            }
        }
    }
    if frame || timer {
        if let Some(msg) = next(Queue::Timer) {
            if !dispatch(&msg) {
                return false;
            }
        }
    }
    paint();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::VecDeque};

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Message {
        Input(u8),
        Timer(u8),
        Posted,
        Quit,
        Paint,
    }
    use Message::*;

    fn run(messages: &[Message], frame: bool, timer: bool) -> (bool, Vec<Message>, Vec<Message>) {
        let queue = RefCell::new(VecDeque::from(messages.to_vec()));
        let events = RefCell::new(Vec::new());
        let running = finish_turn(
            frame,
            timer,
            |kind| {
                let mut queue = queue.borrow_mut();
                // Like PeekMessageW, quit bypasses the category filter.
                let index = queue.iter().position(|msg| {
                    matches!(msg, Quit)
                        || matches!(
                            (kind, msg),
                            (Queue::Input, Input(_)) | (Queue::Timer, Timer(_))
                        )
                })?;
                queue.remove(index)
            },
            |msg| {
                events.borrow_mut().push(*msg);
                *msg != Quit
            },
            || events.borrow_mut().push(Paint),
        );
        (running, events.into_inner(), queue.into_inner().into())
    }

    #[test]
    fn frame_drains_all_input_then_one_timer_then_paints() {
        let (running, events, pending) = run(
            &[
                Posted,
                Timer(1),
                Input(1),
                Input(2),
                Input(3),
                Input(4),
                Input(5),
                Timer(2),
            ],
            true,
            false,
        );
        assert!(running);
        assert_eq!(
            events,
            [
                Input(1),
                Input(2),
                Input(3),
                Input(4),
                Input(5),
                Timer(1),
                Paint
            ]
        );
        assert_eq!(pending, [Posted, Timer(2)]);
    }

    #[test]
    fn frame_without_input_still_gives_only_one_timer_a_turn() {
        let (running, events, pending) = run(&[Timer(1), Timer(2)], true, false);
        assert!(running);
        assert_eq!(events, [Timer(1), Paint]);
        assert_eq!(pending, [Timer(2)]);
    }

    #[test]
    fn frame_with_no_pending_messages_paints_once() {
        assert_eq!(run(&[], true, false), (true, vec![Paint], vec![]));
    }

    #[test]
    fn quit_during_input_drain_stops_before_timer_and_paint() {
        let (running, events, pending) = run(&[Input(1), Quit, Input(2), Timer(1)], true, false);
        assert!(!running);
        assert_eq!(events, [Input(1), Quit]);
        assert_eq!(pending, [Input(2), Timer(1)]);
    }

    #[test]
    fn quit_during_timer_turn_stops_before_paint() {
        let (running, events, pending) = run(&[Quit, Timer(1)], false, true);
        assert!(!running);
        assert_eq!(events, [Quit]);
        assert_eq!(pending, [Timer(1)]);
    }

    #[test]
    fn ordinary_turn_keeps_existing_scheduling() {
        let (running, events, pending) = run(&[Input(1), Timer(1)], false, false);
        assert!(running);
        assert_eq!(events, [Paint]);
        assert_eq!(pending, [Input(1), Timer(1)]);
    }

    #[test]
    fn scroll_hook_keeps_its_single_timer_turn() {
        let (running, events, pending) = run(&[Input(1), Timer(1), Timer(2)], false, true);
        assert!(running);
        assert_eq!(events, [Timer(1), Paint]);
        assert_eq!(pending, [Input(1), Timer(2)]);
    }
}

//! What each key does in the search window. Pure: a key and the state of the text
//! box in, a command out. Every other key belongs to the text box.

use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Something that can be done with a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Open,
    OpenAsAdmin,
    /// Show the result in its folder, in a main window.
    Reveal,
    Menu,
    Copy,
    Cut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Movement {
    Previous,
    Next,
    PreviousPage,
    NextPage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeyCommand {
    Move(Movement),
    Act(Action),
    /// Opens the Nth visible complete row on screen (`1..=9`), like clicking it.
    OpenNumber(u8),
    /// Opens or closes the preview of the selected result.
    Preview,
    Close,
    /// A key without a use here. The text box would answer it with a beep.
    Nothing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// State of the text box that decides who gets a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct TextBox {
    /// An input method is composing text. It needs the arrows, Enter and Esc itself.
    pub composing: bool,
    /// The caret is behind the last character and nothing is selected.
    pub caret_at_end: bool,
    pub has_selection: bool,
}

/// `None` leaves the key to the text box.
pub(super) fn key_command(
    key: VIRTUAL_KEY,
    modifiers: Modifiers,
    text_box: TextBox,
) -> Option<KeyCommand> {
    if text_box.composing {
        return None;
    }
    match modifiers {
        Modifiers {
            ctrl: false,
            shift: false,
            alt: false,
        } => plain_key(key, text_box),
        Modifiers {
            ctrl: true,
            shift: false,
            alt: false,
        } => ctrl_key(key, text_box),
        Modifiers {
            ctrl: true,
            shift: true,
            alt: false,
        } => (key == VK_RETURN).then_some(KeyCommand::Act(Action::OpenAsAdmin)),
        Modifiers {
            ctrl: false,
            shift: false,
            alt: true,
        } => (key == VK_P).then_some(KeyCommand::Preview),
        _ => None,
    }
    .or_else(|| beeps(key).then_some(KeyCommand::Nothing))
}

fn plain_key(key: VIRTUAL_KEY, text_box: TextBox) -> Option<KeyCommand> {
    Some(match key {
        VK_UP => KeyCommand::Move(Movement::Previous),
        VK_DOWN => KeyCommand::Move(Movement::Next),
        VK_PRIOR => KeyCommand::Move(Movement::PreviousPage),
        VK_NEXT => KeyCommand::Move(Movement::NextPage),
        VK_RETURN => KeyCommand::Act(Action::Open),
        VK_RIGHT if text_box.caret_at_end => KeyCommand::Act(Action::Menu),
        VK_ESCAPE => KeyCommand::Close,
        _ => return None,
    })
}

fn ctrl_key(key: VIRTUAL_KEY, text_box: TextBox) -> Option<KeyCommand> {
    if let Some(number) = digit_one_to_nine(key) {
        return Some(KeyCommand::OpenNumber(number));
    }
    Some(match key {
        VK_P => KeyCommand::Move(Movement::Previous),
        VK_N => KeyCommand::Move(Movement::Next),
        VK_RETURN => KeyCommand::Act(Action::Reveal),
        VK_O => KeyCommand::Act(Action::Menu),
        VK_C if !text_box.has_selection => KeyCommand::Act(Action::Copy),
        VK_X if !text_box.has_selection => KeyCommand::Act(Action::Cut),
        _ => return None,
    })
}

fn digit_one_to_nine(key: VIRTUAL_KEY) -> Option<u8> {
    if key.0 >= VK_1.0 && key.0 <= VK_9.0 {
        Some((key.0 - VK_1.0 + 1) as u8)
    } else if key.0 >= VK_NUMPAD1.0 && key.0 <= VK_NUMPAD9.0 {
        Some((key.0 - VK_NUMPAD1.0 + 1) as u8)
    } else {
        None
    }
}

/// Keys that a text box of one line only answers with a beep.
fn beeps(key: VIRTUAL_KEY) -> bool {
    matches!(key, VK_RETURN | VK_ESCAPE | VK_TAB)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers {
        ctrl: false,
        shift: false,
        alt: false,
    };
    const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
    const CTRL_SHIFT: Modifiers = Modifiers {
        shift: true,
        ..CTRL
    };
    const ALT: Modifiers = Modifiers { alt: true, ..NONE };
    const TYPING: TextBox = TextBox {
        composing: false,
        caret_at_end: true,
        has_selection: false,
    };

    const SPECIAL_KEYS: [(Modifiers, VIRTUAL_KEY, KeyCommand); 16] = [
        (CTRL, VK_C, KeyCommand::Act(Action::Copy)),
        (CTRL, VK_X, KeyCommand::Act(Action::Cut)),
        (NONE, VK_UP, KeyCommand::Move(Movement::Previous)),
        (NONE, VK_DOWN, KeyCommand::Move(Movement::Next)),
        (CTRL, VK_P, KeyCommand::Move(Movement::Previous)),
        (CTRL, VK_N, KeyCommand::Move(Movement::Next)),
        (NONE, VK_PRIOR, KeyCommand::Move(Movement::PreviousPage)),
        (NONE, VK_NEXT, KeyCommand::Move(Movement::NextPage)),
        (NONE, VK_RETURN, KeyCommand::Act(Action::Open)),
        (CTRL, VK_RETURN, KeyCommand::Act(Action::Reveal)),
        (CTRL_SHIFT, VK_RETURN, KeyCommand::Act(Action::OpenAsAdmin)),
        (NONE, VK_RIGHT, KeyCommand::Act(Action::Menu)),
        (CTRL, VK_O, KeyCommand::Act(Action::Menu)),
        (ALT, VK_P, KeyCommand::Preview),
        (NONE, VK_ESCAPE, KeyCommand::Close),
        (NONE, VK_TAB, KeyCommand::Nothing),
    ];

    #[test]
    fn every_key_of_the_window_has_its_command() {
        for (modifiers, key, command) in SPECIAL_KEYS {
            let result = key_command(key, modifiers, TYPING);
            assert_eq!(result, Some(command), "{modifiers:?} {key:?}");
        }
    }

    #[test]
    fn an_input_method_that_is_composing_gets_every_key() {
        let composing = TextBox {
            composing: true,
            ..TYPING
        };
        for (modifiers, key, _) in SPECIAL_KEYS {
            assert_eq!(key_command(key, modifiers, composing), None, "{key:?}");
        }
    }

    #[test]
    fn right_moves_the_caret_until_it_is_at_the_end() {
        let inside = TextBox {
            caret_at_end: false,
            ..TYPING
        };
        assert_eq!(key_command(VK_RIGHT, NONE, inside), None);
    }

    #[test]
    fn keys_for_editing_stay_with_the_text_box() {
        let plain = [VK_SPACE, VK_LEFT, VK_HOME, VK_END, VK_BACK, VK_DELETE, VK_A];
        for key in plain {
            assert_eq!(key_command(key, NONE, TYPING), None, "{key:?}");
        }
        let with_ctrl = [VK_A, VK_V, VK_Z, VK_LEFT, VK_RIGHT, VK_BACK];
        for key in with_ctrl {
            assert_eq!(key_command(key, CTRL, TYPING), None, "{key:?}");
        }
    }

    #[test]
    fn copying_and_cutting_selected_text_stays_with_the_text_box() {
        let selected = TextBox {
            has_selection: true,
            ..TextBox::default()
        };
        for key in [VK_C, VK_X] {
            assert_eq!(key_command(key, CTRL, selected), None);
        }
    }

    #[test]
    fn ctrl_digits_open_numbered_rows_from_both_main_keyboard_and_numpad() {
        for number in 1u8..=9 {
            let main = VIRTUAL_KEY(VK_1.0 + u16::from(number - 1));
            let numpad = VIRTUAL_KEY(VK_NUMPAD1.0 + u16::from(number - 1));
            assert_eq!(
                key_command(main, CTRL, TYPING),
                Some(KeyCommand::OpenNumber(number))
            );
            assert_eq!(
                key_command(numpad, CTRL, TYPING),
                Some(KeyCommand::OpenNumber(number))
            );
            assert_eq!(key_command(main, NONE, TYPING), None);
            assert_eq!(key_command(numpad, NONE, TYPING), None);

            let composing = TextBox {
                composing: true,
                ..TYPING
            };
            assert_eq!(key_command(main, CTRL, composing), None);
            assert_eq!(key_command(numpad, CTRL, composing), None);
        }
        assert_eq!(key_command(VK_0, CTRL, TYPING), None);
        assert_eq!(key_command(VK_NUMPAD0, CTRL, TYPING), None);
    }

    #[test]
    fn other_combinations_are_left_alone() {
        let shift = Modifiers {
            shift: true,
            ..NONE
        };
        // AltGr arrives as Ctrl and Alt together. It types characters.
        let alt_gr = Modifiers { alt: true, ..CTRL };
        for modifiers in [CTRL_SHIFT, alt_gr] {
            for key in [VK_P, VK_N, VK_O, VK_1, VK_9, VK_NUMPAD2] {
                assert_eq!(key_command(key, modifiers, TYPING), None, "{modifiers:?}");
            }
        }
        assert_eq!(key_command(VK_RIGHT, shift, TYPING), None);
        assert_eq!(key_command(VK_F4, ALT, TYPING), None);
        assert_eq!(
            key_command(VK_RETURN, shift, TYPING),
            Some(KeyCommand::Nothing)
        );
    }
}

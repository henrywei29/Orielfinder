//! The shortcut that opens the search window, as it is saved and shown.

use crate::{command::KeyChord, strings::Strings};
use oriel_core::catalogue::Key;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
};

/// What the setting contains for it.
const DOUBLE_CTRL: &str = "DoubleCtrl";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::window) enum Shortcut {
    DoubleCtrl,
    Keys(KeyChord),
}

impl Shortcut {
    /// A text that nobody can use stands for the default.
    pub fn from_setting(text: &str) -> Self {
        text.parse::<KeyChord>()
            .ok()
            .and_then(Self::from_keys)
            .unwrap_or(Self::DoubleCtrl)
    }

    /// These keys no longer reach any other program. So a letter alone cannot be used:
    /// nobody could type it any more.
    pub fn from_keys(keys: KeyChord) -> Option<Self> {
        let is_function_key = (0x70..=0x87).contains(&keys.vk);
        let usable = !keys.modifier_only() && (keys.ctrl || keys.alt || is_function_key);
        usable.then_some(Self::Keys(keys))
    }

    pub fn as_setting(self) -> String {
        match self {
            Self::DoubleCtrl => DOUBLE_CTRL.to_owned(),
            Self::Keys(keys) => keys.to_string(),
        }
    }

    pub fn shown(self, strings: &Strings) -> String {
        match self {
            Self::DoubleCtrl => strings.t(Key::Settings_SearchWindowDoubleCtrl).to_owned(),
            Self::Keys(keys) => keys.to_string(),
        }
    }
}

/// For `RegisterHotKey`. Holding the keys down does not open and close the window
/// again and again.
pub(super) fn hot_key_modifiers(keys: KeyChord) -> HOT_KEY_MODIFIERS {
    [
        (keys.ctrl, MOD_CONTROL),
        (keys.alt, MOD_ALT),
        (keys.shift, MOD_SHIFT),
    ]
    .into_iter()
    .filter(|&(is_used, _)| is_used)
    .fold(MOD_NOREPEAT, |all, (_, modifier)| all | modifier)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_combination_survives_saving() {
        for text in ["Ctrl+Alt+Space", "Alt+Space", "F9", "Shift+F1", "Ctrl+F24"] {
            let shortcut = Shortcut::from_setting(text);
            assert_eq!(shortcut, Shortcut::Keys(text.parse().unwrap()));
            assert_eq!(shortcut.as_setting(), text);
        }
    }

    #[test]
    fn everything_else_is_ctrl_twice() {
        for text in [
            "DoubleCtrl",
            "",
            "K",
            "Shift+K",
            "Space",
            "Ctrl+Nothing",
            "Win+K",
        ] {
            assert_eq!(Shortcut::from_setting(text), Shortcut::DoubleCtrl, "{text}");
        }
        assert_eq!(Shortcut::DoubleCtrl.as_setting(), "DoubleCtrl");
    }

    #[test]
    fn a_modifier_alone_is_no_combination() {
        let ctrl_alone = KeyChord {
            ctrl: true,
            alt: false,
            shift: false,
            vk: 0x11,
        };
        assert_eq!(Shortcut::from_keys(ctrl_alone), None);
    }

    #[test]
    fn windows_gets_exactly_the_modifiers_that_were_chosen() {
        let modifiers = |text: &str| hot_key_modifiers(text.parse().unwrap());
        assert_eq!(modifiers("F9"), MOD_NOREPEAT);
        assert_eq!(modifiers("Ctrl+K"), MOD_NOREPEAT | MOD_CONTROL);
        assert_eq!(
            modifiers("Ctrl+Shift+Alt+K"),
            MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT | MOD_ALT
        );
    }
}

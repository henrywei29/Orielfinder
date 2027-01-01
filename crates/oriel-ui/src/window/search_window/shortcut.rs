//! The shortcut that opens the search window, as it is saved and shown.

use crate::{command::KeyChord, strings::Strings};
use oriel_core::{catalogue::Key, settings::Settings};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
};

pub(in crate::window) const PRESETS: [&str; 3] = ["Ctrl+Alt+K", "Ctrl+Alt+J", "Ctrl+Alt+F"];

const DOUBLE_CTRL: &str = "DoubleCtrl";
const MODE: &str = "SearchWindowShortcutMode";
const LAST_KEYS: &str = "SearchWindowLastShortcut";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::window) struct Shortcuts {
    pub double_ctrl: bool,
    pub keys: Option<KeyChord>,
}

impl Shortcuts {
    pub fn read(settings: &Settings) -> Self {
        let mode = settings.string_value(MODE);
        let primary = Shortcut::from_setting(settings.search_window_shortcut());
        Self {
            double_ctrl: mode != Some("None")
                && (primary == Shortcut::DoubleCtrl || mode == Some("Both")),
            keys: match primary {
                Shortcut::Keys(keys) if mode != Some("None") => Some(keys),
                _ => None,
            },
        }
    }

    fn custom_keys(self) -> Option<KeyChord> {
        self.keys
            .filter(|keys| !PRESETS.contains(&keys.to_string().as_str()))
    }

    pub fn last_keys(self, settings: &Settings) -> Option<KeyChord> {
        // An older version only saved the active combination.
        if let Some(keys) = self.custom_keys() {
            return Some(keys);
        }
        match Shortcut::from_setting(settings.string_value(LAST_KEYS)?) {
            Shortcut::Keys(keys) => Some(keys),
            Shortcut::DoubleCtrl => None,
        }
    }

    pub fn save(self, settings: &mut Settings) {
        // Picking a preset or None must keep the user's recording in the picker.
        let last = self
            .custom_keys()
            .or_else(|| Self::read(settings).custom_keys());
        // Older builds can read one active shortcut. Never put a disabled chord there.
        let primary = self.keys.map_or(Shortcut::DoubleCtrl, Shortcut::Keys);
        let mode = match (self.double_ctrl, self.keys) {
            (true, Some(_)) => "Both",
            (false, None) => "None",
            _ => "Single",
        };
        settings.set_string("SearchWindowShortcut", &primary.as_setting());
        settings.set_string(MODE, mode);
        if let Some(keys) = last {
            settings.set_string(LAST_KEYS, &keys.to_string());
        }
    }

    pub fn hint(self, taken: bool) -> Option<Shortcut> {
        if self.double_ctrl {
            Some(Shortcut::DoubleCtrl)
        } else {
            self.keys.filter(|_| !taken).map(Shortcut::Keys)
        }
    }

    pub fn reset(settings: &mut Settings) {
        settings.remove("SearchWindowShortcut");
        settings.remove(MODE);
        settings.remove(LAST_KEYS);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::window) enum Shortcut {
    DoubleCtrl,
    Keys(KeyChord),
}

impl Shortcut {
    /// A text that nobody can use stands for the default.
    pub fn from_setting(text: &str) -> Self {
        if text == DOUBLE_CTRL || text.is_empty() {
            return Self::DoubleCtrl;
        }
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

/// Holding the keys must not turn one press into a request for all results.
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
    fn legacy_and_new_shortcut_modes_keep_the_requested_listeners() {
        let mut settings = Settings::default();
        for old in ["DoubleCtrl", "F9", "Ctrl+Alt+K", "bad"] {
            settings.set_string("SearchWindowShortcut", old);
            let shortcuts = Shortcuts::read(&settings);
            assert_eq!(shortcuts.double_ctrl, matches!(old, "DoubleCtrl" | "bad"));
            assert_eq!(shortcuts.keys, old.parse().ok());
        }
        let chord = "Ctrl+Alt+F9".parse().unwrap();
        for double_ctrl in [true, false] {
            for keys in [Some(chord), None] {
                let shortcuts = Shortcuts { double_ctrl, keys };
                shortcuts.save(&mut settings);
                assert_eq!(Shortcuts::read(&settings), shortcuts);
                assert_eq!(shortcuts.hint(true).is_some(), double_ctrl);
                assert_eq!(
                    shortcuts.hint(false).is_some(),
                    double_ctrl || keys.is_some()
                );
                let old = if keys.is_some() {
                    "Ctrl+Alt+F9"
                } else {
                    "DoubleCtrl"
                };
                assert_eq!(settings.search_window_shortcut(), old);
                assert_eq!(shortcuts.last_keys(&settings), Some(chord));
            }
        }
        Shortcuts::reset(&mut settings);
        assert_eq!(
            Shortcuts::read(&settings),
            Shortcuts::read(&Settings::default())
        );
        assert_eq!(Shortcuts::read(&settings).last_keys(&settings), None);
    }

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

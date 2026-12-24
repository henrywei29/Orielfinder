use oriel_core::catalogue::{format_current, Key};
use std::{fmt, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub vk: u16,
}

const KEY_NAMES: &[(u16, &str)] = &[
    (8, "Back"),
    (9, "Tab"),
    (13, "Enter"),
    (27, "Escape"),
    (32, "Space"),
    (33, "PageUp"),
    (34, "PageDown"),
    (35, "End"),
    (36, "Home"),
    (37, "Left"),
    (38, "Up"),
    (39, "Right"),
    (40, "Down"),
    (44, "PrintScreen"),
    (45, "Insert"),
    (46, "Delete"),
    (106, "Multiply"),
    (107, "Add"),
    (108, "Separator"),
    (109, "Subtract"),
    (110, "Decimal"),
    (111, "Divide"),
    (186, ";"),
    (187, "="),
    (188, ","),
    (189, "-"),
    (190, "."),
    (191, "/"),
    (192, "\u{60}"),
    (219, "["),
    (220, "\\"),
    (221, "]"),
    (222, "'"),
];

impl KeyChord {
    /// M7.1 OEM scan-code fallback shared by dispatch and the settings recorder.
    pub(crate) fn ime_fallback(self, scan_code: u8) -> Option<Self> {
        let vk = match scan_code {
            41 => 192,
            40 => 222,
            51 => 188,
            _ => return None,
        };
        Some(Self { vk, ..self })
    }
    pub fn bare(self, vk: u16) -> bool {
        self.vk == vk && !self.ctrl && !self.shift && !self.alt
    }

    pub fn shift_slash(self) -> bool {
        self.vk == 191 && self.shift && !self.ctrl && !self.alt
    }

    pub fn modifier_only(self) -> bool {
        matches!(self.vk, 0x10..=0x12 | 0x5b..=0x5c | 0xa0..=0xa5)
    }
}

fn parse_key(name: &str) -> Option<u16> {
    let upper = name.to_ascii_uppercase();
    match upper.as_str() {
        "BACKSPACE" => Some(8),
        "RETURN" => Some(13),
        "ESC" => Some(27),
        "DEL" => Some(46),
        "INS" => Some(45),
        "PLUS" => Some(187),
        "MINUS" => Some(189),
        _ if upper.len() == 1 && upper.as_bytes()[0].is_ascii_alphanumeric() => {
            Some(u16::from(upper.as_bytes()[0]))
        }
        _ => {
            if let Some(n) = upper.strip_prefix("F").and_then(|n| n.parse::<u16>().ok()) {
                return (1..=24).contains(&n).then(|| 111 + n);
            }
            if let Some(n) = upper
                .strip_prefix("NUMBERPAD")
                .or_else(|| upper.strip_prefix("NUMPAD"))
            {
                return n.parse::<u16>().ok().filter(|n| *n <= 9).map(|n| 96 + n);
            }
            KEY_NAMES
                .iter()
                .find(|(_, key)| name.eq_ignore_ascii_case(key))
                .map(|&(vk, _)| vk)
        }
    }
}

impl FromStr for KeyChord {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (modifiers, key) = s.rsplit_once('+').unwrap_or(("", s));
        let mut chord = Self {
            ctrl: false,
            alt: false,
            shift: false,
            vk: parse_key(key.trim())
                .ok_or_else(|| format_current(Key::Text_chord_1, &[&(key)]))?,
        };
        if s.contains('+') {
            for part in modifiers.split('+') {
                let flag = match part.trim().to_ascii_lowercase().as_str() {
                    "ctrl" | "control" => &mut chord.ctrl,
                    "shift" => &mut chord.shift,
                    "alt" => &mut chord.alt,
                    _ => return Err(format_current(Key::Text_chord_2, &[&(part)])),
                };
                if std::mem::replace(flag, true) {
                    return Err(format_current(Key::Text_chord_3, &[&(part)]));
                }
            }
        }
        Ok(chord)
    }
}

impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.ctrl, "Ctrl+"),
            (self.shift, "Shift+"),
            (self.alt, "Alt+"),
        ] {
            if on {
                f.write_str(name)?;
            }
        }
        match self.vk {
            48..=57 | 65..=90 => write!(f, "{}", char::from(self.vk as u8)),
            96..=105 => write!(f, "NumberPad{}", self.vk - 96),
            112..=135 => write!(f, "F{}", self.vk - 111),
            vk => match KEY_NAMES.iter().find(|(key, _)| *key == vk) {
                Some((_, name)) => f.write_str(name),
                None => write!(f, "VK{vk}"),
            },
        }
    }
}

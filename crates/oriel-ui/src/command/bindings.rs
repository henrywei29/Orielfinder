use super::{entry, Command, CommandEntry, KeyChord, REGISTRY};
use oriel_core::settings::{key_bindings_json, Settings, KEY_BINDINGS_JSON};
use std::collections::{HashMap, HashSet};

/// Overrides are stored separately from the static table. An empty list unbinds a command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bindings(HashMap<&'static str, Vec<KeyChord>>);

fn defaults(entry: &CommandEntry) -> impl Iterator<Item = KeyChord> + '_ {
    entry.default_keys.iter().filter_map(|key| key.parse().ok())
}

impl Bindings {
    pub fn keys(&self, id: &str) -> Vec<KeyChord> {
        if let Some(keys) = self.0.get(id) {
            return keys.clone();
        }
        entry(id).into_iter().flat_map(defaults).collect()
    }

    pub fn first_text(&self, id: &str) -> Option<String> {
        if let Some(keys) = self.0.get(id) {
            return keys.first().map(ToString::to_string);
        }
        entry(id)?.default_keys.first().map(|key| (*key).to_owned())
    }

    pub fn with_shortcut(&self, label: &str, id: &str, separator: &str) -> String {
        self.first_text(id).map_or_else(
            || label.to_owned(),
            |key| format!("{label}{separator}{key}"),
        )
    }

    pub fn set(&mut self, id: &str, mut keys: Vec<KeyChord>) -> bool {
        let Some(entry) = entry(id).filter(|entry| entry.remappable) else {
            return false;
        };
        keys.retain(|key| !key.bare(122));
        if defaults(entry).eq(keys.iter().copied()) {
            self.0.remove(entry.id);
        } else {
            self.0.insert(entry.id, keys);
        }
        true
    }

    fn release_claimed_defaults(&mut self, overridden: &HashSet<&'static str>) {
        let claimed: HashSet<_> = overridden.iter().flat_map(|id| self.keys(id)).collect();
        for entry in REGISTRY {
            if entry.remappable && !overridden.contains(entry.id) {
                self.set(
                    entry.id,
                    defaults(entry)
                        .filter(|key| !claimed.contains(key))
                        .collect(),
                );
            }
        }
    }

    pub fn from_json(json: &str) -> std::io::Result<Self> {
        let mut bindings = Self::default();
        if json.is_empty() {
            return Ok(bindings);
        }
        let mut overridden = HashSet::new();
        for (id, keys) in key_bindings_json::decode(json)? {
            if let Some(entry) = entry(&id).filter(|entry| entry.remappable) {
                bindings.set(
                    entry.id,
                    keys.iter().filter_map(|key| key.parse().ok()).collect(),
                );
                overridden.insert(entry.id);
            }
        }
        bindings.release_claimed_defaults(&overridden);
        Ok(bindings)
    }

    /// Returns whether a malformed setting in the already-loaded store was cleared.
    pub fn load(settings: &mut Settings) -> (Self, bool) {
        match Self::from_json(settings.string_value(KEY_BINDINGS_JSON).unwrap_or_default()) {
            Ok(bindings) => (bindings, false),
            Err(_) => {
                settings.set_string(KEY_BINDINGS_JSON, "");
                (Self::default(), true)
            }
        }
    }

    pub fn to_json(&self) -> String {
        let rows: Vec<_> = REGISTRY
            .iter()
            .filter_map(|entry| {
                self.0
                    .get(entry.id)
                    .map(|keys| (entry.id, keys.iter().map(ToString::to_string).collect()))
            })
            .collect();
        key_bindings_json::encode(&rows)
    }
}

#[derive(Default)]
pub struct ShortcutIndex(HashMap<KeyChord, &'static CommandEntry>);

impl ShortcutIndex {
    pub fn new(bindings: &Bindings, mut duplicate: impl FnMut(KeyChord, &str, &str)) -> Self {
        let mut index: HashMap<KeyChord, &'static CommandEntry> = HashMap::new();
        for entry in REGISTRY {
            let insert = |key| match index.entry(key) {
                std::collections::hash_map::Entry::Occupied(first) => {
                    duplicate(key, first.get().id, entry.id);
                }
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(entry);
                }
            };
            if let Some(keys) = bindings.0.get(entry.id) {
                keys.iter().copied().for_each(insert);
            } else {
                defaults(entry).for_each(insert);
            }
        }
        Self(index)
    }

    pub fn resolve(&self, chord: KeyChord, scan_code: u8) -> Option<&'static CommandEntry> {
        if chord.modifier_only() {
            return None;
        }
        self.0.get(&chord).copied().or_else(|| {
            let vk = match scan_code {
                41 => 192,
                40 => 222,
                51 => 188,
                _ => return None,
            };
            self.0.get(&KeyChord { vk, ..chord }).copied()
        })
    }
}

pub fn protected_in_edit(chord: KeyChord, command: Option<&Command>) -> bool {
    (chord.ctrl && !chord.shift && !chord.alt && chord.vk == u16::from(b'A'))
        || chord.bare(112)
        || chord.shift_slash()
        || command.is_some_and(Command::text_sensitive)
}

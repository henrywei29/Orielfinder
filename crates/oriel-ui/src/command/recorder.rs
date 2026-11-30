use super::{entry, Bindings, KeyChord, REGISTRY};
use crate::strings::Strings;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Conflict {
    None,
    SystemReserved,
    Structural,
    AlreadyAssigned {
        command: &'static str,
        display_name: &'static str,
    },
}

pub fn check_conflict(key: &str, target: &str, editing: &Bindings, strings: &Strings) -> Conflict {
    if key
        .trim()
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("Win+"))
    {
        return Conflict::SystemReserved;
    }
    let Ok(chord) = key.parse::<KeyChord>() else {
        return Conflict::None;
    };
    if [
        "Alt+F4",
        "Alt+Tab",
        "Alt+Space",
        "Ctrl+Alt+Delete",
        "Ctrl+Shift+Escape",
        "Ctrl+Escape",
        "PrintScreen",
    ]
    .iter()
    .any(|key| key.parse().ok() == Some(chord))
    {
        return Conflict::SystemReserved;
    }
    if entry(target).is_some_and(|entry| !entry.remappable)
        || chord.bare(122)
        || [8, 9, 13, 27, 35, 36, 37, 38, 39, 40]
            .iter()
            .any(|&vk| chord.bare(vk))
    {
        return Conflict::Structural;
    }
    REGISTRY
        .iter()
        .find(|entry| entry.id != target && editing.keys(entry.id).contains(&chord))
        .map_or(Conflict::None, |entry| Conflict::AlreadyAssigned {
            command: entry.id,
            display_name: entry.display_name(strings),
        })
}

#[derive(Clone, Debug)]
pub struct BindingEditor {
    saved: Bindings,
    pub editing: Bindings,
}

impl BindingEditor {
    pub fn new(saved: Bindings) -> Self {
        Self {
            editing: saved.clone(),
            saved,
        }
    }

    pub fn changed(&self) -> bool {
        self.editing != self.saved
    }

    pub fn reset(&mut self, id: &str) -> bool {
        self.editing.set(id, Bindings::default().keys(id))
    }

    pub fn reset_all(&mut self) {
        self.editing = Bindings::default();
    }

    pub fn unbind(&mut self, id: &str) -> bool {
        self.editing.set(id, Vec::new())
    }

    pub fn remove(&mut self, id: &str, key: KeyChord) -> bool {
        let mut keys = self.editing.keys(id);
        keys.retain(|&assigned| assigned != key);
        self.editing.set(id, keys)
    }

    pub fn discard(&mut self) {
        self.editing = self.saved.clone();
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RecordOutcome {
    Ignored,
    Cancelled,
    Warning(Conflict),
    OfferReplace(Conflict),
    Set,
}

/// Appends a recorded key. Replacing a conflict releases that key from its prior owners.
#[derive(Default)]
pub struct Recorder {
    target: Option<&'static str>,
    pending: Option<KeyChord>,
}

impl Recorder {
    pub fn start(&mut self, id: &str) -> bool {
        self.pending = None;
        self.target = entry(id)
            .filter(|entry| entry.remappable)
            .map(|entry| entry.id);
        self.active()
    }

    pub fn active(&self) -> bool {
        self.target.is_some()
    }

    pub fn cancel(&mut self) {
        *self = Self::default();
    }

    pub fn key(
        &mut self,
        chord: KeyChord,
        editor: &mut BindingEditor,
        strings: &Strings,
    ) -> RecordOutcome {
        let Some(target) = self.target else {
            return RecordOutcome::Ignored;
        };
        if chord.vk == 27 {
            self.cancel();
            return RecordOutcome::Cancelled;
        }
        let key = chord.to_string();
        if chord.modifier_only() || key.parse::<KeyChord>().is_err() {
            return RecordOutcome::Ignored;
        }
        self.pending = None;
        match check_conflict(&key, target, &editor.editing, strings) {
            Conflict::None => self.set(target, chord, editor),
            conflict @ Conflict::AlreadyAssigned { .. } => {
                self.pending = Some(chord);
                RecordOutcome::OfferReplace(conflict)
            }
            conflict => RecordOutcome::Warning(conflict),
        }
    }

    pub fn replace(&mut self, editor: &mut BindingEditor) -> RecordOutcome {
        let (Some(target), Some(chord)) = (self.target, self.pending) else {
            return RecordOutcome::Ignored;
        };
        for entry in REGISTRY {
            if entry.id != target && editor.editing.keys(entry.id).contains(&chord) {
                editor.remove(entry.id, chord);
            }
        }
        self.set(target, chord, editor)
    }

    fn set(&mut self, target: &str, chord: KeyChord, editor: &mut BindingEditor) -> RecordOutcome {
        let mut keys = editor.editing.keys(target);
        if !keys.contains(&chord) {
            keys.push(chord);
        }
        editor.editing.set(target, keys);
        self.cancel();
        RecordOutcome::Set
    }
}

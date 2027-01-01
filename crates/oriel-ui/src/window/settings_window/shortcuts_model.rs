//! UI state over M7.1. Recording/conflict/default semantics belong to command::Recorder.
use crate::{
    command::{
        BindingEditor, Bindings, Category, Conflict, KeyChord, RecordOutcome, Recorder, REGISTRY,
    },
    controls::Page,
    strings::Strings,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Destination {
    Page(Page),
    Close,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Prompt {
    ResetAll,
    Discard,
    Leave(Destination),
}
pub(super) struct Editor {
    pub bindings: BindingEditor,
    recorder: Recorder,
    pub target: Option<&'static str>,
    pub pending: Option<KeyChord>,
    pub chord: Option<KeyChord>,
    pub conflict: Conflict,
    pub prompt: Option<Prompt>,
    pub saving: bool,
    pub saved: bool,
    pub failed: bool,
    publish_gate: fn(bool),
}
impl Editor {
    pub fn new(bindings: Bindings, publish_gate: fn(bool)) -> Self {
        Self {
            bindings: BindingEditor::new(bindings),
            recorder: Recorder::default(),
            target: None,
            pending: None,
            chord: None,
            conflict: Conflict::None,
            prompt: None,
            saving: false,
            saved: false,
            failed: false,
            publish_gate,
        }
    }
    pub fn recording(&self) -> bool {
        self.recorder.active()
    }
    pub fn editable(&self) -> bool {
        !self.saving && self.prompt.is_none()
    }
    pub fn cancel_recording(&mut self) {
        self.recorder.cancel();
        self.target = None;
        self.pending = None;
        self.chord = None;
        self.conflict = Conflict::None;
        (self.publish_gate)(false);
    }
    pub fn start(&mut self, id: &str) {
        if !self.editable() {
            return;
        }
        self.cancel_recording();
        if self.recorder.start(id) {
            self.target = crate::command::entry(id).map(|e| e.id);
        }
        (self.publish_gate)(self.recording());
        self.saved = false;
    }
    pub fn key(&mut self, chord: KeyChord, strings: &Strings) -> RecordOutcome {
        let outcome = self.recorder.key(chord, &mut self.bindings, strings);
        self.outcome(&outcome, Some(chord));
        outcome
    }
    pub fn replace(&mut self) -> RecordOutcome {
        let outcome = self.recorder.replace(&mut self.bindings);
        self.outcome(&outcome, self.pending);
        outcome
    }
    fn outcome(&mut self, outcome: &RecordOutcome, chord: Option<KeyChord>) {
        match outcome {
            RecordOutcome::Set | RecordOutcome::Cancelled => self.cancel_recording(),
            RecordOutcome::Warning(conflict) | RecordOutcome::OfferReplace(conflict) => {
                self.chord = chord;
                self.pending = matches!(outcome, RecordOutcome::OfferReplace(_))
                    .then_some(chord)
                    .flatten();
                self.conflict = conflict.clone();
            }
            RecordOutcome::Ignored => {}
        }
        (self.publish_gate)(self.recording());
    }
    pub fn remove(&mut self, id: &str, index: usize) {
        if !self.editable() {
            return;
        }
        self.cancel_recording();
        if let Some(key) = self.bindings.editing.keys(id).get(index).copied() {
            self.bindings.remove(id, key);
        }
        self.saved = false;
    }
    pub fn reset(&mut self, id: &str) {
        if !self.editable() {
            return;
        }
        self.cancel_recording();
        self.bindings.reset(id);
        self.saved = false;
    }
    pub fn ask(&mut self, prompt: Prompt) {
        if !self.editable() {
            return;
        }
        self.cancel_recording();
        self.prompt = Some(prompt);
    }
    /// False means the host must stay open/on this page until a decision is made.
    pub fn leave(&mut self, destination: Destination) -> bool {
        if self.saving || self.prompt.is_some() {
            return false;
        }
        self.cancel_recording();
        if self.bindings.changed() {
            self.prompt = Some(Prompt::Leave(destination));
            false
        } else {
            true
        }
    }
    pub fn cancel_prompt(&mut self) {
        if !self.saving {
            self.prompt = None;
        }
    }
    pub fn confirm(&mut self) -> Option<Destination> {
        if self.saving {
            return None;
        }
        match self.prompt.take()? {
            Prompt::ResetAll => self.bindings.reset_all(),
            Prompt::Discard => self.bindings.discard(),
            Prompt::Leave(destination) => {
                self.bindings.discard();
                return Some(destination);
            }
        }
        self.saved = false;
        None
    }
    pub fn begin_save(&mut self) -> Option<Bindings> {
        if self.saving || !self.bindings.changed() {
            return None;
        }
        if self.prompt.is_some_and(|p| !matches!(p, Prompt::Leave(_))) {
            return None;
        }
        self.cancel_recording();
        self.saving = true;
        self.failed = false;
        Some(self.bindings.editing.clone())
    }
    pub fn saved(&mut self, bindings: Bindings, success: bool) -> Option<Destination> {
        self.saving = false;
        self.saved = success;
        self.failed = !success;
        if success {
            self.bindings = BindingEditor::new(bindings);
            if let Some(Prompt::Leave(destination)) = self.prompt.take() {
                return Some(destination);
            }
        }
        None
    }
    /// Dirty edits win over an external update; the next explicit save commits them.
    pub fn external(&mut self, bindings: Bindings) {
        if !self.bindings.changed() && !self.saving {
            if self.bindings.editing != bindings {
                self.cancel_recording();
            }
            self.bindings = BindingEditor::new(bindings);
        }
    }
}
impl Drop for Editor {
    fn drop(&mut self) {
        self.cancel_recording();
    }
}

/// The existing registry already maps the eight legacy hidden categories one to one.
pub(super) fn categories() -> Vec<Category> {
    let mut result = Vec::new();
    for entry in REGISTRY.iter().filter(|e| e.settings_visible) {
        if !result.contains(&entry.category) {
            result.push(entry.category);
        }
    }
    result
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Collapse {
    pub collapsed: bool,
    pub angle: f32,
    pub opacity: f32,
    started: Option<(u64, f32, f32)>,
}
impl Default for Collapse {
    fn default() -> Self {
        Self {
            collapsed: false,
            angle: 0.,
            opacity: 1.,
            started: None,
        }
    }
}
impl Collapse {
    pub fn running(self) -> bool {
        self.started.is_some()
    }
    pub fn visible(self) -> bool {
        !self.collapsed || self.running()
    }
    pub fn fraction(self) -> f32 {
        (1. + self.angle / 90.).clamp(0., 1.)
    }
    pub fn toggle(&mut self, now: u64, animations: bool) {
        self.tick(now, animations);
        self.collapsed = !self.collapsed;
        self.started = Some((now, self.angle, self.opacity));
        self.tick(now, animations);
    }
    pub fn tick(&mut self, now: u64, animations: bool) {
        let Some((started, angle, opacity)) = self.started else {
            return;
        };
        let t = if animations {
            (now.saturating_sub(started) as f32 / 200.).min(1.)
        } else {
            1.
        };
        let in_out = if t < 0.5 {
            4. * t * t * t
        } else {
            1. - (-2. * t + 2.).powi(3) / 2.
        };
        let target_angle = if self.collapsed { -90. } else { 0. };
        self.angle = angle + (target_angle - angle) * in_out;
        let eased = if self.collapsed {
            t.powi(3)
        } else {
            1. - (1. - t).powi(3)
        };
        let target_opacity = if self.collapsed { 0. } else { 1. };
        self.opacity = opacity + (target_opacity - opacity) * eased;
        if t >= 1. {
            self.started = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::EN;
    use std::cell::Cell;
    thread_local! { static BLOCKED: Cell<bool> = const { Cell::new(false) }; }
    const NEW: &str = "span.edit.newFolder";
    fn editor() -> Editor {
        Editor::new(Bindings::default(), |v| BLOCKED.set(v))
    }
    fn key(e: &mut Editor, k: &str) -> RecordOutcome {
        e.key(k.parse().unwrap(), &EN)
    }
    #[test]
    fn recording_appends_replace_releases_owner_and_gate_covers_the_prompt() {
        let mut e = editor();
        e.start(NEW);
        assert!(BLOCKED.get());
        assert_eq!(key(&mut e, "Ctrl+Alt+N"), RecordOutcome::Set);
        assert!(!BLOCKED.get());
        assert_eq!(e.bindings.editing.keys(NEW).len(), 2);
        e.start(NEW);
        assert!(matches!(
            key(&mut e, "Ctrl+C"),
            RecordOutcome::OfferReplace(_)
        ));
        assert!(BLOCKED.get());
        assert!(e.pending.is_some());
        assert_eq!(e.replace(), RecordOutcome::Set);
        assert!(!BLOCKED.get());
        assert!(e.bindings.editing.keys("span.edit.copy").is_empty());
        assert_eq!(e.bindings.editing.keys(NEW).len(), 3);
    }
    #[test]
    fn warnings_modifiers_escape_nonremappable_and_all_recording_exits() {
        let mut e = editor();
        e.start("span.view.fullscreen");
        assert!(!BLOCKED.get());
        e.start(NEW);
        assert_eq!(
            key(&mut e, "Alt+F4"),
            RecordOutcome::Warning(Conflict::SystemReserved)
        );
        assert!(BLOCKED.get());
        assert_eq!(
            key(&mut e, "Left"),
            RecordOutcome::Warning(Conflict::Structural)
        );
        assert!(BLOCKED.get());
        let modifier = KeyChord {
            vk: 16,
            .."F2".parse().unwrap()
        };
        assert_eq!(e.key(modifier, &EN), RecordOutcome::Ignored);
        assert!(BLOCKED.get());
        assert_eq!(key(&mut e, "Escape"), RecordOutcome::Cancelled);
        assert!(!BLOCKED.get());
        for destination in [Destination::Page(Page::General), Destination::Close] {
            e.start(NEW);
            assert!(BLOCKED.get());
            assert!(e.leave(destination));
            assert!(!BLOCKED.get());
        }
        e.start(NEW);
        e.cancel_recording();
        assert!(!BLOCKED.get());
        e.start(NEW);
        drop(e);
        assert!(!BLOCKED.get());
    }
    #[test]
    fn reset_remove_discard_save_gating_and_leave_decisions_use_editor_semantics() {
        let mut e = editor();
        assert!(e.begin_save().is_none());
        e.remove(NEW, 0);
        assert!(e.bindings.editing.keys(NEW).is_empty());
        e.reset(NEW);
        assert!(!e.bindings.changed());
        e.start(NEW);
        key(&mut e, "Alt+X");
        let editing = e.bindings.editing.clone();
        e.external(Bindings::default());
        assert_eq!(e.bindings.editing, editing);
        assert!(!e.leave(Destination::Page(Page::Appearance)));
        assert!(matches!(e.prompt, Some(Prompt::Leave(_))));
        e.cancel_prompt();
        assert!(e.bindings.changed());
        e.ask(Prompt::Discard);
        e.confirm();
        assert!(!e.bindings.changed());
        e.start(NEW);
        key(&mut e, "Alt+X");
        e.leave(Destination::Close);
        let pending = e.begin_save().unwrap();
        assert!(!e.leave(Destination::Page(Page::General)));
        assert_eq!(e.saved(pending.clone(), false), None);
        assert!(e.bindings.changed());
        assert!(e.failed);
        let pending = e.begin_save().unwrap();
        assert_eq!(e.saved(pending, true), Some(Destination::Close));
        assert!(!e.bindings.changed());
        e.ask(Prompt::ResetAll);
        e.cancel_prompt();
        assert_eq!(e.bindings.editing, editing);
        e.ask(Prompt::ResetAll);
        e.confirm();
        assert!(e.bindings.changed());
        let defaults = e.begin_save().unwrap();
        assert!(defaults.to_json().is_empty());
        e.saved(defaults, true);
        e.external(editing.clone());
        assert_eq!(e.bindings.editing, editing);
        assert!(!e.bindings.changed());
        e.remove(NEW, 0);
        e.leave(Destination::Close);
        assert_eq!(e.confirm(), Some(Destination::Close));
    }
    #[test]
    fn category_order_visibility_matches_the_legacy_mapping() {
        use Category::*;
        assert_eq!(
            categories(),
            [Navigation, Edit, Selection, View, Tab, Window, Help, QuickLook, Workspace, Shelf]
        );
        for hidden in [
            CommandPalette,
            Settings,
            Sidebar,
            Theme,
            Density,
            Language,
            IconPack,
            SettingsSection,
        ] {
            assert!(!categories().contains(&hidden));
            assert!(REGISTRY
                .iter()
                .filter(|e| e.category == hidden)
                .all(|e| !e.settings_visible));
        }
        assert!(REGISTRY.iter().filter(|e| e.settings_visible).count() > 50);
    }
    #[test]
    fn collapse_easing_tracks_height_and_off_settles_immediately() {
        let mut c = Collapse::default();
        c.toggle(10, true);
        assert!(c.visible() && c.running());
        c.tick(110, true);
        assert_eq!(c.angle, -45.);
        assert_eq!(c.fraction(), 0.5);
        assert_eq!(c.opacity, 0.875);
        c.tick(210, true);
        assert!(!c.visible() && !c.running());
        c.toggle(220, true);
        c.tick(320, true);
        assert_eq!(c.angle, -45.);
        assert_eq!(c.opacity, 0.875);
        c.tick(321, false);
        assert!(!c.running());
        assert_eq!(c.opacity, 1.);
        c.toggle(330, false);
        assert_eq!(c.angle, -90.);
        assert!(!c.visible());
        c.toggle(340, false);
        assert_eq!(c.angle, 0.);
        assert!(c.visible());
    }
}

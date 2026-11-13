//! Client input state; native capture and HWND focus happen outside this module.
use crate::{
    command::KeyChord,
    layout::Rects,
    tree::{ElementId, Kind, Tree},
};
use std::collections::VecDeque;

/// Tracks translated characters from handled keys without depending on an HWND.
#[derive(Default)]
pub struct CharSuppression {
    pending: VecDeque<(usize, bool, u32)>,
}
impl CharSuppression {
    pub fn key_down(
        &mut self,
        source: usize,
        system: bool,
        scan: u32,
        chord: KeyChord,
        handled: bool,
    ) {
        // TranslateMessage appends its character to the queue, so another
        // keydown can be dispatched before that character. Keep each identity.
        if handled
            && (matches!(chord.vk, 9 | 13 | 27 | 32)
                || ((65..=90).contains(&chord.vk) && (chord.ctrl || chord.alt)))
        {
            self.pending.push_back((source, system, scan));
        }
    }
    pub fn take_char(&mut self, source: usize, system: bool, scan: u32, _character: usize) -> bool {
        // The value varies with Caps Lock and keyboard layout. Match the source
        // message and physical scan code rather than predicting translated text.
        if let Some(index) = self
            .pending
            .iter()
            .position(|key| *key == (source, system, scan))
        {
            self.pending.remove(index);
            true
        } else {
            false
        }
    }
}

pub fn focus_order(tree: &Tree) -> Vec<ElementId> {
    tree.visible_order()
        .into_iter()
        .filter_map(|(id, enabled)| tree.get(id).filter(|e| enabled && e.focusable).map(|_| id))
        .collect()
}
pub fn hit_test(tree: &Tree, rects: &Rects, x: i32, y: i32) -> Option<ElementId> {
    tree.visible_order()
        .into_iter()
        .rev()
        .find_map(|(id, enabled)| {
            let e = tree.get(id)?;
            (enabled && e.kind != Kind::Container && rects.get(id)?.contains(x, y)).then_some(id)
        })
}
#[derive(Default)]
pub struct Input {
    pub hovered: Option<ElementId>,
    pub pressed: Option<ElementId>,
    pub focused: Option<ElementId>,
    pub keyboard_cues: bool,
    pub active: bool,
    /// Also records cancellation of captured content gestures (not Buttons).
    pub cancel_generation: u64,
}
impl Input {
    pub fn hover(&mut self, id: Option<ElementId>) -> bool {
        let changed = self.hovered != id;
        self.hovered = id;
        changed
    }
    pub fn focus(&mut self, tree: &Tree, id: Option<ElementId>, keyboard: bool) -> bool {
        let id = id.filter(|id| focus_order(tree).contains(id));
        let changed = self.focused != id || self.keyboard_cues != keyboard;
        self.focused = id;
        self.keyboard_cues = keyboard;
        changed
    }
    pub fn tab(&mut self, tree: &Tree, reverse: bool) -> bool {
        let order = focus_order(tree);
        let next = if order.is_empty() {
            None
        } else {
            let index = order.iter().position(|id| Some(*id) == self.focused);
            let index = match (index, reverse) {
                (Some(0), true) | (None, true) => order.len() - 1,
                (Some(i), true) => i - 1,
                (Some(i), false) => (i + 1) % order.len(),
                (None, false) => 0,
            };
            order.get(index).copied()
        };
        self.focus(tree, next, true)
    }
    pub fn press(&mut self, tree: &Tree, id: Option<ElementId>) -> bool {
        let old = self.pressed;
        self.pressed = id.filter(|id| tree.get(*id).is_some_and(|e| e.kind == Kind::Button));
        let changed = if id.is_some_and(|id| focus_order(tree).contains(&id)) {
            self.focus(tree, id, false)
        } else {
            std::mem::take(&mut self.keyboard_cues)
        };
        changed || old != self.pressed
    }
    pub fn release(&mut self, over: Option<ElementId>) -> Option<ElementId> {
        self.pressed.take().filter(|id| Some(*id) == over)
    }
    pub fn cancel_press(&mut self) -> bool {
        self.cancel_generation = self.cancel_generation.wrapping_add(1);
        self.pressed.take().is_some()
    }
}

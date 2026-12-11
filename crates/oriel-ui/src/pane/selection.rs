//! Extended selection stores listing identities; only range/move operations use view order.
use std::collections::{BTreeSet, HashSet};
use std::{
    ops::{Deref, DerefMut},
    sync::atomic::{AtomicU64, Ordering},
};
/// Immutable reads retain BTreeSet's API; every mutable borrow advances the
/// version. A replacement/clone keeps versions tied to values, including direct
/// writes in marquee, refresh, menus and UIA rather than only keyboard methods.
#[derive(Debug, Clone)]
pub struct Selected {
    items: BTreeSet<u32>,
    revision: u64,
}
fn next_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
impl Selected {
    pub fn revision(&self) -> u64 {
        self.revision
    }
}
impl Default for Selected {
    fn default() -> Self {
        Self::from(BTreeSet::new())
    }
}
impl PartialEq for Selected {
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items
    }
}
impl Eq for Selected {}
impl Deref for Selected {
    type Target = BTreeSet<u32>;
    fn deref(&self) -> &Self::Target {
        &self.items
    }
}
impl DerefMut for Selected {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.revision = next_revision();
        &mut self.items
    }
}
impl From<BTreeSet<u32>> for Selected {
    fn from(items: BTreeSet<u32>) -> Self {
        Self {
            items,
            revision: next_revision(),
        }
    }
}
impl From<Selected> for BTreeSet<u32> {
    fn from(value: Selected) -> Self {
        value.items
    }
}
impl<const N: usize> From<[u32; N]> for Selected {
    fn from(value: [u32; N]) -> Self {
        value.into_iter().collect()
    }
}
impl FromIterator<u32> for Selected {
    fn from_iter<T: IntoIterator<Item = u32>>(iter: T) -> Self {
        Self::from(iter.into_iter().collect::<BTreeSet<_>>())
    }
}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub selected: Selected,
    pub focus: Option<u32>,
    pub anchor: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}
/// Single-column (Details) keyboard geometry: Up/Down step, pages of `page` rows.
/// Left/Right do not move the focus there (they scroll horizontally) → None.
pub fn linear_target(
    count: usize,
    current: Option<usize>,
    movement: Move,
    page: usize,
) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let last = count - 1;
    Some(match (movement, current) {
        (Move::Left | Move::Right, _) => return None,
        (Move::End, _) => last,
        (Move::Home, _) => 0,
        (_, None) => 0,
        (Move::Up, Some(i)) => i.saturating_sub(1),
        (Move::Down, Some(i)) => (i + 1).min(last),
        (Move::PageUp, Some(i)) => i.saturating_sub(page.max(1)),
        (Move::PageDown, Some(i)) => i.saturating_add(page.max(1)).min(last),
    })
}
pub fn row_background(base: u32, hover: bool, selected: bool, active: bool) -> u32 {
    row_background_with(&crate::theme::palette(), base, hover, selected, active)
}
pub fn row_background_with(
    p: &crate::theme::Palette,
    base: u32,
    hover: bool,
    selected: bool,
    _active: bool,
) -> u32 {
    row_background_pressed_with(p, base, hover, selected, false)
}
pub fn row_background_pressed_with(
    p: &crate::theme::Palette,
    base: u32,
    hover: bool,
    selected: bool,
    pressed: bool,
) -> u32 {
    // Spec 12 StateOverlay: selected + pointer-over stays Selected, instant.
    if p.is_high_contrast && selected {
        p.list_selected.blend_over(base)
    } else if pressed && selected {
        p.bg_selected_hover.blend_over(base)
    } else if pressed {
        p.bg_active.blend_over(base)
    } else if selected {
        p.list_selected.blend_over(base)
    } else if hover {
        p.bg_hover.blend_over(base)
    } else {
        base
    }
}
pub fn focus_color(base: u32) -> u32 {
    crate::theme::palette().focus_visual.blend_over(base)
}
pub fn row_text(selected: bool, hover: bool) -> u32 {
    row_text_with(&crate::theme::palette(), selected, hover)
}
pub fn row_text_with(p: &crate::theme::Palette, selected: bool, hover: bool) -> u32 {
    p.row_text(selected, hover).rgb
}
pub fn draw_focus(frame: &oriel_render::Frame<'_>, rect: [f32; 4]) {
    draw_focus_with(&crate::theme::palette(), frame, rect);
}
pub fn draw_focus_with(p: &crate::theme::Palette, frame: &oriel_render::Frame<'_>, rect: [f32; 4]) {
    frame.outline_alpha(
        rect,
        p.focus_visual.rgb,
        p.focus_stroke_width,
        p.focus_visual.alpha_f32(),
    );
}
impl Selection {
    /// Explorer item-check-box selection: toggle only this identity and move the
    /// range anchor / keyboard focus, independently of pointer modifiers.
    pub fn checkbox_toggle(&mut self, view: &[u32], id: u32) {
        self.click(view, id, true, false);
    }
    pub fn click(&mut self, view: &[u32], id: u32, ctrl: bool, shift: bool) {
        let Some(end) = view.iter().position(|&row| row == id) else {
            return;
        };
        if shift {
            let start = self
                .anchor
                .or(self.focus)
                .and_then(|anchor| view.iter().position(|&row| row == anchor))
                .unwrap_or(end);
            if self.anchor.is_none() || !view.contains(&self.anchor.unwrap_or(id)) {
                self.anchor = view.get(start).copied();
            }
            if !ctrl {
                self.selected.clear();
            }
            self.selected
                .extend(view[start.min(end)..=start.max(end)].iter().copied());
        } else {
            if ctrl {
                self.toggle(id);
            } else {
                self.selected.clear();
                self.selected.insert(id);
            }
            self.anchor = Some(id);
        }
        self.focus = Some(id);
    }
    fn toggle(&mut self, id: u32) {
        if !self.selected.remove(&id) {
            self.selected.insert(id);
        }
    }
    pub fn move_focus(
        &mut self,
        view: &[u32],
        movement: Move,
        page: usize,
        ctrl: bool,
        shift: bool,
    ) {
        if view.is_empty() {
            *self = Self::default();
            return;
        }
        let current = self
            .focus
            .and_then(|id| view.iter().position(|&row| row == id));
        if let Some(target) = linear_target(view.len(), current, movement, page) {
            self.move_to(view, target, ctrl, shift);
        }
    }
    /// Applies a keyboard move to view position `target`: Ctrl moves focus only,
    /// Shift extends from the anchor, plain selects the target.
    pub fn move_to(&mut self, view: &[u32], target: usize, ctrl: bool, shift: bool) {
        let Some(&id) = view.get(target) else {
            return;
        };
        if ctrl && !shift {
            self.focus = Some(id);
        } else {
            self.click(view, id, ctrl, shift);
        }
    }
    pub fn space(&mut self, ctrl: bool) {
        if let Some(id) = self.focus {
            if ctrl {
                self.toggle(id);
                self.anchor = Some(id);
            } else if self.selected.is_empty() {
                self.selected.insert(id);
                self.anchor = Some(id);
            }
        }
    }
    pub fn select_all(&mut self, view: &[u32]) {
        self.selected = view.iter().copied().collect();
        if self.focus.is_none() {
            self.focus = view.first().copied();
        }
        if self.anchor.is_none() {
            self.anchor = self.focus;
        }
    }
    pub fn empty_click(&mut self, ctrl: bool) {
        if !ctrl {
            self.selected.clear();
        }
    }
    pub fn retain(&mut self, view: &[u32]) {
        let visible: HashSet<_> = view.iter().copied().collect();
        self.selected.retain(|id| visible.contains(id));
        self.focus = self.focus.filter(|id| visible.contains(id));
        self.anchor = self.anchor.filter(|id| visible.contains(id));
    }
}

#[cfg(test)]
mod revision_tests {
    use super::*;
    #[test]
    fn uia_selection_revision_tracks_direct_mutations_replacements_and_restore() {
        let mut selection = Selection::default();
        let initial = selection.selected.revision();
        selection.selected.insert(7);
        assert_ne!(initial, selection.selected.revision());
        let saved = selection.clone();
        selection.selected.clear();
        assert_ne!(saved.selected.revision(), selection.selected.revision());
        selection.selected = [9].into();
        assert_ne!(saved.selected.revision(), selection.selected.revision());
        selection = saved.clone();
        assert_eq!(selection, saved);
        assert_eq!(selection.selected.revision(), saved.selected.revision());
        selection.select_all(&[1, 2, 3]);
        let all = selection.selected.revision();
        selection.retain(&[1, 2]);
        assert_ne!(all, selection.selected.revision());
    }
}

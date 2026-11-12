//! Extended selection stores listing identities; only range/move operations use view order.
use std::collections::{BTreeSet, HashSet};
#[derive(Default, Debug)]
pub struct Selection {
    pub selected: BTreeSet<u32>,
    pub focus: Option<u32>,
    pub anchor: Option<u32>,
}
#[derive(Clone, Copy)]
pub enum Move {
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}
pub fn row_background(base: u32, hover: bool, selected: bool, active: bool) -> u32 {
    if selected && !active {
        return 0xE7E6E3;
    }
    let alpha = if selected {
        if hover {
            48
        } else {
            37
        }
    } else if hover {
        15
    } else {
        0
    };
    blend(base, 0x0078D4, alpha)
}
pub fn focus_color(base: u32) -> u32 {
    blend(base, 0x1769D2, 179)
}
fn blend(base: u32, accent: u32, alpha: u32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |out, shift| {
        out | (((((base >> shift) & 255) * (255 - alpha) + ((accent >> shift) & 255) * alpha)
            / 255)
            << shift)
    })
}
impl Selection {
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
        let last = view.len() - 1;
        let target = match (movement, current) {
            (Move::End, _) => last,
            (Move::Home, _) => 0,
            (_, None) => 0,
            (Move::Up, Some(i)) => i.saturating_sub(1),
            (Move::Down, Some(i)) => (i + 1).min(last),
            (Move::PageUp, Some(i)) => i.saturating_sub(page.max(1)),
            (Move::PageDown, Some(i)) => i.saturating_add(page.max(1)).min(last),
        };
        if ctrl && !shift {
            self.focus = Some(view[target]);
        } else {
            self.click(view, view[target], ctrl, shift);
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

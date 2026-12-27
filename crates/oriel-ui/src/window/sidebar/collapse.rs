//! When the collapsed sidebar slides names out beside its icons and back again.
//! No Win32 here: the caller passes the time in monotonic milliseconds and
//! where the pointer is.
/// Files are often dragged across the icon rail on their way elsewhere.
const DRAG_DWELL: f64 = 150.;
const SLIDE: f64 = 150.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// The full sidebar has its own place next to the files.
    Pinned,
    /// Only the rail shows, or the panel is sliding back to it.
    Collapsed,
    /// Files are held over the rail; names slide out at `opens_at`.
    Waiting { opens_at: f64 },
    /// The slid-out names panel floats over part of the files.
    Open,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Zone {
    /// The icon rail, including the window's left resize border.
    Rail,
    /// Right of the rail, within the width of the slid-out panel. These are
    /// the files while only the rail shows.
    Panel,
    Outside,
}

impl Zone {
    /// `x` is in DIPs from the left of the client area, so the resize border
    /// is negative.
    pub(super) fn at(x: f32, panel_width: f32) -> Self {
        if x < crate::sidebar::RAIL {
            Self::Rail
        } else if x < panel_width {
            Self::Panel
        } else {
            Self::Outside
        }
    }
    fn on_panel(self) -> bool {
        self != Self::Outside
    }
}

/// What the user holds while the pointer moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Held {
    Nothing,
    /// A mouse button, for example to select files or to resize a column.
    Button,
    Files,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Pointer {
    pub(super) zone: Zone,
    /// False while a menu, a dialog or another window has the user's attention.
    pub(super) may_reveal: bool,
    pub(super) held: Held,
    /// Focus, a menu or a rename belongs to the panel, so it must stay.
    pub(super) panel_in_use: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Collapse {
    phase: Phase,
    /// The "slide out names on hover" setting.
    auto_reveal: bool,
    /// Set by collapsing the sidebar, pressing Escape, or dragging a held mouse
    /// button onto the rail: it stays collapsed until the pointer leaves it once.
    must_leave_rail: bool,
    /// When `progress` was last brought up to date.
    slid_at: f64,
    /// 0 = only the rail, 1 = the full slid-out width.
    pub(super) progress: f32,
}

impl Collapse {
    pub(super) fn new(collapsed: bool, auto_reveal: bool) -> Self {
        Self {
            phase: if collapsed {
                Phase::Collapsed
            } else {
                Phase::Pinned
            },
            auto_reveal,
            must_leave_rail: false,
            slid_at: 0.,
            progress: if collapsed { 0. } else { 1. },
        }
    }

    pub(super) fn pinned(self) -> bool {
        self.phase == Phase::Pinned
    }
    pub(super) fn open(self) -> bool {
        self.phase == Phase::Open
    }
    /// Collapsed with no slid-out names on screen.
    pub(super) fn at_rest(self) -> bool {
        !self.pinned() && !self.open() && self.progress <= 0.
    }
    pub(super) fn layout_width(self, width: f32) -> Option<f32> {
        self.pinned().then_some(width)
    }
    /// When `tick` has to run even if nothing else happens.
    pub(super) fn deadline(self) -> Option<f64> {
        match self.phase {
            Phase::Waiting { opens_at } => Some(opens_at),
            _ => None,
        }
    }
    pub(super) fn animating(self) -> bool {
        if self.open() {
            self.progress < 1.
        } else {
            !self.pinned() && self.progress > 0.
        }
    }

    pub(super) fn configure(&mut self, collapsed: bool, auto_reveal: bool, clicked: bool) {
        let turned_off = self.auto_reveal && !auto_reveal;
        if self.pinned() == collapsed || turned_off {
            *self = Self::new(collapsed, auto_reveal);
            self.must_leave_rail = collapsed && clicked;
        }
        self.auto_reveal = auto_reveal;
    }
    pub(super) fn keyboard(&mut self) {
        if !self.pinned() {
            self.phase = Phase::Open;
            self.progress = 1.;
        }
    }
    pub(super) fn escape(&mut self, now: f64) {
        if !self.pinned() {
            self.slide_back(now);
            self.must_leave_rail = true;
        }
    }

    pub(super) fn pointer(&mut self, now: f64, pointer: Pointer) {
        if self.pinned() {
            return;
        }
        if self.has_left_rail(pointer.zone) {
            self.must_leave_rail = false;
        }
        if self.open() {
            self.pointer_while_open(now, pointer);
        } else if self.progress > 0. {
            self.pointer_while_sliding_back(now, pointer);
        } else {
            self.pointer_while_collapsed(now, pointer);
        }
        self.finish_waiting(now);
    }
    fn has_left_rail(&self, zone: Zone) -> bool {
        match zone {
            Zone::Rail => false,
            // Until the panel has gone, this is still the sidebar.
            Zone::Panel => self.progress == 0.,
            Zone::Outside => true,
        }
    }
    fn pointer_while_collapsed(&mut self, now: f64, pointer: Pointer) {
        if pointer.held == Held::Button && pointer.zone == Zone::Rail {
            // Selecting files across the rail does not ask for the panel, and
            // neither does letting go of the button there.
            self.must_leave_rail = true;
        }
        let allowed = self.auto_reveal && pointer.may_reveal && !self.must_leave_rail;
        if !allowed || pointer.zone != Zone::Rail {
            self.phase = Phase::Collapsed;
        } else if pointer.held != Held::Files {
            self.slide_out(now);
        } else if !matches!(self.phase, Phase::Waiting { .. }) {
            self.phase = Phase::Waiting {
                opens_at: now + DRAG_DWELL,
            };
        }
    }
    fn slide_out(&mut self, now: f64) {
        self.phase = Phase::Open;
        self.slid_at = now;
    }
    fn slide_back(&mut self, now: f64) {
        self.phase = Phase::Collapsed;
        self.slid_at = now;
    }
    fn pointer_while_open(&mut self, now: f64, pointer: Pointer) {
        let on_panel = pointer.may_reveal && pointer.zone.on_panel();
        if !on_panel && !pointer.panel_in_use {
            self.slide_back(now);
        }
    }
    /// Coming back to a panel that is sliding away turns it around, unless the
    /// user closed it on purpose.
    fn pointer_while_sliding_back(&mut self, now: f64, pointer: Pointer) {
        let returned = pointer.zone.on_panel() && pointer.held != Held::Button;
        if returned && pointer.may_reveal && !self.must_leave_rail {
            self.slide_out(now);
        }
    }

    fn finish_waiting(&mut self, now: f64) {
        if let Some(opens_at) = self.deadline().filter(|at| now >= *at) {
            self.slide_out(opens_at);
        }
    }
    pub(super) fn tick(&mut self, now: f64, animate: bool) {
        self.finish_waiting(now);
        if self.animating() {
            let step = if animate {
                ((now - self.slid_at).max(0.) / SLIDE) as f32
            } else {
                1.
            };
            self.progress = if self.open() {
                (self.progress + step).min(1.)
            } else {
                (self.progress - step).max(0.)
            };
            self.slid_at = now;
        }
    }
}

#[cfg(test)]
mod tests;

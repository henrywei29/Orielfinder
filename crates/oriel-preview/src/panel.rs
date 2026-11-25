//! Panel geometry and input in device-independent pixels.
pub const REFERENCE_WIDTH: f32 = 320.0;
pub const MIN_WIDTH: f32 = 160.0;
pub const SPLITTER: f32 = 2.0;
const MIN_LIST: f32 = 200.0;

/// A pane that cannot fit both minimums temporarily has no preview column.
pub fn clamp_width(requested: f32, pane_width: f32) -> f32 {
    let max = pane_width - MIN_LIST - SPLITTER;
    if max < MIN_WIDTH {
        0.0
    } else {
        requested.clamp(MIN_WIDTH, max)
    }
}

pub fn scale(width: f32) -> f32 {
    (width / REFERENCE_WIDTH).clamp(0.5, 1.0)
}

pub fn text_scale(scale: f32) -> f32 {
    scale.max(0.85)
}

pub fn overflow(content: f32, visible: f32) -> f32 {
    (content - visible).max(0.0)
}

pub fn page_size(visible: f32, line: f32) -> f32 {
    overflow(visible, line)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scroll {
    Delta(f32),
    Line(f32),
    Page(f32),
    Start,
    End,
}

impl Scroll {
    /// An input belongs to the inner card if it can move in that direction.
    /// Even a partial step reaching an end is consumed in full by that card.
    pub fn can_scroll(self, at_start: bool, at_end: bool) -> bool {
        match self {
            Self::Start => !at_start,
            Self::End => !at_end,
            Self::Delta(n) | Self::Line(n) | Self::Page(n) => {
                (n < 0.0 && !at_start) || (n > 0.0 && !at_end)
            }
        }
    }

    pub fn distance(self, visible: f32, line: f32) -> f32 {
        match self {
            Self::Delta(amount) => amount,
            Self::Line(direction) => direction * line,
            Self::Page(direction) => direction * page_size(visible, line),
            Self::Start => f32::NEG_INFINITY,
            Self::End => f32::INFINITY,
        }
    }

    pub fn offset(self, offset: f32, max: f32, visible: f32, line: f32) -> f32 {
        (offset + self.distance(visible, line)).clamp(0.0, max)
    }
}

/// Returns the axis, action, and whether it must bypass the focused card.
pub fn key_scroll(vk: u16, ctrl: bool) -> Option<(Axis, Scroll, bool)> {
    use Axis::{Horizontal, Vertical};
    use Scroll::{End, Line, Page, Start};
    Some(match (vk, ctrl) {
        (33, false) => (Vertical, Page(-1.0), false),
        (34, false) => (Vertical, Page(1.0), false),
        (35, _) => (Vertical, End, ctrl),
        (36, _) => (Vertical, Start, ctrl),
        (37, false) => (Horizontal, Line(-1.0), false),
        (38, false) => (Vertical, Line(-1.0), false),
        (39, false) => (Horizontal, Line(1.0), false),
        (40, false) => (Vertical, Line(1.0), false),
        _ => return None,
    })
}

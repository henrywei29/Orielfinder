//! Quick Look window policy in platform-independent types.

use crate::{panel::Scroll, PreviewType};
use std::time::Duration;

const TITLE_LIMIT: usize = 50;

/// Shortens a file name by Unicode scalar count, keeping the final extension
/// whenever it fits alongside a leading character and the ellipsis.
pub fn title_name(name: &str) -> String {
    let length = name.chars().count();
    if length <= TITLE_LIMIT {
        return name.into();
    }
    let extension_len = name
        .rsplit_once('.')
        .filter(|(stem, extension)| !stem.is_empty() && !extension.is_empty())
        .map_or(0, |(_, extension)| extension.chars().count() + 1)
        .min(TITLE_LIMIT - 2);
    let stem_budget = TITLE_LIMIT - 1 - extension_len;
    let head = stem_budget.div_ceil(2);
    let tail = TITLE_LIMIT - 1 - head;
    name.chars()
        .take(head)
        .chain(std::iter::once('…'))
        .chain(name.chars().skip(length - tail))
        .collect()
}

/// Screen-space edges in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// The caller supplies the work area of the main window's monitor, or the
/// primary monitor without a main window, and the scale for the requested size.
/// Without a main window the starting size is 800 × 600 before scaling.
pub fn window_rect(main: Option<Rect>, work: Rect, dpi_ratio: f64) -> Rect {
    let scale = if dpi_ratio.is_finite() && dpi_ratio > 0.0 {
        dpi_ratio
    } else {
        1.0
    };
    let anchor = main.unwrap_or(work);
    let axis = |start: i32, end: i32, work_start: i32, work_end: i32, min: f64, fallback: f64| {
        let (start, end) = (f64::from(start), f64::from(end));
        let work_end = f64::from(work_end.max(work_start));
        let work_start = f64::from(work_start);
        let preferred = if main.is_some() {
            (end - start) * 0.8
        } else {
            fallback
        };
        let size = (preferred.max(min) * scale)
            .round()
            .min(work_end - work_start);
        let origin = ((start + end - size) / 2.0)
            .floor()
            .clamp(work_start, work_end - size);
        (origin as i32, (origin + size) as i32)
    };
    let (left, right) = axis(
        anchor.left,
        anchor.right,
        work.left,
        work.right,
        500.0,
        800.0,
    );
    let (top, bottom) = axis(
        anchor.top,
        anchor.bottom,
        work.top,
        work.bottom,
        400.0,
        600.0,
    );
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

/// A selected index in the caller's visible sibling order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Siblings {
    index: usize,
    total: usize,
}

impl Siblings {
    /// An item that was not chosen from a list.
    pub const ALONE: Self = Self { index: 0, total: 1 };

    pub fn new(index: usize, total: usize) -> Option<Self> {
        (index < total).then_some(Self { index, total })
    }

    pub fn index(self) -> usize {
        self.index
    }

    pub fn total(self) -> usize {
        self.total
    }

    pub fn show_buttons(self) -> bool {
        self.total > 1
    }

    pub fn previous(self) -> Option<usize> {
        self.index.checked_sub(1)
    }

    pub fn next(self) -> Option<usize> {
        let next = self.index + 1;
        (next < self.total).then_some(next)
    }

    /// Apply after a successful deletion. An empty sibling list closes Quick Look.
    pub fn after_delete(self) -> Option<Self> {
        let total = self.total - 1;
        Self::new(self.index.min(total.saturating_sub(1)), total)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Space,
    Escape,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyAction {
    Previous,
    Next,
    Scroll(Scroll),
    Close,
}

pub fn key_action(key: Key, kind: PreviewType) -> KeyAction {
    use Key::*;
    use KeyAction::{Close, Next, Previous};
    use PreviewType::{Archive, Csv, HexBinary, Markdown, Office, Pdf, Text};
    let scrolling = matches!(
        kind,
        Text | HexBinary | Markdown | Csv | Archive | Pdf | Office
    );
    KeyAction::Scroll(match key {
        Left => return Previous,
        Right => return Next,
        Up if !scrolling => return Previous,
        Down if !scrolling => return Next,
        Up => Scroll::Line(-1.0),
        Down => Scroll::Line(1.0),
        PageUp => Scroll::Page(-1.0),
        PageDown => Scroll::Page(1.0),
        Home => Scroll::Start,
        End => Scroll::End,
        Space | Escape => return Close,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RotationSave {
    ExifOrientation,
    LosslessReencode,
    Hidden,
}

pub fn rotation_save(extension: &str) -> RotationSave {
    let extension = extension.strip_prefix('.').unwrap_or(extension);
    let is = |extensions: &[&str]| {
        extensions
            .iter()
            .any(|ext| extension.eq_ignore_ascii_case(ext))
    };
    if is(&["jpg", "jpeg", "jfif"]) {
        RotationSave::ExifOrientation
    } else if is(&["png", "bmp", "tif", "tiff", "gif"]) {
        RotationSave::LosslessReencode
    } else {
        RotationSave::Hidden
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rotation(u8);

impl Rotation {
    pub fn new(clockwise_quarter_turns: u8) -> Self {
        Self(clockwise_quarter_turns % 4)
    }

    pub fn quarter_turns(self) -> u8 {
        self.0
    }

    /// Rotates the orientation already on display. Missing or invalid EXIF is
    /// equivalent to orientation 1 (identity).
    pub fn exif_orientation(self, existing: u16) -> u16 {
        // Clockwise rotation advances along one of these cycles, preserving
        // whether the existing orientation is mirrored.
        for cycle in [[1, 6, 3, 8], [2, 7, 4, 5]] {
            if let Some(index) = cycle.iter().position(|&value| value == existing) {
                return cycle[(index + usize::from(self.0)) % 4];
            }
        }
        [1, 6, 3, 8][usize::from(self.0)]
    }

    pub fn oriented_size<T>(self, [width, height]: [T; 2]) -> [T; 2] {
        if self.0.is_multiple_of(2) {
            [width, height]
        } else {
            [height, width]
        }
    }
}

pub const FOLDER_SCAN_MAX_ENTRIES: usize = 100_000;
pub const FOLDER_SCAN_MAX_TIME: Duration = Duration::from_millis(500);

/// Check before consuming another entry. A traversal that already finished
/// still has an exact size, even if it used the entire budget.
pub fn folder_scan_capped(entries: usize, elapsed: Duration) -> bool {
    entries >= FOLDER_SCAN_MAX_ENTRIES || elapsed >= FOLDER_SCAN_MAX_TIME
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderSize {
    Exact(u64),
    AtLeast(u64),
}

impl FolderSize {
    pub fn from_scan(bytes: u64, capped: bool) -> Self {
        if capped {
            Self::AtLeast(bytes)
        } else {
            Self::Exact(bytes)
        }
    }
}

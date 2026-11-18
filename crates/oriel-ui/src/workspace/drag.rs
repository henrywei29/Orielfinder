//! Pure tab-drag state machine and geometry (M5.4, 02 §3.8): reorder past 8 DIP,
//! leaving the window tears the tab off (several tabs), the only tab moves its
//! window, Esc cancels, capture loss ends without docking, release over another
//! window's strip docks. Edge fade, tear-off placement, ghost slot. No Win32:
//! client points in DIP, screen points / window origins in physical pixels.
use super::geometry::{tab_insert_index, tab_width};

/// Reorder / move threshold (02 §3.8 `TAB_DRAG_THRESHOLD`).
pub const THRESHOLD_DIP: f32 = 8.0;
/// Edge-fade distance (02 §3.8 step 3).
pub const EDGE_DIP: f32 = 30.0;
/// Lifted-tab look while reordering away from the edges.
pub const LIFT: (f32, f32) = (0.6, -3.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Pressed, under the threshold.
    Pressed,
    /// Several tabs, moving inside the window.
    Reorder,
    /// The tab left the window: a new window follows the cursor.
    Torn,
    /// The only tab: its window follows the cursor.
    Window,
}

/// What a pointer move means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Idle,
    Reorder,
    /// The cursor just left the window: create the tear-off window.
    TearOff,
    /// Move the dragged window to `origin`; `check` = look for a dock target
    /// (at most every other move).
    Follow {
        origin: [i32; 2],
        check: bool,
    },
}

/// How a drag ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End<T> {
    /// Released under the threshold (the press already activated the tab).
    Click,
    /// Reorder finished where it is.
    Reordered,
    /// Esc: the tab goes back to `index` (reorder / tear-off).
    Cancel {
        index: usize,
    },
    /// Esc while moving the single-tab window: back to its start.
    Restore {
        origin: [i32; 2],
    },
    /// The dragged window stays where it is.
    Finalize,
    Dock(T),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabDrag<T> {
    /// Current index of the dragged tab.
    pub index: usize,
    pub start_index: usize,
    pub mode: Mode,
    /// A single-tab (restored) window: dragging moves the window.
    single: bool,
    /// Several tabs: leaving the window tears the tab off.
    can_tear: bool,
    press: [f32; 2],
    /// Cursor − dragged window origin (physical px).
    pub offset: [i32; 2],
    /// Window origin at the press (single-tab Esc restores it).
    pub start_origin: [i32; 2],
    moves: u32,
    pub target: Option<T>,
    /// Driven by the Dev hook: real pointer input is ignored, no capture.
    pub simulated: bool,
}

impl<T: Copy + PartialEq> TabDrag<T> {
    /// `press` = client DIP; `screen` / `origin` = cursor and window origin (px).
    pub fn press(
        index: usize,
        count: usize,
        maximized: bool,
        press: [f32; 2],
        screen: [i32; 2],
        origin: [i32; 2],
    ) -> Self {
        Self {
            index,
            start_index: index,
            mode: Mode::Pressed,
            single: count == 1 && !maximized,
            can_tear: count > 1,
            press,
            offset: [screen[0] - origin[0], screen[1] - origin[1]],
            start_origin: origin,
            moves: 0,
            target: None,
            simulated: false,
        }
    }
    /// `client` = cursor in source-window DIP, `inside` = within its window rect.
    pub fn motion(&mut self, client: [f32; 2], screen: [i32; 2], inside: bool) -> Motion {
        if self.mode == Mode::Pressed {
            if (client[0] - self.press[0]).hypot(client[1] - self.press[1]) < THRESHOLD_DIP {
                return Motion::Idle;
            }
            self.mode = if self.single {
                Mode::Window
            } else {
                Mode::Reorder
            };
        }
        match self.mode {
            Mode::Reorder if !inside && self.can_tear => {
                self.mode = Mode::Torn;
                Motion::TearOff
            }
            Mode::Reorder => Motion::Reorder,
            Mode::Torn | Mode::Window => {
                self.moves += 1;
                Motion::Follow {
                    origin: [screen[0] - self.offset[0], screen[1] - self.offset[1]],
                    check: self.moves.is_multiple_of(2),
                }
            }
            Mode::Pressed => Motion::Idle,
        }
    }
    /// The tear-off window exists: the cursor keeps `offset` inside it.
    pub fn torn(&mut self, offset: [i32; 2]) {
        self.offset = offset;
        self.moves = 0;
    }
    /// A dock-target lookup result; `true` when it changed.
    pub fn set_target(&mut self, target: Option<T>) -> bool {
        let changed = self.target != target;
        self.target = target;
        changed
    }
    pub fn release(&self) -> End<T> {
        match self.mode {
            Mode::Pressed => End::Click,
            Mode::Reorder => End::Reordered,
            Mode::Torn | Mode::Window => self.target.map_or(End::Finalize, End::Dock),
        }
    }
    pub fn escape(&self) -> End<T> {
        match self.mode {
            Mode::Pressed => End::Click,
            Mode::Reorder | Mode::Torn => End::Cancel {
                index: self.start_index,
            },
            Mode::Window => End::Restore {
                origin: self.start_origin,
            },
        }
    }
    /// Capture taken away (Alt+Tab, a modal): never docks, nothing is lost.
    pub fn capture_lost(&self) -> End<T> {
        match self.mode {
            Mode::Pressed => End::Click,
            Mode::Reorder => End::Reordered,
            Mode::Torn | Mode::Window => End::Finalize,
        }
    }
}

/// Lifted tab near the window edge (02 §3.8 step 3): within 30 DIP of any edge
/// `alpha = 0.3 + 0.3 × ratio`, `lift = −3 − 3 × (1 − ratio)`, ratio = distance / 30.
pub fn edge_fade(client: [f32; 2], size: [f32; 2]) -> (f32, f32) {
    let d = client[0]
        .min(client[1])
        .min(size[0] - client[0])
        .min(size[1] - client[1]);
    if !d.is_finite() || d >= EDGE_DIP {
        return LIFT;
    }
    let ratio = d.max(0.0) / EDGE_DIP;
    (0.3 + 0.3 * ratio, -3.0 - 3.0 * (1.0 - ratio))
}

/// Cursor offset inside a fresh tear-off window: 25 % of its width, 15 DIP down.
pub fn tear_off_offset(width_px: i32, dpi: u32) -> [i32; 2] {
    [
        width_px / 4,
        (15.0 * dpi.max(96) as f64 / 96.0).round() as i32,
    ]
}

/// Keeps a dragged window reachable on the cursor's monitor: its caption never
/// above the work area or below it, and at least 64 DIP of it on screen
/// horizontally. `work` = `[left, top, right, bottom]`, `size` = `[w, h]` px.
pub fn clamp_origin(origin: [i32; 2], size: [i32; 2], work: [i32; 4], dpi: u32) -> [i32; 2] {
    let s = dpi.max(96) as f64 / 96.0;
    let keep = (64.0 * s).round() as i32;
    let caption = (40.0 * s).round() as i32;
    let x = origin[0].clamp(
        work[0] - size[0] + keep,
        (work[2] - keep).max(work[0] - size[0] + keep),
    );
    let y = origin[1].clamp(work[1], (work[3] - caption).max(work[1]));
    [x, y]
}

/// Ghost slot on a target strip (02 §3.8 step 8): insert index
/// `(x − origin) / width` clamped to `[0, count]`, ghost width = the width for
/// `count + 1` tabs. `origin` = strip left − scroll (DIP), `available` = strip width.
pub fn ghost_slot(x: f32, origin: f32, width: f32, count: usize, available: f32) -> (usize, f32) {
    (
        tab_insert_index(x as f64, origin as f64, width as f64, count),
        tab_width(available as f64, count + 1) as f32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    type D = TabDrag<u32>;
    fn drag(count: usize) -> D {
        D::press(1, count, false, [100.0, 20.0], [1100, 220], [1000, 200])
    }
    #[test]
    fn threshold_is_8_dip_then_reorder_inside() {
        let mut d = drag(3);
        assert_eq!(d.motion([107.0, 20.0], [1107, 220], true), Motion::Idle);
        assert_eq!(d.mode, Mode::Pressed);
        assert_eq!(d.release(), End::Click);
        assert_eq!(d.motion([108.0, 20.0], [1108, 220], true), Motion::Reorder);
        assert_eq!(d.release(), End::Reordered);
    }
    #[test]
    fn leaving_the_window_tears_off_once_then_follows() {
        let mut d = drag(3);
        assert_eq!(d.motion([100.0, 40.0], [1100, 250], true), Motion::Reorder);
        assert_eq!(d.motion([100.0, -5.0], [1100, 190], false), Motion::TearOff);
        d.torn([250, 22]);
        assert_eq!(
            d.motion([0.0, 0.0], [1300, 150], false),
            Motion::Follow {
                origin: [1050, 128],
                check: false
            }
        );
        assert_eq!(
            d.motion([0.0, 0.0], [1301, 150], true),
            Motion::Follow {
                origin: [1051, 128],
                check: true
            }
        );
        // Back inside the source: still the torn window (no re-attach by moving).
        assert!(matches!(
            d.motion([50.0, 50.0], [1010, 260], true),
            Motion::Follow { .. }
        ));
        assert_eq!(d.release(), End::Finalize);
        assert!(d.set_target(Some(7)));
        assert!(!d.set_target(Some(7)));
        assert_eq!(d.release(), End::Dock(7));
    }
    #[test]
    fn leaving_directly_from_the_press_tears_off() {
        let mut d = drag(2);
        assert_eq!(
            d.motion([100.0, -30.0], [1100, 170], false),
            Motion::TearOff
        );
    }
    #[test]
    fn single_tab_moves_its_window_and_never_tears() {
        let mut d = drag(1);
        assert_eq!(
            d.motion([120.0, 20.0], [1120, 220], true),
            Motion::Follow {
                origin: [1020, 200],
                check: false
            }
        );
        assert!(matches!(
            d.motion([120.0, 20.0], [1500, 900], false),
            Motion::Follow {
                origin: [1400, 880],
                ..
            }
        ));
        assert_eq!(
            d.escape(),
            End::Restore {
                origin: [1000, 200]
            }
        );
        assert_eq!(d.capture_lost(), End::Finalize);
        // A maximized single-tab window does not move (nor tear off).
        let mut m = D::press(0, 1, true, [100.0, 20.0], [0, 0], [0, 0]);
        assert_eq!(m.motion([150.0, 20.0], [50, 0], true), Motion::Reorder);
        assert_eq!(m.motion([150.0, -20.0], [50, -20], false), Motion::Reorder);
    }
    #[test]
    fn esc_cancels_to_the_start_index_and_capture_loss_never_docks() {
        let mut d = drag(4);
        d.motion([200.0, 20.0], [1200, 220], true);
        d.index = 3;
        assert_eq!(d.escape(), End::Cancel { index: 1 });
        assert_eq!(d.capture_lost(), End::Reordered);
        d.motion([100.0, -9.0], [1100, 190], false);
        d.set_target(Some(2));
        assert_eq!(d.escape(), End::Cancel { index: 1 });
        assert_eq!(d.capture_lost(), End::Finalize);
        assert_eq!(drag(3).escape(), End::Click);
    }
    #[test]
    fn edge_fade_numbers() {
        let size = [800.0, 600.0];
        assert_eq!(edge_fade([400.0, 300.0], size), (0.6, -3.0));
        assert_eq!(edge_fade([400.0, 30.0], size), (0.6, -3.0));
        let (a, l) = edge_fade([400.0, 15.0], size);
        assert!((a - 0.45).abs() < 1e-6 && (l + 4.5).abs() < 1e-6);
        assert_eq!(edge_fade([0.0, 300.0], size), (0.3, -6.0));
        assert_eq!(edge_fade([-5.0, 300.0], size), (0.3, -6.0));
        let (a, _) = edge_fade([797.0, 300.0], size);
        assert!((a - 0.33).abs() < 1e-6);
    }
    #[test]
    fn tear_off_offset_scales_15_dip() {
        assert_eq!(tear_off_offset(1000, 96), [250, 15]);
        assert_eq!(tear_off_offset(1680, 144), [420, 23]);
        assert_eq!(tear_off_offset(2240, 192), [560, 30]);
    }
    #[test]
    fn clamp_origin_keeps_the_caption_on_the_cursor_monitor() {
        let work = [0, 0, 1920, 1040];
        // Inside: unchanged.
        assert_eq!(clamp_origin([100, 100], [1000, 700], work, 96), [100, 100]);
        // Above the top / below the bottom.
        assert_eq!(clamp_origin([100, -50], [1000, 700], work, 96), [100, 0]);
        assert_eq!(
            clamp_origin([100, 1100], [1000, 700], work, 96),
            [100, 1000]
        );
        // Far left / right: 64 DIP stay visible.
        assert_eq!(clamp_origin([-990, 10], [1000, 700], work, 96), [-936, 10]);
        assert_eq!(clamp_origin([1900, 10], [1000, 700], work, 144), [1824, 10]);
        // Monitor left of the primary (negative coordinates), 150 %.
        let left = [-2560, 0, 0, 1400];
        assert_eq!(
            clamp_origin([-2700, -10], [1200, 800], left, 144),
            [-2700, 0]
        );
        assert_eq!(
            clamp_origin([-3800, 1390], [1200, 800], left, 144),
            [-3664, 1340]
        );
    }
    #[test]
    fn ghost_slot_index_and_width_including_scroll() {
        // 3 tabs of 156 from x = 8.
        assert_eq!(ghost_slot(8.0, 8.0, 156.0, 3, 1000.0), (0, 156.0));
        assert_eq!(ghost_slot(170.0, 8.0, 156.0, 3, 1000.0), (1, 156.0));
        assert_eq!(ghost_slot(900.0, 8.0, 156.0, 3, 1000.0), (3, 156.0));
        assert_eq!(ghost_slot(-50.0, 8.0, 156.0, 3, 1000.0), (0, 156.0));
        // Width for n + 1: (500 − 38) / 5 = 92.4.
        let (_, w) = ghost_slot(10.0, 8.0, 115.5, 4, 500.0);
        assert!((w - 92.4).abs() < 1e-4);
        // Scrolled by 120: origin 8 − 120.
        assert_eq!(ghost_slot(100.0, -112.0, 60.0, 20, 600.0), (3, 60.0));
    }
}

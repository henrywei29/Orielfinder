//! Sizes and positions of the search window. Pure: numbers in, rectangles out.
//! `Placement` is in screen pixels, everything else in device-independent units.

use crate::{geometry::Rect, views::image::small_icon_dip};
use oriel_core::view_mode::Metrics;
use std::ops::Range;

pub(super) type BoxDip = [f32; 4];

const WINDOW_WIDTH: f32 = 680.0;
/// Free space between the window and the edges of a screen that is too small for it.
pub(super) const SCREEN_MARGIN: f32 = 24.0;
/// The window's top edge, as a share of the height of the work area.
const TOP_SHARE: f32 = 0.22;
const MOST_ROWS: usize = 9;
const FEWEST_ROWS: usize = 3;

// The command palette uses the same heights.
const INPUT_HEIGHT: f32 = 42.0;
const ROW_HEIGHT: f32 = 36.0;
const SEPARATOR_HEIGHT: f32 = 1.0;
const BOTTOM_PADDING: f32 = 6.0;

const SIDE_PADDING: f32 = 18.0;
pub(super) const ICON_GAP: f32 = 10.0;
/// Between a name and the folder on its right.
const FOLDER_GAP: f32 = 16.0;

/// Heights that grow with the text size the user chose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Sizes {
    pub input: f32,
    pub row: f32,
    pub icon: f32,
}

impl Sizes {
    pub fn new(metrics: Metrics) -> Self {
        let level = metrics.level() as f32;
        Self {
            input: INPUT_HEIGHT + level,
            row: ROW_HEIGHT + level,
            icon: small_icon_dip(metrics),
        }
    }

    fn window_height(self, rows: usize) -> f32 {
        self.input + SEPARATOR_HEIGHT + rows as f32 * self.row + BOTTOM_PADDING
    }
}

/// Where the window goes on the screen that holds the mouse pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Placement {
    pub bounds: Rect,
}

impl Placement {
    /// `work` is the screen without its taskbar.
    pub fn on_screen(work: Rect, dpi: u32, sizes: Sizes) -> Self {
        let scale = dpi.max(96) as f32 / 96.0;
        let work_width = (work.right - work.left) as f32;
        let work_height = (work.bottom - work.top) as f32;
        let margin = SCREEN_MARGIN * scale;

        let width = (WINDOW_WIDTH * scale).min(work_width - 2.0 * margin);
        let rows = rows_that_fit((work_height - 2.0 * margin) / scale, sizes);
        let height = (sizes.window_height(rows) * scale).min(work_height);

        let left = work.left as f32 + (work_width - width) / 2.0;
        let lowest_top = (work_height - margin - height).max(0.0);
        let top = work.top as f32 + (work_height * TOP_SHARE).min(lowest_top);

        let (left, top) = (left.round() as i32, top.round() as i32);
        Self {
            bounds: Rect::new(
                left,
                top,
                left + width.max(1.0).round() as i32,
                top + height.max(1.0).round() as i32,
            ),
        }
    }
}

fn rows_that_fit(available_height: f32, sizes: Sizes) -> usize {
    (FEWEST_ROWS..=MOST_ROWS)
        .rev()
        .find(|&rows| sizes.window_height(rows) <= available_height)
        .unwrap_or(FEWEST_ROWS)
}

/// The parts of the window's client area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Layout {
    pub window: BoxDip,
    /// The magnifying glass in front of the text box.
    pub glass: BoxDip,
    pub input: BoxDip,
    pub separator: BoxDip,
    pub list: BoxDip,
    pub sizes: Sizes,
}

/// The parts of one row that do not depend on its text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RowBoxes {
    /// The rounded background of a selected row.
    pub highlight: BoxDip,
    pub icon: BoxDip,
    pub text: BoxDip,
}

impl Layout {
    pub fn new([width, height]: [f32; 2], sizes: Sizes) -> Self {
        let icon_right = SIDE_PADDING + sizes.icon;
        let list_top = sizes.input + SEPARATOR_HEIGHT;
        Self {
            window: [0.0, 0.0, width, height],
            glass: [SIDE_PADDING, 0.0, icon_right, sizes.input],
            // The text box adds its own left padding, so the text starts where names start.
            input: [icon_right, 0.0, width - SIDE_PADDING, sizes.input],
            separator: [0.0, sizes.input, width, list_top],
            list: [0.0, list_top, width, height - BOTTOM_PADDING],
            sizes,
        }
    }

    pub fn list_height(&self) -> f32 {
        (self.list[3] - self.list[1]).max(0.0)
    }

    pub fn rows_per_page(&self) -> usize {
        ((self.list_height() / self.sizes.row) as usize).max(1)
    }

    pub fn row(&self, index: usize, scroll: f32) -> RowBoxes {
        let top = self.list[1] + index as f32 * self.sizes.row - scroll;
        let bottom = top + self.sizes.row;
        let [left, _, right, _] = self.list;
        let icon_left = left + SIDE_PADDING;
        let icon_right = icon_left + self.sizes.icon;
        let icon_top = (top + bottom - self.sizes.icon) / 2.0;
        RowBoxes {
            highlight: [left + 6.0, top + 1.0, right - 6.0, bottom - 1.0],
            icon: [icon_left, icon_top, icon_right, icon_top + self.sizes.icon],
            text: [icon_right + ICON_GAP, top, right - SIDE_PADDING, bottom],
        }
    }

    pub fn row_at(&self, [x, y]: [f32; 2], scroll: f32, count: usize) -> Option<usize> {
        let [left, top, right, bottom] = self.list;
        let inside = x >= left && x < right && y >= top && y < bottom;
        let index = ((y - top + scroll) / self.sizes.row).floor();
        (inside && index >= 0.0 && (index as usize) < count).then_some(index as usize)
    }

    pub fn visible_rows(&self, scroll: f32, count: usize) -> Range<usize> {
        crate::views::scroll::visible_range(scroll, self.list_height(), self.sizes.row, count)
    }
}

/// Shares the width of a row between the name and the folder on its right.
/// The name gets at least half, more if the folder does not need its part.
pub(super) fn share_row(total: f32, name: f32, folder: f32) -> (f32, f32) {
    if folder <= 0.0 {
        return (name.min(total), 0.0);
    }
    let most_for_name = (total / 2.0).max(total - FOLDER_GAP - folder);
    let name = name.min(most_for_name).max(0.0);
    let folder = folder.min(total - FOLDER_GAP - name).max(0.0);
    (name, folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STANDARD: Sizes = Sizes {
        input: 42.0,
        row: 36.0,
        icon: 16.0,
    };
    const FULL_HEIGHT: i32 = 42 + 1 + 9 * 36 + 6;

    fn placed(work: Rect, dpi: u32) -> Rect {
        Placement::on_screen(work, dpi, STANDARD).bounds
    }

    fn is_inside(inner: Rect, outer: Rect) -> bool {
        inner.left >= outer.left
            && inner.top >= outer.top
            && inner.right <= outer.right
            && inner.bottom <= outer.bottom
    }

    #[test]
    fn an_ordinary_screen_gets_the_full_size_near_the_top_center() {
        let window = placed(Rect::new(0, 0, 1920, 1040), 96);
        assert_eq!(window.right - window.left, 680);
        assert_eq!(window.bottom - window.top, FULL_HEIGHT);
        assert_eq!(window.left, (1920 - 680) / 2);
        assert_eq!(window.top, 229);
    }

    #[test]
    fn the_size_follows_the_scale_of_the_screen() {
        let window = placed(Rect::new(0, 0, 2880, 1560), 144);
        assert_eq!(window.right - window.left, 1020);
        assert_eq!(window.bottom - window.top, FULL_HEIGHT * 3 / 2 + 1);
    }

    #[test]
    fn a_narrow_screen_keeps_a_margin_on_both_sides() {
        let window = placed(Rect::new(0, 0, 600, 1000), 96);
        assert_eq!((window.left, window.right), (24, 576));
    }

    #[test]
    fn a_low_screen_moves_the_window_up_before_it_takes_rows_away() {
        let height = FULL_HEIGHT + 60;
        let window = placed(Rect::new(0, 0, 1920, height), 96);
        assert_eq!(window.bottom - window.top, FULL_HEIGHT);
        assert_eq!(window.bottom, height - 24);

        let window = placed(Rect::new(0, 0, 1920, 300), 96);
        assert_eq!(window.bottom - window.top, 42 + 1 + 5 * 36 + 6);
        assert!(is_inside(window, Rect::new(0, 0, 1920, 300)));
    }

    #[test]
    fn a_tiny_screen_still_gets_a_window_inside_it() {
        let work = Rect::new(0, 0, 320, 120);
        assert!(is_inside(placed(work, 96), work));
    }

    #[test]
    fn the_window_stays_beside_a_taskbar_on_any_edge() {
        let taskbars = [
            Rect::new(0, 48, 1920, 1080),
            Rect::new(0, 0, 1920, 1032),
            Rect::new(62, 0, 1920, 1080),
            Rect::new(0, 0, 1858, 1080),
        ];
        for work in taskbars {
            let window = placed(work, 96);
            assert!(is_inside(window, work), "{work:?} {window:?}");
            let space = [window.left - work.left, work.right - window.right];
            assert!((space[0] - space[1]).abs() <= 1, "{work:?} {window:?}");
        }
    }

    #[test]
    fn a_second_screen_with_negative_coordinates_and_its_own_scale() {
        let main = placed(Rect::new(0, 0, 2880, 1560), 144);
        let second = Rect::new(-1920, -200, 0, 840);
        let window = placed(second, 96);
        assert!(is_inside(window, second));
        assert_eq!(window.right - window.left, 680);
        assert_eq!(main.right - main.left, 1020);
    }

    #[test]
    fn the_client_area_is_divided_without_overlap() {
        let layout = Layout::new([680.0, FULL_HEIGHT as f32], STANDARD);
        assert_eq!(layout.rows_per_page(), 9);
        assert_eq!(layout.input[3], layout.separator[1]);
        assert_eq!(layout.separator[3], layout.list[1]);
        assert!(layout.glass[2] <= layout.input[0]);
        let last = layout.row(8, 0.0);
        assert!(last.highlight[3] <= layout.list[3]);
        assert!(last.icon[2] < last.text[0] && last.text[2] < last.highlight[2]);
    }

    #[test]
    fn a_point_finds_its_row_also_after_scrolling() {
        let layout = Layout::new([680.0, FULL_HEIGHT as f32], STANDARD);
        let top = layout.list[1];
        assert_eq!(layout.row_at([100.0, top], 0.0, 20), Some(0));
        assert_eq!(layout.row_at([100.0, top + 36.0], 0.0, 20), Some(1));
        assert_eq!(layout.row_at([100.0, top], 72.0, 20), Some(2));
        assert_eq!(layout.row_at([100.0, top + 36.0], 0.0, 1), None);
        assert_eq!(layout.row_at([100.0, top - 1.0], 72.0, 20), None);
        assert_eq!(layout.row_at([-1.0, top], 0.0, 20), None);
        assert_eq!(layout.row_at([100.0, layout.list[3]], 0.0, 20), None);
    }

    #[test]
    fn the_name_gets_at_least_half_of_the_row() {
        // Both fit.
        assert_eq!(share_row(600.0, 100.0, 200.0), (100.0, 200.0));
        // A long folder gives way to the name, but keeps what the name does not need.
        assert_eq!(share_row(600.0, 100.0, 900.0), (100.0, 484.0));
        // Both are long.
        assert_eq!(share_row(600.0, 900.0, 900.0), (300.0, 284.0));
        // A short folder leaves more than half to a long name.
        assert_eq!(share_row(600.0, 900.0, 84.0), (500.0, 84.0));
        // A drive has no folder.
        assert_eq!(share_row(600.0, 900.0, 0.0), (600.0, 0.0));
    }
}

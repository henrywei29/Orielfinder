//! Sizes and positions of the search window. Pure: numbers in, rectangles out.
//! `Placement` is in screen pixels, everything else in device-independent units.

use crate::{geometry::Rect, views::image::icon_dip};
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
/// Only `Ctrl+1` to `Ctrl+9` exist.
const MOST_NUMBERS: usize = 9;

const INPUT_HEIGHT: f32 = 56.0;
/// Keeps the background of a selected first row away from the line above it.
const LIST_GAP: f32 = 8.0;
const ROW_HEIGHT: f32 = 52.0;
const ICON_SIZE: f32 = 32.0;
const FOOTER_HEIGHT: f32 = 40.0;
const SEPARATOR_HEIGHT: f32 = 1.0;

pub(super) const SIDE_PADDING: f32 = 18.0;
pub(super) const ICON_GAP: f32 = 12.0;
const SHORTCUT_GAP: f32 = 12.0;
const GLASS_WIDTH: f32 = 24.0;

const NAME_FONT: f32 = 15.0;
const PLACE_FONT: f32 = 12.0;
const SHORTCUT_FONT: f32 = 13.0;
/// Room for one line of text, compared with the size of its font.
const LINE_HEIGHT: f32 = 1.4;
/// Room for `Ctrl+9`, compared with the size of its font.
const SHORTCUT_WIDTH: f32 = 4.0;

/// Sizes that grow with the text size the user chose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Sizes {
    pub input: f32,
    pub list_gap: f32,
    pub row: f32,
    pub icon: f32,
    pub footer: f32,
    pub name_font: f32,
    /// For the second line of a row.
    pub place_font: f32,
    pub shortcut_font: f32,
}

impl Sizes {
    pub fn new(metrics: Metrics) -> Self {
        let level = metrics.level() as f32;
        Self {
            input: INPUT_HEIGHT + level,
            list_gap: LIST_GAP + level,
            row: ROW_HEIGHT + 2.0 * level,
            icon: icon_dip(ICON_SIZE, metrics),
            footer: FOOTER_HEIGHT + level,
            name_font: metrics.chrome_font(NAME_FONT),
            place_font: metrics.chrome_font(PLACE_FONT),
            shortcut_font: metrics.chrome_font(SHORTCUT_FONT),
        }
    }

    pub fn window_height(self, rows: usize) -> f32 {
        self.input
            + SEPARATOR_HEIGHT
            + self.list_gap
            + rows as f32 * self.row
            + SEPARATOR_HEIGHT
            + self.footer
    }
}

/// Where the window goes on the screen that holds the mouse pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Placement {
    pub bounds: Rect,
}

impl Placement {
    /// `work` is the screen without its taskbar.
    pub fn on_screen(work: Rect, dpi: u32, sizes: Sizes, position: Option<[f64; 2]>) -> Self {
        let scale = dpi.max(96) as f32 / 96.0;
        let work_width = (work.right - work.left) as f32;
        let work_height = (work.bottom - work.top) as f32;
        let margin = SCREEN_MARGIN * scale;

        let width = (WINDOW_WIDTH * scale).min(work_width - 2.0 * margin);
        let rows = rows_that_fit((work_height - 2.0 * margin) / scale, sizes);
        let height = (sizes.window_height(rows) * scale).min(work_height);

        let pixel_width = width.max(1.0).round() as i32;
        let pixel_height = height.max(1.0).round() as i32;
        let (left, top) = if let Some([x, y]) = position {
            let dx = work.right - work.left - pixel_width;
            let dy = work.bottom - work.top - pixel_height;
            (
                work.left + (x * f64::from(dx)).round() as i32,
                work.top + (y * f64::from(dy)).round() as i32,
            )
        } else {
            // Keep the original subpixel centering until the user moves the window.
            let left = work.left as f32 + (work_width - width) / 2.0;
            let lowest_top = (work_height - margin - height).max(0.0);
            let top = work.top as f32 + (work_height * TOP_SHARE).min(lowest_top);
            (left.round() as i32, top.round() as i32)
        };
        Self {
            bounds: Rect::new(left, top, left + pixel_width, top + pixel_height),
        }
    }

    /// The window can travel only as far as its opposite edge allows.
    pub fn position_in(self, work: Rect) -> [f64; 2] {
        fn share(offset: i32, travel: i32) -> f64 {
            if travel <= 0 {
                return 0.0;
            }
            (f64::from(offset) / f64::from(travel)).clamp(0.0, 1.0)
        }
        let window = self.bounds;
        let dx = work.right - work.left - (window.right - window.left);
        let dy = work.bottom - work.top - (window.bottom - window.top);
        [
            share(window.left - work.left, dx),
            share(window.top - work.top, dy),
        ]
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
    pub input: BoxDip,
    /// The magnifying glass at the right end of the input area.
    pub glass: BoxDip,
    pub separator: BoxDip,
    /// Where rows are drawn and clicked. The gap above it is not a part of it.
    pub list: BoxDip,
    pub footer_separator: BoxDip,
    pub footer: BoxDip,
    pub sizes: Sizes,
}

/// The parts of one row that do not depend on its text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RowBoxes {
    /// Full-width background of a selected or hovered row (square corners).
    pub highlight: BoxDip,
    pub icon: BoxDip,
    pub text: BoxDip,
    pub shortcut: BoxDip,
}

impl Layout {
    pub fn new([width, height]: [f32; 2], sizes: Sizes) -> Self {
        let right_edge = (width - SIDE_PADDING).max(SIDE_PADDING);
        let glass_left = (right_edge - GLASS_WIDTH).max(SIDE_PADDING);
        let separator_bottom = sizes.input + SEPARATOR_HEIGHT;
        let list_top = separator_bottom + sizes.list_gap;
        let footer_top = (height - sizes.footer).max(list_top + SEPARATOR_HEIGHT);
        let list_bottom = (footer_top - SEPARATOR_HEIGHT).max(list_top);
        Self {
            window: [0.0, 0.0, width, height],
            input: [SIDE_PADDING, 0.0, glass_left, sizes.input],
            glass: [glass_left, 0.0, right_edge, sizes.input],
            separator: [SIDE_PADDING, sizes.input, right_edge, separator_bottom],
            list: [0.0, list_top, width, list_bottom],
            footer_separator: [0.0, list_bottom, width, footer_top],
            footer: [0.0, footer_top, width, height],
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
        let text_left = icon_right + ICON_GAP;
        let shortcut_right = (right - SIDE_PADDING).max(text_left);
        let shortcut_width = (self.sizes.shortcut_font * SHORTCUT_WIDTH).ceil();
        let shortcut_left = (shortcut_right - shortcut_width).max(text_left);
        let text_right = (shortcut_left - SHORTCUT_GAP).max(text_left);
        RowBoxes {
            highlight: [left, top, right, bottom],
            icon: [icon_left, icon_top, icon_right, icon_top + self.sizes.icon],
            text: [text_left, top, text_right, bottom],
            shortcut: [shortcut_left, top, shortcut_right, bottom],
        }
    }

    /// The name and the second line, which are together in the middle of the row.
    pub fn two_lines(&self, [left, top, right, bottom]: BoxDip) -> (BoxDip, BoxDip) {
        let line_height = |font: f32| (font * LINE_HEIGHT).ceil();
        let name_height = line_height(self.sizes.name_font);
        let place_height = line_height(self.sizes.place_font);
        let name_top = ((top + bottom - name_height - place_height) / 2.0).max(top);
        let place_top = name_top + name_height;
        (
            [left, name_top, right, place_top],
            [left, place_top, right, place_top + place_height],
        )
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

    /// The rows with `Ctrl+1` and so on beside them. A row that is cut off has no number.
    pub fn numbered_rows(&self, scroll: f32, count: usize) -> Range<usize> {
        // Positions are not exact. A row still counts if so little of it is missing.
        const TOLERANCE: f32 = 0.01;
        let row = self.sizes.row;
        let first = ((scroll - TOLERANCE) / row).ceil().max(0.0) as usize;
        let end = ((scroll + self.list_height() + TOLERANCE) / row).floor() as usize;
        let first = first.min(count);
        first..end.min(count).min(first + MOST_NUMBERS).max(first)
    }

    /// The number beside that row.
    pub fn number_of_row(&self, index: usize, scroll: f32, count: usize) -> Option<u8> {
        let rows = self.numbered_rows(scroll, count);
        rows.contains(&index)
            .then(|| (index - rows.start + 1) as u8)
    }

    /// The row beside that number, which is `1..=9`.
    pub fn numbered_row(&self, number: u8, scroll: f32, count: usize) -> Option<usize> {
        let mut rows = self.numbered_rows(scroll, count);
        rows.nth(usize::from(number - 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STANDARD: Sizes = Sizes {
        input: 56.0,
        list_gap: 8.0,
        row: 52.0,
        icon: 32.0,
        footer: 40.0,
        name_font: 15.0,
        place_font: 12.0,
        shortcut_font: 13.0,
    };
    const FULL_HEIGHT: i32 = height_with(9);

    const fn height_with(rows: i32) -> i32 {
        56 + 1 + 8 + rows * 52 + 1 + 40
    }

    fn placed(work: Rect, dpi: u32) -> Rect {
        Placement::on_screen(work, dpi, STANDARD, None).bounds
    }

    fn is_inside(inner: Rect, outer: Rect) -> bool {
        inner.left >= outer.left
            && inner.top >= outer.top
            && inner.right <= outer.right
            && inner.bottom <= outer.bottom
    }

    #[test]
    fn saved_positions_round_trip_within_a_pixel_on_each_screen() {
        for (work, dpi) in [
            (Rect::new(0, 0, 600, 420), 96),
            (Rect::new(0, 0, 3840, 2160), 144),
            (Rect::new(-1920, -200, 0, 840), 96),
            (Rect::new(61, 0, 1920, 1080), 96),
        ] {
            for position in [
                [0., 0.],
                [1., 0.],
                [0., 1.],
                [1., 1.],
                [0.5, 0.5],
                [0.37, 0.22],
            ] {
                let placed = Placement::on_screen(work, dpi, STANDARD, Some(position));
                let window = placed.bounds;
                assert!(is_inside(window, work));
                let dx = work.right - work.left - (window.right - window.left);
                let dy = work.bottom - work.top - (window.bottom - window.top);
                let [x, y] = placed.position_in(work);
                assert!((x - position[0]).abs() * f64::from(dx) < 1.0);
                assert!((y - position[1]).abs() * f64::from(dy) < 1.0);
            }
        }
    }

    #[test]
    fn a_partial_escape_stops_at_the_nearest_edge() {
        let work = Rect::new(30, 50, 800, 700);
        let window = Placement {
            bounds: Rect::new(0, 200, 680, 774),
        };
        assert_eq!(window.position_in(work), [0., 1.]);
    }

    #[test]
    fn no_room_to_move_means_zero_offset() {
        let work = Rect::new(-400, 20, 0, 320);
        assert_eq!(Placement { bounds: work }.position_in(work), [0., 0.]);
    }

    #[test]
    fn everything_grows_with_the_text_size() {
        assert_eq!(Sizes::new(Metrics::default()), STANDARD);
        assert_eq!(
            Sizes::new(Metrics::new(2.0, 5.0)),
            Sizes {
                input: 61.0,
                list_gap: 13.0,
                row: 62.0,
                icon: 40.0,
                footer: 45.0,
                name_font: 20.0,
                place_font: 17.0,
                shortcut_font: 18.0,
            }
        );
    }

    #[test]
    fn two_lines_are_in_the_middle_of_the_row_without_touching_its_edges() {
        for text_size in 0..=5 {
            let sizes = Sizes::new(Metrics::new(2.0, text_size as f32));
            let layout = Layout::new([680.0, sizes.window_height(9)], sizes);
            let [_, top, _, bottom] = layout.row(3, 0.0).text;
            let (name, place) = layout.two_lines(layout.row(3, 0.0).text);
            assert_eq!(name[3], place[1]);
            assert!(name[3] - name[1] >= 1.4 * sizes.name_font);
            assert!(place[3] - place[1] >= 1.4 * sizes.place_font);
            let [above, below] = [name[1] - top, bottom - place[3]];
            assert!(
                above >= 4.0 && (above - below).abs() < 0.01,
                "{above} {below}"
            );
        }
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
        assert_eq!(window.bottom - window.top, FULL_HEIGHT * 3 / 2);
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

        let window = placed(Rect::new(0, 0, 1920, 420), 96);
        assert_eq!(window.bottom - window.top, height_with(5));
        assert!(is_inside(window, Rect::new(0, 0, 1920, 420)));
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
        let first = layout.row(0, 0.0);
        // The text starts above the icons, and the magnifying glass is on the right.
        assert_eq!(layout.input[0], first.icon[0]);
        assert!(layout.input[2] <= layout.glass[0]);
        assert_eq!(layout.separator[0], SIDE_PADDING);
        assert_eq!(layout.separator[2], 680.0 - SIDE_PADDING);
        assert_eq!(layout.input[3], layout.separator[1]);
        assert_eq!(layout.list[1], layout.separator[3] + 8.0);
        assert_eq!(layout.list[3], layout.footer_separator[1]);
        assert_eq!(layout.footer_separator[3], layout.footer[1]);
        assert_eq!(layout.footer[3] - layout.footer[1], 40.0);
        let last = layout.row(8, 0.0);
        assert_eq!((last.highlight[0], last.highlight[2]), (0.0, 680.0));
        assert!(last.highlight[3] <= layout.list[3]);
        assert_eq!(last.text[0] - last.icon[2], 12.0);
        assert!(last.text[2] < last.shortcut[0] && last.shortcut[2] < last.highlight[2]);
    }

    #[test]
    fn a_point_finds_its_row_also_after_scrolling() {
        let layout = Layout::new([680.0, FULL_HEIGHT as f32], STANDARD);
        let top = layout.list[1];
        assert_eq!(layout.row_at([100.0, top], 0.0, 20), Some(0));
        assert_eq!(layout.row_at([100.0, top + 52.0], 0.0, 20), Some(1));
        assert_eq!(layout.row_at([100.0, top], 104.0, 20), Some(2));
        assert_eq!(layout.row_at([100.0, top + 52.0], 0.0, 1), None);
        // Nothing is in the gap above, not even a row that is scrolled halfway out.
        assert_eq!(layout.row_at([100.0, top - 1.0], 0.0, 20), None);
        assert_eq!(layout.row_at([100.0, top - 1.0], 104.0, 20), None);
        assert_eq!(layout.row_at([-1.0, top], 0.0, 20), None);
        assert_eq!(layout.row_at([100.0, layout.list[3]], 0.0, 20), None);
    }

    #[test]
    fn numbers_start_at_the_first_row_that_is_not_cut_off() {
        let layout = Layout::new([680.0, FULL_HEIGHT as f32], STANDARD);
        for (scroll, rows) in [
            (0.0, 0..9),
            // One row further down.
            (52.0, 1..10),
            // Half of the first row and half of the last one are cut off.
            (26.0, 1..9),
        ] {
            assert_eq!(layout.numbered_rows(scroll, 20), rows);
            for (number, row) in (1..).zip(rows.clone()) {
                assert_eq!(layout.number_of_row(row, scroll, 20), Some(number));
                assert_eq!(layout.numbered_row(number, scroll, 20), Some(row));
            }
            assert_eq!(layout.number_of_row(rows.end, scroll, 20), None);
        }
        assert_eq!(layout.number_of_row(0, 26.0, 20), None);
        assert_eq!(layout.numbered_row(9, 26.0, 20), None);
    }

    #[test]
    fn only_rows_that_are_there_and_fit_have_numbers() {
        let layout = Layout::new([680.0, FULL_HEIGHT as f32], STANDARD);
        assert_eq!(layout.numbered_rows(0.0, 0), 0..0);
        assert_eq!(layout.numbered_rows(0.0, 3), 0..3);
        assert_eq!(layout.numbered_row(4, 0.0, 3), None);

        let tall = Layout::new([680.0, STANDARD.window_height(12)], STANDARD);
        assert_eq!(tall.numbered_rows(0.0, 20), 0..9);

        let short = Layout::new([680.0, STANDARD.window_height(5)], STANDARD);
        assert_eq!(short.numbered_rows(0.0, 20), 0..5);
        assert_eq!(short.numbered_row(6, 0.0, 20), None);
    }
}

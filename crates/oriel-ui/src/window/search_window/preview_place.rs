//! Where the window and its preview go together. Pure, in pixels of the screen.

use super::layout::SCREEN_MARGIN;
use crate::geometry::Rect;

/// Between the two windows.
const GAP: f32 = 12.0;
/// Quick Look has this size without a main window, and never gets smaller than the second.
const PREFERRED: [f32; 2] = [800.0, 600.0];
const SMALLEST: [f32; 2] = [500.0, 400.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Pair {
    pub window: Rect,
    pub preview: Rect,
}

impl Pair {
    /// A saved position may be flush with the taskbar. Use the entire work area first.
    pub fn anchored(work: Rect, dpi: u32, window: Rect) -> Self {
        let screen = Screen::new(work, dpi);
        if let Some(preview) = screen.around(work, window) {
            return Self { window, preview };
        }
        let mut pair = Self::new(work, dpi, window);
        // On very short screens even the search window alone needs the margins.
        if pair.window.bottom > work.bottom {
            pair.window = moved_to(window, pair.window.left, work.bottom - height(window));
        }
        pair
    }

    /// `work` is the screen without its taskbar, and `window` the place without a preview.
    pub fn new(work: Rect, dpi: u32, window: Rect) -> Self {
        let screen = Screen::new(work, dpi);
        screen
            .side_by_side(window)
            .or_else(|| screen.preview_below(window))
            .unwrap_or_else(|| screen.overlapping(window))
    }
}

/// The free part of a screen, and the sizes at its scale.
struct Screen {
    free: Rect,
    gap: i32,
    preferred: [i32; 2],
    smallest: [i32; 2],
}

impl Screen {
    fn new(work: Rect, dpi: u32) -> Self {
        let scale = dpi.max(96) as f32 / 96.0;
        let pixels = |dip: f32| (dip * scale).round() as i32;
        let margin = pixels(SCREEN_MARGIN);
        Self {
            free: Rect::new(
                work.left + margin,
                work.top + margin,
                work.right - margin,
                work.bottom - margin,
            ),
            gap: pixels(GAP),
            preferred: PREFERRED.map(pixels),
            smallest: SMALLEST.map(pixels),
        }
    }

    fn around(&self, work: Rect, window: Rect) -> Option<Rect> {
        let [min_width, min_height] = self.smallest;
        let [ideal_width, ideal_height] = self.preferred;
        let right = work.right - window.right - self.gap;
        let left = window.left - work.left - self.gap;
        if height(work) >= min_height {
            let h = ideal_height.min(height(work));
            let top = window.top.min(work.bottom - h);
            if right >= min_width {
                return Some(sized(
                    window.right + self.gap,
                    top,
                    ideal_width.min(right),
                    h,
                ));
            }
            if left >= min_width {
                let w = ideal_width.min(left);
                return Some(sized(window.left - self.gap - w, top, w, h));
            }
        }
        let below = work.bottom - window.bottom - self.gap;
        if below < min_height || width(work) < min_width {
            return None;
        }
        let w = ideal_width.min(width(work));
        let x = window.left.min(work.right - w);
        Some(sized(
            x,
            window.bottom + self.gap,
            w,
            ideal_height.min(below),
        ))
    }

    /// Both together in the middle.
    fn side_by_side(&self, window: Rect) -> Option<Pair> {
        let space = width(self.free) - width(window) - self.gap;
        let preview_width = space.min(self.preferred[0]);
        if preview_width < self.smallest[0] {
            return None;
        }
        let left = self.free.left + (space - preview_width) / 2;
        let (top, preview_height) = self.beside(window);
        let window = moved_to(window, left, top);
        let preview = sized(window.right + self.gap, top, preview_width, preview_height);
        Some(Pair { window, preview })
    }

    fn preview_below(&self, window: Rect) -> Option<Pair> {
        let space = height(self.free) - height(window) - self.gap;
        if space < self.smallest[1] {
            return None;
        }
        let lowest_top = self.free.top + space - self.smallest[1];
        let window = moved_to(window, window.left, window.top.min(lowest_top));
        let top = window.bottom + self.gap;
        let preview_width = self.preferred[0].min(width(self.free));
        let preview_height = self.preferred[1].min(self.free.bottom - top);
        let left = self.free.left + (width(self.free) - preview_width) / 2;
        let preview = sized(left, top, preview_width, preview_height);
        Some(Pair { window, preview })
    }

    /// There is no room for both. The names on the left stay visible for the longest.
    fn overlapping(&self, window: Rect) -> Pair {
        let (top, preview_height) = self.beside(window);
        let preview_width = self.smallest[0].min(width(self.free));
        let left = self.free.right - preview_width;
        Pair {
            window: moved_to(window, self.free.left, top),
            preview: sized(left, top, preview_width, preview_height),
        }
    }

    /// The common top edge and the height of the preview. A low screen moves both up.
    fn beside(&self, window: Rect) -> (i32, i32) {
        let needed = self.smallest[1].max(height(window));
        let lowest_top = self.free.bottom - needed;
        let top = window.top.min(lowest_top).max(self.free.top);
        (top, self.preferred[1].min(self.free.bottom - top))
    }
}

fn width(rect: Rect) -> i32 {
    rect.right - rect.left
}

fn height(rect: Rect) -> i32 {
    rect.bottom - rect.top
}

fn sized(left: i32, top: i32, width: i32, height: i32) -> Rect {
    Rect::new(left, top, left + width, top + height)
}

fn moved_to(rect: Rect, left: i32, top: i32) -> Rect {
    sized(left, top, width(rect), height(rect))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::search_window::layout::{Placement, Sizes};
    use oriel_core::view_mode::Metrics;

    fn pair(work: Rect, dpi: u32) -> (Rect, Pair) {
        let sizes = Sizes::new(Metrics::default());
        let alone = Placement::on_screen(work, dpi, sizes, None).bounds;
        (alone, Pair::new(work, dpi, alone))
    }

    fn assert_inside(work: Rect, pair: Pair) {
        for rect in [pair.window, pair.preview] {
            assert!(
                rect.left >= work.left && rect.right <= work.right,
                "{pair:?}"
            );
            assert!(
                rect.top >= work.top && rect.bottom <= work.bottom,
                "{pair:?}"
            );
        }
    }

    fn assert_centered(work: Rect, pair: Pair) {
        let space = [
            pair.window.left - work.left,
            work.right - pair.preview.right,
        ];
        assert!((space[0] - space[1]).abs() <= 1, "{pair:?}");
    }

    fn anchored(work: Rect, window: Rect) -> Rect {
        let pair = Pair::anchored(work, 96, window);
        assert_inside(work, pair);
        assert_eq!(pair.window, window);
        pair.preview
    }

    #[test]
    fn a_saved_position_prefers_the_right_even_when_both_sides_fit() {
        let work = Rect::new(-1920, 0, 0, 1040);
        let window = sized(-1300, 466, 680, 574);
        assert_eq!(anchored(work, window).left, window.right + 12);
    }

    #[test]
    fn exactly_the_minimum_width_on_the_left_is_enough() {
        let work = Rect::new(60, 0, 1252, 1040);
        let window = sized(572, 0, 680, 574);
        assert_eq!(anchored(work, window).right, window.left - 12);
    }

    #[test]
    fn a_narrow_screen_with_a_saved_position_uses_the_space_below() {
        let work = Rect::new(0, 0, 1080, 1600);
        let window = sized(400, 150, 680, 574);
        let preview = anchored(work, window);
        assert_eq!([preview.left, preview.top], [280, window.bottom + 12]);
    }

    #[test]
    fn the_fallback_keeps_a_full_height_window_inside_the_work_area() {
        let work = Rect::new(-600, 0, 0, 180);
        let (window, _) = pair(work, 144);
        let pair = Pair::anchored(work, 144, window);
        assert_inside(work, pair);
        assert_eq!(pair.window.top, work.top);
    }

    #[test]
    fn without_room_at_the_saved_position_the_usual_pair_takes_over() {
        let work = Rect::new(0, 0, 1300, 850);
        let window = sized(310, 120, 680, 574);
        let pair = Pair::anchored(work, 96, window);
        assert_eq!(pair, Pair::new(work, 96, window));
        assert_inside(work, pair);
    }

    #[test]
    fn on_an_ordinary_screen_both_are_in_the_middle_side_by_side() {
        let work = Rect::new(0, 0, 1920, 1040);
        let (alone, pair) = pair(work, 96);
        assert_eq!(pair.window, sized(214, alone.top, 680, 574));
        assert_eq!(pair.preview, sized(214 + 680 + 12, alone.top, 800, 600));
        assert_centered(work, pair);
    }

    #[test]
    fn everything_grows_with_the_scale_of_the_screen() {
        let work = Rect::new(0, 0, 3840, 2080);
        let (_, pair) = pair(work, 144);
        assert_eq!(pair.preview.left - pair.window.right, 18);
        assert_eq!([width(pair.preview), height(pair.preview)], [1200, 900]);
        assert_centered(work, pair);
    }

    #[test]
    fn a_second_screen_has_its_own_coordinates() {
        let work = Rect::new(-1920, -200, 0, 840);
        let (alone, pair) = pair(work, 96);
        assert_eq!(pair.window.top, alone.top);
        assert_inside(work, pair);
        assert_centered(work, pair);
    }

    #[test]
    fn on_a_narrower_screen_the_preview_gets_narrower() {
        let work = Rect::new(0, 0, 1280, 1040);
        let (_, pair) = pair(work, 96);
        assert_eq!(width(pair.window), 680);
        assert_eq!(width(pair.preview), 1280 - 2 * 24 - 680 - 12);
        assert_centered(work, pair);
    }

    #[test]
    fn on_a_low_screen_both_move_up() {
        let work = Rect::new(0, 0, 1920, 450);
        let (_, first) = pair(work, 96);
        assert_eq!(first.window.top, first.preview.top);
        assert_eq!(height(first.preview), 400);
        assert_inside(work, first);

        let work = Rect::new(0, 0, 1920, 500);
        let (_, second) = pair(work, 96);
        assert_eq!(second.window.top, second.preview.top);
        assert_eq!(height(second.preview), height(second.window));
        assert_inside(work, second);
    }

    #[test]
    fn on_a_screen_that_stands_upright_the_preview_goes_below() {
        let work = Rect::new(0, 0, 1080, 1880);
        let (alone, pair) = pair(work, 96);
        assert_eq!(pair.window, alone);
        assert_eq!(pair.preview, sized(140, alone.bottom + 12, 800, 600));
    }

    #[test]
    fn below_the_window_needs_room_too() {
        let work = Rect::new(0, 0, 1080, 1040);
        let (alone, pair) = pair(work, 96);
        assert!(pair.window.top < alone.top);
        assert_eq!(pair.preview.top, pair.window.bottom + 12);
        assert_eq!(height(pair.preview), 400);
        assert_inside(work, pair);
    }

    #[test]
    fn without_room_for_both_the_names_stay_visible() {
        let work = Rect::new(0, 0, 1100, 590);
        let (_, pair) = pair(work, 96);
        assert_eq!(pair.window.left, 24);
        assert_eq!(pair.preview.right, 1100 - 24);
        assert!(pair.preview.left - pair.window.left > width(pair.window) / 2);
        assert_inside(work, pair);
    }

    #[test]
    fn a_tiny_screen_still_gets_both_inside_it() {
        let work = Rect::new(0, 0, 400, 300);
        let (_, pair) = pair(work, 96);
        assert_inside(work, pair);
        assert!(width(pair.preview) > 0 && height(pair.preview) > 0);
    }
}

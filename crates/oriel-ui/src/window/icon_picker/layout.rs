//! Where everything on the icon picker is, in DIP. Needs no window.
use std::ops::Range;

/// The presets come in groups of eight, and there are eight colors.
pub const COLUMNS: usize = 8;
const ROWS: f32 = 9.0;
const CELL: f32 = 42.0;
const PADDING: f32 = 20.0;
/// From the top of the card to the icons, and below them.
const ABOVE_CELLS: f32 = 156.0;
const BELOW_CELLS: f32 = 14.0;
/// What stays free between the card and the edges of a small window.
const MARGIN: f32 = 12.0;
const MIN_THUMB: f32 = 24.0;

/// Left, top, right, bottom.
pub type Rect = [f32; 4];

pub fn contains([left, top, right, bottom]: Rect, x: f32, y: f32) -> bool {
    (left..right).contains(&x) && (top..bottom).contains(&y)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub card: Rect,
    pub current_icon: Rect,
    pub name: Rect,
    /// The button that brings the usual icon back.
    pub usual: Rect,
    pub close: Rect,
    pub pages: [Rect; 3],
    /// The line above the icons: the colors, the text box or the button.
    pub tools: Rect,
    pub browse: Rect,
    /// The part of the card in which the icons scroll.
    pub cells: Rect,
    /// Side of the square around one icon.
    pub cell: f32,
}

impl Layout {
    /// The widths of the two buttons depend on the language.
    pub fn new([width, height]: [f32; 2], usual_width: f32, browse_width: f32) -> Self {
        let columns = COLUMNS as f32;
        let card_width = (columns * CELL + 2.0 * PADDING).min(width - 2.0 * MARGIN);
        let cell = ((card_width - 2.0 * PADDING) / columns).max(1.0);
        let free = height - 2.0 * MARGIN - ABOVE_CELLS - BELOW_CELLS;
        let cells_height = (ROWS * cell).min(free).max(cell);
        let card_height = ABOVE_CELLS + cells_height + BELOW_CELLS;

        let left = ((width - card_width) * 0.5).max(0.0);
        let top = ((height - card_height) * 0.5).max(0.0);
        let (inner_left, inner_right) = (left + PADDING, left + PADDING + columns * cell);
        let close = [
            inner_right - 24.0,
            top + 24.0,
            inner_right + 4.0,
            top + 52.0,
        ];
        let usual = [
            close[0] - 4.0 - usual_width,
            top + 24.0,
            close[0] - 4.0,
            top + 52.0,
        ];
        let page_width = columns * cell / 3.0;
        let page = |index: usize| {
            let page_left = inner_left + index as f32 * page_width;
            [page_left, top + 70.0, page_left + page_width, top + 102.0]
        };
        let tools = [inner_left, top + 114.0, inner_right, top + 146.0];
        let cells_top = top + ABOVE_CELLS;
        Self {
            card: [left, top, left + card_width, top + card_height],
            current_icon: [inner_left, top + 18.0, inner_left + 40.0, top + 58.0],
            name: [inner_left + 52.0, top + 18.0, usual[0] - 8.0, top + 58.0],
            usual,
            close,
            pages: [page(0), page(1), page(2)],
            tools,
            browse: [tools[0], tools[1], tools[0] + browse_width, tools[3]],
            cells: [inner_left, cells_top, inner_right, cells_top + cells_height],
            cell,
        }
    }

    /// One of the eight colors, above the column of icons with the same number.
    pub fn color(&self, index: usize) -> Rect {
        let left = self.tools[0] + index as f32 * self.cell;
        [left, self.tools[1], left + self.cell, self.tools[3]]
    }

    pub fn cell(&self, index: usize, scroll: f32) -> Rect {
        let (row, column) = (index / COLUMNS, index % COLUMNS);
        let left = self.cells[0] + column as f32 * self.cell;
        let top = self.cells[1] + row as f32 * self.cell - scroll;
        [left, top, left + self.cell, top + self.cell]
    }

    pub fn cell_at(&self, x: f32, y: f32, scroll: f32, count: usize) -> Option<usize> {
        if !contains(self.cells, x, y) {
            return None;
        }
        let column = ((x - self.cells[0]) / self.cell) as usize;
        let row = ((y - self.cells[1] + scroll) / self.cell) as usize;
        let index = row * COLUMNS + column.min(COLUMNS - 1);
        (index < count).then_some(index)
    }

    /// The icons of which at least a part is in view.
    pub fn visible_cells(&self, scroll: f32, count: usize) -> Range<usize> {
        let first_row = (scroll / self.cell).floor() as usize;
        let end_row = ((scroll + self.height()) / self.cell).ceil() as usize;
        (first_row * COLUMNS).min(count)..(end_row * COLUMNS).min(count)
    }

    pub fn rows_in_view(&self) -> usize {
        ((self.height() / self.cell).floor() as usize).max(1)
    }

    fn height(&self) -> f32 {
        self.cells[3] - self.cells[1]
    }

    pub fn max_scroll(&self, count: usize) -> f32 {
        let rows = count.div_ceil(COLUMNS) as f32;
        (rows * self.cell - self.height()).max(0.0)
    }

    /// The nearest scroll position that shows all of one icon.
    pub fn scroll_to(&self, index: usize, scroll: f32) -> f32 {
        let top = (index / COLUMNS) as f32 * self.cell;
        let lowest = (top + self.cell - self.height()).max(0.0);
        scroll.clamp(lowest.min(top), top)
    }

    /// The part of the scroll bar to drag. `None` if everything fits.
    pub fn thumb(&self, scroll: f32, count: usize) -> Option<Rect> {
        let max_scroll = self.max_scroll(count);
        if max_scroll <= 0.0 {
            return None;
        }
        let length = self.thumb_length(max_scroll);
        let top = self.cells[1] + scroll / max_scroll * (self.height() - length);
        let right = self.card[2] - 4.0;
        Some([right - 10.0, top, right, top + length])
    }

    fn thumb_length(&self, max_scroll: f32) -> f32 {
        let height = self.height();
        (height * height / (height + max_scroll)).clamp(MIN_THUMB.min(height), height)
    }

    /// The scroll position that puts the top of the thumb at this height.
    pub fn scroll_for_thumb(&self, thumb_top: f32, count: usize) -> f32 {
        let max_scroll = self.max_scroll(count);
        let track = self.height() - self.thumb_length(max_scroll);
        if track <= 0.0 {
            return 0.0;
        }
        ((thumb_top - self.cells[1]) / track).clamp(0.0, 1.0) * max_scroll
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANY: usize = 700;

    fn layout(client: [f32; 2]) -> Layout {
        Layout::new(client, 90.0, 70.0)
    }

    #[test]
    fn all_presets_are_visible_without_scrolling_in_a_usual_window() {
        let layout = layout([1100.0, 700.0]);
        assert_eq!(layout.max_scroll(72), 0.0);
        assert_eq!(layout.visible_cells(0.0, 72), 0..72);
        assert_eq!(layout.thumb(0.0, 72), None);
        let last = layout.cell(71, 0.0);
        assert!(last[2] <= layout.cells[2] + 0.01 && last[3] <= layout.cells[3] + 0.01);
    }

    #[test]
    fn the_card_is_in_the_middle_and_stays_inside_a_small_window() {
        let usual = layout([1100.0, 700.0]).card;
        assert!((usual[0] + usual[2] - 1100.0).abs() < 0.01);
        assert!((usual[1] + usual[3] - 700.0).abs() < 0.01);
        for client in [[360.0, 420.0], [300.0, 300.0]] {
            let layout = layout(client);
            assert!(layout.card[0] >= 0.0 && layout.card[2] <= client[0]);
            assert!(layout.card[1] >= 0.0 && layout.card[3] <= client[1]);
            assert!(layout.cells[2] <= layout.card[2]);
            assert!(layout.rows_in_view() >= 1);
            assert!(layout.max_scroll(72) > 0.0, "{client:?}");
        }
    }

    /// Windows calls this size while a window is being minimized.
    #[test]
    fn an_empty_window_has_a_layout_without_nonsense_numbers() {
        let layout = layout([0.0, 0.0]);
        assert!(layout.cell >= 1.0);
        assert!(layout.max_scroll(MANY).is_finite());
        assert!(layout.scroll_for_thumb(50.0, MANY).is_finite());
        assert!(layout.visible_cells(0.0, MANY).len() < MANY);
    }

    #[test]
    fn every_icon_is_found_where_it_is_drawn() {
        let layout = layout([1100.0, 500.0]);
        let scroll = 100.0;
        for index in layout.visible_cells(scroll, MANY) {
            let [left, top, right, bottom] = layout.cell(index, scroll);
            let middle = [(left + right) * 0.5, (top + bottom) * 0.5];
            let shown = contains(layout.cells, middle[0], middle[1]);
            let found = layout.cell_at(middle[0], middle[1], scroll, MANY);
            assert_eq!(found, shown.then_some(index));
        }
        let [left, _, _, bottom] = layout.cells;
        assert_eq!(layout.cell_at(left + 1.0, bottom - 1.0, 0.0, 3), None);
    }

    #[test]
    fn scrolling_to_an_icon_moves_no_more_than_needed() {
        let layout = layout([1100.0, 700.0]);
        assert_eq!(layout.scroll_to(0, 0.0), 0.0);
        assert_eq!(layout.scroll_to(71, 0.0), 0.0);
        let scroll = layout.scroll_to(72, 0.0);
        assert!((scroll - layout.cell).abs() < 0.01, "one row further");
        assert_eq!(layout.scroll_to(72, scroll), scroll);
        assert_eq!(layout.scroll_to(3, scroll), 0.0);
        let end = layout.scroll_to(MANY - 1, 0.0);
        assert!((end - layout.max_scroll(MANY)).abs() < 0.01);
    }

    #[test]
    fn the_thumb_follows_the_scroll_position_and_back() {
        let layout = layout([1100.0, 700.0]);
        let max_scroll = layout.max_scroll(MANY);
        let top = layout.thumb(0.0, MANY).unwrap();
        let bottom = layout.thumb(max_scroll, MANY).unwrap();
        assert!((top[1] - layout.cells[1]).abs() < 0.01);
        assert!((bottom[3] - layout.cells[3]).abs() < 0.01);
        assert!(top[0] >= layout.cells[2], "beside the icons");
        for scroll in [0.0, 500.0, max_scroll] {
            let thumb = layout.thumb(scroll, MANY).unwrap();
            assert!((layout.scroll_for_thumb(thumb[1], MANY) - scroll).abs() < 0.1);
        }
        assert_eq!(layout.scroll_for_thumb(-1000.0, MANY), 0.0);
        assert_eq!(layout.scroll_for_thumb(9000.0, MANY), max_scroll);
    }
}

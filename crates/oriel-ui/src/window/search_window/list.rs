//! Which result is selected and how far the list is scrolled. No window, no clock.

use super::{input::Movement, layout::Layout, rows::Row};
use crate::views::scroll::{self, Axis};

#[derive(Default)]
pub(super) struct List {
    pub selected: usize,
    count: usize,
    suggestions: usize,
    /// The address of the selected result, once the user has moved to it. It stays selected when
    /// more results for the same text arrive.
    chosen: Option<String>,
    axis: Axis,
}

impl List {
    pub fn count(&self) -> usize {
        self.count
    }

    pub fn scroll(&self) -> f32 {
        self.axis.position
    }

    pub fn is_scrolling(&self) -> bool {
        self.axis.position != self.axis.target
    }

    /// Other text: the next results start at the first row again.
    pub fn text_changed(&mut self) {
        self.chosen = None;
        self.suggestions = 0;
    }

    pub fn show(&mut self, rows: &[Row], layout: &Layout) {
        self.count = rows.len();
        let kept = self
            .chosen
            .as_deref()
            .and_then(|address| rows.iter().position(|row| row.address() == address));
        if kept.is_none() {
            self.chosen = None;
        }
        self.selected = kept.unwrap_or(0);
        let count = super::rows::suggestion_count(rows);
        let previous = std::mem::replace(&mut self.suggestions, count);
        if (count > 0 || previous > 0) && self.scroll() >= layout.sizes.row {
            // The insertion is above the viewport. Keep the same file under the
            // pointer, including during a wheel animation away from the selection.
            let shift = (count as f32 - previous as f32) * layout.sizes.row;
            self.axis.shift(shift, self.farthest(layout));
            return;
        }
        self.show_selected(layout);
    }

    pub fn move_selection(&mut self, movement: Movement, rows: &[Row], layout: &Layout) {
        let Some(last) = self.count.checked_sub(1) else {
            return;
        };
        let page = layout.rows_per_page();
        let target = match movement {
            Movement::Previous => self.selected.saturating_sub(1),
            Movement::Next => self.selected + 1,
            Movement::PreviousPage => self.selected.saturating_sub(page),
            Movement::NextPage => self.selected + page,
        };
        self.select(target.min(last), rows, layout);
    }

    pub fn select(&mut self, index: usize, rows: &[Row], layout: &Layout) {
        let Some(row) = rows.get(index) else {
            return;
        };
        self.selected = index;
        self.chosen = Some(row.address().into_owned());
        self.show_selected(layout);
    }

    fn show_selected(&mut self, layout: &Layout) {
        let offset = scroll::keep_visible(
            self.axis.target,
            layout.list_height(),
            layout.sizes.row,
            self.selected,
            self.count,
        );
        self.axis.jump(offset, self.farthest(layout));
    }

    fn farthest(&self, layout: &Layout) -> f32 {
        (self.count as f32 * layout.sizes.row - layout.list_height()).max(0.0)
    }

    /// `lines` is how far Windows wants one notch of the wheel to go.
    pub fn wheel(&mut self, delta: i16, lines: u32, layout: &Layout, now_ms: f64, animate: bool) {
        let farthest = self.farthest(layout);
        let page = layout.list_height();
        let row = layout.sizes.row;
        let target = scroll::wheel_target(self.axis.target, delta, lines, row, page, farthest);
        if animate {
            self.axis.wheel(target, delta, now_ms, farthest);
        } else {
            self.axis.jump(target, farthest);
        }
    }

    /// Goes on with a scroll movement. False once it has arrived.
    pub fn tick(&mut self, now_ms: f64) -> bool {
        self.axis.tick(now_ms)
    }

    pub fn finish_scrolling(&mut self, layout: &Layout) {
        self.axis.jump(self.axis.target, self.farthest(layout));
    }

    pub fn scrollbar(&self, layout: &Layout) -> Option<scroll::Bar> {
        const WIDTH: f32 = 3.0;
        const SHORTEST_THUMB: f32 = 20.0;
        let content = self.count as f32 * layout.sizes.row;
        let visible = layout.list_height();
        let [_, top, right, bottom] = layout.list;
        let track = [right - 2.0 - WIDTH, top, right - 2.0, bottom];
        (content > visible).then(|| {
            scroll::Bar::new(
                track,
                false,
                visible,
                content,
                self.scroll(),
                SHORTEST_THUMB,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::{settings::RecentItem, view_mode::Metrics};

    const NOTCH_DOWN: i16 = -120;

    fn layout() -> Layout {
        let sizes = super::super::layout::Sizes::new(Metrics::default());
        Layout::new([680.0, sizes.window_height(9)], sizes)
    }

    fn rows(names: impl IntoIterator<Item = usize>) -> Vec<Row> {
        let row = |number| {
            super::super::rows::row_from_recent(&RecentItem {
                path: format!(r"D:\folder\{number}.txt").into(),
                time: 0,
                is_dir: false,
            })
        };
        names.into_iter().map(row).collect()
    }

    fn list_of(rows: &[Row]) -> List {
        let mut list = List::default();
        list.show(rows, &layout());
        list
    }

    #[test]
    fn the_selection_stops_at_both_ends() {
        let rows = rows(0..3);
        let mut list = list_of(&rows);
        list.move_selection(Movement::Previous, &rows, &layout());
        assert_eq!(list.selected, 0);
        for _ in 0..5 {
            list.move_selection(Movement::Next, &rows, &layout());
        }
        assert_eq!(list.selected, 2);
    }

    #[test]
    fn a_page_is_what_fits_into_the_list() {
        let rows = rows(0..50);
        let mut list = list_of(&rows);
        list.move_selection(Movement::NextPage, &rows, &layout());
        assert_eq!(list.selected, 9);
        list.move_selection(Movement::PreviousPage, &rows, &layout());
        assert_eq!(list.selected, 0);
    }

    #[test]
    fn an_empty_list_has_nothing_to_select() {
        let mut list = list_of(&[]);
        for movement in [Movement::Next, Movement::PreviousPage] {
            list.move_selection(movement, &[], &layout());
            assert_eq!((list.selected, list.count()), (0, 0));
        }
    }

    #[test]
    fn the_first_row_stays_selected_until_the_user_moves() {
        let mut list = list_of(&rows([5, 6, 7]));
        list.show(&rows([1, 5, 6, 7]), &layout());
        assert_eq!(list.selected, 0);
    }

    #[test]
    fn a_chosen_result_stays_selected_when_more_results_arrive() {
        let first = rows([5, 6, 7]);
        let mut list = list_of(&first);
        list.move_selection(Movement::Next, &first, &layout());
        list.show(&rows([1, 2, 5, 6, 7]), &layout());
        assert_eq!(list.selected, 3);
    }

    #[test]
    fn a_chosen_result_that_is_gone_gives_way_to_the_first_row() {
        let first = rows([5, 6, 7]);
        let mut list = list_of(&first);
        list.select(2, &first, &layout());
        list.show(&rows([5]), &layout());
        assert_eq!(list.selected, 0);
        list.show(&first, &layout());
        assert_eq!(list.selected, 0);
    }

    #[test]
    fn other_text_starts_at_the_first_row() {
        let first = rows([5, 6, 7]);
        let mut list = list_of(&first);
        list.select(2, &first, &layout());
        list.text_changed();
        list.show(&first, &layout());
        assert_eq!(list.selected, 0);
    }

    #[test]
    fn late_suggestions_keep_the_chosen_file_at_the_same_height_after_scrolling() {
        let mut files = rows(0..30);
        files.insert(0, Row::website("search".into(), "site".into()));
        let mut list = list_of(&files);
        list.select(14, &files, &layout());
        list.wheel(120, 3, &layout(), 0.0, false);
        let before = list.scroll();
        files.insert(1, Row::website("one".into(), "first".into()));
        files.insert(2, Row::website("two".into(), "second".into()));
        list.show(&files, &layout());
        assert_eq!(list.selected, 16);
        assert_eq!(list.scroll(), before + 2.0 * layout().sizes.row);
        list.show(&files, &layout());
        assert_eq!(list.scroll(), before + 2.0 * layout().sizes.row);
    }

    #[test]
    fn the_list_scrolls_with_the_selection() {
        let rows = rows(0..50);
        let mut list = list_of(&rows);
        for _ in 0..8 {
            list.move_selection(Movement::Next, &rows, &layout());
        }
        assert_eq!(list.scroll(), 0.0);
        list.move_selection(Movement::Next, &rows, &layout());
        assert_eq!(list.scroll(), 52.0);
        list.text_changed();
        list.show(&rows, &layout());
        assert_eq!(list.scroll(), 0.0);
    }

    #[test]
    fn a_shorter_list_is_not_scrolled_past_its_end() {
        let long = rows(0..50);
        let mut list = list_of(&long);
        list.select(49, &long, &layout());
        assert!(list.scroll() > 0.0);
        list.show(&long[45..], &layout());
        assert_eq!((list.selected, list.scroll()), (4, 0.0));
    }

    #[test]
    fn the_wheel_scrolls_without_moving_the_selection() {
        let mut list = list_of(&rows(0..50));
        list.wheel(NOTCH_DOWN, 3, &layout(), 0.0, false);
        assert_eq!((list.scroll(), list.selected), (156.0, 0));
        assert!(!list.is_scrolling());

        list.wheel(NOTCH_DOWN, 3, &layout(), 0.0, true);
        assert!(list.is_scrolling());
        assert!(!list.tick(10_000.0));
        assert_eq!(list.scroll(), 312.0);
    }

    #[test]
    fn the_scrollbar_appears_only_when_there_is_more_to_see() {
        assert!(list_of(&rows(0..9)).scrollbar(&layout()).is_none());
        let bar = list_of(&rows(0..10)).scrollbar(&layout()).unwrap();
        assert!(bar.thumb[3] < bar.track[3]);
    }
}

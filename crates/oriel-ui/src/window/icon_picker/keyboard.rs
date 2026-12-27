//! Tab goes from one group of the card to the next, the arrow keys move
//! inside a group, and Enter or the space bar does the same as a click.
use super::{layout::COLUMNS, *};

/// `None` if no card is open. Otherwise whether the key has been dealt with.
pub(in crate::window) fn key(hwnd: HWND, chord: KeyChord) -> Option<bool> {
    let window = with_app(|a| a.icon_picker.as_ref().map(|picker| picker.window)).flatten()?;
    if hwnd != window {
        return Some(key_in_text_box(hwnd, chord));
    }
    if chord.alt {
        // Such as Alt+F4.
        return Some(false);
    }
    match VIRTUAL_KEY(chord.vk) {
        VK_ESCAPE => close(),
        VK_RETURN | VK_SPACE => {
            if let Some(focus) = with_picker(|picker| picker.focus) {
                activate(focus);
            }
        }
        VK_TAB => {
            with_picker(|picker| picker.focus_next_group(chord.shift));
        }
        key => {
            with_picker(|picker| picker.move_focus(key));
        }
    }
    // The commands of the window have to wait until the card is closed.
    Some(true)
}

/// Only the keys that lead out of the box. The rest is for the box itself.
fn key_in_text_box(emoji_box: HWND, chord: KeyChord) -> bool {
    if edit::composing(emoji_box) {
        return false;
    }
    if chord.ctrl && chord.vk == u16::from(b'A') {
        edit::select(emoji_box, 0, -1);
        return true;
    }
    match VIRTUAL_KEY(chord.vk) {
        // Closing destroys the box, which is still busy with this key.
        VK_ESCAPE => emoji_box::tell_window(emoji_box, CLOSE),
        VK_TAB => {
            with_picker(|picker| picker.focus_next_group(chord.shift));
        }
        VK_DOWN => {
            with_picker(|picker| picker.move_focus(VK_DOWN));
        }
        // It would only beep.
        VK_RETURN => {}
        _ => return false,
    }
    true
}

impl Picker {
    /// Where Tab stops: once in every group.
    fn groups(&self) -> Vec<Spot> {
        let mut groups = vec![Spot::Page(self.page), self.tool()];
        if self.cell_count() > 0 {
            groups.push(Spot::Cell(self.current_cell().unwrap_or(0)));
        }
        if self.current.is_changed {
            groups.push(Spot::Usual);
        }
        groups.push(Spot::Close);
        groups
    }

    /// What is above the icons of this page.
    fn tool(&self) -> Spot {
        match self.page {
            Page::Presets => {
                let color = COLORS.iter().position(|color| *color == self.color);
                Spot::Color(color.unwrap_or(0))
            }
            Page::Emoji => Spot::EmojiBox,
            Page::Files => Spot::Browse,
        }
    }

    fn focus_next_group(&mut self, backwards: bool) {
        use std::mem::discriminant;
        let groups = self.groups();
        let focused = discriminant(&self.focus);
        let index = groups
            .iter()
            .position(|spot| discriminant(spot) == focused)
            .unwrap_or(0);
        let step = if backwards { groups.len() - 1 } else { 1 };
        self.set_focus(groups[(index + step) % groups.len()]);
    }

    /// Moves to a neighbor in the same group. Up and down also lead from the
    /// icons to what is above them, and back.
    fn move_focus(&mut self, key: VIRTUAL_KEY) {
        let next = match (self.focus, key) {
            (Spot::Page(page), VK_LEFT | VK_RIGHT) => {
                let page = neighbor(&Page::ALL, page, key);
                self.show_page(page);
                Spot::Page(page)
            }
            (Spot::Color(index), VK_LEFT) => Spot::Color(index.saturating_sub(1)),
            (Spot::Color(index), VK_RIGHT) => Spot::Color((index + 1).min(COLORS.len() - 1)),
            (Spot::Page(_), VK_DOWN) => self.tool(),
            (Spot::Color(_) | Spot::EmojiBox | Spot::Browse, VK_UP) => Spot::Page(self.page),
            (Spot::Color(_) | Spot::EmojiBox | Spot::Browse, VK_DOWN) if self.cell_count() > 0 => {
                Spot::Cell(0)
            }
            (Spot::Cell(index), VK_UP) if index < COLUMNS => self.tool(),
            (Spot::Cell(index), key) => {
                let rows = self.layout.rows_in_view();
                match next_cell(index, key, self.cell_count(), rows) {
                    Some(next) => Spot::Cell(next),
                    None => return,
                }
            }
            _ => return,
        };
        self.set_focus(next);
    }

    pub(super) fn set_focus(&mut self, spot: Spot) {
        self.focus = spot;
        self.shows_focus = true;
        if let Spot::Cell(index) = spot {
            self.scroll = self.layout.scroll_to(index, self.scroll);
        }
    }
}

fn neighbor(pages: &[Page], page: Page, key: VIRTUAL_KEY) -> Page {
    let index = pages.iter().position(|other| *other == page).unwrap_or(0);
    let next = if key == VK_LEFT {
        index.saturating_sub(1)
    } else {
        (index + 1).min(pages.len() - 1)
    };
    pages[next]
}

/// `None` if the key does not move among icons.
fn next_cell(index: usize, key: VIRTUAL_KEY, count: usize, rows_in_view: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let page = rows_in_view * COLUMNS;
    // Below the last row there is nothing in the same column.
    let below = |distance: usize| Some(index + distance).filter(|next| *next <= last);
    Some(match key {
        VK_LEFT => index.saturating_sub(1),
        VK_RIGHT => (index + 1).min(last),
        VK_UP => index.checked_sub(COLUMNS).unwrap_or(index),
        VK_DOWN => below(COLUMNS).unwrap_or(index),
        VK_PRIOR => index.checked_sub(page).unwrap_or(index % COLUMNS),
        VK_NEXT => below(page).unwrap_or(last),
        VK_HOME => 0,
        VK_END => last,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_keys_move_among_the_icons_and_stay_inside() {
        // Three rows: 0 to 7, 8 to 15 and 16 to 19.
        let press = |index, key| next_cell(index, key, 20, 2);
        for (index, key, expected) in [
            (0, VK_LEFT, 0),
            (7, VK_RIGHT, 8),
            (19, VK_RIGHT, 19),
            (9, VK_UP, 1),
            (1, VK_DOWN, 9),
            (15, VK_DOWN, 15),
            (3, VK_NEXT, 19),
            (17, VK_PRIOR, 1),
            (9, VK_PRIOR, 1),
            (12, VK_HOME, 0),
            (12, VK_END, 19),
        ] {
            assert_eq!(press(index, key), Some(expected), "{index} {key:?}");
        }
        assert_eq!(press(3, VK_F5), None);
        assert_eq!(next_cell(0, VK_DOWN, 0, 2), None);
    }

    fn picker() -> Picker {
        let mut picker = Picker::new(HWND::default(), vec![r"D:\games".into()]);
        picker.layout = Layout::new([1100.0, 700.0], 90.0, 70.0);
        picker
    }

    #[test]
    fn tab_stops_once_in_every_group() {
        let mut picker = picker();
        assert_eq!(picker.focus, Spot::Cell(0));
        assert!(!picker.shows_focus);
        let mut stops = Vec::new();
        for _ in 0..4 {
            picker.focus_next_group(false);
            stops.push(picker.focus);
        }
        let groups = [
            Spot::Close,
            Spot::Page(Page::Presets),
            Spot::Color(0),
            Spot::Cell(0),
        ];
        assert_eq!(stops, groups);
        assert!(picker.shows_focus);
        picker.focus_next_group(true);
        assert_eq!(picker.focus, Spot::Color(0));

        picker.current.is_changed = true;
        picker.focus = Spot::Cell(5);
        picker.focus_next_group(false);
        assert_eq!(picker.focus, Spot::Usual);
    }

    #[test]
    fn arrow_keys_reach_everything_above_the_icons() {
        let mut picker = picker();
        picker.color = COLORS[3];
        picker.move_focus(VK_UP);
        assert_eq!(picker.focus, Spot::Color(3));
        picker.move_focus(VK_RIGHT);
        assert_eq!(picker.focus, Spot::Color(4));
        assert_eq!(picker.color, COLORS[3], "only Enter picks a color");
        picker.move_focus(VK_UP);
        assert_eq!(picker.focus, Spot::Page(Page::Presets));
        picker.move_focus(VK_RIGHT);
        assert_eq!(
            (picker.page, picker.focus),
            (Page::Emoji, Spot::Page(Page::Emoji))
        );
        picker.move_focus(VK_DOWN);
        assert_eq!(picker.focus, Spot::EmojiBox);
        picker.move_focus(VK_DOWN);
        assert_eq!(picker.focus, Spot::Cell(0));
        picker.move_focus(VK_END);
        assert_eq!(picker.focus, Spot::Cell(EMOJI.len() - 1));
        assert!(picker.scroll > 0.0, "the last row is in view");
    }
}

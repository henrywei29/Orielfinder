//! What screen readers see and do. The text box is a native control and
//! brings its own description.
use super::*;
use crate::strings::Strings;
use uia::chrome::ElementInfo;
use windows::Win32::UI::Accessibility::*;

/// Numbers of the elements that contain others.
const CARD: u32 = 0;
const PAGES: u32 = 1;
const COLOR_LIST: u32 = 2;
const CELL_LIST: u32 = 3;
const BUTTONS: [Spot; 3] = [Spot::Usual, Spot::Close, Spot::Browse];
const BUTTON_GROUP: u32 = 4;

/// The number of the group an element belongs to, and its own in that group.
fn numbers(spot: Spot) -> Option<(u32, u32)> {
    let (group, index) = match spot {
        Spot::Page(page) => (PAGES, page as usize),
        Spot::Color(index) => (COLOR_LIST, index),
        Spot::Cell(index) => (CELL_LIST, index),
        Spot::EmojiBox => return None,
        Spot::Usual | Spot::Close | Spot::Browse => {
            let index = BUTTONS.iter().position(|button| *button == spot)?;
            (BUTTON_GROUP, index)
        }
    };
    Some((group, index as u32 + 1))
}

fn spot(group: u32, number: u32) -> Option<Spot> {
    let index = number.checked_sub(1)? as usize;
    match group {
        PAGES => Page::ALL.get(index).copied().map(Spot::Page),
        COLOR_LIST => (index < COLORS.len()).then_some(Spot::Color(index)),
        CELL_LIST => Some(Spot::Cell(index)),
        BUTTON_GROUP => BUTTONS.get(index).copied(),
        _ => None,
    }
}

/// A screen reader presses a button or picks something from a list.
pub(in crate::window) fn invoke(group: u32, number: u32) {
    if let Some(spot) = spot(group, number) {
        activate(spot);
    }
}

impl App {
    pub(in crate::window) fn focus_icon_picker_element(&mut self, group: u32, number: u32) {
        if let (Some(picker), Some(spot)) = (self.icon_picker.as_deref_mut(), spot(group, number)) {
            picker.set_focus(spot);
            uia::chrome::invalidate_surface(Surface::IconPicker);
            changed(self, true);
        }
    }

    pub(in crate::window) fn icon_picker_elements(&self) -> Vec<ElementInfo> {
        let Some(picker) = &self.icon_picker else {
            return Vec::new();
        };
        let strings = self.win.active().model.strings;
        let mut elements = picker.containers(strings);
        elements.extend(picker.page_elements(strings));
        if picker.page == Page::Presets {
            elements.extend(picker.color_elements(strings));
        }
        elements.extend(picker.cell_elements(strings));
        elements.extend(picker.button_elements(strings));
        elements
    }
}

impl Picker {
    /// What a new frame can change of the elements.
    pub(super) fn shown_to_screen_readers(&self) -> (Layout, f32, u64) {
        (self.layout.clone(), self.scroll, self.current.generation)
    }

    fn containers(&self, strings: &Strings) -> Vec<ElementInfo> {
        let [first, _, last] = self.layout.pages;
        let pages = [first[0], first[1], last[2], last[3]];
        let title = strings.t(Key::Icon_Change);
        let new =
            |group, kind, area| ElementInfo::new(Surface::IconPicker, group, 0, kind, title, area);
        let mut card = new(CARD, UIA_WindowControlTypeId, self.layout.card);
        card.help = self.error.clone().unwrap_or_default();
        card.modal = true;
        let list = |group, kind, area| {
            let mut list = new(group, kind, area).parent(Surface::IconPicker, CARD, 0);
            list.selection = true;
            list
        };
        let mut containers = vec![
            card,
            list(PAGES, UIA_TabControlTypeId, pages),
            list(CELL_LIST, UIA_ListControlTypeId, self.layout.cells),
        ];
        if self.page == Page::Presets {
            containers.push(list(COLOR_LIST, UIA_ListControlTypeId, self.layout.tools));
        }
        containers
    }

    fn element(
        &self,
        spot: Spot,
        kind: UIA_CONTROLTYPE_ID,
        name: impl Into<String>,
    ) -> Option<ElementInfo> {
        let (group, number) = numbers(spot)?;
        let parent = if group == BUTTON_GROUP { CARD } else { group };
        let area = self.area_of(spot);
        let mut element = ElementInfo::new(Surface::IconPicker, group, number, kind, name, area)
            .parent(Surface::IconPicker, parent, 0);
        element.focusable = true;
        element.focused = self.focus == spot;
        element.invoke = true;
        Some(element)
    }

    fn page_elements(&self, strings: &Strings) -> Vec<ElementInfo> {
        let element = |page| {
            let name = paint::page_name(strings, page);
            let mut element = self.element(Spot::Page(page), UIA_TabItemControlTypeId, name)?;
            element.selected = Some(page == self.page);
            Some(element)
        };
        Page::ALL.into_iter().filter_map(element).collect()
    }

    fn color_elements(&self, strings: &Strings) -> Vec<ElementInfo> {
        let element = |(index, color)| {
            let name = if color == FolderTagColor::None {
                strings.t(Key::Icon_UsualColor)
            } else {
                strings.tag_name(color)
            };
            let mut element = self.element(Spot::Color(index), UIA_ListItemControlTypeId, name)?;
            element.selected = Some(color == self.color);
            Some(element)
        };
        COLORS.into_iter().enumerate().filter_map(element).collect()
    }

    /// Only the icons in view, as there can be hundreds.
    fn cell_elements(&self, strings: &Strings) -> Vec<ElementInfo> {
        let chosen = self.current_cell();
        let element = |index| {
            let name = self.cell_name(strings, index);
            let mut element = self.element(Spot::Cell(index), UIA_ListItemControlTypeId, name)?;
            element.selected = Some(chosen == Some(index));
            let [_, top, _, bottom] = self.layout.cells;
            element.rect[1] = element.rect[1].clamp(top, bottom);
            element.rect[3] = element.rect[3].clamp(top, bottom);
            // The same place on another page is another element.
            element.set_generation(self.page as u64 + 1);
            element.set_parent_generation(0);
            Some(element)
        };
        let visible = self.layout.visible_cells(self.scroll, self.cell_count());
        visible.filter_map(element).collect()
    }

    fn cell_name(&self, strings: &Strings, index: usize) -> String {
        match self.page {
            Page::Presets => strings.icon_name(&PRESETS[index]).into(),
            Page::Emoji => EMOJI[index].into(),
            Page::Files => {
                let icon = self
                    .file_icons
                    .as_ref()
                    .and_then(|files| files.icons.get(index));
                icon.map_or_else(String::new, |icon| {
                    let file = icon.file.file_name().unwrap_or_default();
                    format!("{} {}", file.to_string_lossy(), icon.index + 1)
                })
            }
        }
    }

    fn button_elements(&self, strings: &Strings) -> Vec<ElementInfo> {
        let mut buttons = vec![(Spot::Close, strings.t(Key::Icon_Close))];
        if self.current.is_changed {
            buttons.push((Spot::Usual, strings.t(Key::Icon_Usual)));
        }
        if self.page == Page::Files {
            buttons.push((Spot::Browse, strings.t(Key::SshKeyBrowse)));
        }
        let element = |(spot, name)| self.element(spot, UIA_ButtonControlTypeId, name);
        buttons.into_iter().filter_map(element).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_element_leads_back_to_its_part_of_the_card() {
        let spots = [
            Spot::Page(Page::Presets),
            Spot::Page(Page::Files),
            Spot::Color(0),
            Spot::Color(7),
            Spot::Cell(0),
            Spot::Cell(500),
            Spot::Usual,
            Spot::Close,
            Spot::Browse,
        ];
        let mut seen = std::collections::HashSet::new();
        for part in spots {
            let (group, number) = numbers(part).unwrap();
            assert!(number > 0, "0 is the group itself");
            assert!(seen.insert((group, number)));
            assert_eq!(spot(group, number), Some(part));
        }
        assert_eq!(numbers(Spot::EmojiBox), None);
        assert_eq!(spot(CARD, 0), None);
        assert_eq!(spot(COLOR_LIST, 9), None);
    }
}

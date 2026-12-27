//! A list with two text boxes in each row, and one empty row at the end for something new.
//! The boxes are controls like all others, in the order of the Tab key.
use super::*;
use crate::controls::{CardRow, TextBox};

pub(super) struct PairList {
    /// What the ids of its controls start with.
    pub prefix: &'static str,
    /// What a screen reader calls the left and the right box.
    pub names: [TextKey; 2],
    /// The number of the first box among the text boxes of Windows.
    pub first_id: usize,
}

impl PairList {
    /// The row and the column of a control.
    pub fn cell(&self, id: &str) -> Option<(usize, usize)> {
        let (number, side) = id.strip_prefix(self.prefix)?.split_once('.')?;
        let column = match side {
            "left" => 0,
            "right" => 1,
            _ => return None,
        };
        Some((number.parse().ok()?, column))
    }

    pub fn native_id(&self, id: &str) -> Option<usize> {
        let (row, column) = self.cell(id)?;
        // The rows of four lists take turns, so no list can grow into the numbers of another.
        Some(self.first_id + 8 * row + column)
    }

    /// Where its first box is among the controls.
    pub fn start(&self, controls: &[Control]) -> Option<usize> {
        controls.iter().position(|c| self.cell(&c.id).is_some())
    }

    pub fn boxes(&self, row: usize, values: [&str; 2], examples: [&str; 2]) -> [Control; 2] {
        let strings = language::strings();
        std::array::from_fn(|column| {
            let side = ["left", "right"][column];
            let id = format!("{}{row}.{side}", self.prefix);
            let mut text = TextBox::new(values[column]);
            text.fill_slot = true;
            text.placeholder = examples[column].to_owned();
            Control::new(&id, strings.t(self.names[column]), Kind::TextBox(text))
        })
    }

    pub fn rows(&self, controls: &[Control]) -> impl Iterator<Item = CardRow> {
        let start = self.start(controls).unwrap_or(controls.len());
        let count = controls[start..]
            .iter()
            .take_while(|c| self.cell(&c.id).is_some())
            .count();
        (start..start + count)
            .step_by(2)
            .map(|i| CardRow::pair(i, i + 1))
    }

    pub fn append_empty(&self, controls: &mut Vec<Control>, row: usize, examples: [&str; 2]) {
        let end = self.start(controls).unwrap() + row * 2;
        controls.splice(end..end, self.boxes(row, ["", ""], examples));
    }

    pub fn clear(&self, controls: &mut [Control], row: usize) {
        let first = self.start(controls).unwrap() + row * 2;
        for control in &mut controls[first..first + 2] {
            if let Kind::TextBox(text) = &mut control.kind {
                text.text.clear();
                text.committed.clear();
                text.invalid = false;
                control.tooltip.clear();
            }
        }
    }

    /// Read only completed edits. A settings refresh may already have copied a live draft.
    pub fn values<'a>(&self, controls: &'a [Control], row: usize) -> [&'a str; 2] {
        let first = self.start(controls).unwrap() + 2 * row;
        std::array::from_fn(|column| {
            let Kind::TextBox(text) = &controls[first + column].kind else {
                unreachable!()
            };
            text.committed.as_str()
        })
    }

    pub fn mark(&self, controls: &mut [Control], row: usize, errors: [bool; 2], help: &str) {
        let first = self.start(controls).unwrap() + 2 * row;
        for (control, invalid) in controls[first..first + 2].iter_mut().zip(errors) {
            if let Kind::TextBox(text) = &mut control.kind {
                text.invalid = invalid;
                control.tooltip = if invalid { help.into() } else { String::new() };
            }
        }
    }

    /// After the controls were built again: takes over the boxes with what the user has
    /// written but not finished, and says everything else in the current language.
    pub fn keep_boxes(
        &self,
        new: &mut Vec<Control>,
        old: Vec<Control>,
        examples: [&str; 2],
        help: &str,
    ) {
        let Some(first) = self.start(new) else { return };
        new.retain(|c| self.cell(&c.id).is_none());
        let drafts = old.into_iter().filter_map(|mut control| {
            let (_, column) = self.cell(&control.id)?;
            let Kind::TextBox(text) = &mut control.kind else {
                return None;
            };
            control.name = language::strings().t(self.names[column]).into();
            text.placeholder = examples[column].to_owned();
            if text.invalid {
                control.tooltip = help.into();
            }
            Some(control)
        });
        new.splice(first..first, drafts);
    }
}

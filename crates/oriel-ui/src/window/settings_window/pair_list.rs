//! A list with two text boxes in each row, and one empty row at the end for something new.
//! The boxes are controls like all others, in the order of the Tab key. They are only there
//! while the user edits the list.
use super::*;
use crate::controls::{ButtonStyle, CardRow, TextBox};
use oriel_core::{
    custom_action::CustomAction, custom_command::CustomCommand, search_filter::SearchFilter,
    web_search::WebSearch,
};

/// The number of the first box of all lists among the text boxes of Windows.
pub(super) const FIRST_ID: usize = 400;

/// The rows of four lists take turns, so no list can grow into the numbers of another.
const IDS_PER_ROW: usize = 8;

/// The error says which of the two texts makes no sense.
pub(super) type Parsed<T> = std::result::Result<T, [bool; 2]>;

/// What one row stands for, such as a keyword and a website.
pub(super) trait Pair: Clone {
    const LIST: PairList;
    /// The setting with all entries of the list. Without a text, the usual ones are there.
    const SETTING: &'static str;

    fn parse(texts: [&str; 2]) -> Parsed<Self>;
    fn texts(&self) -> [&str; 2];
    fn is_called(&self, name: &str) -> bool;

    fn saved_in(settings: &Settings) -> Vec<Self>;
    fn to_json(entries: &[Self]) -> String;
    fn is_shown(settings: &Settings) -> bool;
    fn is_enabled(settings: &Settings) -> bool {
        settings.search_window_enabled()
    }

    /// The empty boxes show this one.
    fn example() -> Self;
    /// What a text has to be like.
    fn help() -> String;

    fn editing(state: &mut State) -> &mut Editing<Self>;
}

pub(super) struct PairList {
    /// Stands beside the button that opens the list.
    pub title: Option<TextKey>,
    /// The ids of the buttons.
    pub edit: &'static str,
    pub reset: &'static str,
    /// What the ids of the boxes start with.
    pub prefix: &'static str,
    /// What a screen reader calls the left and the right box.
    pub names: [TextKey; 2],
    /// 0 to 3. Each list has its own.
    pub number: usize,
}

/// `None` if the control is no box of a list.
pub(super) fn native_id(id: &str) -> Option<usize> {
    let lists = [
        WebSearch::LIST,
        CustomCommand::LIST,
        CustomAction::LIST,
        SearchFilter::LIST,
    ];
    lists.iter().find_map(|list| list.native_id(id))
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

    fn native_id(&self, id: &str) -> Option<usize> {
        let (row, column) = self.cell(id)?;
        Some(FIRST_ID + IDS_PER_ROW * row + 2 * self.number + column)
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

    pub fn box_rows(&self, controls: &[Control]) -> impl Iterator<Item = CardRow> {
        let start = self.start(controls).unwrap_or(controls.len());
        let count = controls[start..]
            .iter()
            .take_while(|c| self.cell(&c.id).is_some())
            .count();
        (start..start + count)
            .step_by(2)
            .map(|i| CardRow::pair(i, i + 1))
    }

    fn append_empty(&self, controls: &mut Vec<Control>, row: usize, examples: [&str; 2]) {
        let end = self.start(controls).unwrap() + row * 2;
        controls.splice(end..end, self.boxes(row, ["", ""], examples));
    }

    fn clear(&self, controls: &mut [Control], row: usize) {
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
}

/// The buttons and the boxes of one list, one after the other.
pub(super) fn build<T: Pair>(settings: &Settings) -> Vec<Control> {
    let strings = language::strings();
    let button = |id, name| Control::new(id, strings.t(name), Kind::Button(ButtonStyle::Normal));
    let (list, entries, example) = (T::LIST, T::saved_in(settings), T::example());

    let mut edit = button(list.edit, TextKey::Settings_KeysEdit);
    edit.row_label = list.title.map(|title| strings.t(title).to_owned());
    let names: Vec<_> = entries.iter().map(|entry| entry.texts()[0]).collect();
    edit.description = names.join("   ");

    let mut controls = vec![edit];
    for (row, entry) in entries.iter().enumerate() {
        controls.extend(list.boxes(row, entry.texts(), example.texts()));
    }
    controls.extend(list.boxes(entries.len(), ["", ""], example.texts()));
    controls.push(button(list.reset, TextKey::Settings_AccentReset));
    controls
}

pub(super) fn rows<T: Pair>(controls: &[Control]) -> Vec<CardRow> {
    let list = T::LIST;
    let index = |id| controls.iter().position(|control| control.id == id);
    let (Some(edit), Some(reset)) = (index(list.edit), index(list.reset)) else {
        return Vec::new();
    };
    let edit = match list.title {
        Some(_) => CardRow::new(vec![edit]),
        None => CardRow::buttons(vec![edit]),
    };
    let mut rows = vec![edit.description()];
    rows.extend(list.box_rows(controls));
    rows.push(CardRow::buttons(vec![reset]));
    rows
}

pub(super) fn update<T: Pair>(controls: &mut [Control], settings: &Settings, editing: &Editing<T>) {
    let list = T::LIST;
    let (is_shown, can_be_used) = (T::is_shown(settings), T::is_enabled(settings));
    let is_open = is_shown && can_be_used && editing.is_open;
    let edit_name = if is_open {
        TextKey::OK
    } else {
        TextKey::Settings_KeysEdit
    };
    for control in controls {
        if control.id == list.edit {
            control.visible = is_shown;
            control.enabled = can_be_used;
            control.name = language::strings().t(edit_name).to_owned();
        } else if control.id == list.reset || list.cell(&control.id).is_some() {
            control.visible = is_open;
        }
    }
}

/// What the user does with a list.
pub(super) struct Editing<T> {
    pub is_open: bool,
    /// The last text of each row that made sense. `None` for a row without one.
    saved: Vec<Option<T>>,
}

impl<T> Default for Editing<T> {
    fn default() -> Self {
        Self {
            is_open: false,
            saved: Vec::new(),
        }
    }
}

enum Change<T> {
    Delete,
    Draft([bool; 2]),
    Save(T),
}

fn change<T: Pair>(texts: [&str; 2]) -> Change<T> {
    match texts.map(str::is_empty) {
        [true, true] => Change::Delete,
        [false, false] => T::parse(texts).map_or_else(Change::Draft, Change::Save),
        _ => Change::Draft([false, false]),
    }
}

impl<T: Pair> Editing<T> {
    pub fn open(settings: &Settings) -> Self {
        Self {
            is_open: true,
            saved: T::saved_in(settings).into_iter().map(Some).collect(),
        }
    }

    /// With the numbers of their rows.
    pub fn saved(&self) -> impl Iterator<Item = (usize, &T)> {
        let rows = self.saved.iter().enumerate();
        rows.filter_map(|(row, entry)| Some((row, entry.as_ref()?)))
    }

    /// The user has written something in this row. The result is what to save now.
    pub fn finish(&mut self, controls: &mut Vec<Control>, row: usize) -> Option<String> {
        let list = T::LIST;
        let change = change::<T>(list.values(controls, row));
        if row == self.saved.len() && !matches!(change, Change::Delete) {
            self.saved.push(None);
            list.append_empty(controls, self.saved.len(), T::example().texts());
        }
        if let Change::Draft(errors) = change {
            list.mark(controls, row, errors, &T::help());
            return None;
        }
        list.mark(controls, row, [false, false], "");
        if let Change::Save(entry) = change {
            self.clear_duplicates(controls, row, entry.texts()[0]);
            self.saved[row] = Some(entry);
        } else {
            self.saved.get_mut(row)?.take()?;
        }
        let entries: Vec<_> = self.saved.iter().flatten().cloned().collect();
        Some(T::to_json(&entries))
    }

    fn clear_duplicates(&mut self, controls: &mut [Control], changed: usize, name: &str) {
        for (row, entry) in self.saved.iter_mut().enumerate() {
            if row != changed && entry.as_ref().is_some_and(|entry| entry.is_called(name)) {
                *entry = None;
                T::LIST.clear(controls, row);
            }
        }
    }

    /// The page was built again. What the user has written but not finished stays, and
    /// everything else is said in the current language.
    pub fn keep_boxes(&self, new: &mut Vec<Control>, old: &mut Vec<Control>) {
        let list = T::LIST;
        let Some(first) = list.start(new).filter(|_| self.is_open) else {
            return;
        };
        let (example, help) = (T::example(), T::help());
        new.retain(|control| list.cell(&control.id).is_none());
        let is_box = |control: &mut Control| list.cell(&control.id).is_some();
        let boxes = old.extract_if(.., is_box).filter_map(|mut control| {
            let (_, column) = list.cell(&control.id)?;
            let Kind::TextBox(text) = &mut control.kind else {
                return None;
            };
            control.name = language::strings().t(list.names[column]).into();
            text.placeholder = example.texts()[column].to_owned();
            if text.invalid {
                control.tooltip.clone_from(&help);
            }
            Some(control)
        });
        new.splice(first..first, boxes);
    }
}

/// Without the rows that are empty or make no sense. All other controls stay: another list
/// can have something that the user has not finished.
fn show_saved<T: Pair>(controls: &mut Vec<Control>, settings: &Settings) {
    let index = |id| controls.iter().position(|control| control.id == id);
    if let (Some(first), Some(last)) = (index(T::LIST.edit), index(T::LIST.reset)) {
        controls.splice(first..=last, build::<T>(settings));
    }
}

impl State {
    /// True if the control belongs to this list.
    pub(super) fn pair_list_action<T: Pair>(&mut self, id: &str) -> bool {
        let list = T::LIST;
        if let Some((row, _)) = list.cell(id) {
            if T::editing(self).is_open {
                self.pair_written::<T>(row);
            }
            return true;
        }
        if id == list.reset {
            self.save_pairs::<T>("");
        } else if id != list.edit {
            return false;
        }
        let is_done = id == list.edit && T::editing(self).is_open;
        *T::editing(self) = if is_done {
            Editing::default()
        } else {
            Editing::open(&self.settings)
        };
        self.request_tooltip(None);
        self.show_saved_pairs::<T>();
        true
    }

    fn pair_written<T: Pair>(&mut self, row: usize) {
        let mut editing = std::mem::take(T::editing(self));
        let page = self.pages[Page::Search as usize].as_mut();
        let json = page.and_then(|page| editing.finish(&mut page.controls, row));
        *T::editing(self) = editing;
        if let Some(json) = json {
            self.save_pairs::<T>(&json);
        }
        if self.navigation.page == Page::Search && self.tooltip_pending.is_some() {
            self.request_tooltip(None);
        }
        self.decorate_pages();
    }

    fn save_pairs<T: Pair>(&mut self, json: &str) {
        if let Err(e) = self.store.set(T::SETTING, json.into()) {
            error(&self.diag, &format!("save {}: {e}", T::SETTING));
        }
        self.settings = self.store.snapshot();
    }

    fn show_saved_pairs<T: Pair>(&mut self) {
        if let Some(page) = self.pages[Page::Search as usize].as_mut() {
            show_saved::<T>(&mut page.controls, &self.settings);
        }
        self.decorate_pages();
        self.focus_control(T::LIST.edit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list with one entry while the user edits it.
    struct Opened<T: Pair> {
        settings: Settings,
        controls: Vec<Control>,
        editing: Editing<T>,
    }

    impl<T: Pair> Opened<T> {
        fn new(entry: [&str; 2]) -> Self {
            let entry = T::parse(entry).unwrap();
            let mut settings = Settings::default();
            settings.set_bool("SearchWindowEnabled", true);
            settings.set_string(T::SETTING, &T::to_json(&[entry]));
            Self {
                controls: build::<T>(&settings),
                editing: Editing::open(&settings),
                settings,
            }
        }

        fn write(&mut self, row: usize, texts: [&str; 2]) -> Option<String> {
            let first = T::LIST.start(&self.controls).unwrap() + 2 * row;
            for (control, new) in self.controls[first..first + 2].iter_mut().zip(texts) {
                let Kind::TextBox(text) = &mut control.kind else {
                    unreachable!()
                };
                text.text = new.to_owned();
                text.commit();
            }
            self.editing.finish(&mut self.controls, row)
        }

        fn shown(&self) -> Vec<[&str; 2]> {
            let boxes = T::LIST.box_rows(&self.controls).count();
            let row = |row| T::LIST.values(&self.controls, row);
            (0..boxes).map(row).collect()
        }

        fn saved(&self) -> Vec<[&str; 2]> {
            let entries = self.editing.saved();
            entries.map(|(_, entry)| entry.texts()).collect()
        }

        fn is_marked(&self, row: usize) -> [bool; 2] {
            let first = T::LIST.start(&self.controls).unwrap() + 2 * row;
            [first, first + 1].map(|index| match &self.controls[index].kind {
                Kind::TextBox(text) => text.invalid,
                _ => unreachable!(),
            })
        }
    }

    const EMPTY: [&str; 2] = ["", ""];

    /// Both texts of `bad` make no sense.
    fn follows_the_rules<T: Pair>(left: [&str; 2], good: &str, bad: [&str; 2]) {
        let [own, other] = left;
        let open = || Opened::<T>::new([own, good]);

        let mut list = open();
        assert_eq!(list.shown(), [[own, good], EMPTY]);
        assert_eq!(list.write(1, [other, ""]), None, "half written");
        assert_eq!(list.saved(), [[own, good]]);
        assert_eq!(list.is_marked(1), [false, false]);
        assert!(list.write(1, [other, good]).is_some());
        assert_eq!(list.saved(), [[own, good], [other, good]]);
        assert_eq!(list.shown(), [[own, good], [other, good], EMPTY]);

        let mut list = open();
        assert_eq!(list.write(0, bad), None);
        assert_eq!(list.is_marked(0), [true, true]);
        assert_eq!(list.saved(), [[own, good]], "the last good one stays");
        assert!(list.write(0, [own, good]).is_some());
        assert_eq!(list.is_marked(0), [false, false]);

        let mut list = open();
        list.write(1, [&own.to_uppercase(), good]);
        assert_eq!(list.shown()[0], EMPTY, "no two entries with one name");
        assert_eq!(list.saved().len(), 1);

        let mut list = open();
        assert_eq!(list.write(0, EMPTY).as_deref(), Some("[]"));
        list.settings.set_string(T::SETTING, "[]");
        assert!(T::saved_in(&list.settings).is_empty());
    }

    #[test]
    fn a_bad_filter_name_marks_only_the_left_box_and_other_rows_still_save() {
        let mut list = Opened::<SearchFilter>::new(["tz", "ext:dwg"]);
        for name in ["ext", "D", "two words", "-old", "a：b"] {
            assert_eq!(list.write(0, [name, "plain"]), None);
            assert_eq!(list.is_marked(0), [true, false]);
        }
        let json = list.write(1, ["甲", "施工"]).unwrap();
        assert_eq!(json, r#"[["tz","ext:dwg"],["甲","施工"]]"#);
        assert_eq!(list.is_marked(0), [true, false]);
    }

    #[test]
    fn a_blank_filter_condition_is_an_unfinished_row_without_a_name_error() {
        let mut list = Opened::<SearchFilter>::new(["tz", "ext:dwg"]);
        assert_eq!(list.write(0, ["tz", "   "]), None);
        assert_eq!(list.is_marked(0), [false, false]);
        assert_eq!(list.saved(), [["tz", "ext:dwg"]]);
    }

    #[test]
    fn only_filters_can_open_with_the_search_window_disabled() {
        fn can_open<T: Pair>(settings: &Settings) -> bool {
            let mut controls = build::<T>(settings);
            update::<T>(&mut controls, settings, &Editing::open(settings));
            let first = T::LIST.start(&controls).unwrap();
            controls[0].enabled && controls[0].visible && controls[first].visible
        }
        let mut settings = Settings::default();
        settings.set_bool("SearchWindowEnabled", false);
        assert!(can_open::<SearchFilter>(&settings));
        assert!(!can_open::<WebSearch>(&settings));
        assert!(!can_open::<CustomCommand>(&settings));
        assert!(!can_open::<CustomAction>(&settings));
    }

    #[test]
    fn every_language_has_a_usable_filter_example() {
        let _guard = crate::test_language::ProcessLanguage::capture();
        let mut settings = Settings::default();
        for lang in oriel_core::language::Lang::ALL {
            settings.set_string("Language", lang.code());
            assert_eq!(language::initialize(&settings), lang);
            let example = SearchFilter::example();
            let [name, condition] = example.fields();
            assert!(SearchFilter::parse([name, condition]).is_ok());
            assert!(condition.starts_with(r"D:\") && condition.ends_with(r"\ ext:dwg;dxf"));
        }
    }

    #[test]
    fn all_lists_follow_the_same_rules() {
        let address = "https://example.com/?q={query}";
        let bad_line = "\"tool.exe";
        follows_the_rules::<WebSearch>(["d", "e"], address, ["two words", "bad"]);
        let bad_command = ["two words", bad_line];
        follows_the_rules::<CustomCommand>(["d", "e"], "tool.exe {query}", bad_command);
        let names = ["My editor", "Another editor"];
        follows_the_rules::<CustomAction>(names, "tool.exe {path}", ["\u{7}", bad_line]);
    }

    #[test]
    fn the_empty_boxes_show_what_makes_sense() {
        fn first<T: Pair>() -> Option<T> {
            T::saved_in(&Settings::default()).into_iter().next()
        }
        let search = first::<WebSearch>().unwrap();
        assert_eq!(search.texts(), WebSearch::example().texts());
        assert_eq!(
            CustomCommand::example().texts(),
            ["ping", "ping.exe {query}"]
        );
        // There are no usual actions, because everybody has other programs.
        assert!(first::<CustomAction>().is_none());
        assert_eq!(CustomAction::example().name(), "VS Code");
    }

    #[test]
    fn a_list_that_is_closed_leaves_the_others_alone() {
        let mut web = Opened::<WebSearch>::new(["d", "https://example.com/?q={query}"]);
        let mut commands = Opened::<CustomCommand>::new(["d", "tool.exe"]);
        web.write(1, ["web", ""]);
        commands.write(1, ["command", ""]);
        let mut both = web.controls;
        both.append(&mut commands.controls);
        show_saved::<WebSearch>(&mut both, &web.settings);
        let rows = |list: PairList| list.box_rows(&both).count();
        assert_eq!(rows(WebSearch::LIST), 2, "the draft is gone");
        assert_eq!(rows(CustomCommand::LIST), 3);
        assert_eq!(CustomCommand::LIST.values(&both, 1), ["command", ""]);
        assert_eq!(both.last().unwrap().id, CustomCommand::LIST.reset);
    }

    #[test]
    fn a_refresh_keeps_the_drafts_of_every_open_list() {
        let mut web = Opened::<WebSearch>::new(["d", "https://example.com/?q={query}"]);
        let mut commands = Opened::<CustomCommand>::new(["d", "tool.exe"]);
        web.write(1, ["web", ""]);
        commands.write(1, ["command", ""]);
        let controls = || {
            let mut controls = build::<WebSearch>(&web.settings);
            controls.extend(build::<CustomCommand>(&commands.settings));
            controls
        };
        let mut new = controls();
        let mut old = std::mem::take(&mut web.controls);
        old.append(&mut commands.controls);
        web.editing.keep_boxes(&mut new, &mut old);
        commands.editing.keep_boxes(&mut new, &mut old);
        let ids = |controls: &[Control]| -> Vec<String> {
            controls.iter().map(|control| control.id.clone()).collect()
        };
        assert_eq!(WebSearch::LIST.values(&new, 1), ["web", ""]);
        assert_eq!(CustomCommand::LIST.values(&new, 1), ["command", ""]);
        // Both lists have got one more empty row, and everything is still in its place.
        let first = ids(&new)
            .iter()
            .position(|id| id == CustomCommand::LIST.edit);
        assert_eq!(first, Some(1 + 6 + 1));
        assert_eq!(new.len(), controls().len() + 4);

        // A list that is closed shows what is saved.
        let mut new = controls();
        Editing::<WebSearch>::default().keep_boxes(&mut new, &mut Vec::new());
        assert_eq!(ids(&new), ids(&controls()));
    }
}

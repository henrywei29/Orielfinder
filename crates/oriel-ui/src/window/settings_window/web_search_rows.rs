//! Searches on the web, in the card of the search window. The user writes each one as
//! "keyword address". Without a text it is gone, and the last box is for a new one.

use super::*;
use crate::controls::{ButtonStyle, CardRow, TextBox};
use oriel_core::{
    settings::KEY_SEARCH_WINDOW_WEB_JSON,
    web_search::{searches_to_json, usual_searches, WebSearch, WORDS},
};

const SWITCH: &str = "tools.searchWindowWeb";
const EDIT: &str = "tools.searchWindowWebEdit";
const LINE: &str = "tools.searchWindowWebLine.";
const WARNING: &str = "tools.searchWindowWebWarning";
const RESET: &str = "tools.searchWindowWebReset";

#[derive(Default)]
pub(super) struct Editing {
    is_open: bool,
    /// The text that was written last makes no sense.
    is_refused: bool,
}

/// The position of the box in the list, if it is one of these.
pub(super) fn line_number(id: &str) -> Option<usize> {
    id.strip_prefix(LINE)?.parse().ok()
}

pub(super) fn build(settings: &Settings) -> Vec<Control> {
    let strings = language::strings();
    let searches = settings.web_searches(strings.lang());
    let button = |id, name| Control::new(id, strings.t(name), Kind::Button(ButtonStyle::Normal));
    let keywords: Vec<_> = searches.iter().map(WebSearch::keyword).collect();
    let mut edit = button(EDIT, TextKey::Settings_KeysEdit);
    edit.description = keywords.join("   ");
    let kind = Kind::Info {
        warning: true,
        closable: false,
        closed: false,
    };
    let mut warning = Control::new(WARNING, strings.t(TextKey::Settings_WebSearch), kind);
    warning.description = strings.fmt(TextKey::Settings_WebSearchFormat, &[&WORDS]);

    let mut controls = vec![
        Control::toggle(
            SWITCH,
            strings.t(TextKey::Settings_WebSearch),
            strings.t(TextKey::Settings_WebSearchExample),
            "SearchWindowWebEnabled",
            true,
        ),
        edit,
    ];
    let lines = searches.iter().enumerate();
    controls.extend(lines.map(|(number, search)| line(number, Some(search))));
    controls.push(line(searches.len(), None));
    controls.push(warning);
    controls.push(button(RESET, TextKey::Settings_AccentReset));
    controls
}

/// Without a search it is the box for a new one.
fn line(number: usize, search: Option<&WebSearch>) -> Control {
    let mut text = TextBox::new(&search.map(WebSearch::line).unwrap_or_default());
    let example = usual_searches(language::strings().lang());
    text.placeholder = example[0].line();
    text.is_wide = true;
    let id = format!("{LINE}{number}");
    Control::new(&id, &label(search), Kind::TextBox(text))
}

fn label(search: Option<&WebSearch>) -> String {
    let strings = language::strings();
    let name = search.map(|search| search.site(strings.lang()));
    name.unwrap_or(strings.t(TextKey::Settings_WebSearchAdd))
        .to_owned()
}

pub(super) fn rows(controls: &[Control]) -> impl Iterator<Item = CardRow> + '_ {
    let is_row = |control: &Control| {
        [SWITCH, EDIT, WARNING, RESET].contains(&control.id.as_str())
            || line_number(&control.id).is_some()
    };
    let rows = controls.iter().enumerate();
    rows.filter(move |(_, control)| is_row(control))
        .map(|(index, control)| match control.id.as_str() {
            // Only the description, because a name never has more than one line.
            EDIT | WARNING => CardRow::buttons(vec![index]).description(),
            RESET => CardRow::buttons(vec![index]),
            _ => CardRow::new(vec![index]),
        })
}

pub(super) fn update(controls: &mut [Control], settings: &Settings, editing: &Editing) {
    let strings = language::strings();
    let can_be_used = settings.search_window_enabled();
    let is_on = can_be_used && settings.search_window_web_enabled();
    let is_open = is_on && editing.is_open;
    for control in controls {
        match control.id.as_str() {
            SWITCH => control.enabled = can_be_used,
            EDIT => {
                control.visible = is_on;
                let name = if is_open {
                    TextKey::OK
                } else {
                    TextKey::Settings_KeysEdit
                };
                control.name = strings.t(name).to_owned();
            }
            WARNING => control.visible = is_open && editing.is_refused,
            RESET => control.visible = is_open,
            id if line_number(id).is_some() => control.visible = is_open,
            _ => {}
        }
    }
}

/// While the user edits the list, no box moves away: the ones without a text stay, too.
pub(super) fn keep_boxes(new: &mut Vec<Control>, old: Vec<Control>, editing: &Editing) {
    let is_box = |control: &Control| line_number(&control.id).is_some();
    let first = new.iter().position(is_box);
    if let (true, Some(first)) = (editing.is_open, first) {
        new.retain(|control| !is_box(control));
        new.splice(first..first, old.into_iter().filter(is_box));
    }
}

fn lines(controls: &mut [Control]) -> impl Iterator<Item = (usize, &mut String, &mut TextBox)> {
    controls.iter_mut().filter_map(|control| {
        let number = line_number(&control.id)?;
        match &mut control.kind {
            Kind::TextBox(text) => Some((number, &mut control.name, text)),
            _ => None,
        }
    })
}

/// The whole list after a change of one box. `None` if its text makes no sense.
/// Any other search with the same keyword is replaced.
fn searches_after_change(controls: &mut [Control], changed: usize) -> Option<Vec<WebSearch>> {
    let (_, name, text) = lines(controls).find(|(number, ..)| *number == changed)?;
    let written = WebSearch::from_line(&text.text);
    if written.is_none() && !text.text.trim().is_empty() {
        return None;
    }
    *name = label(written.as_ref());

    let mut searches = Vec::new();
    for (number, name, text) in lines(controls) {
        let search = WebSearch::from_line(&text.text);
        let has_same_keyword = matches!(
            (&search, &written),
            (Some(search), Some(written)) if search.has_keyword(written.keyword())
        );
        if number != changed && has_same_keyword {
            text.text.clear();
            text.committed.clear();
            *name = label(None);
        } else {
            searches.extend(search);
        }
    }
    Some(searches)
}

/// There is always a box for a new search.
fn add_empty_box(controls: &mut Vec<Control>) {
    let last = lines(controls).last();
    let Some((number, _, _)) = last.filter(|(_, _, text)| !text.text.trim().is_empty()) else {
        return;
    };
    let last = controls.iter().rposition(|c| line_number(&c.id).is_some());
    controls.insert(last.map_or(0, |last| last + 1), line(number + 1, None));
}

impl State {
    /// Returns whether `id` belongs to these rows.
    pub(super) fn web_search_action(&mut self, id: &str) -> bool {
        if let Some(number) = line_number(id) {
            self.web_search_written(number);
            return true;
        }
        match id {
            EDIT => {
                self.web_searches = Editing {
                    is_open: !self.web_searches.is_open,
                    is_refused: false,
                };
                self.rebuild_web_searches();
            }
            RESET => {
                self.web_searches.is_refused = false;
                self.save_web_searches("");
                self.rebuild_web_searches();
            }
            _ => return false,
        }
        true
    }

    fn web_search_written(&mut self, number: usize) {
        let Some(page) = self.pages[Page::Tools as usize].as_mut() else {
            return;
        };
        let searches = searches_after_change(&mut page.controls, number);
        self.web_searches.is_refused = searches.is_none();
        if let Some(searches) = searches {
            add_empty_box(&mut page.controls);
            self.save_web_searches(&searches_to_json(&searches));
        }
        self.decorate_pages();
    }

    fn save_web_searches(&mut self, json: &str) {
        if let Err(e) = self.store.set(KEY_SEARCH_WINDOW_WEB_JSON, json.into()) {
            error(&self.diag, &format!("save web searches: {e}"));
        }
        self.settings = self.store.snapshot();
    }

    /// Shows what is saved, without the empty boxes.
    fn rebuild_web_searches(&mut self) {
        let controls = pages::build(Page::Tools, &self.settings);
        if let Some(page) = self.pages[Page::Tools as usize].as_mut() {
            page.controls = controls;
            self.binding.load(&mut page.controls, &self.settings);
        }
        self.decorate_pages();
        self.focus_control(EDIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::{control_box_rect, edit_content_rect, Card, ControlText, PageLayout};
    use oriel_render::{TextEngine, TextStyle};

    const OWN: &str = "d https://duckduckgo.com/?q={query}";

    fn settings(web: &str) -> Settings {
        let mut settings = Settings::default();
        settings.set_bool("SearchWindowEnabled", true);
        settings.set_string(KEY_SEARCH_WINDOW_WEB_JSON, web);
        settings
    }

    fn visible(settings: &Settings, editing: &Editing) -> Vec<String> {
        let mut controls = build(settings);
        update(&mut controls, settings, editing);
        let shown = controls.into_iter().filter(|control| control.visible);
        shown.map(|control| control.id).collect()
    }

    /// Writes a text into one box. The result is the list that is saved.
    fn write(controls: &mut [Control], number: usize, text: &str) -> Option<Vec<String>> {
        let line = lines(controls).find(|(line, ..)| *line == number);
        line.unwrap().2.text = text.into();
        let searches = searches_after_change(controls, number)?;
        Some(searches.iter().map(WebSearch::line).collect())
    }

    fn texts(controls: &mut [Control]) -> Vec<String> {
        lines(controls)
            .map(|(_, _, text)| text.text.clone())
            .collect()
    }

    fn open() -> Editing {
        Editing {
            is_open: true,
            is_refused: false,
        }
    }

    #[test]
    fn the_boxes_are_only_there_while_the_user_edits_the_list() {
        let mut settings = settings(&searches_to_json(&[WebSearch::from_line(OWN).unwrap()]));
        assert_eq!(visible(&settings, &Editing::default()), [SWITCH, EDIT]);
        let boxes = [0, 1].map(|number| format!("{LINE}{number}"));
        let all = [SWITCH, EDIT, &boxes[0], &boxes[1], RESET];
        assert_eq!(visible(&settings, &open()), all);
        let refused = Editing {
            is_refused: true,
            ..open()
        };
        assert!(visible(&settings, &refused).contains(&WARNING.to_owned()));

        settings.set_bool("SearchWindowWebEnabled", false);
        assert_eq!(visible(&settings, &open()), [SWITCH]);
    }

    /// The rectangles of the rows with text of the largest size.
    fn layout(engine: &TextEngine, controls: &[Control], width: f32) -> PageLayout {
        let texts: Vec<_> = controls
            .iter()
            .map(|control| ControlText::new(engine, control, width, 5.).unwrap())
            .collect();
        let mut card = Card::new(controls.len() - 1);
        card.rows.extend(rows(controls));
        let buttons = vec![80.; controls.len()];
        PageLayout::with_text(controls, &[card], &buttons, &texts, width, 5., 0.)
    }

    #[test]
    fn no_text_is_cut_off() {
        let engine = TextEngine::new().unwrap();
        let settings = settings("");
        let mut controls = build(&settings);
        // The header of the card, which is not a part of these rows.
        controls.push(Control::new(
            "header",
            "",
            Kind::Button(ButtonStyle::Normal),
        ));
        let refused = Editing {
            is_refused: true,
            ..open()
        };
        update(&mut controls, &settings, &refused);

        for id in [EDIT, WARNING] {
            let index = controls.iter().position(|c| c.id == id).unwrap();
            let height = |width| {
                let row = layout(&engine, &controls, width).slots[index].rect;
                row[3] - row[1]
            };
            assert!(
                height(400.) > height(1600.),
                "{id}: more lines, not less text"
            );
        }

        let usual_width = 756.;
        let layout = layout(&engine, &controls, usual_width);
        for (index, control) in controls.iter().enumerate() {
            let Kind::TextBox(text) = &control.kind else {
                continue;
            };
            let line: Vec<_> = text.text.encode_utf16().collect();
            let size = Some(14.);
            let line = engine.layout_sized(&line, 9999., 40., TextStyle::Name, false, size);
            let place = control_box_rect(control, layout.slots[index].rect);
            let place = edit_content_rect(place, 20.);
            let width = line.unwrap().width();
            assert!(width < place[2] - place[0], "{}", text.text);
        }
    }

    #[test]
    fn a_text_can_be_changed_added_and_taken_away() {
        let own = |keyword: &str| format!("{keyword} https://{keyword}.com/?q={{query}}");
        let saved = [own("a"), own("b")].map(|line| WebSearch::from_line(&line).unwrap());
        let mut controls = build(&settings(&searches_to_json(&saved)));

        let changed = write(&mut controls, 0, &own("c")).unwrap();
        assert_eq!(changed, [own("c"), own("b")]);
        let added = write(&mut controls, 2, OWN).unwrap();
        assert_eq!(added, [&own("c"), &own("b"), OWN]);
        add_empty_box(&mut controls);
        add_empty_box(&mut controls);
        assert_eq!(texts(&mut controls), [&own("c"), &own("b"), OWN, ""]);

        // The others stay where they are.
        assert_eq!(write(&mut controls, 1, " ").unwrap(), [&own("c"), OWN]);
        assert_eq!(texts(&mut controls), [&own("c"), " ", OWN, ""]);
    }

    #[test]
    fn a_text_that_makes_no_sense_is_not_saved() {
        let mut controls = build(&settings(""));
        assert_eq!(write(&mut controls, 0, "google"), None);
        assert_eq!(texts(&mut controls)[0], "google", "the user can correct it");
    }

    #[test]
    fn a_keyword_leads_to_one_website_only() {
        let mut controls = build(&settings(""));
        let usual = usual_searches(language::strings().lang());
        let own = "G https://duckduckgo.com/?q={query}";
        let saved = write(&mut controls, usual.len(), own).unwrap();
        assert_eq!(saved.len(), usual.len());
        assert_eq!(saved.last().unwrap(), own);
        assert_eq!(texts(&mut controls)[0], "");
    }

    #[test]
    fn a_refresh_leaves_the_boxes_alone_while_they_are_open() {
        let settings = settings("");
        let written = || {
            let mut controls = build(&settings);
            write(&mut controls, 1, "");
            controls
        };
        let count = build(&settings).len();
        for (editing, second) in [(open(), ""), (Editing::default(), "wiki")] {
            let mut new = build(&settings);
            keep_boxes(&mut new, written(), &editing);
            assert_eq!(new.len(), count);
            let texts = texts(&mut new);
            assert_eq!(texts[1].split(' ').next(), Some(second));
            assert_eq!(new.last().unwrap().id, RESET);
        }
    }
}

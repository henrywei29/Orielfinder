//! Web searches use two fields in Settings and one line per entry on disk.
use super::*;
use crate::controls::{ButtonStyle, CardRow};
use oriel_core::{
    settings::KEY_SEARCH_WINDOW_WEB_JSON,
    web_search::{searches_to_json, usual_searches, WebSearch, WORDS},
};

const SWITCH: &str = "search.windowWeb";
const EDIT: &str = "search.windowWebEdit";
const RESET: &str = "search.windowWebReset";
pub(super) const WEB: pair_list::PairList = pair_list::PairList {
    prefix: "search.windowWeb.",
    names: [
        TextKey::Settings_WebSearchKeyword,
        TextKey::Settings_WebSearchUrl,
    ],
    first_id: 400,
};

#[derive(Default)]
pub(super) struct Editing {
    is_open: bool,
    // Keep the last valid value at its original position, even across empty rows.
    saved: Vec<Option<WebSearch>>,
}

fn example() -> WebSearch {
    usual_searches(language::strings().lang()).remove(0)
}

fn help() -> String {
    language::strings().fmt(TextKey::Settings_WebSearchFormat, &[&WORDS])
}

pub(super) fn build(settings: &Settings) -> Vec<Control> {
    let strings = language::strings();
    let searches = settings.web_searches(strings.lang());
    let button = |id, name| Control::new(id, strings.t(name), Kind::Button(ButtonStyle::Normal));
    let keywords: Vec<_> = searches.iter().map(WebSearch::keyword).collect();
    let mut edit = button(EDIT, TextKey::Settings_KeysEdit);
    edit.description = keywords.join("   ");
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
    let example = example();
    for (row, search) in searches.iter().enumerate() {
        controls.extend(WEB.boxes(row, search.fields(), example.fields()));
    }
    controls.extend(WEB.boxes(searches.len(), ["", ""], example.fields()));
    controls.push(button(RESET, TextKey::Settings_AccentReset));
    controls
}

pub(super) fn rows(controls: &[Control]) -> Vec<CardRow> {
    let mut rows = Vec::new();
    let index = |id| controls.iter().position(|c| c.id == id);
    if let (Some(switch), Some(edit), Some(reset)) = (index(SWITCH), index(EDIT), index(RESET)) {
        rows.push(CardRow::new(vec![switch]));
        rows.push(CardRow::buttons(vec![edit]).description());
        rows.extend(WEB.rows(controls));
        rows.push(CardRow::buttons(vec![reset]));
    }
    rows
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
            RESET => control.visible = is_open,
            id if WEB.cell(id).is_some() => control.visible = is_open,
            _ => {}
        }
    }
}

pub(super) fn keep_boxes(new: &mut Vec<Control>, old: Vec<Control>, editing: &Editing) {
    if editing.is_open {
        WEB.keep_boxes(new, old, example().fields(), &help());
    }
}

enum Change {
    Delete,
    Draft([bool; 2]),
    Save(WebSearch),
}

fn change([keyword, address]: [&str; 2]) -> Change {
    match (keyword.is_empty(), address.is_empty()) {
        (true, true) => Change::Delete,
        (true, false) | (false, true) => Change::Draft([false, false]),
        (false, false) => match WebSearch::from_fields(keyword, address) {
            Ok(search) => Change::Save(search),
            Err(errors) => Change::Draft([errors.keyword, errors.address]),
        },
    }
}

impl Editing {
    fn open(settings: &Settings) -> Self {
        let searches = settings.web_searches(language::strings().lang());
        Self {
            is_open: true,
            saved: searches.into_iter().map(Some).collect(),
        }
    }

    fn finish(&mut self, controls: &mut Vec<Control>, row: usize) -> Option<String> {
        let change = change(WEB.values(controls, row));
        if row == self.saved.len() && !matches!(change, Change::Delete) {
            self.saved.push(None);
            WEB.append_empty(controls, self.saved.len(), example().fields());
        }
        if let Change::Draft(errors) = change {
            WEB.mark(controls, row, errors, &help());
            return None;
        }
        WEB.mark(controls, row, [false, false], "");
        if let Change::Save(search) = change {
            self.clear_duplicates(controls, row, search.keyword());
            self.saved[row] = Some(search);
        } else {
            self.saved.get_mut(row)?.take()?;
        }
        let searches: Vec<_> = self.saved.iter().flatten().cloned().collect();
        Some(searches_to_json(&searches))
    }

    fn clear_duplicates(&mut self, controls: &mut [Control], changed: usize, keyword: &str) {
        for (row, entry) in self.saved.iter_mut().enumerate() {
            if row != changed && entry.as_ref().is_some_and(|s| s.has_keyword(keyword)) {
                *entry = None;
                WEB.clear(controls, row);
            }
        }
    }
}

impl State {
    pub(super) fn web_search_action(&mut self, id: &str) -> bool {
        if let Some((row, _)) = WEB.cell(id) {
            if self.web_searches.is_open {
                self.web_search_written(row);
            }
            return true;
        }
        match id {
            EDIT if self.web_searches.is_open => self.web_searches = Editing::default(),
            EDIT => self.web_searches = Editing::open(&self.settings),
            RESET => {
                self.save_web_searches("");
                self.web_searches = Editing::open(&self.settings);
            }
            _ => return false,
        }
        self.request_tooltip(None);
        self.rebuild_web_searches();
        true
    }

    fn web_search_written(&mut self, row: usize) {
        let Some(page) = self.pages[Page::Search as usize].as_mut() else {
            return;
        };
        if let Some(json) = self.web_searches.finish(&mut page.controls, row) {
            self.save_web_searches(&json);
        }
        if self.navigation.page == Page::Search && self.tooltip_pending.is_some() {
            self.request_tooltip(None);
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
        let controls = pages::build(Page::Search, &self.settings);
        if let Some(page) = self.pages[Page::Search as usize].as_mut() {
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
    use crate::controls::TextBox;
    use crate::controls::{
        control_box_rect, edit_content_rect, next_focus, Card, ControlText, PageLayout,
    };
    use oriel_render::{TextEngine, TextStyle};

    const URL: &str = "https://example.com/?q={query}";
    const OWN: &str = "d https://duckduckgo.com/?q={query}";

    fn settings(web: &str) -> Settings {
        let mut settings = Settings::default();
        settings.set_bool("SearchWindowEnabled", true);
        settings.set_string(KEY_SEARCH_WINDOW_WEB_JSON, web);
        settings
    }

    fn sample() -> Settings {
        settings(&searches_to_json(&[WebSearch::from_line(OWN).unwrap()]))
    }

    fn boxes(controls: &[Control]) -> Vec<&TextBox> {
        controls
            .iter()
            .filter_map(|c| match &c.kind {
                Kind::TextBox(text) => Some(text),
                _ => None,
            })
            .collect()
    }

    fn opened(settings: &Settings) -> Vec<Control> {
        let mut controls = build(settings);
        update(&mut controls, settings, &Editing::open(settings));
        controls
    }

    fn write(controls: &mut [Control], row: usize, fields: [&str; 2]) {
        let start = WEB.start(controls).unwrap() + row * 2;
        for (c, value) in controls[start..start + 2].iter_mut().zip(fields) {
            let Kind::TextBox(field) = &mut c.kind else {
                panic!()
            };
            field.text = value.into();
            field.commit();
        }
    }

    fn saved(editing: &Editing) -> Vec<String> {
        editing
            .saved
            .iter()
            .flatten()
            .map(WebSearch::line)
            .collect()
    }

    #[test]
    fn the_boxes_are_only_there_while_the_user_edits_the_list() {
        let mut settings = sample();
        let mut controls = build(&settings);
        let mut visible = |settings: &Settings, editing: Editing| {
            update(&mut controls, settings, &editing);
            controls
                .iter()
                .filter(|c| c.visible)
                .map(|c| c.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(visible(&settings, Editing::default()), [SWITCH, EDIT]);
        assert_eq!(
            visible(&settings, Editing::open(&settings)),
            [
                SWITCH,
                EDIT,
                "search.windowWeb.0.left",
                "search.windowWeb.0.right",
                "search.windowWeb.1.left",
                "search.windowWeb.1.right",
                RESET
            ]
        );
        settings.set_bool("SearchWindowWebEnabled", false);
        assert_eq!(visible(&settings, Editing::open(&settings)), [SWITCH]);
    }

    #[test]
    fn the_collapsed_summary_shows_the_saved_keywords_and_edit_button() {
        let _guard = crate::test_language::ProcessLanguage::capture();
        let settings = sample();
        let mut controls = build(&settings);
        update(&mut controls, &settings, &Editing::default());
        let edit = controls.iter().find(|c| c.id == EDIT).unwrap();
        assert_eq!(edit.description, "d");
        assert_eq!(edit.name, language::strings().t(TextKey::Settings_KeysEdit));
    }

    #[test]
    fn a_half_written_row_is_neither_saved_nor_marked() {
        for fields in [["new", ""], ["", URL], ["two words", ""]] {
            let mut controls = opened(&sample());
            let mut editing = Editing::open(&sample());
            write(&mut controls, 0, fields);
            assert_eq!(editing.finish(&mut controls, 0), None);
            assert_eq!(saved(&editing), [OWN]);
            assert!(boxes(&controls).iter().all(|text| !text.invalid));
        }
    }

    #[test]
    fn a_text_that_makes_no_sense_is_not_saved() {
        let mut controls = opened(&sample());
        let mut editing = Editing::open(&sample());
        for (fields, flags) in [
            (["a b", URL], [true, false]),
            (["new", "ftp://example.com/{query}"], [false, true]),
            (["new", "https://example.com"], [false, true]),
            (["new", "https://example.com/ {query}"], [false, true]),
            (["a b", "bad"], [true, true]),
        ] {
            write(&mut controls, 0, fields);
            assert_eq!(editing.finish(&mut controls, 0), None);
            assert_eq!(saved(&editing), [OWN]);
            for (i, invalid) in flags.into_iter().enumerate() {
                let text = boxes(&controls)[i];
                assert_eq!(text.invalid, invalid, "{fields:?}");
                assert_eq!(text.text, fields[i]);
            }
        }
    }

    #[test]
    fn invalid_cells_have_help_for_hover_and_screen_readers_until_corrected() {
        let mut controls = opened(&sample());
        let mut editing = Editing::open(&sample());
        let first = WEB.start(&controls).unwrap();
        for address in ["bad", "", URL] {
            write(&mut controls, 0, ["a", address]);
            editing.finish(&mut controls, 0);
            let right = &controls[first + 1];
            let help = native_edit::edit_help(right);
            assert_eq!(help.contains(WORDS), address == "bad");
            assert_eq!(
                control_tooltip(right, None, false).unwrap_or_default(),
                help
            );
            assert!(native_edit::edit_help(&controls[first]).is_empty());
        }
    }

    #[test]
    fn reopening_shows_the_last_valid_values_and_other_saved_rows() {
        for address in ["bad", ""] {
            let mut controls = opened(&sample());
            let mut editing = Editing::open(&sample());
            write(&mut controls, 0, ["new", URL]);
            editing.finish(&mut controls, 0).unwrap();
            write(&mut controls, 0, ["draft", address]);
            editing.finish(&mut controls, 0);
            write(&mut controls, 1, ["b", URL]);
            let json = editing.finish(&mut controls, 1).unwrap();
            let reopened = opened(&settings(&json));
            let rows = boxes(&reopened);
            assert_eq!([rows[0].text.as_str(), rows[2].text.as_str()], ["new", "b"]);
            assert_eq!(rows[1].text, URL);
            assert_eq!(boxes(&controls)[0].text, "draft");
        }
    }

    #[test]
    fn a_text_can_be_changed_added_and_taken_away() {
        let mut controls = opened(&sample());
        let mut editing = Editing::open(&sample());
        write(&mut controls, 0, ["a", URL]);
        editing.finish(&mut controls, 0).unwrap();
        write(&mut controls, 1, ["b", ""]);
        assert_eq!(editing.finish(&mut controls, 1), None);
        assert_eq!(boxes(&controls).len(), 6);
        write(&mut controls, 1, ["b", URL]);
        editing.finish(&mut controls, 1).unwrap();
        assert_eq!(saved(&editing), [format!("a {URL}"), format!("b {URL}")]);
        write(&mut controls, 0, ["", ""]);
        let json = editing.finish(&mut controls, 0).unwrap();
        assert_eq!(saved(&editing), [format!("b {URL}")]);
        let rows = boxes(&controls);
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0].text, "");
        assert_eq!(rows[2].text, "b");
        assert_eq!(rows[4].text, "");
        assert_eq!(boxes(&opened(&settings(&json)))[0].text, "b");
    }

    #[test]
    fn clearing_an_unsaved_draft_does_not_replace_language_defaults() {
        let mut controls = opened(&settings(""));
        let mut editing = Editing::open(&settings(""));
        let row = editing.saved.len();
        write(&mut controls, row, ["draft", ""]);
        editing.finish(&mut controls, row);
        write(&mut controls, row, ["", ""]);
        assert_eq!(editing.finish(&mut controls, row), None);
    }

    #[test]
    fn filling_the_last_pair_leaves_one_more_pair() {
        let mut controls = opened(&sample());
        let mut editing = Editing::open(&sample());
        write(&mut controls, 1, ["b", URL]);
        editing.finish(&mut controls, 1).unwrap();
        let rows = boxes(&controls);
        assert_eq!(rows.len(), 6);
        assert!(rows[4].text.is_empty() && rows[5].text.is_empty());
    }

    #[test]
    fn a_bad_row_keeps_its_previous_value_when_another_row_is_saved() {
        let mut controls = opened(&sample());
        let mut editing = Editing::open(&sample());
        write(&mut controls, 0, ["d", "invalid"]);
        editing.finish(&mut controls, 0);
        write(&mut controls, 1, ["b", URL]);
        editing.finish(&mut controls, 1).unwrap();
        assert_eq!(saved(&editing), [OWN, &format!("b {URL}")]);
        assert!(boxes(&controls)[1].invalid);
    }

    #[test]
    fn clearing_both_fields_deletes_even_the_last_search() {
        let mut controls = opened(&sample());
        let mut editing = Editing::open(&sample());
        write(&mut controls, 0, ["", ""]);
        let json = editing.finish(&mut controls, 0).unwrap();
        assert_eq!(json, "[]");
        assert_eq!(boxes(&controls).len(), 4);
        assert_eq!(boxes(&opened(&settings(&json))).len(), 2);
    }

    #[test]
    fn a_keyword_leads_to_one_website_only() {
        let mut controls = opened(&sample());
        let mut editing = Editing::open(&sample());
        write(&mut controls, 1, ["D", URL]);
        editing.finish(&mut controls, 1).unwrap();
        assert_eq!(saved(&editing), [format!("D {URL}")]);
        let rows = boxes(&controls);
        assert!(rows[0].text.is_empty() && rows[1].text.is_empty());
        assert_eq!(rows[2].text, "D");
        write(&mut controls, 0, ["d", URL]);
        editing.finish(&mut controls, 0).unwrap();
        assert_eq!(saved(&editing), [format!("d {URL}")]);
        assert!(boxes(&controls)[2].text.is_empty());
    }

    #[test]
    fn a_refresh_leaves_the_boxes_alone_while_they_are_open() {
        let settings = sample();
        for editing in [Editing::open(&settings), Editing::default()] {
            let mut old = opened(&settings);
            write(&mut old, 0, ["draft", ""]);
            let mut new = build(&settings);
            keep_boxes(&mut new, old, &editing);
            let expected = if editing.is_open { "draft" } else { "d" };
            assert_eq!(boxes(&new)[0].text, expected);
            assert_eq!(new.last().unwrap().id, RESET);
        }
    }

    #[test]
    fn live_drafts_and_errors_survive_refresh_in_every_language() {
        let _guard = crate::test_language::ProcessLanguage::capture();
        let mut settings = sample();
        let mut editing = Editing::open(&settings);
        let mut controls = opened(&settings);
        write(&mut controls, 0, ["d", "bad"]);
        editing.finish(&mut controls, 0);
        let first = WEB.start(&controls).unwrap();
        let Kind::TextBox(text) = &mut controls[first + 2].kind else {
            panic!()
        };
        text.text = "typing".into();
        for lang in oriel_core::language::Lang::ALL {
            settings.set_string("Language", lang.code());
            assert_eq!(language::initialize(&settings), lang);
            let mut new = build(&settings);
            keep_boxes(&mut new, controls, &editing);
            controls = new;
            let rows = boxes(&controls);
            assert_eq!(rows[2].text, "typing");
            assert!(rows[2].committed.is_empty());
            assert_eq!(native_edit::edit_help(&controls[first + 1]), help());
            assert_eq!(
                controls[first].name,
                language::strings().t(TextKey::Settings_WebSearchKeyword)
            );
            assert_eq!(saved(&editing), [OWN]);
        }
    }

    #[test]
    fn names_and_examples_follow_the_two_columns() {
        let _guard = crate::test_language::ProcessLanguage::capture();
        let controls = opened(&sample());
        let strings = language::strings();
        let examples = usual_searches(strings.lang());
        let first = WEB.start(&controls).unwrap();
        let fields = boxes(&controls);
        assert_eq!(fields[2].placeholder, examples[0].keyword());
        assert_eq!(fields[3].placeholder, examples[0].fields()[1]);
        assert_eq!(
            controls[first].data().name,
            strings.t(TextKey::Settings_WebSearchKeyword)
        );
        assert_eq!(
            controls[first + 1].data().name,
            strings.t(TextKey::Settings_WebSearchUrl)
        );
    }

    #[test]
    fn tab_moves_left_right_then_to_the_next_row() {
        let controls = opened(&sample());
        let first = WEB.start(&controls).unwrap();
        for i in first..first + 3 {
            assert_eq!(next_focus(&controls, Some(i), false), Some(i + 1));
            assert_eq!(next_focus(&controls, Some(i + 1), true), Some(i));
        }
    }

    #[test]
    fn narrow_pairs_have_separate_hit_and_edit_bounds() {
        let engine = TextEngine::new().unwrap();
        let mut controls = opened(&sample());
        controls.push(Control::new(
            "header",
            "",
            Kind::Button(ButtonStyle::Normal),
        ));
        let first = WEB.start(&controls).unwrap();
        for width in [1., 60., 126., 200., 366., 400., 756.] {
            let layout = layout(&engine, &controls, width);
            let mut edge = 0.;
            for i in first..first + 2 {
                let slot = layout.slots[i];
                assert!(!slot.style.label && !slot.style.description);
                let r = control_box_rect(&controls[i], slot.rect);
                assert!(r[0] > edge && r[2] <= width);
                assert_eq!(
                    r[1],
                    control_box_rect(&controls[first], layout.slots[first].rect)[1]
                );
                edge = r[2];
                let edit = edit_content_rect(r, 24.);
                assert!(edit[2] > edit[0] && edit[0] > r[0] && edit[2] < r[2]);
                assert_eq!(layout.hit(&controls, [edit[0], edit[1]]), Some(i));
                assert_eq!(layout.hit(&controls, [edit[2], edit[3]]), Some(i));
            }
            let left = layout.slots[first].rect;
            let right = layout.slots[first + 1].rect;
            let total = left[2] - left[0] + right[2] - right[0];
            assert!(((left[2] - left[0]) / total - 0.3).abs() < 0.01);
        }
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
        update(&mut controls, &settings, &Editing::open(&settings));

        let index = controls.iter().position(|c| c.id == EDIT).unwrap();
        let height = |width| {
            let row = layout(&engine, &controls, width).slots[index].rect;
            row[3] - row[1]
        };
        assert!(height(400.) > height(1600.), "keywords wrap");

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
}

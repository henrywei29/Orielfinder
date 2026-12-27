//! The search window card and its shortcut recorder.

use super::{shortcuts_page::conflict_text, *};
use crate::{
    command::{check_conflict, Conflict, KeyChord},
    controls::{ButtonStyle, Card, CardRow},
    strings::Strings,
    window::search_window::{
        double_ctrl::{DoubleCtrl, Input},
        shortcut::Shortcut,
        trigger,
    },
};
use oriel_core::{
    custom_action::CustomAction, custom_command::CustomCommand, search_filter::SearchFilter,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_ESCAPE};

const SWITCH: &str = "search.windowEnabled";
const SHORTCUT: &str = "search.windowShortcut";
const RESET: &str = "search.windowShortcutReset";
const WARNING: &str = "search.windowShortcutWarning";
const FULL_SCREEN: &str = "search.windowIgnoreFullscreen";
const RESET_POSITION: &str = "search.windowResetPosition";
const PROGRAMS: &str = "search.windowIgnoredPrograms";
const PROGRAM_ERROR: &str = "search.windowIgnoredPrograms.error";
pub(super) const ADD_PROGRAM: &str = "search.windowIgnoredPrograms.add";
pub(super) const REMOVE_PROGRAM: &str = "search.windowIgnoredPrograms.remove.";

/// Only a change to the list rebuilds its rows. Other changes hide unused controls
/// in place because the keyboard focus is an index.
pub(super) fn build(settings: &Settings) -> Vec<Control> {
    let strings = language::strings();
    let switch = |id, name, key| Control::toggle(id, strings.t(name), "", key, false);
    let button =
        |id: &str, name| Control::new(id, strings.t(name), Kind::Button(ButtonStyle::Normal));

    let mut shortcut = button(SHORTCUT, TextKey::Settings_SearchWindowDoubleCtrl);
    let label = strings.t(TextKey::Settings_SearchWindowShortcut);
    shortcut.row_label = Some(label.to_owned());
    let warning = Kind::Info {
        warning: true,
        closable: false,
        closed: false,
    };
    let mut controls = vec![
        switch(
            SWITCH,
            TextKey::Settings_SearchWindow,
            "SearchWindowEnabled",
        ),
        shortcut,
        button(RESET, TextKey::Settings_AccentReset),
        Control::new(WARNING, "", warning),
        button(RESET_POSITION, TextKey::Settings_SearchWindowResetPosition),
        switch(
            FULL_SCREEN,
            TextKey::Settings_SearchWindowFullScreen,
            "SearchWindowIgnoreFullscreen",
        ),
        Control::new(
            PROGRAMS,
            strings.t(TextKey::Settings_SearchWindowIgnoredPrograms),
            Kind::Group,
        ),
    ];
    for (index, name) in settings
        .search_window_ignored_programs()
        .into_iter()
        .enumerate()
    {
        let id = format!("{REMOVE_PROGRAM}{index}");
        let mut remove = button(&id, TextKey::Settings_RemoveFolder);
        remove.tooltip = name.clone();
        remove.row_label = Some(name);
        controls.push(remove);
    }
    controls.push(button(
        ADD_PROGRAM,
        TextKey::Settings_SearchWindowAddProgram,
    ));
    controls.push(Control::new(
        PROGRAM_ERROR,
        strings.t(TextKey::Settings_SearchWindowPickerFailed),
        Kind::Info {
            warning: true,
            closable: false,
            closed: false,
        },
    ));
    controls
}

pub(super) fn card(controls: &[Control]) -> Option<Card> {
    let index = |id: &str| controls.iter().position(|control| control.id == id);
    let (shortcut, reset) = (index(SHORTCUT)?, index(RESET)?);
    let buttons = if controls[reset].visible {
        vec![shortcut, reset]
    } else {
        vec![shortcut]
    };
    let mut card = Card::new(index(SWITCH)?)
        .row(CardRow::new(buttons))
        .row(CardRow::new(vec![index(WARNING)?]))
        .row(CardRow::buttons(vec![index(RESET_POSITION)?]))
        .row(CardRow::new(vec![index(FULL_SCREEN)?]));
    for (i, control) in controls.iter().enumerate() {
        if control.id == ADD_PROGRAM {
            card.rows.push(CardRow::buttons(vec![i]));
        } else if control.id.starts_with(PROGRAMS) {
            card.rows.push(CardRow::new(vec![i]));
        }
    }
    card.rows.extend(web_search_rows::rows(controls));
    card.rows.extend(pair_list::rows::<CustomCommand>(controls));
    card.rows.extend(pair_list::rows::<CustomAction>(controls));
    card.rows.extend(pair_list::rows::<SearchFilter>(controls));
    Some(card)
}

/// Shows the current shortcut and what is wrong with it.
pub(super) fn update(
    controls: &mut [Control],
    settings: &Settings,
    recorder: Option<&Recorder>,
    taken: bool,
    picker_error: Option<&str>,
) {
    let strings = language::strings();
    let is_on = settings.search_window_enabled();
    let shortcut = Shortcut::from_setting(settings.search_window_shortcut());
    let warning = match recorder {
        Some(recorder) => recorder.refusal.clone(),
        None if is_on => problem(shortcut, taken, strings),
        None => None,
    };
    for control in controls {
        match control.id.as_str() {
            SHORTCUT => {
                control.enabled = is_on;
                control.name = match recorder {
                    Some(_) => strings.t(TextKey::Settings_KeysWaiting).to_owned(),
                    None => shortcut.shown(strings),
                };
            }
            RESET => {
                control.enabled = is_on;
                control.visible = shortcut != Shortcut::DoubleCtrl;
            }
            WARNING => {
                control.visible = warning.is_some();
                control.name = warning.clone().unwrap_or_default();
            }
            RESET_POSITION => {
                control.enabled = is_on;
                control.visible = settings.search_window_position().is_some();
            }
            PROGRAM_ERROR => {
                control.enabled = is_on;
                control.visible = picker_error == Some(ADD_PROGRAM);
            }
            FULL_SCREEN => control.enabled = is_on,
            id if id.starts_with(PROGRAMS) => control.enabled = is_on,
            _ => {}
        }
    }
}

/// Why the shortcut does not work, or which command of the main window it replaces.
fn problem(shortcut: Shortcut, taken: bool, strings: &Strings) -> Option<String> {
    let Shortcut::Keys(keys) = shortcut else {
        return None;
    };
    if taken {
        return Some(strings.t(TextKey::Settings_SearchWindowTaken).to_owned());
    }
    conflict_text(keys, &conflict_of(keys, strings), strings)
}

fn conflict_of(keys: KeyChord, strings: &Strings) -> Conflict {
    // The shortcut belongs to no command, so every command that has the keys counts.
    let no_command = "";
    check_conflict(&keys.to_string(), no_command, &hub::bindings(), strings)
}

/// Exists while the user chooses another shortcut. Meanwhile no shortcut does anything
/// else: neither the ones of the main windows nor the one that is being replaced.
pub(super) struct Recorder {
    gesture: DoubleCtrl,
    /// Why the keys that were pressed last cannot be used.
    refusal: Option<String>,
}

/// A key and the time of its message.
#[derive(Clone, Copy)]
struct Press {
    keys: KeyChord,
    at: u32,
    longest_double_press: u32,
}

#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Waiting,
    Chosen(Shortcut),
    Refused(String),
    Cancelled,
}

impl Recorder {
    fn start() -> Self {
        hub::set_recording_shortcut(true);
        trigger::pause(true);
        Self {
            gesture: DoubleCtrl::default(),
            refusal: None,
        }
    }

    fn key_down(&mut self, press: Press, strings: &Strings) -> Answer {
        let input = if press.keys.vk == VK_CONTROL.0 {
            Input::CtrlDown
        } else {
            Input::Other
        };
        self.gesture
            .input(input, press.at, press.longest_double_press);
        if press.keys.vk == VK_ESCAPE.0 {
            return Answer::Cancelled;
        }
        answer_to(press.keys, strings)
    }

    fn key_up(&mut self, press: Press) -> Answer {
        let is_double = press.keys.vk == VK_CONTROL.0
            && self
                .gesture
                .input(Input::CtrlUp, press.at, press.longest_double_press);
        if is_double {
            Answer::Chosen(Shortcut::DoubleCtrl)
        } else {
            Answer::Waiting
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        trigger::pause(false);
        hub::set_recording_shortcut(false);
    }
}

fn answer_to(keys: KeyChord, strings: &Strings) -> Answer {
    let has_name = keys.to_string().parse::<KeyChord>().is_ok();
    if keys.modifier_only() || !has_name {
        return Answer::Waiting;
    }
    let conflict = conflict_of(keys, strings);
    if matches!(conflict, Conflict::SystemReserved | Conflict::Structural) {
        let reason = conflict_text(keys, &conflict, strings);
        return Answer::Refused(reason.unwrap_or_default());
    }
    match Shortcut::from_keys(keys) {
        Some(shortcut) => Answer::Chosen(shortcut),
        None => Answer::Refused(strings.fmt(TextKey::Settings_SearchWindowNeedsModifier, &[&keys])),
    }
}

impl State {
    /// Returns whether `id` is one of the buttons of this card.
    pub(super) fn search_window_action(&mut self, id: &str) -> bool {
        match id {
            SHORTCUT => {
                self.search_shortcut = Some(Recorder::start());
                self.decorate_pages();
            }
            RESET => {
                self.save_search_shortcut(Shortcut::DoubleCtrl);
                // The button is gone now.
                self.focus_control(SHORTCUT);
            }
            RESET_POSITION => {
                if self.store.set_search_window_position(None).is_err() {
                    error(&self.diag, "reset search window position");
                }
                self.settings = self.store.snapshot();
                self.decorate_pages();
                // This one is gone too.
                self.focus_control(SHORTCUT);
            }
            _ => return false,
        }
        true
    }

    /// Returns whether the key was meant for the recording.
    pub(super) fn record_search_shortcut(&mut self, message: u32, wp: WPARAM, lp: LPARAM) -> bool {
        let Some(recorder) = &mut self.search_shortcut else {
            return false;
        };
        // The key that has started the recording may still be held down.
        let is_repeated = lp.0 & (1 << 30) != 0;
        // SAFETY: queries about the current message and a setting of Windows.
        let (at, longest_double_press) = unsafe { (GetMessageTime() as u32, GetDoubleClickTime()) };
        let press = Press {
            keys: host::recording_chord(wp, lp),
            at,
            longest_double_press,
        };
        let answer = match message {
            WM_KEYUP | WM_SYSKEYUP => recorder.key_up(press),
            _ if is_repeated => Answer::Waiting,
            _ => recorder.key_down(press, language::strings()),
        };
        match answer {
            Answer::Waiting => {}
            Answer::Chosen(shortcut) => self.save_search_shortcut(shortcut),
            Answer::Cancelled => self.stop_recording_search_shortcut(),
            Answer::Refused(reason) => {
                recorder.refusal = Some(reason);
                self.decorate_pages();
            }
        }
        true
    }

    pub(super) fn is_recording_search_shortcut(&self) -> bool {
        self.search_shortcut.is_some()
    }

    pub(super) fn stop_recording_search_shortcut(&mut self) {
        if self.search_shortcut.take().is_some() {
            self.decorate_pages();
        }
    }

    fn save_search_shortcut(&mut self, shortcut: Shortcut) {
        self.search_shortcut = None;
        let text = shortcut.as_setting();
        if let Err(e) = self.store.set("SearchWindowShortcut", text.into()) {
            error(&self.diag, &format!("save search shortcut: {e}"));
        }
        self.settings = self.store.snapshot();
        self.decorate_pages();
    }

    /// The user has clicked on the notice that the shortcut does not work.
    pub(super) fn show_search_shortcut(&mut self) {
        if self.navigation.page != Page::Search {
            return;
        }
        let last_row = self
            .page()
            .controls
            .iter()
            .position(|c| c.id == FULL_SCREEN);
        if let Some(last_row) = last_row {
            self.reveal_control(last_row);
        }
        self.focus_control(SHORTCUT);
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::EN;

    const LIMIT: u32 = 500;

    fn keys(text: &str) -> KeyChord {
        text.parse().unwrap()
    }

    fn settings(enabled: bool, shortcut: &str) -> Settings {
        let mut settings = Settings::default();
        settings.set_bool("SearchWindowEnabled", enabled);
        settings.set_string("SearchWindowShortcut", shortcut);
        settings
    }

    fn shown(settings: &Settings, recorder: Option<&Recorder>, taken: bool) -> Vec<Control> {
        let mut controls = build(settings);
        update(&mut controls, settings, recorder, taken, None);
        controls
    }

    fn control<'a>(controls: &'a [Control], id: &str) -> &'a Control {
        controls.iter().find(|control| control.id == id).unwrap()
    }

    fn warning(controls: &[Control]) -> Option<&str> {
        let warning = control(controls, WARNING);
        warning.visible.then_some(warning.name.as_str())
    }

    fn press(vk: u16, at: u32) -> Press {
        Press {
            keys: KeyChord { vk, ..keys("F2") },
            at,
            longest_double_press: LIMIT,
        }
    }

    #[test]
    fn resetting_a_saved_position_hides_only_the_button_and_leaves_focus_on_the_shortcut() {
        let mut settings = settings(true, "DoubleCtrl");
        settings.set_string("SearchWindowPosition", "[0.5,0.22]");
        let before = shown(&settings, None, false);
        assert!(control(&before, RESET_POSITION).focusable());
        settings.set_string("SearchWindowPosition", "");
        let after = shown(&settings, None, false);
        assert_eq!(before.len(), after.len());
        assert!(!control(&after, RESET_POSITION).visible);
        assert!(control(&after, SHORTCUT).focusable());
    }

    #[test]
    fn an_empty_program_list_only_shows_the_heading_and_add_button() {
        let controls = shown(&settings(true, "DoubleCtrl"), None, false);
        let visible: Vec<_> = controls
            .iter()
            .filter(|c| c.visible && c.id.starts_with(PROGRAMS))
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(visible, [PROGRAMS, ADD_PROGRAM]);
    }

    #[test]
    fn picker_errors_appear_under_the_add_button_without_shifting_controls() {
        let settings = settings(true, "DoubleCtrl");
        let mut controls = shown(&settings, None, false);
        let add = controls.iter().position(|c| c.id == ADD_PROGRAM).unwrap();
        for other in [None, Some("search.indexRoots.add")] {
            update(&mut controls, &settings, None, false, other);
            assert!(!controls[add + 1].visible);
        }
        update(&mut controls, &settings, None, false, Some(ADD_PROGRAM));
        assert_eq!(controls[add + 1].id, PROGRAM_ERROR);
        let cards = [card(&controls).unwrap()];
        let layout = controls::PageLayout::new(&controls, &cards, &[], 700., 3., 2.);
        assert!(layout.slots[add + 1].visible);
        assert!(layout.slots[add + 1].rect[1] >= layout.slots[add].rect[3]);
    }

    #[test]
    fn program_rows_show_the_names_and_follow_the_switch() {
        for enabled in [true, false] {
            let mut settings = settings(enabled, "DoubleCtrl");
            settings.set_string("SearchWindowIgnoredProgramsJson", r#"["a.exe","b.exe"]"#);
            let controls = shown(&settings, None, false);
            let cards = [card(&controls).unwrap()];
            let layout = controls::PageLayout::new(&controls, &cards, &[], 700., 3., 2.);
            let mut names = Vec::new();
            for (i, row) in controls.iter().enumerate() {
                if !row.id.starts_with(PROGRAMS) || row.id == PROGRAM_ERROR {
                    continue;
                }
                assert!(layout.slots[i].visible);
                assert_eq!(row.enabled, enabled);
                if row.id.starts_with(REMOVE_PROGRAM) {
                    names.push(row.row_label.as_deref().unwrap());
                }
            }
            assert_eq!(names, ["a.exe", "b.exe"]);
        }
    }

    #[test]
    fn the_notice_about_a_taken_shortcut_leads_to_the_page_with_the_shortcut() {
        let page = crate::window::search_window::notice::SETTINGS_PAGE;
        let controls = pages::build(page, &Settings::default());
        assert!(controls.iter().any(|control| control.id == SHORTCUT));
    }

    #[test]
    fn the_shortcut_can_be_changed_only_while_the_switch_is_on() {
        for is_on in [true, false] {
            let controls = shown(&settings(is_on, "Ctrl+Alt+K"), None, false);
            assert!(control(&controls, SWITCH).enabled);
            for id in [SHORTCUT, RESET, FULL_SCREEN] {
                assert_eq!(control(&controls, id).enabled, is_on, "{id}");
            }
        }
    }

    #[test]
    fn the_button_shows_the_shortcut_and_only_another_one_can_be_reset() {
        let strings = language::strings();
        let controls = shown(&settings(true, "DoubleCtrl"), None, false);
        let default = strings.t(TextKey::Settings_SearchWindowDoubleCtrl);
        assert_eq!(control(&controls, SHORTCUT).name, default);
        assert!(!control(&controls, RESET).visible);

        let controls = shown(&settings(true, "Ctrl+Alt+K"), None, false);
        assert_eq!(control(&controls, SHORTCUT).name, "Ctrl+Alt+K");
        assert!(control(&controls, RESET).visible);
    }

    #[test]
    fn filter_boxes_fit_the_narrowest_card_at_the_largest_text_size() {
        use pair_list::Pair;
        let settings = settings(false, "DoubleCtrl");
        let mut controls = shown(&settings, None, false);
        controls.extend(pair_list::build::<SearchFilter>(&settings));
        let editing = pair_list::Editing::<SearchFilter>::open(&settings);
        pair_list::update(&mut controls, &settings, &editing);
        let cards = [card(&controls).unwrap()];
        let first = SearchFilter::LIST.start(&controls).unwrap();
        for width in [126., 366., 756.] {
            let layout = controls::PageLayout::new(&controls, &cards, &[], width, 5., 2.);
            let mut edge = 0.;
            for index in [first, first + 1] {
                let slot = layout.slots[index];
                assert!(slot.visible);
                let rect = controls::control_box_rect(&controls[index], slot.rect);
                assert!(edge < rect[0] && rect[0] < rect[2] && rect[2] <= width);
                edge = rect[2];
            }
        }
    }

    #[test]
    fn the_card_holds_every_control_that_can_be_seen() {
        for (shortcut, taken) in [("DoubleCtrl", false), ("Ctrl+Alt+K", true)] {
            let controls = shown(&settings(true, shortcut), None, taken);
            let cards = [card(&controls).unwrap()];
            let layout = controls::PageLayout::new(&controls, &cards, &[], 700., 3., 2.);
            assert_eq!(layout.cards.len(), 1);
            for (control, slot) in controls.iter().zip(&layout.slots) {
                assert_eq!(control.visible, slot.visible, "{}", control.id);
            }
        }
    }

    #[test]
    fn a_shortcut_of_another_program_is_a_problem_only_while_it_is_wanted() {
        let taken = language::strings().t(TextKey::Settings_SearchWindowTaken);
        let controls = shown(&settings(true, "Ctrl+Alt+K"), None, true);
        assert_eq!(warning(&controls), Some(taken));
        let controls = shown(&settings(false, "Ctrl+Alt+K"), None, true);
        assert_eq!(warning(&controls), None);
        let controls = shown(&settings(true, "Ctrl+Alt+K"), None, false);
        assert_eq!(warning(&controls), None);
    }

    #[test]
    fn the_user_learns_which_command_loses_its_shortcut() {
        let copy = conflict_of(keys("Ctrl+C"), &EN);
        let expected = conflict_text(keys("Ctrl+C"), &copy, &EN);
        assert!(expected.is_some());
        let shortcut = Shortcut::Keys(keys("Ctrl+C"));
        assert_eq!(problem(shortcut, false, &EN), expected);
        assert_eq!(problem(Shortcut::DoubleCtrl, false, &EN), None);
    }

    #[test]
    fn while_recording_the_button_waits_for_keys_and_says_what_is_wrong() {
        let mut recorder = Recorder::start();
        let settings = settings(true, "Ctrl+Alt+K");
        let controls = shown(&settings, Some(&recorder), true);
        let waiting = language::strings().t(TextKey::Settings_KeysWaiting);
        assert_eq!(control(&controls, SHORTCUT).name, waiting);
        assert_eq!(warning(&controls), None, "that was about the old shortcut");

        recorder.refusal = Some("no".into());
        assert_eq!(
            warning(&shown(&settings, Some(&recorder), true)),
            Some("no")
        );
    }

    #[test]
    fn a_combination_can_be_chosen_even_if_a_command_already_has_it() {
        for text in ["Ctrl+Alt+K", "Alt+K", "F9", "Ctrl+C"] {
            let expected = Answer::Chosen(Shortcut::Keys(keys(text)));
            assert_eq!(answer_to(keys(text), &EN), expected);
        }
    }

    #[test]
    fn keys_that_are_needed_elsewhere_are_refused_with_a_reason() {
        for text in [
            "K", "Shift+K", "Delete", "Alt+F4", "Alt+Tab", "Enter", "F11",
        ] {
            let Answer::Refused(reason) = answer_to(keys(text), &EN) else {
                panic!("{text} must be refused");
            };
            assert!(reason.starts_with(text), "{reason}");
        }
    }

    #[test]
    fn ctrl_twice_chooses_the_double_press() {
        let mut recorder = Recorder::start();
        let (ctrl, waiting) = (VK_CONTROL.0, Answer::Waiting);
        assert_eq!(recorder.key_down(press(ctrl, 0), &EN), waiting);
        assert_eq!(recorder.key_up(press(ctrl, 50)), waiting);
        assert_eq!(recorder.key_down(press(ctrl, 200), &EN), waiting);
        let chosen = Answer::Chosen(Shortcut::DoubleCtrl);
        assert_eq!(recorder.key_up(press(ctrl, 250)), chosen);
    }

    #[test]
    fn another_key_in_between_is_no_double_press() {
        let mut recorder = Recorder::start();
        let ctrl = VK_CONTROL.0;
        recorder.key_down(press(ctrl, 0), &EN);
        recorder.key_down(press(u16::from(b'K'), 20), &EN);
        recorder.key_up(press(u16::from(b'K'), 40));
        recorder.key_up(press(ctrl, 50));
        recorder.key_down(press(ctrl, 200), &EN);
        assert_eq!(recorder.key_up(press(ctrl, 250)), Answer::Waiting);
    }

    #[test]
    fn escape_ends_the_recording() {
        let mut recorder = Recorder::start();
        let answer = recorder.key_down(press(VK_ESCAPE.0, 0), &EN);
        assert_eq!(answer, Answer::Cancelled);
    }
}

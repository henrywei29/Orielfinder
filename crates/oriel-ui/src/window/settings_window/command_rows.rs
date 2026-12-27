//! The user's own commands and actions: a name, and a command line. A program that is
//! missing is marked, but the row is saved: it can be on a drive that is not connected now.
use super::{
    pair_list::{Editing, Pair, PairList, Parsed},
    *,
};
use oriel_core::{
    command_line::CommandLine,
    custom_action::{self, actions_to_json, CustomAction},
    custom_command::{self, commands_to_json, CustomCommand},
    settings::{KEY_SEARCH_WINDOW_ACTIONS_JSON, KEY_SEARCH_WINDOW_COMMANDS_JSON},
};
use std::{collections::HashSet, fmt::Display};

/// The right text of a row is a command line.
pub(super) trait PairWithCommandLine: Pair {
    fn line(&self) -> &CommandLine;
}

impl PairWithCommandLine for CustomCommand {
    fn line(&self) -> &CommandLine {
        self.line()
    }
}

impl PairWithCommandLine for CustomAction {
    fn line(&self) -> &CommandLine {
        self.line()
    }
}

impl Pair for CustomCommand {
    const LIST: PairList = PairList {
        title: Some(TextKey::Settings_Commands),
        edit: "search.windowCommandsEdit",
        reset: "search.windowCommandsReset",
        prefix: "search.windowCommands.",
        names: [
            TextKey::Settings_WebSearchKeyword,
            TextKey::Settings_CommandLine,
        ],
        number: 1,
    };
    const SETTING: &'static str = KEY_SEARCH_WINDOW_COMMANDS_JSON;

    fn parse([keyword, line]: [&str; 2]) -> Parsed<Self> {
        Self::from_fields(keyword, line)
    }

    fn texts(&self) -> [&str; 2] {
        self.fields()
    }

    fn is_called(&self, name: &str) -> bool {
        self.has_keyword(name)
    }

    fn saved_in(settings: &Settings) -> Vec<Self> {
        settings.custom_commands()
    }

    fn to_json(entries: &[Self]) -> String {
        commands_to_json(entries)
    }

    fn is_shown(_: &Settings) -> bool {
        true
    }

    /// Unlike the usual commands, it shows how to use the words behind the keyword.
    fn example() -> Self {
        Self::from_fields("ping", "ping.exe {query}").expect("the example makes sense")
    }

    fn help() -> String {
        let places: [&dyn Display; 2] = [&custom_command::WORDS, &custom_command::FOLDER];
        language::strings().fmt(TextKey::Settings_CommandFormat, &places)
    }

    fn editing(state: &mut State) -> &mut Editing<Self> {
        &mut state.commands
    }
}

impl Pair for CustomAction {
    const LIST: PairList = PairList {
        title: Some(TextKey::Settings_Actions),
        edit: "search.windowActionsEdit",
        reset: "search.windowActionsReset",
        prefix: "search.windowActions.",
        names: [TextKey::Name, TextKey::Settings_CommandLine],
        number: 2,
    };
    const SETTING: &'static str = KEY_SEARCH_WINDOW_ACTIONS_JSON;

    fn parse([name, line]: [&str; 2]) -> Parsed<Self> {
        Self::from_fields(name, line)
    }

    fn texts(&self) -> [&str; 2] {
        self.fields()
    }

    fn is_called(&self, name: &str) -> bool {
        self.is_called(name)
    }

    fn saved_in(settings: &Settings) -> Vec<Self> {
        settings.custom_actions()
    }

    fn to_json(entries: &[Self]) -> String {
        actions_to_json(entries)
    }

    fn is_shown(_: &Settings) -> bool {
        true
    }

    fn example() -> Self {
        const LINE: &str = r#""%LOCALAPPDATA%\Programs\Microsoft VS Code\Code.exe" {path}"#;
        Self::from_fields("VS Code", LINE).expect("the example makes sense")
    }

    fn help() -> String {
        let places: [&dyn Display; 2] = [&custom_action::PATH, &custom_action::FOLDER];
        language::strings().fmt(TextKey::Settings_ActionFormat, &places)
    }

    fn editing(state: &mut State) -> &mut Editing<Self> {
        &mut state.custom_actions
    }
}

/// What is known about the programs while the user edits a list.
#[derive(Default)]
pub(super) struct Programs {
    /// Somebody has looked for these, or is still looking.
    asked_for: HashSet<String>,
    missing: HashSet<String>,
}

impl Programs {
    /// These are missing.
    pub fn accept(&mut self, missing: Vec<String>) {
        self.missing.extend(missing);
    }

    fn not_asked_for(&mut self, programs: impl Iterator<Item = String>) -> Vec<String> {
        let is_new = |program: &String| self.asked_for.insert(program.clone());
        programs.filter(is_new).collect()
    }
}

/// None if the list is closed.
fn programs_in<T: PairWithCommandLine>(editing: &Editing<T>) -> impl Iterator<Item = String> + '_ {
    editing.saved().map(|(_, entry)| entry.line().program())
}

pub(super) fn update<T: PairWithCommandLine>(
    controls: &mut [Control],
    settings: &Settings,
    editing: &Editing<T>,
    programs: &Programs,
) {
    pair_list::update(controls, settings, editing);
    if editing.is_open {
        mark_missing(controls, editing, programs);
    }
}

fn mark_missing<T: PairWithCommandLine>(
    controls: &mut [Control],
    editing: &Editing<T>,
    programs: &Programs,
) {
    let list = T::LIST;
    for (row, entry) in editing.saved() {
        // Otherwise the user has written something else, which makes no sense yet.
        if list.values(controls, row) == entry.texts() {
            let program = entry.line().program();
            let is_missing = programs.missing.contains(&program);
            let help = language::strings().fmt(TextKey::FileDialog_FileNotFound, &[&program]);
            list.mark(controls, row, [false, is_missing], &help);
        }
    }
}

impl State {
    /// True if the control belongs to this list.
    pub(super) fn command_line_action<T: PairWithCommandLine>(&mut self, id: &str) -> bool {
        if [T::LIST.edit, T::LIST.reset].contains(&id) {
            self.programs = Programs::default();
        }
        let is_in_list = self.pair_list_action::<T>(id);
        if is_in_list {
            self.look_for_programs();
        }
        is_in_list
    }

    /// Takes many seconds if a program is on a server that is gone.
    fn look_for_programs(&mut self) {
        let in_both_lists = programs_in(&self.commands).chain(programs_in(&self.custom_actions));
        let programs = self.programs.not_asked_for(in_both_lists);
        if programs.is_empty() {
            return;
        }
        let no = self.no;
        let look = move || {
            let is_missing = |program: &String| oriel_shell::find_program(program).is_none();
            let missing = programs.into_iter().filter(is_missing).collect();
            hub::settings_message(Message::ProgramsMissing { no, missing });
        };
        let thread = std::thread::Builder::new().name("oriel-settings-programs".into());
        if let Err(e) = thread.spawn(look) {
            error(&self.diag, &format!("look for programs: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_language::ProcessLanguage;
    use oriel_core::custom_command::usual_commands;

    const LIST: PairList = CustomCommand::LIST;

    fn settings(commands: &str) -> Settings {
        let mut settings = Settings::default();
        settings.set_bool("SearchWindowEnabled", true);
        settings.set_string(KEY_SEARCH_WINDOW_COMMANDS_JSON, commands);
        settings
    }

    fn write_line(controls: &mut [Control], row: usize, line: &str) {
        let index = LIST.start(controls).unwrap() + 2 * row + 1;
        let Kind::TextBox(text) = &mut controls[index].kind else {
            unreachable!()
        };
        text.text = line.to_owned();
        text.commit();
    }

    /// What is wrong with the command line in this row.
    fn problem(controls: &[Control], row: usize) -> &str {
        let index = LIST.start(controls).unwrap() + 2 * row;
        assert!(native_edit::edit_help(&controls[index]).is_empty());
        native_edit::edit_help(&controls[index + 1])
    }

    fn missing(program: &str) -> String {
        language::strings().fmt(TextKey::FileDialog_FileNotFound, &[&program])
    }

    #[test]
    fn the_list_is_closed_until_the_user_edits_it() {
        let _guard = ProcessLanguage::capture();
        let mut settings = settings("");
        let mut controls = pair_list::build::<CustomCommand>(&settings);
        let mut visible = |settings: &Settings, editing: &Editing<CustomCommand>| {
            update(&mut controls, settings, editing, &Programs::default());
            let edit = &controls[0];
            assert_eq!(edit.id, LIST.edit);
            assert_eq!(edit.enabled, settings.search_window_enabled());
            assert_eq!(edit.description, "cmd   psh   hosts   shutdown   reboot");
            let title = language::strings().t(TextKey::Settings_Commands);
            assert_eq!(edit.row_label.as_deref(), Some(title));
            controls.iter().filter(|control| control.visible).count()
        };
        let (closed, open) = (Editing::default(), Editing::open(&settings));
        assert_eq!(visible(&settings, &closed), 1);
        assert_eq!(visible(&settings, &open), 1 + 2 * 6 + 1);
        settings.set_bool("SearchWindowEnabled", false);
        assert_eq!(visible(&settings, &open), 1);
    }

    #[test]
    fn a_line_that_could_run_something_else_is_not_saved() {
        let _guard = ProcessLanguage::capture();
        let settings = settings(r#"[["run","tool.exe"]]"#);
        let mut controls = pair_list::build::<CustomCommand>(&settings);
        let mut editing = Editing::<CustomCommand>::open(&settings);
        for line in [
            "\"\"",
            "\"tool.exe",
            "{query}",
            "{folder}\\tool.exe",
            "tool.exe \"D:\\docs\"\\{query}",
            "powershell.exe {query}",
            "powershell.exe -Command {query}",
            "tool.lnk {query}",
        ] {
            write_line(&mut controls, 0, line);
            assert_eq!(editing.finish(&mut controls, 0), None, "{line}");
            assert_eq!(problem(&controls, 0), CustomCommand::help(), "{line}");
        }
        for line in [
            "tool.exe {query}",
            "tool.exe \"D:\\docs\\{query}\"",
            "explorer.exe /select,\"{folder}\"",
            "powershell.exe -File D:\\run.ps1 {query}",
        ] {
            write_line(&mut controls, 0, line);
            assert!(editing.finish(&mut controls, 0).is_some(), "{line}");
            assert_eq!(problem(&controls, 0), "", "{line}");
        }
    }

    #[test]
    fn the_help_names_all_places() {
        for (help, places) in [
            (CustomCommand::help(), ["{query}", "{folder}"]),
            (CustomAction::help(), ["{path}", "{folder}"]),
        ] {
            assert!(places.iter().all(|place| help.contains(place)), "{help}");
        }
    }

    #[test]
    fn a_closed_list_has_no_programs() {
        let settings = settings("");
        assert_eq!(programs_in(&Editing::<CustomCommand>::default()).count(), 0);
        let open = Editing::<CustomCommand>::open(&settings);
        assert_eq!(programs_in(&open).count(), usual_commands().len());
    }

    #[test]
    fn a_missing_program_is_marked_in_both_lists() {
        let _guard = ProcessLanguage::capture();
        let mut settings = settings(r#"[["a","gone.exe"]]"#);
        settings.set_string(
            KEY_SEARCH_WINDOW_ACTIONS_JSON,
            r#"[["Tool","gone.exe {path}"],["Other","there.exe {path}"]]"#,
        );
        let mut programs = Programs::default();
        programs.accept(vec!["gone.exe".into()]);
        let mut controls = pair_list::build::<CustomCommand>(&settings);
        controls.extend(pair_list::build::<CustomAction>(&settings));
        let (commands, actions) = (Editing::open(&settings), Editing::open(&settings));
        update::<CustomCommand>(&mut controls, &settings, &commands, &programs);
        update::<CustomAction>(&mut controls, &settings, &actions, &programs);
        let marked = controls.iter().filter(|control| {
            let is_box = matches!(control.kind, Kind::TextBox(_));
            is_box && !native_edit::edit_help(control).is_empty()
        });
        let marked: Vec<_> = marked.map(|control| control.id.as_str()).collect();
        assert_eq!(
            marked,
            [
                "search.windowCommands.0.right",
                "search.windowActions.0.right"
            ]
        );
    }

    #[test]
    fn a_command_with_a_missing_program_is_marked_but_saved() {
        let _guard = ProcessLanguage::capture();
        let settings = settings(r#"[["a","gone.exe /x"],["b","there.exe"],["c","gone.exe"]]"#);
        let mut controls = pair_list::build::<CustomCommand>(&settings);
        let mut editing = Editing::<CustomCommand>::open(&settings);
        let mut programs = Programs::default();
        let not_asked_for = programs.not_asked_for(programs_in(&editing));
        assert_eq!(not_asked_for, ["gone.exe", "there.exe"]);
        assert!(programs.not_asked_for(programs_in(&editing)).is_empty());

        update(&mut controls, &settings, &editing, &programs);
        assert_eq!(problem(&controls, 0), "");
        programs.accept(vec!["gone.exe".into()]);
        update(&mut controls, &settings, &editing, &programs);
        let problems = [0, 1, 2].map(|row| problem(&controls, row).to_owned());
        assert_eq!(
            problems,
            [missing("gone.exe"), String::new(), missing("gone.exe")]
        );

        // The old answer says nothing about a new program.
        write_line(&mut controls, 0, "other.exe");
        assert!(editing.finish(&mut controls, 0).is_some());
        update(&mut controls, &settings, &editing, &programs);
        assert_eq!(problem(&controls, 0), "");
        assert_eq!(programs.not_asked_for(programs_in(&editing)), ["other.exe"]);

        // Something is still wrong with the text itself, and that comes first.
        write_line(&mut controls, 2, "\"gone.exe");
        assert_eq!(editing.finish(&mut controls, 2), None);
        update(&mut controls, &settings, &editing, &programs);
        assert_eq!(problem(&controls, 2), CustomCommand::help());
    }

    #[test]
    fn a_missing_program_is_still_marked_after_a_refresh_in_another_language() {
        let _guard = ProcessLanguage::capture();
        let mut settings = settings(r#"[["a","gone.exe"]]"#);
        let editing = Editing::<CustomCommand>::open(&settings);
        let mut programs = Programs::default();
        programs.accept(vec!["gone.exe".into()]);
        let mut controls = pair_list::build::<CustomCommand>(&settings);
        update(&mut controls, &settings, &editing, &programs);
        for lang in oriel_core::language::Lang::ALL {
            settings.set_string("Language", lang.code());
            assert_eq!(language::initialize(&settings), lang);
            let mut new = pair_list::build::<CustomCommand>(&settings);
            editing.keep_boxes(&mut new, &mut controls);
            controls = new;
            update(&mut controls, &settings, &editing, &programs);
            assert_eq!(problem(&controls, 0), missing("gone.exe"));
        }
    }
}

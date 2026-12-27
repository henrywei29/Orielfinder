//! The user's own commands. A program that is missing is marked, but the command is saved:
//! it can be on a drive that is not connected now.
use super::{
    pair_list::{Editing, Pair, PairList, Parsed},
    *,
};
use oriel_core::{
    custom_command::{commands_to_json, usual_commands, CustomCommand, FOLDER, WORDS},
    settings::KEY_SEARCH_WINDOW_COMMANDS_JSON,
};
use std::collections::HashSet;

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

    fn example() -> Self {
        usual_commands().remove(0)
    }

    fn help() -> String {
        language::strings().fmt(TextKey::Settings_CommandFormat, &[&WORDS, &FOLDER])
    }

    fn editing(state: &mut State) -> &mut Editing<Self> {
        &mut state.commands
    }
}

/// What is known about the programs while the user edits the list.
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

    fn not_asked_for(&mut self, editing: &Editing<CustomCommand>) -> Vec<String> {
        let programs = editing.saved().map(|(_, command)| command.line().program());
        let is_new = |program: &String| self.asked_for.insert(program.clone());
        programs.filter(is_new).collect()
    }
}

pub(super) fn update(
    controls: &mut [Control],
    settings: &Settings,
    editing: &Editing<CustomCommand>,
    programs: &Programs,
) {
    pair_list::update(controls, settings, editing);
    if editing.is_open {
        mark_missing(controls, editing, programs);
    }
}

fn mark_missing(controls: &mut [Control], editing: &Editing<CustomCommand>, programs: &Programs) {
    let list = CustomCommand::LIST;
    for (row, command) in editing.saved() {
        // Otherwise the user has written something else, which makes no sense yet.
        if list.values(controls, row) == command.texts() {
            let program = command.line().program();
            let is_missing = programs.missing.contains(&program);
            let help = language::strings().fmt(TextKey::FileDialog_FileNotFound, &[&program]);
            list.mark(controls, row, [false, is_missing], &help);
        }
    }
}

impl State {
    pub(super) fn command_action(&mut self, id: &str) -> bool {
        if [CustomCommand::LIST.edit, CustomCommand::LIST.reset].contains(&id) {
            self.programs = Programs::default();
        }
        let is_command = self.pair_list_action::<CustomCommand>(id);
        if is_command && self.commands.is_open {
            self.look_for_programs();
        }
        is_command
    }

    /// Takes many seconds if a program is on a server that is gone.
    fn look_for_programs(&mut self) {
        let programs = self.programs.not_asked_for(&self.commands);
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
    fn the_live_help_names_both_places() {
        let help = CustomCommand::help();
        assert!(help.contains(WORDS) && help.contains(FOLDER), "{help}");
    }

    #[test]
    fn a_command_with_a_missing_program_is_marked_but_saved() {
        let _guard = ProcessLanguage::capture();
        let settings = settings(r#"[["a","gone.exe /x"],["b","there.exe"],["c","gone.exe"]]"#);
        let mut controls = pair_list::build::<CustomCommand>(&settings);
        let mut editing = Editing::open(&settings);
        let mut programs = Programs::default();
        let not_asked_for = programs.not_asked_for(&editing);
        assert_eq!(not_asked_for, ["gone.exe", "there.exe"]);
        assert!(programs.not_asked_for(&editing).is_empty());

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
        assert_eq!(programs.not_asked_for(&editing), ["other.exe"]);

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
        let editing = Editing::open(&settings);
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

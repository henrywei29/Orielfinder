//! The user's own actions for a result, at the end of its menu.

use super::{
    commands::{file_of, ProgramFiles},
    rows::{FileTarget, Row, Target},
};
use crate::pane::context_menu::CustomActionItem;
use oriel_core::{
    command_line::ReadyCommand, custom_action::CustomAction, location::VirtualLocation,
    settings::Settings,
};

/// What an action does with one result. The menu shows it and starts exactly this later,
/// even if the settings have changed while the menu was open.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ActionForRow {
    pub name: String,
    pub command: ReadyCommand,
    /// False if the program would read the name of the file as a command.
    pub is_safe: bool,
}

impl ActionForRow {
    fn new(action: &CustomAction, file: &FileTarget, programs: &ProgramFiles) -> Self {
        let command = action.command_for(&file.path, file.folder());
        let program = file_of(&command, programs).map(|file| file.path.to_string_lossy());
        let is_safe = command.arguments(program.as_deref()).is_some();
        Self {
            name: action.name().to_owned(),
            command,
            is_safe,
        }
    }

    pub fn menu_item(&self) -> CustomActionItem<'_> {
        CustomActionItem {
            name: &self.name,
            enabled: self.is_safe,
        }
    }
}

/// In the order of the settings. Only a file or a folder that another program can open has
/// any.
pub(super) fn actions_for(
    row: &Row,
    settings: &Settings,
    programs: &ProgramFiles,
) -> Vec<ActionForRow> {
    let Some(file) = file_for_programs(row) else {
        return Vec::new();
    };
    let actions = settings.custom_actions();
    let action = |action| ActionForRow::new(action, &file, programs);
    actions.iter().map(action).collect()
}

fn file_for_programs(row: &Row) -> Option<FileTarget> {
    match &row.target {
        Target::File(file) => {
            let is_on_disk = VirtualLocation::from_path(&file.path).is_none();
            is_on_disk.then(|| file.clone())
        }
        Target::Program(program) => Some(FileTarget::at(program.file.clone()?, false)),
        Target::Setting(_) | Target::Website(_) | Target::Command(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::search_window::{commands::command_start, rows::Setting};
    use oriel_core::{
        command_line::PlacedText, custom_command::usual_commands,
        settings::KEY_SEARCH_WINDOW_ACTIONS_JSON,
    };
    use oriel_shell::{
        system_items::{Program, WindowsSetting},
        ItemId,
    };
    use std::{
        path::{Path, PathBuf},
        sync::Arc,
    };
    use windows::Win32::Foundation::ERROR_BAD_ARGUMENTS;

    const IS_FOLDER: u32 = 0x10;

    fn settings(actions: &str) -> Settings {
        let mut settings = Settings::default();
        settings.set_string(KEY_SEARCH_WINDOW_ACTIONS_JSON, actions);
        settings
    }

    /// The only action has both places.
    fn places_for(row: &Row) -> Option<[String; 2]> {
        let settings = settings(r#"[["Tool","tool.exe {path} {folder}"]]"#);
        let action = actions_for(row, &settings, &ProgramFiles::new()).pop()?;
        let folder = action.command.folder.to_str().unwrap();
        let texts = action.command.texts.iter();
        let texts: Vec<_> = texts.map(|(_, text): &PlacedText| text.clone()).collect();
        assert_eq!(folder, texts[1]);
        texts.try_into().ok()
    }

    fn row_for(target: Target) -> Row {
        let mut row = Row::at(r"D:\", IS_FOLDER);
        row.target = target;
        row
    }

    fn program(file: Option<&str>) -> Row {
        row_for(Target::Program(Arc::new(Program {
            name: "Editor".into(),
            app_id: "editor".into(),
            file: file.map(PathBuf::from),
            item: ItemId::desktop_for_test(),
        })))
    }

    #[test]
    fn an_action_gets_the_file_and_its_folder() {
        for (row, expected) in [
            (
                Row::at(r"D:\Work\a & b.txt", 0),
                [r"D:\Work\a & b.txt", r"D:\Work"],
            ),
            (Row::at(r"D:\a.txt", 0), [r"D:\a.txt", r"D:\"]),
            (Row::at(r"D:\Work", IS_FOLDER), [r"D:\Work", r"D:\Work"]),
            (Row::at(r"D:\", IS_FOLDER), [r"D:\", r"D:\"]),
            (
                program(Some(r"C:\Editor\editor.exe")),
                [r"C:\Editor\editor.exe", r"C:\Editor"],
            ),
        ] {
            assert_eq!(places_for(&row).unwrap(), expected, "{row:?}");
        }
    }

    #[test]
    fn what_no_program_can_open_has_no_actions() {
        let command = ReadyCommand {
            line: usual_commands()[0].line().clone(),
            texts: Vec::new(),
            folder: PathBuf::new(),
        };
        let setting = WindowsSetting {
            name: "Display".into(),
            link: "ms-settings:display".into(),
            glyph: None,
            is_page: true,
            keywords: Default::default(),
        };
        for row in [
            Row::at(r"archive://D:\old.zip\notes.txt", 0),
            Row::at(r"sftp://host/notes.txt", 0),
            program(None),
            Row::command(command, None),
            row_for(Target::Website("https://example.com".into())),
            row_for(Target::Setting(Arc::new(Setting::Windows(setting)))),
        ] {
            assert_eq!(places_for(&row), None, "{row:?}");
        }
    }

    #[test]
    fn the_name_of_a_file_cannot_start_something_else() {
        let settings = settings(
            r#"[["Show","cmd.exe /k type {path}"],["Edit","edit {path}"],["New","cmd.exe"]]"#,
        );
        let batch_file = FileTarget::at(r"D:\Tools\edit.cmd".into(), false);
        let known = ProgramFiles::from([("edit".to_owned(), Some(batch_file.clone()))]);
        let safe = |path, programs| {
            let actions = actions_for(&Row::at(path, 0), &settings, programs);
            let safe: Vec<_> = actions.iter().map(|action| action.is_safe).collect();
            safe
        };
        let dangerous = r"D:\a&calc.txt";
        assert_eq!(safe(dangerous, &known), [false, false, true]);
        assert_eq!(safe(r"D:\a b.txt", &known), [true, true, true]);

        // Nobody has found the program yet. Then the start is what finds out.
        let unknown = ProgramFiles::new();
        assert_eq!(safe(dangerous, &unknown), [false, true, true]);
        let actions = actions_for(&Row::at(dangerous, 0), &settings, &unknown);
        for action in &actions[..2] {
            let start = command_start(&action.command, |_| Some(batch_file.path.clone()));
            assert_eq!(start, Err(ERROR_BAD_ARGUMENTS));
        }
    }

    #[test]
    fn a_dangerous_action_is_grey_in_the_menu() {
        let settings = settings(r#"[["Show","cmd.exe /k type {path}"]]"#);
        for (path, expected) in [(r"D:\a&calc.txt", false), (r"D:\a b.txt", true)] {
            let actions = actions_for(&Row::at(path, 0), &settings, &ProgramFiles::new());
            assert_eq!(actions[0].menu_item().enabled, expected, "{path}");
        }
    }

    #[test]
    fn a_menu_starts_what_it_shows() {
        let old = settings(r#"[["First","first.exe"],["Second","second.exe {path}"]]"#);
        let row = Row::at(r"D:\Work\a.txt", 0);
        let actions = actions_for(&row, &old, &ProgramFiles::new());
        let names: Vec<_> = actions
            .iter()
            .map(|action| action.menu_item().name)
            .collect();
        assert_eq!(names, ["First", "Second"]);
        // The user can delete the first action while the menu is open.
        let second = &actions[1].command;
        assert_eq!(second.line.program(), "second.exe");
        assert_eq!(second.arguments(None).unwrap(), r"D:\Work\a.txt");
        assert_eq!(second.folder, Path::new(r"D:\Work"));
    }
}

//! The first row while the user writes the keyword of one of their own commands.

use super::rows::{FileTarget, Row};
use crate::window::split::profile;
use oriel_core::{
    command_line::ReadyCommand,
    custom_command::{CustomCommand, FOLDER, WORDS},
    settings::Settings,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};
use windows::Win32::Foundation::{ERROR_BAD_ARGUMENTS, ERROR_FILE_NOT_FOUND, WIN32_ERROR};

/// The files of programs, by the names that the commands have for them. `None` if there is
/// no such program.
pub(super) type ProgramFiles = HashMap<String, Option<FileTarget>>;

/// What happens when the user chooses a command.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CommandStart {
    OpenFolder(PathBuf),
    Launch {
        /// The full path. Windows would look for a name once more, and could find another file
        /// than the one that was checked.
        file: PathBuf,
        arguments: String,
        /// The program starts in this folder.
        folder: PathBuf,
    },
}

#[derive(Default)]
pub(super) struct Commands {
    commands: Vec<CustomCommand>,
    /// From the last time somebody has looked.
    files: Arc<ProgramFiles>,
}

impl Commands {
    /// The files that are known already stay until somebody has looked again.
    pub fn reload(&mut self, settings: &Settings) {
        self.commands = settings.custom_commands();
    }

    pub fn clear(&mut self) {
        self.commands.clear();
    }

    pub fn programs(&self) -> HashSet<String> {
        let commands = self.commands.iter();
        commands.map(|command| command.line().program()).collect()
    }

    pub fn accept(&mut self, files: Arc<ProgramFiles>) {
        self.files = files;
    }

    pub fn matching<'a>(&self, text: &'a str) -> Option<(&CustomCommand, &'a str)> {
        self.commands
            .iter()
            .find_map(|command| Some((command, command.words_in(text)?)))
    }

    /// Not even a command for this text is offered if its program would read the text as
    /// something else.
    pub fn row_for(&self, text: &str, folder: impl FnOnce() -> PathBuf) -> Option<Row> {
        let (command, words) = self.matching(text)?;
        let line = command.line().clone();
        let folder = folder();
        let command = ReadyCommand {
            texts: vec![
                (WORDS, words.to_owned()),
                (FOLDER, folder.to_string_lossy().into_owned()),
            ],
            line,
            folder,
        };
        let file = file_of(&command, &self.files);
        let path = file.map(|file| file.path.to_string_lossy());
        command.arguments(path.as_deref())?;
        let file = file.cloned();
        Some(Row::command(command, file))
    }
}

/// `None` if there is no such program, or if nobody has looked for it yet.
pub(super) fn file_of<'a>(
    command: &ReadyCommand,
    programs: &'a ProgramFiles,
) -> Option<&'a FileTarget> {
    programs.get(&command.line.program())?.as_ref()
}

/// What `find` finds now counts, and not what the row shows: that can be an hour old, or
/// nobody has looked yet.
pub(super) fn command_start(
    command: &ReadyCommand,
    find: impl FnOnce(&str) -> Option<PathBuf>,
) -> Result<CommandStart, WIN32_ERROR> {
    let file = find(&command.line.program()).ok_or(ERROR_FILE_NOT_FOUND)?;
    let arguments = command.arguments(Some(&file.to_string_lossy()));
    let arguments = arguments.ok_or(ERROR_BAD_ARGUMENTS)?;
    if file.is_dir() {
        return Ok(CommandStart::OpenFolder(file));
    }
    Ok(CommandStart::Launch {
        file,
        arguments,
        folder: existing_or_home(&command.folder),
    })
}

/// Windows starts nothing in a folder that is gone.
fn existing_or_home(folder: &Path) -> PathBuf {
    let folder = folder.is_dir().then(|| folder.to_owned());
    folder.or_else(profile).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::{custom_command::usual_commands, test_root::TestDir};
    use std::fs;

    const SYSTEM: &str = r"C:\Windows\System32";

    fn command(line: &str, words: &str, folder: &Path) -> ReadyCommand {
        let command = CustomCommand::from_fields("key", line).unwrap();
        ReadyCommand {
            line: command.line().clone(),
            texts: vec![
                (WORDS, words.to_owned()),
                (FOLDER, folder.display().to_string()),
            ],
            folder: folder.to_owned(),
        }
    }

    fn in_system_folder(name: &str) -> Option<PathBuf> {
        Some(Path::new(SYSTEM).join(name))
    }

    #[test]
    fn the_usual_commands_start_the_programs_of_windows() {
        let folder = std::env::temp_dir();
        let hosts = std::env::var("SystemRoot").unwrap() + r"\System32\drivers\etc\hosts";
        let expected = [
            ("cmd", "cmd.exe", ""),
            ("psh", "powershell.exe", ""),
            ("hosts", "notepad.exe", &hosts),
            ("shutdown", "shutdown.exe", "/s /t 0"),
            ("reboot", "shutdown.exe", "/r /t 0"),
        ];
        let commands = usual_commands();
        assert_eq!(commands.len(), expected.len());
        for (command, (keyword, program, arguments)) in commands.iter().zip(expected) {
            assert!(command.has_keyword(keyword));
            let ready = ReadyCommand {
                line: command.line().clone(),
                texts: Vec::new(),
                folder: folder.clone(),
            };
            let start = CommandStart::Launch {
                file: Path::new(SYSTEM).join(program),
                arguments: arguments.to_owned(),
                folder: folder.clone(),
            };
            assert_eq!(command_start(&ready, in_system_folder), Ok(start));
        }
    }

    #[test]
    fn what_was_found_decides_whether_a_text_is_safe() {
        let folder = std::env::temp_dir();
        let start = |words, file: &'static str| {
            let command = command("tool {query}", words, &folder);
            command_start(&command, |_| Some(PathBuf::from(file)))
        };
        assert!(start("a & calc", r"D:\tool.exe").is_ok());
        assert_eq!(start("a & calc", r"D:\tool.bat"), Err(ERROR_BAD_ARGUMENTS));
        assert!(start("a b", r"D:\tool.bat").is_ok());
    }

    #[test]
    fn a_program_that_is_missing_is_not_started() {
        let command = command("tool.exe", "", &std::env::temp_dir());
        let start = command_start(&command, |_| None);
        assert_eq!(start, Err(ERROR_FILE_NOT_FOUND));
    }

    #[test]
    fn a_folder_is_opened_and_not_started() {
        let dir = TestDir::new("imp019-command-start", "folder");
        let command = command("notes", "", dir.path());
        let start = command_start(&command, |_| Some(dir.path().to_owned()));
        assert_eq!(start, Ok(CommandStart::OpenFolder(dir.path().to_owned())));
    }

    #[test]
    fn a_program_starts_in_the_folder_of_the_user_if_the_other_one_is_gone() {
        let dir = TestDir::new("imp019-command-start", "gone");
        let gone = dir.path().join("gone");
        let started_in = |folder: &Path| {
            let command = command("tool.exe {folder}", "", folder);
            match command_start(&command, in_system_folder) {
                Ok(CommandStart::Launch { folder, .. }) => folder,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(started_in(&gone), profile().unwrap());
        fs::create_dir(&gone).unwrap();
        assert_eq!(started_in(&gone), gone);
    }
}

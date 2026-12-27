//! Actions of the user: their own programs for a file that the search window has found.

use crate::{
    command_line::{CommandLine, ReadyCommand},
    pairs,
};
use std::path::Path;

/// Stands for the file or the folder that the user has chosen.
pub const PATH: &str = "{path}";

/// Stands for the folder where it is. A folder stands for itself.
pub const FOLDER: &str = "{folder}";

const PLACES: [&str; 2] = [PATH, FOLDER];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomAction {
    /// What the menu shows.
    name: String,
    /// The way the user has written it.
    written: String,
    line: CommandLine,
}

impl CustomAction {
    /// The error says which of the two fields makes no sense.
    pub fn from_fields(name: &str, line: &str) -> Result<Self, [bool; 2]> {
        // In a menu, a tab would move the rest of the name to the other side.
        let is_name = !name.trim().is_empty() && !name.contains(char::is_control);
        match CommandLine::parse(line, &PLACES) {
            Some(parsed) if is_name => Ok(Self {
                name: name.to_owned(),
                written: line.to_owned(),
                line: parsed,
            }),
            parsed => Err([!is_name, parsed.is_none()]),
        }
    }

    pub fn fields(&self) -> [&str; 2] {
        [&self.name, &self.written]
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn is_called(&self, name: &str) -> bool {
        self.name.to_lowercase() == name.to_lowercase()
    }

    pub fn line(&self) -> &CommandLine {
        &self.line
    }

    /// `folder` is where `path` is, and also where the program starts.
    pub fn command_for(&self, path: &Path, folder: &Path) -> ReadyCommand {
        let text = |path: &Path| path.to_string_lossy().into_owned();
        ReadyCommand {
            line: self.line.clone(),
            texts: vec![(PATH, text(path)), (FOLDER, text(folder))],
            folder: folder.to_owned(),
        }
    }
}

/// Actions that make no sense are left out. `None` if it is no list at all.
pub fn actions_from_json(json: &str) -> Option<Vec<CustomAction>> {
    pairs::from_json(json, |[name, line]| {
        CustomAction::from_fields(name, line).ok()
    })
}

pub fn actions_to_json(actions: &[CustomAction]) -> String {
    pairs::to_json(actions.iter().map(CustomAction::fields))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(name: &str, line: &str) -> CustomAction {
        CustomAction::from_fields(name, line).unwrap()
    }

    /// What the program gets for a file in a folder.
    fn arguments(line: &str, path: &str, folder: &str) -> Option<String> {
        let command = action("Tool", line).command_for(Path::new(path), Path::new(folder));
        assert_eq!(command.folder, Path::new(folder));
        command.arguments(None)
    }

    #[test]
    fn a_program_gets_the_file_and_its_folder() {
        for (path, folder, expected) in [
            (r"D:\a\b.txt", r"D:\a", r"D:\a\b.txt D:\a"),
            (
                r"D:\my work\it's.txt",
                r"D:\my work",
                r#""D:\my work\it's.txt" "D:\my work""#,
            ),
            (
                r"D:\工作\a&b%PATH%.txt",
                r"D:\工作",
                r"D:\工作\a&b%PATH%.txt D:\工作",
            ),
            (r"D:\", r"D:\", r"D:\ D:\"),
        ] {
            let arguments = arguments("tool.exe {path} {folder}", path, folder);
            assert_eq!(arguments.as_deref(), Some(expected));
        }
        let quoted = arguments(r#"tool.exe "{path}" -x"#, r"D:\", r"D:\");
        assert_eq!(quoted.as_deref(), Some(r#""D:\\" -x"#));
    }

    #[test]
    fn an_action_does_not_have_to_use_the_file() {
        let nothing = arguments("tool.exe -new", r"D:\a.txt", r"D:\");
        assert_eq!(nothing.as_deref(), Some("-new"));
    }

    #[test]
    fn the_name_of_a_file_never_becomes_a_command() {
        for program in ["cmd.exe /k type", "D:\\tools\\show.bat", "show.cmd"] {
            let line = format!("{program} {{path}}");
            for name in ["a&calc.txt", "%PATH%.txt", "a^b.txt", "a%b.txt"] {
                let path = format!(r"D:\{name}");
                assert_eq!(arguments(&line, &path, r"D:\"), None, "{line} {path}");
            }
            assert!(arguments(&line, r"D:\a b.txt", r"D:\").is_some(), "{line}");
        }
        // Only what the action uses can be dangerous.
        assert!(arguments("cmd.exe /k cd {folder}", r"D:\a&b.txt", r"D:\").is_some());
        assert_eq!(
            arguments("cmd.exe /k cd {folder}", r"D:\a&b\c.txt", r"D:\a&b"),
            None
        );
    }

    #[test]
    fn a_name_can_be_nearly_anything() {
        for name in ["VS Code", "用 VS Code 打开", "Compare & merge"] {
            assert_eq!(action(name, "tool.exe").name(), name);
        }
        for (name, line, errors) in [
            ("", "tool.exe", [true, false]),
            ("  ", "tool.exe", [true, false]),
            ("a\tb", "tool.exe", [true, false]),
            ("Tool", "\"tool.exe", [false, true]),
            ("Tool", "{path}", [false, true]),
            ("", "", [true, true]),
        ] {
            let result = CustomAction::from_fields(name, line);
            assert_eq!(result, Err(errors), "{name:?} | {line}");
        }
        assert!(action("VS Code", "code.exe").is_called("vs code"));
        assert!(!action("VS Code", "code.exe").is_called("VS"));
    }

    #[test]
    fn actions_are_saved_as_pairs() {
        let actions = [
            action("VS Code", "\"C:\\VS Code\\Code.exe\" {path}"),
            action("Hex", "hex.exe {path}"),
        ];
        let json = actions_to_json(&actions);
        assert_eq!(actions_from_json(&json), Some(actions.to_vec()));
        assert_eq!(actions_from_json("[]"), Some(Vec::new()));
        assert_eq!(actions_from_json(""), None);
        let mixed = r#"[["Hex","hex.exe {path}"],["","a.exe"],7,["only one"]]"#;
        assert_eq!(actions_from_json(mixed), Some(actions[1..].to_vec()));
    }
}

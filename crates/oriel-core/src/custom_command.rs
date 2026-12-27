//! Commands of the user: a keyword in the search window runs a command line.

use crate::command_line::CommandLine;

/// Stands for what the user has typed after the keyword.
pub const WORDS: &str = "{query}";

/// Stands for the folder that is open in the main window.
pub const FOLDER: &str = "{folder}";

const PLACES: [&str; 2] = [WORDS, FOLDER];

/// The same keywords as in Listary. Without "/f" a program with unsaved work can still stop
/// the shutdown.
const USUAL: [(&str, &str); 5] = [
    ("cmd", "cmd.exe"),
    ("psh", "powershell.exe"),
    (
        "hosts",
        r"notepad.exe %SystemRoot%\System32\drivers\etc\hosts",
    ),
    ("shutdown", "shutdown.exe /s /t 0"),
    ("reboot", "shutdown.exe /r /t 0"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomCommand {
    keyword: String,
    /// The way the user has written it.
    written: String,
    line: CommandLine,
}

impl CustomCommand {
    /// The error says which of the two fields makes no sense.
    pub fn from_fields(keyword: &str, line: &str) -> Result<Self, [bool; 2]> {
        let is_keyword = !keyword.is_empty() && !keyword.contains(char::is_whitespace);
        match CommandLine::parse(line, &PLACES) {
            Some(parsed) if is_keyword => Ok(Self {
                keyword: keyword.to_owned(),
                written: line.to_owned(),
                line: parsed,
            }),
            parsed => Err([!is_keyword, parsed.is_none()]),
        }
    }

    pub fn fields(&self) -> [&str; 2] {
        [&self.keyword, &self.written]
    }

    pub fn has_keyword(&self, keyword: &str) -> bool {
        self.keyword.to_lowercase() == keyword.to_lowercase()
    }

    pub fn line(&self) -> &CommandLine {
        &self.line
    }

    /// What the user has typed for this command. `None` if the text is not for it.
    ///
    /// Only the whole keyword counts. A command without a place for words does not take
    /// "cmd tutorial", which is a search like any other.
    pub fn words_in<'a>(&self, text: &'a str) -> Option<&'a str> {
        let text = text.trim_start();
        if !self.line.has(WORDS) {
            return self.has_keyword(text.trim_end()).then_some("");
        }
        let (keyword, words) = text.split_once(char::is_whitespace)?;
        self.has_keyword(keyword).then(|| words.trim())
    }
}

/// The commands that are there until the user changes them.
pub fn usual_commands() -> Vec<CustomCommand> {
    let command = |(keyword, line)| CustomCommand::from_fields(keyword, line).ok();
    USUAL.into_iter().filter_map(command).collect()
}

/// Commands that make no sense are left out. `None` if it is no list at all.
pub fn commands_from_json(json: &str) -> Option<Vec<CustomCommand>> {
    let pairs = pairs_from_json(json)?;
    let command = |[keyword, line]: &[String; 2]| CustomCommand::from_fields(keyword, line).ok();
    Some(pairs.iter().filter_map(command).collect())
}

pub fn commands_to_json(commands: &[CustomCommand]) -> String {
    let pairs: Vec<_> = commands.iter().map(CustomCommand::fields).collect();
    serde_json::json!(pairs).to_string()
}

/// `[["left","right"], …]`. What is no pair of texts is left out.
fn pairs_from_json(json: &str) -> Option<Vec<[String; 2]>> {
    let entries: Vec<serde_json::Value> = serde_json::from_str(json).ok()?;
    let pair = |entry| serde_json::from_value(entry).ok();
    Some(entries.into_iter().filter_map(pair).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(keyword: &str, line: &str) -> CustomCommand {
        CustomCommand::from_fields(keyword, line).unwrap()
    }

    #[test]
    fn a_command_without_words_needs_exactly_its_keyword() {
        let command = command("cmd", "cmd.exe");
        for text in ["cmd", "CMD", " cmd "] {
            assert_eq!(command.words_in(text), Some(""), "{text:?}");
        }
        for text in ["", "cm", "cmdd", "cmd tutorial", "my cmd"] {
            assert_eq!(command.words_in(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_command_with_words_needs_its_keyword_and_a_space() {
        let command = command("ping", "ping.exe {query}");
        for (text, words) in [
            ("ping ", ""),
            ("PING example.com", "example.com"),
            ("  ping  a  b  ", "a  b"),
            ("ping\u{3000}例子", "例子"),
        ] {
            assert_eq!(command.words_in(text), Some(words), "{text:?}");
        }
        for text in ["", "ping", "pin example.com", "pingexample.com"] {
            assert_eq!(command.words_in(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_keyword_can_be_in_any_language() {
        assert!(command("记事本", "notepad.exe").has_keyword("记事本"));
        assert!(command("ÜBER", "notepad.exe").has_keyword("über"));
    }

    #[test]
    fn the_field_that_makes_no_sense_is_named() {
        for (keyword, line, errors) in [
            ("two words", "cmd.exe", [true, false]),
            ("", "cmd.exe", [true, false]),
            ("cmd", "", [false, true]),
            ("cmd", "\"\"", [false, true]),
            ("cmd", "{folder}\\run.exe", [false, true]),
            ("two words", "\"cmd.exe", [true, true]),
        ] {
            let result = CustomCommand::from_fields(keyword, line);
            assert_eq!(result, Err(errors), "{keyword} | {line}");
        }
    }

    #[test]
    fn commands_are_saved_as_pairs() {
        assert_eq!(usual_commands().len(), USUAL.len());
        let json = commands_to_json(&usual_commands());
        assert!(json.starts_with(r#"[["cmd","cmd.exe"],["psh","powershell.exe"],"#));
        assert_eq!(commands_from_json(&json), Some(usual_commands()));
        assert_eq!(commands_from_json("[]"), Some(Vec::new()));
        assert_eq!(commands_from_json(""), None);
        assert_eq!(commands_from_json(r#"{"cmd":"cmd.exe"}"#), None);
    }

    #[test]
    fn only_the_saved_commands_that_make_no_sense_are_left_out() {
        let json = r#"[["a b","x.exe"],["a"],["b","x.exe","y"],7,["ok","x.exe"],["c",3]]"#;
        assert_eq!(commands_from_json(json), Some(vec![command("ok", "x.exe")]));
    }
}

//! Programs that do not read what they get by the usual rules. For them, a text that is
//! harmless everywhere else can be a command.

use super::PlacedText;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reader {
    Usual,
    /// `&` starts another command, and quotes do not always protect it.
    CommandPrompt,
    /// `;` starts another command even inside of quotes.
    WindowsTerminal,
    LinuxShell,
    /// Everything is code, except for what comes after "-File".
    PowerShell,
    /// Nobody can see here what it starts in the end.
    Shortcut,
}

/// `parts` are a program and what it gets, with the places for the texts. One program can
/// start another one, as in `wt.exe cmd.exe /k {query}`, so each word can be a program.
pub(super) fn take_texts(parts: &[String], texts: &[PlacedText]) -> bool {
    (0..parts.len()).all(|first| {
        let parts = &parts[first..];
        let mut words = parts[0].split_whitespace();
        words.all(|word| Reader::of(word).takes(parts, texts))
    })
}

/// A batch file gets "a,b" as two arguments, unless there are quotes around it.
pub(super) fn split_at_commas(parts: &[String]) -> bool {
    let mut words = parts.iter().flat_map(|part| part.split_whitespace());
    words.any(|word| Reader::of(word) == Reader::CommandPrompt)
}

impl Reader {
    fn of(program: &str) -> Self {
        let path = program.trim_matches('"').to_lowercase();
        let file = path.rsplit(['\\', '/']).next().unwrap_or_default();
        // Windows does not care about dots at the end.
        let file = file.trim_end_matches('.');
        let is = |extension: &str| file.ends_with(extension);
        match file.strip_suffix(".exe").unwrap_or(file) {
            "cmd" => Self::CommandPrompt,
            "wt" | "windowsterminal" => Self::WindowsTerminal,
            "bash" | "sh" | "wsl" => Self::LinuxShell,
            "powershell" | "pwsh" => Self::PowerShell,
            _ if is(".bat") || is(".cmd") => Self::CommandPrompt,
            _ if is(".lnk") => Self::Shortcut,
            _ => Self::Usual,
        }
    }

    fn takes(self, parts: &[String], texts: &[PlacedText]) -> bool {
        let has = |part: &String, place: &str| part.contains(place);
        let is_used = |place: &str| parts.iter().any(|part| has(part, place));
        let has_place = |part: &String| texts.iter().any(|(place, _)| has(part, place));
        match self {
            Self::Shortcut => !parts.iter().any(has_place),
            Self::PowerShell => !parts[..start_of_texts(parts)].iter().any(has_place),
            _ => {
                let is_harmless = |text: &str| !text.contains(|letter| self.is_special(letter));
                let mut texts = texts.iter().filter(|(place, _)| is_used(place));
                texts.all(|(_, text)| is_harmless(text))
            }
        }
    }

    fn is_special(self, letter: char) -> bool {
        let letters = match self {
            Self::CommandPrompt => "\"%&|<>^",
            Self::WindowsTerminal => ";",
            Self::LinuxShell => "\"'`$;&|<>()",
            // For everybody it is the end of the whole command line.
            _ => return letter == '\0',
        };
        letters.contains(letter) || letter.is_control()
    }
}

/// How many of the parts PowerShell reads itself. The others are for the script.
fn start_of_texts(parts: &[String]) -> usize {
    let mut position = 1;
    while let Some(part) = parts.get(position) {
        position += match part.to_lowercase().as_str() {
            "-file" => return position + 1,
            "-noprofile" | "-nop" | "-nologo" | "-noexit" | "-noninteractive" => 1,
            "-sta" | "-mta" => 1,
            "-executionpolicy" | "-ep" | "-windowstyle" | "-version" | "-workingdirectory" => 2,
            _ => break,
        };
    }
    parts.len()
}

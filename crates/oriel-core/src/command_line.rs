//! A command line that the user has written in the settings: a program and what it gets,
//! such as `code.exe --goto {query}`.
//!
//! What goes into a place like `{query}` can be anything: people paste texts, and files
//! that were downloaded have names that somebody else has chosen. It has to stay inside the
//! argument where the user has put the place. It must never become another argument, and
//! never another command.

mod readers;

use std::{iter::Peekable, path::PathBuf, str::Chars};

/// A place, such as `{query}`, and the text for it.
pub type PlacedText = (&'static str, String);

type Variable = fn(&str) -> Option<String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandLine {
    program: String,
    arguments: Vec<Argument>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Argument {
    space_before: String,
    /// Exactly what the user has written, with the quotes.
    written: String,
    pieces: Vec<Piece>,
    /// Two quotes inside of quotes, as in `"a ""b"" c"`. The next argument is somewhere else
    /// for programs that use the C runtime than for those that ask Windows.
    has_doubled_quotes: bool,
}

/// The part of an argument from one quote to the next.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Piece {
    is_quoted: bool,
    /// What the program gets to see: without the quotes and the backslashes before them.
    text: String,
}

/// A command line with everything that it needs to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadyCommand {
    pub line: CommandLine,
    pub texts: Vec<PlacedText>,
    /// Where the program starts.
    pub folder: PathBuf,
}

impl CommandLine {
    /// `None` if the line makes no sense, or if a text could not be put safely into the
    /// `places` that it has.
    pub fn parse(line: &str, places: &[&'static str]) -> Option<Self> {
        let line = line.trim();
        if line.contains(|letter: char| letter.is_control() && letter != '\t') {
            return None;
        }
        let (program, rest) = split_program(line)?;
        let parsed = Self {
            program: program.to_owned(),
            arguments: split_arguments(rest)?,
        };
        let is_in_program = places.iter().any(|place| program.contains(place));
        let has_place = places.iter().any(|place| parsed.has(place));
        let has_doubled_quotes = parsed.arguments.iter().any(|a| a.has_doubled_quotes);
        let is_kept_together = |argument: &Argument| argument.keeps_texts_together(places);
        let is_safe = !is_in_program
            && !(has_place && has_doubled_quotes)
            && parsed.arguments.iter().all(is_kept_together)
            && readers::take_texts(&parsed.parts(program, |_| None), &no_texts(places));
        is_safe.then_some(parsed)
    }

    /// The name or the path of the program.
    pub fn program(&self) -> String {
        self.program_with(environment)
    }

    pub fn has(&self, place: &str) -> bool {
        self.arguments.iter().any(|argument| argument.has(place))
    }

    fn program_with(&self, variable: Variable) -> String {
        fill(&self.program, &[], variable)
    }

    /// The program and what it gets to see, with the places instead of the texts.
    fn parts(&self, program: &str, variable: Variable) -> Vec<String> {
        let arguments = self.arguments.iter();
        let texts = arguments.map(|argument| fill(&argument.text(), &[], variable));
        std::iter::once(program.to_owned()).chain(texts).collect()
    }
}

impl ReadyCommand {
    /// What the program gets. `None` if it would read one of the texts as a command.
    /// `file` is what will really start, as soon as somebody has looked for it: the name
    /// alone does not say that "tool" is a batch file.
    pub fn arguments(&self, file: Option<&str>) -> Option<String> {
        self.arguments_with(file, environment)
    }

    /// For the user to read.
    pub fn shown(&self) -> String {
        self.shown_with(environment)
    }

    fn arguments_with(&self, file: Option<&str>, variable: Variable) -> Option<String> {
        let name = self.line.program_with(variable);
        let programs = std::iter::once(name.as_str()).chain(file);
        let lines: Vec<_> = programs
            .map(|program| self.line.parts(program, variable))
            .collect();
        let is_safe = lines
            .iter()
            .all(|parts| readers::take_texts(parts, &self.texts));
        let is_split_at_commas = lines.iter().any(|parts| readers::split_at_commas(parts));
        is_safe.then(|| {
            let line = self.filled(variable, is_split_at_commas);
            line.trim_start().to_owned()
        })
    }

    fn shown_with(&self, variable: Variable) -> String {
        let program = self.line.program_with(variable);
        let is_split_at_commas = readers::split_at_commas(&self.line.parts(&program, variable));
        quote_argument(&program) + &self.filled(variable, is_split_at_commas)
    }

    fn filled(&self, variable: Variable, is_split_at_commas: bool) -> String {
        let mut line = String::new();
        for argument in &self.line.arguments {
            line += &argument.space_before;
            line += &argument.filled(&self.texts, variable, is_split_at_commas);
        }
        line
    }
}

impl Argument {
    /// Reads up to the next space that is not inside of quotes. `None` if a quote is missing.
    fn read(space_before: String, letters: &mut Peekable<Chars>) -> Option<Self> {
        let mut written = String::new();
        let mut pieces = Vec::new();
        let mut piece = Piece::default();
        let mut backslashes = 0;
        let mut has_doubled_quotes = false;
        while let Some(letter) = letters.next_if(|&next| piece.is_quoted || !is_space(next)) {
            written.push(letter);
            match letter {
                '\\' => {
                    backslashes += 1;
                    continue;
                }
                '"' => {
                    piece.add_backslashes(backslashes / 2);
                    let is_protected = backslashes % 2 == 1;
                    if is_protected {
                        piece.text.push('"');
                    } else if piece.is_quoted && letters.next_if_eq(&'"').is_some() {
                        written.push('"');
                        piece.text.push('"');
                        has_doubled_quotes = true;
                    } else {
                        let is_quoted = !piece.is_quoted;
                        let text = String::new();
                        pieces.push(std::mem::replace(&mut piece, Piece { is_quoted, text }));
                    }
                }
                _ => {
                    piece.add_backslashes(backslashes);
                    piece.text.push(letter);
                }
            }
            backslashes = 0;
        }
        piece.add_backslashes(backslashes);
        let is_complete = !piece.is_quoted;
        pieces.push(piece);
        pieces.retain(|piece| piece.is_quoted || !piece.text.is_empty());
        is_complete.then_some(Self {
            space_before,
            written,
            pieces,
            has_doubled_quotes,
        })
    }

    fn text(&self) -> String {
        joined(&self.pieces)
    }

    fn has(&self, place: &str) -> bool {
        self.pieces.iter().any(|piece| piece.text.contains(place))
    }

    fn has_quotes(&self) -> bool {
        self.pieces.iter().any(|piece| piece.is_quoted)
    }

    /// Whether everything in the `places` can only be a part of this argument.
    fn keeps_texts_together(&self, places: &[&'static str]) -> bool {
        let has_place = |piece: &Piece| places.iter().any(|place| piece.text.contains(place));
        if !self.pieces.iter().any(has_place) {
            return true;
        }
        let is_behind_quotes = |piece: &Piece| !piece.is_quoted && has_place(piece);
        let is_outside = self.has_quotes() && self.pieces.iter().any(is_behind_quotes);
        // These quotes are for another program, which this one starts. It would read the
        // text once more.
        let has_inner_quotes = self.text().contains('"');
        !is_outside && !has_inner_quotes
    }

    /// The user's own quotes stay where they are: some programs, like Explorer with
    /// `/select,"C:\a b"`, read them in their own way.
    fn filled(&self, texts: &[PlacedText], variable: Variable, is_split_at_commas: bool) -> String {
        let fill = |piece: &Piece| Piece {
            is_quoted: piece.is_quoted,
            text: fill(&piece.text, texts, variable),
        };
        let pieces: Vec<_> = self.pieces.iter().map(fill).collect();
        if pieces == self.pieces {
            return self.written.clone();
        }
        if !self.has_quotes() {
            let has_comma =
                |(place, text): &PlacedText| self.has(place) && text.contains([',', ';', '=']);
            let is_split = is_split_at_commas && texts.iter().any(has_comma);
            let quote = if is_split { in_quotes } else { quote_argument };
            return quote(&joined(&pieces));
        }
        let is_split = |piece: &Piece| !piece.is_quoted && piece.text.contains(is_space);
        if pieces.iter().any(is_split) {
            return in_quotes(&joined(&pieces));
        }
        let mut line = String::new();
        for (position, piece) in pieces.iter().enumerate() {
            let quote = if piece.is_quoted { "\"" } else { "" };
            let is_before_quote = piece.is_quoted || position + 1 < pieces.len();
            line += quote;
            line += &protected(&piece.text, is_before_quote);
            line += quote;
        }
        line
    }
}

impl Piece {
    fn add_backslashes(&mut self, count: usize) {
        self.text.extend(std::iter::repeat_n('\\', count));
    }
}

fn joined(pieces: &[Piece]) -> String {
    pieces.iter().map(|piece| piece.text.as_str()).collect()
}

fn no_texts(places: &[&'static str]) -> Vec<PlacedText> {
    let without_text = |&place| (place, String::new());
    places.iter().map(without_text).collect()
}

/// The only letters that stand between two arguments.
fn is_space(letter: char) -> bool {
    matches!(letter, ' ' | '\t')
}

fn split_program(line: &str) -> Option<(&str, &str)> {
    let (program, rest) = match line.strip_prefix('"') {
        Some(line) => line.split_once('"')?,
        None => line.split_at(line.find(is_space).unwrap_or(line.len())),
    };
    let makes_sense = !program.trim().is_empty()
        && !program.contains('"')
        && (rest.is_empty() || rest.starts_with(is_space));
    makes_sense.then_some((program, rest))
}

fn split_arguments(line: &str) -> Option<Vec<Argument>> {
    let mut letters = line.chars().peekable();
    let mut arguments = Vec::new();
    loop {
        let mut space = String::new();
        while let Some(letter) = letters.next_if(|&letter| is_space(letter)) {
            space.push(letter);
        }
        if letters.peek().is_none() {
            return Some(arguments);
        }
        arguments.push(Argument::read(space, &mut letters)?);
    }
}

/// Puts the texts into their places, and the values into variables like `%APPDATA%`, all in
/// one go. What was put in is not looked at again, so a `%PATH%` that the user is looking
/// for stays as it is.
fn fill(text: &str, texts: &[PlacedText], variable: Variable) -> String {
    let mut filled = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(['%', '{']) {
        filled += &rest[..start];
        rest = &rest[start..];
        let (value, length) =
            replacement(rest, texts, variable).unwrap_or_else(|| (rest[..1].to_owned(), 1));
        filled += &value;
        rest = &rest[length..];
    }
    filled + rest
}

/// What stands for the start of `text`, and how much of it.
fn replacement(text: &str, texts: &[PlacedText], variable: Variable) -> Option<(String, usize)> {
    if let Some(name) = text.strip_prefix('%') {
        let (name, _) = name.split_once('%')?;
        return Some((variable(name)?, name.len() + 2));
    }
    let (place, value) = texts.iter().find(|(place, _)| text.starts_with(place))?;
    Some((value.clone(), place.len()))
}

fn environment(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// One argument for a program that reads its command line by the rules of
/// `CommandLineToArgvW`, like nearly all do.
pub fn quote_argument(argument: &str) -> String {
    let is_plain = |letter: char| !letter.is_whitespace() && letter != '"';
    if !argument.is_empty() && argument.chars().all(is_plain) {
        return argument.to_owned();
    }
    in_quotes(argument)
}

fn in_quotes(argument: &str) -> String {
    format!("\"{}\"", protected(argument, true))
}

/// Backslashes only have a meaning before a quote. There each one needs another one.
fn protected(text: &str, is_before_quote: bool) -> String {
    let mut line = String::new();
    let mut backslashes = 0;
    for letter in text.chars() {
        if letter == '"' {
            line.extend(std::iter::repeat_n('\\', backslashes + 1));
        }
        backslashes = if letter == '\\' { backslashes + 1 } else { 0 };
        line.push(letter);
    }
    if is_before_quote {
        line.extend(std::iter::repeat_n('\\', backslashes));
    }
    line
}

#[cfg(test)]
mod tests;

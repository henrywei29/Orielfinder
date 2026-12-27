//! What the words of a query mean. A word that is not understood belongs to the name.

use crate::{
    date,
    exclusion::Exclusion,
    filters::{self, FileKind},
    folders::{starts_with_drive, MOST_FOLDERS},
    name::eq_ignore_case,
    LocalDateTime, NameMatcher, SearchQuery, WildcardMatcher,
};

const FOLDER_SEPARATORS: [char; 2] = ['/', '\\'];

/// The user's names for conditions. With `tz` for `D:\work\ ext:dwg`, the query `tz:plan`
/// finds the same as `D:\work\ ext:dwg plan`.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct SavedFilters(Vec<(String, String)>);

impl SavedFilters {
    pub(crate) fn empty() -> &'static Self {
        static EMPTY: SavedFilters = SavedFilters(Vec::new());
        &EMPTY
    }

    /// Names that cannot be used are left out. Of two equal names the first one counts.
    pub fn new<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let usable = pairs.into_iter().filter(|(name, _)| is_filter_name(name));
        Self(
            usable
                .map(|(name, condition)| (name.to_owned(), condition.to_owned()))
                .collect(),
        )
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| eq_ignore_case(key, name))
            .map(|(_, condition)| condition.as_str())
    }

    /// If the text begins with a name and a colon: the condition, and what follows the colon.
    fn take_name<'a, 'b>(&'a self, text: &'b str) -> Option<(&'a str, &'b str)> {
        let (name, after_colon) = text.split_once([':', '：'])?;
        Some((self.get(name)?, after_colon))
    }
}

/// Whether a saved filter can have this name. All other names already mean something in a
/// query: `D:` is a drive, a minus sign excludes, quotes and spaces end a word, slashes stand
/// for folders, and `ext:` belongs to the search itself.
pub fn is_filter_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.contains(char::is_whitespace)
        && !name.contains([':', '：', '"', '\'', '\\', '/'])
        && !matches!(name.as_bytes(), [letter] if letter.is_ascii_alphabetic())
        && Prefix::named(name).is_none()
}

pub(crate) fn parse(text: &str, now: LocalDateTime, filters: &SavedFilters) -> SearchQuery {
    let mut parser = Parser {
        now,
        query: SearchQuery::default(),
        name: Vec::new(),
        extension_patterns: Vec::new(),
    };
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        rest = match filters.take_name(rest) {
            Some((condition, after_colon)) => {
                parser.query.used_filter = true;
                parser.read_condition(condition);
                after_colon.trim_start()
            }
            None => parser.read_word(rest),
        };
    }
    parser.finish()
}

/// Whether a word is `content:` with or without a value.
fn is_content_filter(word: &str) -> bool {
    matches!(
        split_prefix(word),
        Some((Prefix::Filter(Filter::Content), _))
    )
}

/// Split on whitespace, preserving quote-led groups (without their quotes).
/// Only the same quote closes a group; escapes are not interpreted. An unclosed
/// group extends to the end. Quotes within an unquoted token remain literal.
pub fn tokenize(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let (token, after) = take_phrase(rest).unwrap_or_else(|| rest.split_at(end_of_word(rest)));
        tokens.push(token);
        rest = after.trim_start();
    }
    tokens
}

/// A word of the query, without the quotes around it.
enum Word<'a> {
    /// As it was typed.
    Plain(&'a str),
    /// `"two words"`
    Phrase(&'a str),
    /// `-"two words"`
    ExcludedPhrase(&'a str),
    /// `-""`: not an exclusion, kept as literal name text.
    Literal(&'a str),
}

fn take_word(text: &str) -> (Word<'_>, &str) {
    if let Some((phrase, after)) = take_phrase(text) {
        return (Word::Phrase(phrase), after);
    }
    if let Some((phrase, after)) = text.strip_prefix('-').and_then(take_phrase) {
        // Every name contains an empty phrase, and `-"` is empty while it is being typed.
        let word = if phrase.trim().is_empty() {
            Word::Literal(&text[..text.len() - after.len()])
        } else {
            Word::ExcludedPhrase(phrase)
        };
        return (word, after);
    }
    let end = end_of_content_phrase(text).unwrap_or_else(|| end_of_word(text));
    (Word::Plain(&text[..end]), &text[end..])
}

/// The text between the quote at the start and the next one like it, and what follows.
fn take_phrase(text: &str) -> Option<(&str, &str)> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let inside = &text[quote.len_utf8()..];
    Some(inside.split_once(quote).unwrap_or((inside, "")))
}

fn end_of_word(text: &str) -> usize {
    text.find(char::is_whitespace).unwrap_or(text.len())
}

/// `content:"two words"` is one word.
fn end_of_content_phrase(text: &str) -> Option<usize> {
    let first_word = &text[..end_of_word(text)];
    if !is_content_filter(first_word) {
        return None;
    }
    let (_, value) = split_prefix(first_word)?;
    let phrase_and_rest = &text[first_word.len() - value.len()..];
    let (_, after) = take_phrase(phrase_and_rest)?;
    Some(text.len() - after.len())
}

#[derive(Clone, Copy)]
enum Prefix {
    /// `size:>1mb`: the prefix needs a value.
    Filter(Filter),
    /// `doc:report`: the rest is a word like any other, and there need not be one.
    Only(Only),
}

#[derive(Clone, Copy)]
enum Filter {
    Content,
    Date,
    Extension,
    Kind,
    Size,
}

#[derive(Clone, Copy)]
enum Only {
    Folders,
    Files,
    Kind(FileKind),
}

impl Prefix {
    /// All prefixes there are.
    fn named(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "content" => Self::Filter(Filter::Content),
            "date" => Self::Filter(Filter::Date),
            "ext" => Self::Filter(Filter::Extension),
            "kind" => Self::Filter(Filter::Kind),
            "size" => Self::Filter(Filter::Size),
            "folder" => Self::Only(Only::Folders),
            "file" => Self::Only(Only::Files),
            "doc" => Self::Only(Only::Kind(FileKind::Document)),
            "pic" => Self::Only(Only::Kind(FileKind::Image)),
            "video" => Self::Only(Only::Kind(FileKind::Video)),
            "audio" => Self::Only(Only::Kind(FileKind::Audio)),
            _ => return None,
        })
    }
}

/// The prefix and what follows its colon. A Chinese keyboard types `：`, which also stands in
/// many file names, so a word is only taken apart if it begins with a known prefix.
fn split_prefix(word: &str) -> Option<(Prefix, &str)> {
    let (name, value) = word.split_once([':', '：'])?;
    Some((Prefix::named(name)?, value))
}

struct Parser<'a> {
    now: LocalDateTime,
    query: SearchQuery,
    /// The words and phrases of the name, in the order in which they were typed.
    name: Vec<&'a str>,
    /// `*.pdf`. Only the end of the query tells whether such a word stands alone.
    extension_patterns: Vec<&'a str>,
}

impl<'a> Parser<'a> {
    /// A condition is read on its own: a quote that is not closed in it ends with it. The names
    /// of filters mean nothing here, so that a condition cannot lead back to itself.
    fn read_condition(&mut self, condition: &'a str) {
        let mut rest = condition.trim_start();
        while !rest.is_empty() {
            rest = self.read_word(rest);
        }
    }

    /// Returns the text from the next word on.
    fn read_word(&mut self, text: &'a str) -> &'a str {
        let (word, after) = take_word(text);
        match word {
            Word::Plain(word) => self.read_plain(word),
            Word::Phrase(phrase) => self.read_phrase(phrase),
            Word::ExcludedPhrase(phrase) => self.exclude(Exclusion::Text(phrase.to_owned())),
            Word::Literal(word) => self.name.push(word),
        }
        after.trim_start()
    }

    fn read_plain(&mut self, word: &'a str) {
        if let Some(after_minus) = word.strip_prefix('-') {
            match read_exclusion(after_minus) {
                Some(exclusion) => self.exclude(exclusion),
                None => self.name.push(word),
            }
            return;
        }
        match split_prefix(word) {
            Some((Prefix::Filter(filter), value)) => {
                if !self.set_filter(filter, value) {
                    self.name.push(word);
                }
            }
            Some((Prefix::Only(only), rest)) => {
                self.set_only(only);
                self.read_path_or_name(rest);
            }
            None => self.read_path_or_name(word),
        }
    }

    fn read_phrase(&mut self, phrase: &'a str) {
        let prefix = split_prefix(phrase);
        if let Some((Prefix::Filter(filter), value)) = prefix {
            if self.set_filter(filter, value) {
                return;
            }
        }
        // No name contains a backslash, so this can only be a path with a space in it.
        if prefix.is_none() && phrase.contains('\\') {
            let name = self.read_folders(phrase);
            if !name.is_empty() {
                self.name.push(name);
            }
        } else {
            self.name.push(phrase);
        }
    }

    fn exclude(&mut self, exclusion: Exclusion) {
        self.query.filters.excluded.push(exclusion);
    }

    /// False if the value makes no sense. A filter that is written twice counts as the last one
    /// says, but extensions add up.
    fn set_filter(&mut self, filter: Filter, value: &str) -> bool {
        let filters = &mut self.query.filters;
        let value = value.trim();
        match filter {
            Filter::Content => {
                self.query.mentions_content = true;
                replace(&mut filters.content, read_content(value))
            }
            Filter::Date => replace(&mut filters.date, date::parse_date(value, self.now)),
            Filter::Kind => replace(&mut filters.kind, FileKind::parse(value)),
            Filter::Size => replace(&mut filters.size, filters::parse_size(value)),
            Filter::Extension => {
                let extensions = read_extensions(value);
                filters.add_extensions(&extensions);
                !extensions.is_empty()
            }
        }
    }

    fn set_only(&mut self, only: Only) {
        let filters = &mut self.query.filters;
        match only {
            Only::Folders => filters.directory = Some(true),
            Only::Files => filters.directory = Some(false),
            Only::Kind(kind) => filters.kind = Some(kind),
        }
    }

    fn read_path_or_name(&mut self, word: &'a str) {
        let name = self.read_folders(word);
        if extension_of_pattern(name).is_some() {
            self.extension_patterns.push(name);
        } else if !name.is_empty() {
            self.name.push(name);
        }
    }

    /// Everything before the last separator is folders. Returns the rest, or the whole word if
    /// the query has too many folders.
    fn read_folders(&mut self, word: &'a str) -> &'a str {
        let Some((path, name)) = word.rsplit_once(FOLDER_SEPARATORS) else {
            return word;
        };
        let parts = path.split(FOLDER_SEPARATORS);
        let folders = parts.filter(|part| !part.is_empty()).map(str::to_owned);
        if self.add_folders(folders.collect()) {
            name
        } else {
            word
        }
    }

    fn add_folders(&mut self, path: Vec<String>) -> bool {
        let paths = &mut self.query.filters.folders;
        // Two saved filters can both begin with it. No drive is inside another folder, so the
        // second one asks for nothing new.
        if starts_with_drive(&path) && paths.contains(&path) {
            return true;
        }
        if paths.iter().map(Vec::len).sum::<usize>() + path.len() > MOST_FOLDERS {
            return false;
        }
        if path.is_empty() {
            return true;
        }
        // `src\ src\` asks for one such folder inside another. As two paths they would both be
        // found in the same folder.
        let is_repeat = |known: &Vec<String>| known.chunks(path.len()).all(|part| part == path);
        match paths.iter().position(is_repeat) {
            Some(known) => paths[known].extend(path),
            None => paths.push(path),
        }
        true
    }

    fn finish(mut self) -> SearchQuery {
        // Alone it stays a pattern for the name, which finds folders as well.
        let is_alone = self.extension_patterns.len() == 1
            && self.name.is_empty()
            && self.query.filters.extensions.is_none();
        if is_alone {
            self.name.append(&mut self.extension_patterns);
        }
        let extensions = self.extension_patterns.into_iter();
        let extensions: Vec<_> = extensions.filter_map(extension_of_pattern).collect();
        self.query.filters.add_extensions(&extensions);

        if !self.name.is_empty() {
            let name = self.name.join(" ");
            if is_pattern(&name) {
                self.query.wildcard = Some(WildcardMatcher::new(&name));
            } else {
                self.query.matcher = Some(NameMatcher::new(&name, &self.name));
            }
            self.query.name = Some(name);
        }
        self.query
    }
}

/// What a word after a minus sign excludes. Folders and the other prefixes cannot be excluded.
fn read_exclusion(word: &str) -> Option<Exclusion> {
    match split_prefix(word) {
        Some((Prefix::Filter(Filter::Extension), value)) => {
            let extensions = read_extensions(value);
            (!extensions.is_empty()).then(|| Exclusion::extensions(&extensions))
        }
        Some(_) => None,
        // A dash or two between words is no exclusion.
        None if word.trim_matches('-').is_empty() || word.contains(FOLDER_SEPARATORS) => None,
        None => Some(match extension_of_pattern(word) {
            Some(extension) => Exclusion::extensions(&[extension]),
            None if is_pattern(word) => Exclusion::Pattern(WildcardMatcher::new(word)),
            None => Exclusion::Text(word.to_owned()),
        }),
    }
}

/// True if there is a new value.
fn replace<T>(filter: &mut Option<T>, value: Option<T>) -> bool {
    let is_understood = value.is_some();
    if is_understood {
        *filter = value;
    }
    is_understood
}

fn read_content(value: &str) -> Option<String> {
    let phrase = value
        .strip_prefix(['"', '\''])
        .and_then(|rest| rest.strip_suffix(value.chars().next()?));
    let content = phrase.unwrap_or(value).trim();
    (!content.is_empty()).then(|| content.to_owned())
}

fn read_extensions(value: &str) -> Vec<&str> {
    let extensions = value.split(';').map(str::trim);
    extensions
        .filter(|extension| !extension.is_empty())
        .collect()
}

fn is_pattern(name: &str) -> bool {
    name.contains(['*', '?'])
}

/// `.pdf` of `*.pdf`. A second dot or wildcard makes it a pattern for the whole name.
fn extension_of_pattern(word: &str) -> Option<&str> {
    let extension = word.strip_prefix('*')?;
    let letters = extension.strip_prefix('.')?;
    let is_extension = !letters.is_empty() && !letters.contains(['*', '?', '.']);
    is_extension.then_some(extension)
}

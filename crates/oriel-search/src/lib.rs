//! Pure search syntax and matching primitives. Callers supply local times and entry facts.
//!
//! Ranking can reuse [`compact`], [`split_words`], [`one_edit_apart`] and
//! [`NameMatcher::terms`]. Walkers use [`SearchQuery::matches_with_scratch`] with one
//! scratch buffer per worker; palettes can use [`NameMatcher`] without file filters.
#![forbid(unsafe_code)]

mod corpus;
mod date;
mod filters;
mod highlight;
mod name;
mod pinyin;
mod ranking;
mod scoring;
mod wildcard;

pub use corpus::{AppendEntry, AppendError, Corpus, Entry, EntryFlags, EntryId, NameId, NameInput};
pub use date::LocalDateTime;
pub use filters::{CompareOp, FileKind};
pub use highlight::matched_ranges;
pub use name::{compact, one_edit_apart, split_words, MatchScratch, NameMatcher};
pub use ranking::{
    Picks, SearchHooks, SearchResult, Session, SessionStats, Threading, THREAD_THRESHOLD,
};
pub use scoring::{MatchClass, NameScorer, PreparedName};
pub use wildcard::WildcardMatcher;

/// Borrowed file-system facts; no paths, handles, I/O or timezone conversion are needed.
#[derive(Clone, Copy, Debug)]
pub struct EntryFacts<'a> {
    /// File or directory name, including its extension.
    pub name: &'a str,
    /// Whether this entry is a directory.
    pub is_dir: bool,
    /// File length in bytes; ignored for directories.
    pub size: u64,
    /// Last-write time already converted to local civil time; `None` means unknown.
    pub modified: Option<LocalDateTime>,
}

/// Immutable, prepared query. All present filters are combined with AND.
#[derive(Clone, Debug, Default)]
pub struct SearchQuery {
    name: Option<String>,
    matcher: Option<NameMatcher>,
    wildcard: Option<WildcardMatcher>,
    directory: Option<bool>,
    kind: Option<FileKind>,
    size: Option<(CompareOp, u64)>,
    date: Option<(CompareOp, LocalDateTime)>,
    extensions: Option<Vec<String>>,
    path_terms: Vec<String>,
    content: Option<String>,
}

enum FilterToken<'a> {
    Consumed,
    Remainder(&'a str),
    NotFilter,
}

fn parse_content_value(value: &str) -> &str {
    value
        .strip_prefix(['"', '\''])
        .and_then(|rest| rest.strip_suffix(value.chars().next()?))
        .unwrap_or(value)
        .trim()
}

fn parse_extensions(value: &str) -> Option<Vec<String>> {
    let extensions: Vec<_> = value
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.starts_with('.') {
                s.to_owned()
            } else {
                format!(".{s}")
            }
        })
        .collect();
    (!extensions.is_empty()).then_some(extensions)
}

impl SearchQuery {
    /// Parse once using caller-supplied local time. Invalid filters become name text.
    /// Repeated valid filters replace earlier filters of the same type.
    pub fn parse(text: &str, now: LocalDateTime) -> Self {
        let mut query = Self::default();
        let mut terms = Vec::new();
        for (token, quoted) in tokenize_groups(text, true) {
            match query.apply_filter(token, quoted, now) {
                FilterToken::Consumed => {}
                FilterToken::Remainder(rest) if !rest.is_empty() => {
                    query.push_term(rest, false, &mut terms);
                }
                FilterToken::Remainder(_) => {}
                FilterToken::NotFilter => {
                    query.push_term(token, quoted, &mut terms);
                }
            }
        }
        if !terms.is_empty() {
            let name = terms.join(" ");
            if name.contains(['*', '?']) {
                query.wildcard = Some(WildcardMatcher::new(&name));
            } else {
                query.matcher = Some(NameMatcher::new(&name, &terms));
            }
            query.name = Some(name);
        }
        query
    }

    fn apply_filter<'a>(
        &mut self,
        token: &'a str,
        quoted: bool,
        now: LocalDateTime,
    ) -> FilterToken<'a> {
        let Some((prefix, raw_value)) = token.split_once(':') else {
            return FilterToken::NotFilter;
        };
        if !prefix.is_ascii() {
            return FilterToken::NotFilter;
        }
        let prefix = prefix.to_ascii_lowercase();
        let value = raw_value.trim();
        match prefix.as_str() {
            "content" => {
                let term = parse_content_value(value);
                if term.is_empty() {
                    FilterToken::NotFilter
                } else {
                    self.content = Some(term.to_owned());
                    FilterToken::Consumed
                }
            }
            "kind" => match FileKind::parse(value) {
                Some(kind) => {
                    self.kind = Some(kind);
                    FilterToken::Consumed
                }
                None => FilterToken::NotFilter,
            },
            "size" => match filters::parse_size(value) {
                Some(size) => {
                    self.size = Some(size);
                    FilterToken::Consumed
                }
                None => FilterToken::NotFilter,
            },
            "date" => match date::parse_date(value, now) {
                Some(date) => {
                    self.date = Some(date);
                    FilterToken::Consumed
                }
                None => FilterToken::NotFilter,
            },
            "ext" => match parse_extensions(value) {
                Some(extensions) => {
                    self.extensions = Some(extensions);
                    FilterToken::Consumed
                }
                None => FilterToken::NotFilter,
            },
            // Listary-style shorthand prefixes take optional trailing name/path text;
            // quoting the token escapes the prefix back into literal name text.
            "folder" if !quoted => {
                self.directory = Some(true);
                FilterToken::Remainder(raw_value)
            }
            "file" if !quoted => {
                self.directory = Some(false);
                FilterToken::Remainder(raw_value)
            }
            "doc" | "pic" | "video" | "audio" if !quoted => {
                self.kind = FileKind::parse(&prefix);
                FilterToken::Remainder(raw_value)
            }
            _ => FilterToken::NotFilter,
        }
    }

    fn push_term<'a>(&mut self, token: &'a str, quoted: bool, terms: &mut Vec<&'a str>) {
        if !quoted && token.ends_with(['/', '\\']) {
            self.path_terms.extend(
                token
                    .split(['/', '\\'])
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            );
        } else {
            terms.push(token);
        }
    }

    /// Whether no effective name or metadata filters are present.
    pub fn is_empty(&self) -> bool {
        self.name.as_ref().is_none_or(|s| s.is_empty()) && !self.has_filters()
    }

    /// Only words of a name: no filter, no folder and no wildcard. Such a query can also
    /// be answered with things that are not files.
    pub fn is_plain_name(&self) -> bool {
        self.matcher.is_some() && !self.has_filters()
    }

    fn has_filters(&self) -> bool {
        self.content.is_some()
            || self.directory.is_some()
            || self.kind.is_some()
            || self.size.is_some()
            || self.date.is_some()
            || self.extensions.is_some()
            || !self.path_terms.is_empty()
    }

    pub fn content_filter(&self) -> Option<&str> {
        self.content.as_deref()
    }

    /// Name tokens joined by a single space, before normalization.
    pub fn name_filter(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// An unquoted name token ending in `/` or `\` is removed from name text and split on
    /// either separator into consecutive path terms; empty components are ignored.
    /// Terms match distinct ancestor folders in root-to-leaf order (subsequence).
    /// The search root is excluded unless explicitly inserted into the corpus.
    /// Quoted groups stay literal name text, preserving M7.2 quote semantics.
    /// Path-only queries list descendants of matching folders. Path constraints
    /// require a corpus/Session; the borrow-only `matches` API checks name/metadata.
    pub fn path_terms(&self) -> &[String] {
        &self.path_terms
    }

    /// Prepared tolerant name matcher, absent for wildcard queries.
    pub fn name_matcher(&self) -> Option<&NameMatcher> {
        self.matcher.as_ref()
    }

    /// Prepared anchored wildcard matcher, absent for plain name queries.
    pub fn wildcard_matcher(&self) -> Option<&WildcardMatcher> {
        self.wildcard.as_ref()
    }

    /// Directory constraint: `Some(true)` for `folder:`, `Some(false)` for `file:`.
    pub fn directory_filter(&self) -> Option<bool> {
        self.directory
    }

    /// Selected kind category.
    pub fn kind_filter(&self) -> Option<FileKind> {
        self.kind
    }

    /// Size comparison and its threshold in bytes.
    pub fn size_filter(&self) -> Option<(CompareOp, u64)> {
        self.size
    }

    /// Date comparison and its local-midnight threshold.
    pub fn date_filter(&self) -> Option<(CompareOp, LocalDateTime)> {
        self.date
    }

    /// Normalized dotted extensions, matched with OR and ignoring case.
    pub fn extensions(&self) -> Option<&[String]> {
        self.extensions.as_deref()
    }

    /// Match an entry using stack scratch for ordinary names (up to 256 normalized scalars).
    /// For repeated long names, reuse scratch with [`Self::matches_with_scratch`].
    pub fn matches(&self, entry: &EntryFacts<'_>) -> bool {
        self.matches_with_scratch(entry, &mut MatchScratch::default())
    }

    /// Match an entry reusing caller-owned storage; the query remains `Send + Sync`.
    pub fn matches_with_scratch(&self, entry: &EntryFacts<'_>, scratch: &mut MatchScratch) -> bool {
        if !self.matches_metadata(entry) {
            return false;
        }
        if let Some(wildcard) = &self.wildcard {
            return wildcard.matches_with_scratch(entry.name, scratch);
        }
        self.matcher
            .as_ref()
            .is_none_or(|m| m.matches_with_scratch(entry.name, scratch))
    }

    /// Apply only metadata predicates, shared by the corpus evaluator and M7.2 API.
    pub fn matches_metadata(&self, entry: &EntryFacts<'_>) -> bool {
        self.matches_name_metadata(entry.name)
            && self.matches_row_metadata(entry.is_dir, entry.size, entry.modified)
    }

    pub(crate) fn excludes_directories(&self) -> bool {
        self.directory == Some(false)
            || self.kind.is_some()
            || self.size.is_some()
            || self.extensions.is_some()
    }

    pub(crate) fn matches_name_metadata(&self, name: &str) -> bool {
        if self.kind.is_none() && self.extensions.is_none() {
            return true;
        }
        let ext = filters::extension(name);
        self.kind.is_none_or(|kind| kind.matches_extension(ext))
            && self
                .extensions
                .as_ref()
                .is_none_or(|extensions| extensions.iter().any(|e| name::eq_ignore_case(e, ext)))
    }

    pub(crate) fn matches_row_metadata(
        &self,
        is_dir: bool,
        size: u64,
        modified: Option<LocalDateTime>,
    ) -> bool {
        if self.directory.is_some_and(|want_dir| want_dir != is_dir) {
            return false;
        }
        if self.excludes_directories() {
            if is_dir {
                return false;
            }
            if self
                .size
                .is_some_and(|(op, bytes)| !op.compare(size, bytes))
            {
                return false;
            }
        }
        if let Some((op, threshold)) = self.date {
            let Some(modified) = modified else {
                return false;
            };
            let matches = if op == CompareOp::Equals {
                modified.date() == threshold.date()
            } else {
                op.compare(modified, threshold)
            };
            if !matches {
                return false;
            }
        }
        true
    }
}

/// Split on whitespace, preserving quote-led groups (without their quotes).
/// Only the same quote closes a group; escapes are not interpreted. An unclosed
/// group extends to the end. Quotes within an unquoted token remain literal.
pub fn tokenize(text: &str) -> Vec<&str> {
    tokenize_groups(text, false)
        .into_iter()
        .map(|(token, _)| token)
        .collect()
}

fn tokenize_groups(text: &str, content_quotes: bool) -> Vec<(&str, bool)> {
    let mut rest = text;
    let mut tokens = Vec::new();
    loop {
        rest = rest.trim_start();
        let Some(first) = rest.chars().next() else {
            break;
        };
        if first == '\'' || first == '"' {
            rest = &rest[1..];
            let end = rest.find(first).unwrap_or(rest.len());
            tokens.push((&rest[..end], true));
            rest = &rest[end..];
            if !rest.is_empty() {
                rest = &rest[1..];
            }
        } else {
            let quote = rest
                .get(..8)
                .filter(|p| content_quotes && p.eq_ignore_ascii_case("content:"))
                .and_then(|_| rest[8..].chars().next())
                .filter(|q| matches!(q, '"' | '\''));
            let end = match quote {
                Some(q) => rest[9..].find(q).map_or(rest.len(), |i| i + 10),
                None => rest.find(char::is_whitespace).unwrap_or(rest.len()),
            };
            tokens.push((&rest[..end], false));
            rest = &rest[end..];
        }
    }
    tokens
}

//! Pure search syntax and matching primitives. Callers supply local times and entry facts.
//!
//! Ranking can reuse [`compact`], [`split_words`], [`one_edit_apart`] and
//! [`NameMatcher::terms`]. Walkers use [`SearchQuery::matches_with_scratch`] with one
//! scratch buffer per worker; palettes can use [`NameMatcher`] without file filters.
#![forbid(unsafe_code)]

mod date;
mod filters;
mod name;
mod wildcard;

pub use date::LocalDateTime;
pub use filters::{CompareOp, FileKind};
pub use name::{compact, one_edit_apart, split_words, MatchScratch, NameMatcher};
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
    kind: Option<FileKind>,
    size: Option<(CompareOp, u64)>,
    date: Option<(CompareOp, LocalDateTime)>,
    extensions: Option<Vec<String>>,
}

impl SearchQuery {
    /// Parse once using caller-supplied local time. Invalid filters become name text.
    /// Repeated valid filters replace earlier filters of the same type.
    pub fn parse(text: &str, now: LocalDateTime) -> Self {
        let mut query = Self::default();
        let mut terms = Vec::new();
        for token in tokenize(text) {
            let recognized = if let Some((prefix, value)) = token.split_once(':') {
                let value = value.trim();
                if prefix.eq_ignore_ascii_case("kind") {
                    FileKind::parse(value)
                        .map(|v| query.kind = Some(v))
                        .is_some()
                } else if prefix.eq_ignore_ascii_case("size") {
                    filters::parse_size(value)
                        .map(|v| query.size = Some(v))
                        .is_some()
                } else if prefix.eq_ignore_ascii_case("date") {
                    date::parse_date(value, now)
                        .map(|v| query.date = Some(v))
                        .is_some()
                } else if prefix.eq_ignore_ascii_case("ext") {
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
                    if extensions.is_empty() {
                        false
                    } else {
                        query.extensions = Some(extensions);
                        true
                    }
                } else {
                    false
                }
            } else {
                false
            };
            if !recognized {
                terms.push(token);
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

    /// Whether no effective name or metadata filters are present.
    pub fn is_empty(&self) -> bool {
        self.name.as_ref().is_none_or(|s| s.is_empty())
            && self.kind.is_none()
            && self.size.is_none()
            && self.date.is_none()
            && self.extensions.is_none()
    }

    /// Name tokens joined by a single space, before normalization.
    pub fn name_filter(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Prepared tolerant name matcher, absent for wildcard queries.
    pub fn name_matcher(&self) -> Option<&NameMatcher> {
        self.matcher.as_ref()
    }

    /// Prepared anchored wildcard matcher, absent for plain name queries.
    pub fn wildcard_matcher(&self) -> Option<&WildcardMatcher> {
        self.wildcard.as_ref()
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
        if self.kind.is_some() || self.size.is_some() || self.extensions.is_some() {
            if entry.is_dir {
                return false;
            }
            let ext = filters::extension(entry.name);
            if self.kind.is_some_and(|kind| !kind.matches_extension(ext)) {
                return false;
            }
            if self
                .size
                .is_some_and(|(op, bytes)| !op.compare(entry.size, bytes))
            {
                return false;
            }
            if self
                .extensions
                .as_ref()
                .is_some_and(|extensions| !extensions.iter().any(|e| name::eq_ignore_case(e, ext)))
            {
                return false;
            }
        }
        if let Some((op, threshold)) = self.date {
            let Some(modified) = entry.modified else {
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
        if let Some(wildcard) = &self.wildcard {
            return wildcard.matches_with_scratch(entry.name, scratch);
        }
        self.matcher
            .as_ref()
            .is_none_or(|m| m.matches_with_scratch(entry.name, scratch))
    }
}

/// Split on whitespace, preserving quote-led groups (without their quotes).
/// Only the same quote closes a group; escapes are not interpreted. An unclosed
/// group extends to the end. Quotes within an unquoted token remain literal.
pub fn tokenize(text: &str) -> Vec<&str> {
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
            tokens.push(&rest[..end]);
            rest = &rest[end..];
            if !rest.is_empty() {
                rest = &rest[1..];
            }
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            tokens.push(&rest[..end]);
            rest = &rest[end..];
        }
    }
    tokens
}

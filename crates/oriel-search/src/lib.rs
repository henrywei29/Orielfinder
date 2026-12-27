//! Pure search syntax and matching primitives. Callers supply local times and entry facts.
//!
//! Ranking can reuse [`compact`], [`split_words`], [`one_edit_apart`] and
//! [`NameMatcher::terms`]. Walkers use [`SearchQuery::matches_with_scratch`] with one
//! scratch buffer per worker; palettes can use [`NameMatcher`] without file filters.
#![forbid(unsafe_code)]

mod best;
mod corpus;
mod date;
mod exclusion;
mod filters;
mod folders;
mod highlight;
mod name;
mod pinyin;
mod ranking;
mod scoring;
mod syntax;
mod wildcard;

pub use best::Standing;
pub use corpus::{AppendEntry, AppendError, Corpus, Entry, EntryFlags, EntryId, NameId, NameInput};
pub use date::LocalDateTime;
pub use filters::{CompareOp, FileKind};
pub use highlight::matched_ranges;
pub use name::{compact, one_edit_apart, split_words, MatchScratch, NameMatcher};
pub use ranking::{
    Picks, SearchHooks, SearchResult, Session, SessionStats, Threading, THREAD_THRESHOLD,
};
pub use scoring::{MatchClass, NameScorer, PreparedName};
pub use syntax::{is_filter_name, tokenize, SavedFilters};
pub use wildcard::WildcardMatcher;

use exclusion::Exclusion;
use filters::Limit;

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
    filters: Filters,
    // These two do not change what matches. They are not in `Filters`, because there every
    // change makes a session start over.
    used_filter: bool,
    /// `content:` was written, even if nothing follows it yet.
    mentions_content: bool,
}

/// Everything besides the name. `Session` compares it as a whole to know whether it can go on
/// from its last results, so whatever is added here counts at once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Filters {
    directory: Option<bool>,
    kind: Option<FileKind>,
    size: Option<Limit<u64>>,
    date: Option<Limit<LocalDateTime>>,
    /// Any of them, with their dots.
    extensions: Option<Vec<String>>,
    /// See [`folders::FolderFilter`].
    folders: Vec<Vec<String>>,
    excluded: Vec<Exclusion>,
    content: Option<String>,
}

impl Filters {
    fn add_extensions(&mut self, extensions: &[&str]) {
        if !extensions.is_empty() {
            let known = self.extensions.get_or_insert_default();
            known.extend(filters::with_dots(extensions));
        }
    }
}

impl SearchQuery {
    /// Parse once using caller-supplied local time. Invalid filters become name text.
    /// Repeated valid filters replace earlier filters of the same type; extensions, folders
    /// and exclusions add up.
    pub fn parse(text: &str, now: LocalDateTime) -> Self {
        Self::parse_with_filters(text, now, SavedFilters::empty())
    }

    /// As if the condition of a saved filter had been written instead of its name.
    pub fn parse_with_filters(text: &str, now: LocalDateTime, filters: &SavedFilters) -> Self {
        syntax::parse(text, now, filters)
    }

    /// Whether the name of a saved filter was written.
    pub fn used_filter(&self) -> bool {
        self.used_filter
    }

    /// Whoever only knows names has no answer to these. Also true while nothing follows
    /// `content:` yet: without the filter, everything would match.
    pub fn is_content_query(&self) -> bool {
        self.mentions_content
    }

    /// Whether no effective name or metadata filters are present.
    pub fn is_empty(&self) -> bool {
        self.name.as_ref().is_none_or(|s| s.is_empty()) && !self.has_filters()
    }

    /// Only words of a name: no filter, no folder and no wildcard. Such a query can also
    /// be answered with things that are not files. A saved filter always looks for files, even
    /// if its condition is only a word.
    pub fn is_plain_name(&self) -> bool {
        !self.used_filter && self.matcher.is_some() && !self.has_filters()
    }

    fn has_filters(&self) -> bool {
        self.filters != Filters::default()
    }

    pub fn content_filter(&self) -> Option<&str> {
        self.filters.content.as_deref()
    }

    /// Name tokens joined by a single space, before normalization.
    pub fn name_filter(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The folders that an entry has to be in, one path after the other. In `work\report`
    /// everything before the last separator (`\` or `/`) is a path; empty components are
    /// ignored. Within a path the folders match distinct ancestors in root-to-leaf order
    /// (subsequence), and different paths match independently of each other.
    /// Only drive paths can also match the ancestors supplied with the corpus.
    /// Quoted groups are paths only if they contain a `\`, which no name can have.
    /// Path-only queries list descendants of matching folders. Path constraints
    /// require a corpus/Session; the borrow-only `matches` API checks name/metadata.
    pub fn path_terms(&self) -> Vec<&str> {
        self.filters
            .folders
            .iter()
            .flatten()
            .map(String::as_str)
            .collect()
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
        self.filters.directory
    }

    /// Selected kind category.
    pub fn kind_filter(&self) -> Option<FileKind> {
        self.filters.kind
    }

    /// Size comparison and its threshold in bytes, absent for a range.
    pub fn size_filter(&self) -> Option<(CompareOp, u64)> {
        self.filters.size.and_then(Limit::comparison)
    }

    /// Smallest and largest size of a range such as `10mb..1gb`.
    pub fn size_range(&self) -> Option<(u64, u64)> {
        self.filters.size.and_then(Limit::range)
    }

    /// Date comparison and its threshold, absent for a range.
    pub fn date_filter(&self) -> Option<(CompareOp, LocalDateTime)> {
        self.filters.date.and_then(Limit::comparison)
    }

    /// First and last moment of a month, a year or a range such as `2026-01..2026-06`.
    pub fn date_range(&self) -> Option<(LocalDateTime, LocalDateTime)> {
        self.filters.date.and_then(Limit::range)
    }

    /// Normalized dotted extensions, matched with OR and ignoring case.
    pub fn extensions(&self) -> Option<&[String]> {
        self.filters.extensions.as_deref()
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
        let filters = &self.filters;
        filters.directory == Some(false)
            || filters.kind.is_some()
            || filters.size.is_some()
            || filters.extensions.is_some()
    }

    pub(crate) fn matches_name_metadata(&self, name: &str) -> bool {
        self.matches_extension(name) && !self.is_excluded(name)
    }

    pub(crate) fn matches_extension(&self, name: &str) -> bool {
        let (kind, extensions) = (self.filters.kind, &self.filters.extensions);
        if kind.is_none() && extensions.is_none() {
            return true;
        }
        let extension = filters::extension(name);
        kind.is_none_or(|kind| kind.matches_extension(extension))
            && extensions
                .as_ref()
                .is_none_or(|extensions| filters::is_one_of(extensions, extension))
    }

    pub(crate) fn is_excluded(&self, name: &str) -> bool {
        let mut excluded = self.filters.excluded.iter();
        excluded.any(|exclusion| exclusion.applies_to(name))
    }

    pub(crate) fn matches_row_metadata(
        &self,
        is_dir: bool,
        size: u64,
        modified: Option<LocalDateTime>,
    ) -> bool {
        let filters = &self.filters;
        if filters.directory.is_some_and(|want_dir| want_dir != is_dir) {
            return false;
        }
        if is_dir && self.excludes_directories() {
            return false;
        }
        if filters.size.is_some_and(|limit| !limit.allows(size)) {
            return false;
        }
        filters
            .date
            .is_none_or(|limit| modified.is_some_and(|modified| date::allows(limit, modified)))
    }
}

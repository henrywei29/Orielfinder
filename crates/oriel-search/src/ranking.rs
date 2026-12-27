use crate::{
    best::best_matches,
    folders::FolderFilter,
    scoring::{can_refine, ScoreScratch},
    Corpus, EntryId, LocalDateTime, MatchClass, NameId, NameScorer, SavedFilters, SearchQuery,
};
use std::{
    collections::VecDeque,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

fn normalize_query(query: &str) -> String {
    query
        .split_whitespace()
        .map(|s| s.chars().flat_map(char::to_uppercase).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Bounded last-pick LRU, oldest to newest. `record` refreshes recency; immutable
/// lookup does not change it. Keys are caller-owned relative paths (or palette IDs).
/// Persistence is the caller's responsibility; this type performs no I/O.
#[derive(Clone, Debug)]
pub struct Picks {
    capacity: usize,
    values: VecDeque<(String, String)>,
}
impl Default for Picks {
    fn default() -> Self {
        Self::with_capacity(256)
    }
}
impl Picks {
    /// Maximum remembered queries; zero disables recording.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            capacity,
            values: VecDeque::new(),
        }
    }
    /// Store the most recent pick for a trim/whitespace/case-normalized query.
    pub fn record(&mut self, query: &str, key: String) {
        if self.capacity == 0 {
            return;
        }
        let query = normalize_query(query);
        if let Some(pos) = self.values.iter().position(|(q, _)| *q == query) {
            self.values.remove(pos);
        }
        if self.values.len() == self.capacity {
            self.values.pop_front();
        }
        self.values.push_back((query, key));
    }
    /// Last key picked for this normalized query, if any.
    pub fn lookup(&self, query: &str) -> Option<&str> {
        let query = normalize_query(query);
        self.values
            .iter()
            .find(|(q, _)| *q == query)
            .map(|(_, key)| key.as_str())
    }
    /// Plain owned records in oldest-to-newest order, ready for serialization.
    pub fn entries(&self) -> Vec<(String, String)> {
        self.values.iter().cloned().collect()
    }
    /// Restore records in oldest-to-newest order; duplicates/overflow use normal LRU rules.
    pub fn from_entries(
        capacity: usize,
        entries: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        let mut picks = Self::with_capacity(capacity);
        for (query, key) in entries {
            picks.record(&query, key);
        }
        picks
    }
}

/// Minimum candidate distinct-name count for scoped parallel matching. The bench
/// compares single/parallel at this boundary and larger sizes; never spawn below it.
pub const THREAD_THRESHOLD: usize = 32_768;

/// Execution policy for per-distinct-name matching only (entry scans stay linear).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Threading {
    /// Parallel at THREAD_THRESHOLD and above, with up to twelve available cores.
    #[default]
    Auto,
    /// No scoped threads (also useful for measuring the threshold).
    Single,
    /// Request parallel matching, still respecting the minimum threshold.
    Parallel,
}

fn no_boost(_: EntryId) -> f32 {
    0.0
}

/// Per-update ranking hooks. The pick ranks first overall, then class, descending
/// boost, scalar name length, path depth, uppercase name and EntryId. Nonfinite
/// boosts are treated as zero. The closure is evaluated once per matching entry.
/// Select best `limit` by partial selection, fully sort its first `ranked`, then
/// order the remaining shown entries by class and EntryId only. Thus only the
/// fully ranked prefix has complete frecency/length/depth/name ordering.
pub struct SearchHooks<'a> {
    pub filters: &'a SavedFilters,
    /// Frecency injected by the caller; may capture read-only action-log data.
    pub boost: &'a (dyn Fn(EntryId) -> f32 + Sync),
    /// Optional last-pick store. Corpus searches interpret keys as relative paths.
    pub picks: Option<&'a Picks>,
    /// Maximum shown results (default 10,000).
    pub limit: usize,
    /// Fully ranked prefix length (default 500), clamped to limit.
    pub ranked: usize,
    /// Name matching execution policy.
    pub threading: Threading,
}
impl Default for SearchHooks<'_> {
    fn default() -> Self {
        Self {
            boost: &no_boost,
            filters: SavedFilters::empty(),
            picks: None,
            limit: 10_000,
            ranked: 500,
            threading: Threading::Auto,
        }
    }
}

/// Match identity and class; get name and parent from the immutable corpus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchResult {
    /// Stable append-order entry identifier.
    pub entry: EntryId,
    /// Worst term's best class.
    pub class: MatchClass,
}

/// Work actually performed in the most recent update, for streaming diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionStats {
    /// Distinct names re-evaluated (before bitmap rejection).
    pub evaluated_names: usize,
    /// Entry metadata/path checks (ranking old matches is not counted).
    pub evaluated_entries: usize,
    /// Whether an ASCII append reused the previous monotonic candidate superset.
    pub refined: bool,
    /// Parse, distinct-name matching, and name-only metadata/path predicates.
    pub name_time: Duration,
    /// Entry metadata checks and linear ancestor propagation.
    pub entry_time: Duration,
    /// Partial selection and shown-result ranking.
    pub top_k_time: Duration,
}

/// Append-only walk/query state. Use one session per corpus/search. An unchanged
/// parsed query evaluates only names/entries beyond the watermarks; existing name
/// matches are reused for new entries with repeated names. ASCII append refinement
/// checks the previous one-edit-to-word-prefix envelope, never just previous hits. Unicode edits,
/// changed filters/paths or wildcard changes fall back to a full name pass.
/// Call off the UI thread; scoped threads are joined within update, not at shutdown.
#[derive(Default)]
pub struct Session {
    corpus: Option<u64>,
    last: Option<SearchQuery>,
    candidates: Vec<NameId>,
    classes: Vec<Option<MatchClass>>,
    folders: FolderFilter,
    entry_watermark: usize,
    matches: Vec<SearchResult>,
    matched_folders: usize,
    results: Vec<SearchResult>,
    stats: SessionStats,
}
impl Session {
    /// Parse + match + top-K for a keystroke or appended walk batch. Returned results
    /// borrow this session and remain valid until its next update. Hooks/picks can
    /// change on an unchanged query: all cached matches are ranked again.
    pub fn update(
        &mut self,
        corpus: &Corpus,
        text: &str,
        now: LocalDateTime,
        hooks: &SearchHooks<'_>,
    ) -> &[SearchResult] {
        let started = Instant::now();
        let query = SearchQuery::parse_with_filters(text, now, hooks.filters);
        if self.corpus != Some(corpus.identity) {
            *self = Self::default();
            self.corpus = Some(corpus.identity);
        }
        let same = self.last.as_ref().is_some_and(|last| {
            last.filters == query.filters
                && last.name_filter() == query.name_filter()
                && last.name_matcher().map(|m| m.terms()) == query.name_matcher().map(|m| m.terms())
        });
        let refine = !same
            && self
                .last
                .as_ref()
                .is_some_and(|last| can_refine(last, &query));
        let same_folders = self
            .last
            .as_ref()
            .is_some_and(|last| last.filters.folders == query.filters.folders);
        let old_names = self.classes.len();
        let name_start = if same { old_names } else { 0 };
        let mut candidates = if refine {
            std::mem::take(&mut self.candidates)
        } else {
            Vec::new()
        };
        if refine {
            candidates.extend((old_names..corpus.name_count()).map(|i| NameId(i as u32)));
        } else {
            candidates.extend((name_start..corpus.name_count()).map(|i| NameId(i as u32)));
        }
        let scorer = NameScorer::from_query(&query);
        let evaluated = evaluate(corpus, &scorer, &candidates, hooks.threading, Some(&query));
        if !same {
            self.classes.fill(None);
            self.candidates.clear();
        }
        self.classes.resize(corpus.name_count(), None);
        self.stats = SessionStats {
            evaluated_names: candidates.len(),
            evaluated_entries: 0,
            refined: refine,
            ..SessionStats::default()
        };
        for Candidate { name, class } in evaluated.into_iter().flatten() {
            self.classes[name.0 as usize] = class;
            self.candidates.push(name);
        }
        if !same_folders {
            self.folders = FolderFilter::new(&query.filters.folders, &corpus.ancestors);
        }
        self.folders.read_new_names(corpus, hooks.threading);
        self.stats.name_time = started.elapsed();
        let entry_started = Instant::now();
        self.folders.read_new_entries(corpus);
        let entry_start = if same {
            self.entry_watermark
        } else {
            self.matches.clear();
            self.matched_folders = 0;
            0
        };
        for (i, row) in corpus.entries.iter().enumerate().skip(entry_start) {
            self.stats.evaluated_entries += 1;
            if row.flags().is_path_only() {
                continue;
            }
            let Some(class) = self.classes[row.name.0 as usize] else {
                continue;
            };
            let modified = if query.filters.date.is_some() {
                corpus.modified(row)
            } else {
                None
            };
            if query.content_filter().is_some() && row.flags().is_dir() {
                continue;
            }
            if !query.matches_row_metadata(row.flags().is_dir(), row.size, modified) {
                continue;
            }
            if !self.folders.is_inside(row.parent()) {
                continue;
            }
            self.matches.push(SearchResult {
                entry: EntryId(i as u32),
                class,
            });
            self.matched_folders += usize::from(row.flags().is_dir());
        }
        self.entry_watermark = corpus.len();
        self.last = Some(query);
        self.stats.entry_time = entry_started.elapsed();
        let ranking_started = Instant::now();
        let picked = hooks
            .picks
            .and_then(|picks| picks.lookup(text))
            .and_then(|path| corpus.find_relative(path));
        self.results = best_matches(corpus, &self.matches, picked, hooks);
        self.stats.top_k_time = ranking_started.elapsed();
        &self.results
    }
    /// Most recent parsed query (includes resolved date presets).
    pub fn query(&self) -> Option<&SearchQuery> {
        self.last.as_ref()
    }
    /// Current shown results.
    pub fn results(&self) -> &[SearchResult] {
        &self.results
    }
    /// Most recent name/entry evaluation counters.
    pub fn stats(&self) -> SessionStats {
        self.stats
    }
    /// Matching (entries, folders) before the snapshot's top-K limit.
    pub fn match_counts(&self) -> (usize, usize) {
        (self.matches.len(), self.matched_folders)
    }
}

/// A name that matches, or one that may match when the user types on.
pub(crate) struct Candidate {
    pub name: NameId,
    pub class: Option<MatchClass>,
}

/// The candidates are in the order of `ids`, one list for every part of it.
pub(crate) fn evaluate(
    corpus: &Corpus,
    scorer: &NameScorer,
    ids: &[NameId],
    threading: Threading,
    query: Option<&SearchQuery>,
) -> Vec<Vec<Candidate>> {
    let metadata = NameMetadata::new(query);
    let evaluate_part = |ids: &[NameId], scratch: &mut ScoreScratch| {
        let mut candidates = Vec::new();
        for &name in ids {
            let view = corpus.view(name);
            let (is_candidate, class) = scorer.evaluate(view, scratch, query.is_some());
            // Last, because it has to read the name. Most names are ruled out without that.
            if is_candidate && metadata.matches(view.text()) {
                candidates.push(Candidate { name, class });
            }
        }
        candidates
    };
    let mut evaluated = Vec::new();
    evaluated.resize_with(ids.len().div_ceil(NAMES_AT_ONCE), Vec::new);
    let parts = Mutex::new(ids.chunks(NAMES_AT_ONCE).zip(&mut evaluated));
    let work = || {
        let mut scratch = ScoreScratch::default();
        while let Some((ids, candidates)) = next_part(&parts) {
            *candidates = evaluate_part(ids, &mut scratch);
        }
    };
    std::thread::scope(|scope| {
        for number in 1..thread_count(threading, ids.len()) {
            let thread = std::thread::Builder::new().name(format!("search-match-{number}"));
            // If Windows has no thread left, the others do its part.
            let _ = thread.spawn_scoped(scope, work);
        }
        work();
    });
    evaluated
}

/// Small enough that fast and slow processor cores finish at the same time.
const NAMES_AT_ONCE: usize = 4096;

fn next_part<T>(parts: &Mutex<impl Iterator<Item = T>>) -> Option<T> {
    parts.lock().unwrap_or_else(PoisonError::into_inner).next()
}

/// More threads were not faster in a corpus of a million names.
const MOST_THREADS: usize = 12;

/// This thread is one of them.
fn thread_count(threading: Threading, names: usize) -> usize {
    if threading == Threading::Single || names < THREAD_THRESHOLD {
        return 1;
    }
    std::thread::available_parallelism().map_or(1, |n| n.get().min(MOST_THREADS))
}

// Prepare the name-only filter once. Sorted ASCII extensions avoid scanning the
// complete kind extension list for every name; non-ASCII extensions retain the
// exact M7.2 scalar case comparison (including dotless i and uppercase expansion).
struct NameMetadata<'a> {
    query: Option<&'a SearchQuery>,
    allowed: Option<Vec<String>>,
}
impl<'a> NameMetadata<'a> {
    fn new(query: Option<&'a SearchQuery>) -> Self {
        let mut allowed = query.and_then(|q| {
            if let Some(kind) = q.kind_filter() {
                Some(
                    kind.extensions()
                        .iter()
                        .filter(|e| {
                            q.extensions().is_none_or(|exts| {
                                exts.iter().any(|v| crate::name::eq_ignore_case(e, v))
                            })
                        })
                        .map(|e| e.to_ascii_uppercase())
                        .collect::<Vec<_>>(),
                )
            } else {
                q.extensions()
                    .filter(|v| v.iter().all(|e| e.is_ascii()))
                    .map(|v| v.iter().map(|e| e.to_ascii_uppercase()).collect())
            }
        });
        if let Some(allowed) = &mut allowed {
            allowed.sort_unstable();
            allowed.dedup();
        }
        Self { query, allowed }
    }
    fn matches(&self, name: &str) -> bool {
        self.query
            .is_none_or(|query| self.matches_extension(query, name) && !query.is_excluded(name))
    }
    fn matches_extension(&self, query: &SearchQuery, name: &str) -> bool {
        if let Some(allowed) = &self.allowed {
            let ext = crate::filters::extension(name);
            if ext.is_ascii() {
                return allowed
                    .binary_search_by(|e| {
                        e.bytes().cmp(ext.bytes().map(|b| b.to_ascii_uppercase()))
                    })
                    .is_ok();
            }
        }
        query.matches_extension(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// To start threads takes longer than to look at a few names.
    #[test]
    fn a_few_names_need_no_other_thread() {
        for threading in [Threading::Auto, Threading::Parallel] {
            assert_eq!(thread_count(threading, 0), 1);
            assert_eq!(thread_count(threading, THREAD_THRESHOLD - 1), 1);
        }
        assert_eq!(thread_count(Threading::Single, usize::MAX), 1);
    }

    #[test]
    fn many_names_get_a_thread_for_each_core_up_to_a_limit() {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        for threading in [Threading::Auto, Threading::Parallel] {
            let threads = thread_count(threading, THREAD_THRESHOLD);
            assert_eq!(threads, cores.min(MOST_THREADS));
        }
    }

    #[test]
    fn path_only_ancestors_resolve_folder_filters_without_matching_or_counting() {
        use crate::{AppendEntry, EntryFlags};
        let now = LocalDateTime::midnight(2026, 7, 15).unwrap();
        let mut corpus = Corpus::default();
        let mut drive = AppendEntry::new("C:", None);
        drive.flags = EntryFlags(EntryFlags::DIRECTORY.0 | EntryFlags::PATH_ONLY.0);
        let mut work = AppendEntry::new("work", Some(EntryId(0)));
        work.flags = EntryFlags(EntryFlags::DIRECTORY.0 | EntryFlags::PATH_ONLY.0);
        let mut indexed = AppendEntry::new("alpha", Some(EntryId(1)));
        indexed.flags = EntryFlags::DIRECTORY;
        let file = AppendEntry::new("campus.txt", Some(EntryId(2)));
        corpus
            .append_batch([drive, work, indexed, file])
            .expect("valid ancestor chain");

        let mut session = Session::default();
        let hooks = SearchHooks::default();

        session.update(&corpus, "c", now, &hooks);
        assert_eq!(session.match_counts(), (1, 0));
        assert_eq!(session.results().len(), 1);
        assert_eq!(session.results()[0].entry, EntryId(3));

        session.update(&corpus, "work", now, &hooks);
        assert_eq!(session.match_counts(), (0, 0));
        assert!(session.results().is_empty());

        session.update(&corpus, r"C:\work\ campus", now, &hooks);
        assert_eq!(session.match_counts(), (1, 0));
        assert_eq!(session.results()[0].entry, EntryId(3));
        assert_eq!(
            corpus.find_relative(r"C:\work\alpha\campus.txt"),
            Some(EntryId(3))
        );
    }
}

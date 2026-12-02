use crate::{
    scoring::{can_refine, same_constraints, ScoreScratch},
    Corpus, EntryId, LocalDateTime, MatchClass, NameId, NameScorer, SearchQuery,
};
use std::{
    cmp::Ordering,
    collections::VecDeque,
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
    /// Parallel at THREAD_THRESHOLD and above, with up to eight available cores.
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
    path_names: Vec<Vec<bool>>,
    path_progress: Vec<usize>,
    path_folder_watermark: usize,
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
        let query = SearchQuery::parse(text, now);
        if self.corpus != Some(corpus.identity) {
            *self = Self::default();
            self.corpus = Some(corpus.identity);
        }
        let same = self.last.as_ref().is_some_and(|last| {
            same_constraints(last, &query)
                && last.name_filter() == query.name_filter()
                && last.name_matcher().map(|m| m.terms()) == query.name_matcher().map(|m| m.terms())
        });
        let refine = !same
            && self
                .last
                .as_ref()
                .is_some_and(|last| can_refine(last, &query));
        let same_paths = self
            .last
            .as_ref()
            .is_some_and(|last| last.path_terms() == query.path_terms());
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
        for (id, (candidate, class)) in candidates.into_iter().zip(evaluated) {
            self.classes[id.0 as usize] = class;
            if candidate {
                self.candidates.push(id);
            }
        }
        if !same_paths {
            self.path_names.clear();
            self.path_progress.clear();
        }
        let path_start = if same_paths {
            self.path_folder_watermark
        } else {
            0
        };
        self.path_names
            .resize_with(query.path_terms().len(), Vec::new);
        for (term, values) in query.path_terms().iter().zip(&mut self.path_names) {
            let scorer = NameScorer::new(term);
            let ids = &corpus.folder_names[path_start..];
            values.resize(corpus.name_count(), false);
            for (&id, (_, class)) in
                ids.iter()
                    .zip(evaluate(corpus, &scorer, ids, hooks.threading, None))
            {
                values[id.0 as usize] = class.is_some();
            }
        }
        self.path_folder_watermark = corpus.folder_names.len();
        self.stats.name_time = started.elapsed();
        let entry_started = Instant::now();
        // Parent-before-child invariant makes ordered, distinct-ancestor matching
        // one linear propagation pass, with no per-result ancestor traversal.
        if !query.path_terms().is_empty() {
            for i in self.path_progress.len()..corpus.len() {
                let row = &corpus.entries[i];
                let before = row.parent().map_or(0, |p| self.path_progress[p.0 as usize]);
                let after = if row.flags().is_dir()
                    && before < self.path_names.len()
                    && self.path_names[before][row.name.0 as usize]
                {
                    before + 1
                } else {
                    before
                };
                self.path_progress.push(after);
            }
        }
        let entry_start = if same {
            self.entry_watermark
        } else {
            self.matches.clear();
            self.matched_folders = 0;
            0
        };
        for (i, row) in corpus.entries.iter().enumerate().skip(entry_start) {
            self.stats.evaluated_entries += 1;
            let Some(class) = self.classes[row.name.0 as usize] else {
                continue;
            };
            let modified = if query.date_filter().is_some() {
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
            if !query.path_terms().is_empty()
                && row.parent().map_or(0, |p| self.path_progress[p.0 as usize])
                    != query.path_terms().len()
            {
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
        self.results = top_k(corpus, &self.matches, text, hooks);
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

fn evaluate(
    corpus: &Corpus,
    scorer: &NameScorer,
    ids: &[NameId],
    threading: Threading,
    query: Option<&SearchQuery>,
) -> Vec<(bool, Option<MatchClass>)> {
    let metadata = NameMetadata::new(query);
    let mut output = vec![(false, None); ids.len()];
    let workers = if threading != Threading::Single && ids.len() >= THREAD_THRESHOLD {
        std::thread::available_parallelism().map_or(1, |n| n.get().min(8))
    } else {
        1
    };
    let run = |ids: &[NameId], out: &mut [(bool, Option<MatchClass>)]| {
        let mut scratch = ScoreScratch::default();
        for (&id, slot) in ids.iter().zip(out) {
            let name = corpus.view(id);
            *slot = if !metadata.matches(name.text) {
                (false, None)
            } else {
                scorer.evaluate(name, &mut scratch, query.is_some())
            };
        }
    };
    if workers <= 1 {
        run(ids, &mut output);
    } else {
        let chunk = ids.len().div_ceil(workers);
        std::thread::scope(|scope| {
            let handles: Vec<_> = ids
                .chunks(chunk)
                .enumerate()
                .map(|(i, ids)| {
                    let handle = std::thread::Builder::new()
                        .name(format!("search-match-{i}"))
                        .spawn_scoped(scope, move || {
                            let mut out = vec![(false, None); ids.len()];
                            run(ids, &mut out);
                            out
                        });
                    (ids, handle)
                })
                .collect();
            for ((ids, handle), out) in handles.into_iter().zip(output.chunks_mut(chunk)) {
                match handle {
                    Ok(handle) => match handle.join() {
                        Ok(values) => out.copy_from_slice(&values),
                        Err(error) => std::panic::resume_unwind(error),
                    },
                    Err(_) => run(ids, out),
                }
            }
        });
    }
    output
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
        let Some(q) = self.query else {
            return true;
        };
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
        q.matches_name_metadata(name)
    }
}

struct Ranked {
    result: SearchResult,
    boost: f32,
    picked: bool,
    name: NameId,
    length: usize,
    depth: u32,
}
fn top_k(
    corpus: &Corpus,
    matches: &[SearchResult],
    text: &str,
    hooks: &SearchHooks<'_>,
) -> Vec<SearchResult> {
    if hooks.limit == 0 {
        return Vec::new();
    }
    let pick = hooks
        .picks
        .and_then(|p| p.lookup(text))
        .and_then(|p| corpus.find_relative(p));
    let mut rows: Vec<_> = matches
        .iter()
        .map(|&result| {
            let boost = (hooks.boost)(result.entry);
            let name = corpus.entries[result.entry.0 as usize].name;
            Ranked {
                result,
                boost: if boost.is_finite() { boost } else { 0.0 },
                picked: pick == Some(result.entry),
                name,
                length: corpus.name_length(name),
                depth: corpus.depth(result.entry),
            }
        })
        .collect();
    let compare = |a: &Ranked, b: &Ranked| -> Ordering {
        b.picked
            .cmp(&a.picked)
            .then_with(|| a.result.class.cmp(&b.result.class))
            .then_with(|| b.boost.total_cmp(&a.boost))
            .then_with(|| a.length.cmp(&b.length))
            .then_with(|| a.depth.cmp(&b.depth))
            .then_with(|| corpus.compare_names(a.name, b.name))
            .then_with(|| a.result.entry.cmp(&b.result.entry))
    };
    let limit = hooks.limit.min(rows.len());
    if limit < rows.len() {
        rows.select_nth_unstable_by(limit, &compare);
        rows.truncate(limit);
    }
    let ranked = hooks.ranked.min(limit);
    if ranked < limit {
        rows.select_nth_unstable_by(ranked, &compare);
    }
    rows[..ranked].sort_unstable_by(compare);
    rows[ranked..].sort_unstable_by_key(|r| (r.result.class, r.result.entry));
    // With ranked=0 the pick still has the specified first-overall priority.
    if ranked == 0 {
        if let Some(index) = rows.iter().position(|r| r.picked) {
            rows[..=index].rotate_right(1);
        }
    }
    rows.into_iter().map(|r| r.result).collect()
}

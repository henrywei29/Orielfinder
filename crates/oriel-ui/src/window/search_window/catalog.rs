//! Progressive `IndexSnapshot -> Corpus` builder, query evaluator, and first-row stabilizer.

use super::{
    boosts::{BoostTable, BoostTrie},
    rows::{row_from_corpus, Row},
    SEARCH_RESULT_LIMIT,
};
use crate::window::search::worker::entry_flags;
use oriel_fs::index::{IndexSnapshot, Subtree};
use oriel_search::{
    tokenize, AppendEntry, Corpus, EntryId, LocalDateTime, MatchClass, Picks, SearchHooks,
    SearchQuery, SearchResult, Session,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CatalogKey {
    pub content_version: u64,
    pub show_hidden: bool,
}

/// Stability tier of an already-published first row while the corpus is still streaming.
/// Ordered from weakest to strongest so `new_tier > old_tier` means strictly stronger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum SteadyTier {
    Prefix,
    Exact,
    Picked,
}

impl SteadyTier {
    pub(super) fn of(result: SearchResult, picked_entry: Option<EntryId>) -> Option<Self> {
        if picked_entry == Some(result.entry) {
            Some(Self::Picked)
        } else {
            match result.class {
                MatchClass::Exact => Some(Self::Exact),
                MatchClass::Prefix => Some(Self::Prefix),
                _ => None,
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stabilization {
    pub pinned: Option<SearchResult>,
    pub first_is_settled: bool,
}

/// Pure streaming first-row stabilizer:
/// - Once `complete` is true, canonical ranking order is kept untouched and `first_is_settled` is true.
/// - While incomplete, an already-published steady first row (`Picked`, `Exact`, or `Prefix`) stays
///   at index 0 unless replaced by a strictly stronger tier (`Picked` > `Exact` > `Prefix`).
///   Better-ranked entries of the same tier sit immediately behind the pinned first row.
pub(super) fn stabilize_first_row(
    ranked: &mut Vec<SearchResult>,
    limit: usize,
    complete: bool,
    previous_pinned: Option<SearchResult>,
    picked_entry: Option<EntryId>,
) -> Stabilization {
    if complete {
        return Stabilization {
            pinned: None,
            first_is_settled: true,
        };
    }
    let Some(&candidate) = ranked.first() else {
        return Stabilization {
            pinned: None,
            first_is_settled: false,
        };
    };
    let candidate_tier = SteadyTier::of(candidate, picked_entry);
    let candidate_decision = Stabilization {
        pinned: candidate_tier.map(|_| candidate),
        first_is_settled: candidate_tier.is_some(),
    };

    let Some(prev) = previous_pinned else {
        return candidate_decision;
    };
    let Some(prev_tier) = SteadyTier::of(prev, picked_entry) else {
        return candidate_decision;
    };
    if candidate_tier.is_some_and(|new_tier| new_tier > prev_tier) {
        return candidate_decision;
    }

    keep_at_front(ranked, prev, limit);
    Stabilization {
        pinned: Some(prev),
        first_is_settled: true,
    }
}

fn keep_at_front(ranked: &mut Vec<SearchResult>, pinned: SearchResult, limit: usize) {
    if let Some(pos) = ranked.iter().position(|r| r.entry == pinned.entry) {
        if pos > 0 {
            ranked[..=pos].rotate_right(1);
        }
    } else if limit > 0 {
        ranked.insert(0, pinned);
        ranked.truncate(limit);
    }
}

/// Pane search answers `content:...` through Windows Search. The search window only knows names,
/// so it answers with nothing: ignoring the filter would list the whole index instead.
pub(super) fn is_content_query(text: &str, parsed: &SearchQuery) -> bool {
    parsed.content_filter().is_some()
        || tokenize(text).into_iter().any(|token| {
            token
                .get(..8)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("content:"))
        })
}

pub(super) struct QueryEvaluation {
    pub rows: Vec<Row>,
    pub total_matches: usize,
    pub pinned: Option<SearchResult>,
    pub first_is_settled: bool,
}

struct ActiveBuild {
    snapshot: Arc<IndexSnapshot>,
    cursor: Subtree,
}

pub(super) struct Catalog {
    key: CatalogKey,
    started_at: Instant,
    corpus: Corpus,
    attributes: Vec<u32>,
    boosts: BoostTable,
    session: Session,
    build: Option<ActiveBuild>,
}

impl Catalog {
    pub(super) fn new(
        snapshot: Arc<IndexSnapshot>,
        show_hidden: bool,
        boost_trie: BoostTrie,
        started_at: Instant,
    ) -> Self {
        let key = CatalogKey {
            content_version: snapshot.content_version(),
            show_hidden,
        };
        let cursor = snapshot.everything(show_hidden);
        Self {
            key,
            started_at,
            corpus: Corpus::default(),
            attributes: Vec::new(),
            boosts: BoostTable::new(boost_trie),
            session: Session::default(),
            build: Some(ActiveBuild { snapshot, cursor }),
        }
    }

    pub(super) fn key(&self) -> CatalogKey {
        self.key
    }

    pub(super) fn is_complete(&self) -> bool {
        self.build.is_none()
    }

    pub(super) fn entry_count(&self) -> usize {
        self.corpus.len()
    }

    pub(super) fn corpus_heap_bytes(&self) -> usize {
        self.corpus.heap_bytes()
    }

    pub(super) fn build_elapsed_ms(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.started_at).as_secs_f64() * 1000.0
    }

    pub(super) fn recompute_boosts(&mut self, boost_trie: BoostTrie) {
        self.boosts.recompute(boost_trie, &self.corpus);
    }

    /// Ingest batches from `IndexSnapshot::everything` until `budget` elapses or the cursor finishes.
    /// Drops `Arc<IndexSnapshot>` immediately upon completion so `IndexService` can evict when idle.
    pub(super) fn ingest_slice(&mut self, budget: Duration, clock: &dyn Fn() -> Instant) -> bool {
        let Some(mut build) = self.build.take() else {
            return false;
        };
        let slice_started = clock();
        loop {
            match build.cursor.next_batch(&build.snapshot) {
                Some(batch) => {
                    self.append_walk_batch(batch);
                    if clock().saturating_duration_since(slice_started) >= budget {
                        self.build = Some(build);
                        return true;
                    }
                }
                None => {
                    // Leaving `self.build` as `None` drops `Arc<IndexSnapshot>`.
                    return true;
                }
            }
        }
    }

    fn append_walk_batch(&mut self, batch: Vec<oriel_fs::search::WalkEntry>) {
        if batch.is_empty() {
            return;
        }
        self.attributes.reserve(batch.len());
        let mut entries = Vec::with_capacity(batch.len());
        for row in batch {
            debug_assert_eq!(row.id, self.corpus.len() + entries.len());
            let parent = row.parent.map(|p| EntryId(p as u32));
            self.attributes.push(row.attributes);
            let mut entry = AppendEntry::new(row.name, parent);
            entry.flags = entry_flags(row.attributes);
            entry.size = row.size;
            entry.modified = row.modified;
            entries.push(entry);
        }
        let _ = self.corpus.append_batch(entries);
        self.boosts.extend_to(&self.corpus);
    }

    /// Run `text` against the current corpus. Returns `None` when `superseded()` becomes true
    /// mid-evaluation so stale keystrokes skip row materialization and highlight range work.
    pub(super) fn evaluate(
        &mut self,
        text: &str,
        now: LocalDateTime,
        picks: &Picks,
        previous_pinned: Option<SearchResult>,
        superseded: impl Fn() -> bool,
    ) -> Option<QueryEvaluation> {
        let parsed = SearchQuery::parse(text, now);
        if is_content_query(text, &parsed) {
            return Some(QueryEvaluation {
                rows: Vec::new(),
                total_matches: 0,
                pinned: None,
                first_is_settled: true,
            });
        }

        let boosts = &self.boosts;
        let hooks = SearchHooks {
            boost: &|id| boosts.get(id),
            picks: Some(picks),
            limit: SEARCH_RESULT_LIMIT,
            ranked: SEARCH_RESULT_LIMIT,
            ..SearchHooks::default()
        };
        self.session.update(&self.corpus, text, now, &hooks);
        if superseded() {
            return None;
        }

        let (total_matches, _) = self.session.match_counts();
        let mut ranked = self.session.results().to_vec();
        let picked_entry = picks
            .lookup(text)
            .and_then(|picked_path| self.corpus.find_relative(picked_path));
        let stabilization = stabilize_first_row(
            &mut ranked,
            SEARCH_RESULT_LIMIT,
            self.is_complete(),
            previous_pinned,
            picked_entry,
        );

        let mut rows = Vec::with_capacity(ranked.len());
        for result in ranked {
            let attrs = self
                .attributes
                .get(result.entry.0 as usize)
                .copied()
                .unwrap_or(0);
            if let Some(row) = row_from_corpus(&self.corpus, result.entry, attrs, &parsed) {
                rows.push(row);
            }
        }
        if superseded() {
            return None;
        }

        Some(QueryEvaluation {
            rows,
            total_matches,
            pinned: stabilization.pinned,
            first_is_settled: stabilization.first_is_settled,
        })
    }
}

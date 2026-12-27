//! Progressive `IndexSnapshot -> Corpus` builder and query evaluator.

use super::{
    boosts::{BoostTable, BoostTrie},
    engine::Wanted,
    found::Found,
    rows::row_from_corpus,
    system_items::is_setup_or_removal,
    SEARCH_RESULT_LIMIT,
};
use crate::window::search::worker::entry_flags;
use oriel_fs::index::{IndexSnapshot, Subtree};
use oriel_search::{
    AppendEntry, Corpus, EntryId, LocalDateTime, MatchClass, Picks, SavedFilters, SearchHooks,
    SearchQuery, SearchResult, Session, Standing,
};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CatalogKey {
    pub content_version: u64,
    pub show_hidden: bool,
}

/// The integer part of the search window's tie-breaker. Higher comes first.
#[derive(Clone, Copy)]
enum FileTier {
    DocumentOrComponent,
    Ordinary,
    Launchable,
}

impl FileTier {
    fn of(name: &str, is_dir: bool) -> Self {
        let Some((stem, extension)) = name.rsplit_once('.') else {
            return Self::Ordinary;
        };
        if is_dir || stem.is_empty() {
            return Self::Ordinary;
        }
        // Most extensions are already lowercase, even in a large index.
        let lowercase;
        let extension = if extension.bytes().any(|byte| byte.is_ascii_uppercase()) {
            lowercase = extension.to_ascii_lowercase();
            lowercase.as_str()
        } else {
            extension
        };
        match extension {
            "exe" | "lnk" | "bat" | "cmd" | "msi" | "appref-ms" => {
                if is_setup_or_removal(stem) {
                    Self::Ordinary
                } else {
                    Self::Launchable
                }
            }
            "ppt" | "pptx" | "pptm" | "pps" | "ppsx" | "xls" | "xlsx" | "xlsm" | "xlsb" | "csv"
            | "doc" | "docx" | "docm" | "dll" | "pdb" | "sys" | "lib" | "obj" => {
                Self::DocumentOrComponent
            }
            _ => Self::Ordinary,
        }
    }
}

/// Only strip a trailing architecture marker, never arbitrary product digits.
fn stem_without_bitness(file_name: &str) -> Option<&str> {
    let (stem, _) = file_name.rsplit_once('.')?;
    if stem.eq_ignore_ascii_case("base64") {
        return None;
    }
    for suffix in ["win64", "win32", "x64", "x86", "64", "32"] {
        let Some(start) = stem.len().checked_sub(suffix.len()) else {
            continue;
        };
        if stem
            .get(start..)
            .is_some_and(|s| s.eq_ignore_ascii_case(suffix))
        {
            let name = stem[..start].trim_end_matches(['-', '_', ' ']);
            return (!name.is_empty() && !is_setup_or_removal(name)).then_some(name);
        }
    }
    None
}

#[test]
fn bitness_must_leave_a_nonempty_application_name() {
    for name in [
        "64.exe",
        "32.exe",
        "x64.exe",
        "_x86.exe",
        "-win64.exe",
        "base64.exe",
    ] {
        assert_eq!(stem_without_bitness(name), None, "{name}");
    }
    assert_eq!(stem_without_bitness("录屏-x64.exe"), Some("录屏"));
}

fn use_file_tiers(wanted: Wanted, query: &SearchQuery, text: &str) -> bool {
    // A bare .xlsx or a prefix like ppt: can still be a name to the parser.
    wanted == Wanted::Everything
        && query.is_plain_name()
        && !text
            .split_whitespace()
            .any(|word| word.starts_with('.') || word.contains([':', '：']))
}

#[derive(Default)]
pub(super) struct RankedFiles {
    /// The best ones, in order, and where each belongs among those of other indexes.
    pub files: Vec<(Standing, Found)>,
    pub total_matches: usize,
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
    mixed_boosts: Vec<f32>,
    launchers_by_stem: HashMap<String, Vec<EntryId>>,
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
            mixed_boosts: Vec::new(),
            launchers_by_stem: HashMap::new(),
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
        self.refresh_mixed_boosts(0);
    }

    // SearchHooks compares one number after pick and match class. The integer part
    // keeps the tier. Only the fraction changes when recent items (0..=1) change.
    fn refresh_mixed_boosts(&mut self, start: usize) {
        for (index, value) in self.mixed_boosts.iter_mut().enumerate().skip(start) {
            let recent = self.boosts.get(EntryId(index as u32));
            *value = value.trunc() + recent / 2.0;
        }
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
        let start = self.mixed_boosts.len();
        self.mixed_boosts.reserve(batch.len());
        let mut entries = Vec::with_capacity(batch.len());
        for row in batch {
            debug_assert_eq!(row.id, self.corpus.len() + entries.len());
            let parent = row.parent.map(|p| EntryId(p as u32));
            self.attributes.push(row.attributes);
            let flags = entry_flags(row.attributes);
            let tier = FileTier::of(row.name.as_str(), flags.is_dir());
            if matches!(tier, FileTier::Launchable) {
                if let Some(name) = stem_without_bitness(row.name.as_str()) {
                    self.launchers_by_stem
                        .entry(name.to_uppercase())
                        .or_default()
                        .push(EntryId(row.id as u32));
                }
            }
            self.mixed_boosts.push(f32::from(tier as u8));
            let mut entry = AppendEntry::new(row.name, parent);
            entry.flags = flags;
            entry.size = row.size;
            entry.modified = row.modified;
            entries.push(entry);
        }
        let _ = self.corpus.append_batch(entries);
        self.boosts.extend_to(&self.corpus);
        self.refresh_mixed_boosts(start);
    }

    /// Run `text` against the current corpus. Returns `None` when `superseded()` becomes true
    /// mid-evaluation so stale keystrokes skip row materialization and highlight range work.
    pub(super) fn evaluate(
        &mut self,
        text: &str,
        now: LocalDateTime,
        picks: &Picks,
        filters: &SavedFilters,
        wanted: Wanted,
        superseded: impl Fn() -> bool,
    ) -> Option<RankedFiles> {
        let parsed = SearchQuery::parse_with_filters(text, now, filters);
        if parsed.is_content_query() {
            return Some(RankedFiles::default());
        }

        let use_tiers = use_file_tiers(wanted, &parsed, text);
        // These entries already match by prefix and count towards total_matches.
        // Keep them independently so even a full page of exact names cannot evict them.
        let launchers = if use_tiers && !self.launchers_by_stem.is_empty() {
            self.launchers_by_stem.get(&text.trim().to_uppercase())
        } else {
            None
        };
        let mixed = |id: EntryId| self.mixed_boosts[id.0 as usize];
        let recent = |id| self.boosts.get(id);
        let hooks = SearchHooks {
            filters,
            boost: if use_tiers { &mixed } else { &recent },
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
        let picked_entry = picks
            .lookup(text)
            .and_then(|picked_path| self.corpus.find_relative(picked_path));
        let ranked = self.session.results();
        let mut files = Vec::with_capacity(ranked.len());
        let ordinary = ranked.iter().copied().filter(|result| {
            !launchers.is_some_and(|ids| ids.binary_search(&result.entry).is_ok())
        });
        let exact = launchers.into_iter().flatten().map(|&entry| SearchResult {
            entry,
            class: MatchClass::Exact,
        });
        for result in ordinary.chain(exact) {
            let attrs = self
                .attributes
                .get(result.entry.0 as usize)
                .copied()
                .unwrap_or(0);
            if let Some(row) = row_from_corpus(&self.corpus, result.entry, attrs, &parsed) {
                let is_picked = picked_entry == Some(result.entry);
                let found = Found {
                    row,
                    class: result.class,
                    is_picked,
                    program: None,
                };
                let standing =
                    Standing::new(&self.corpus, result, is_picked, (hooks.boost)(result.entry));
                files.push((standing, found));
            }
        }
        if launchers.is_some() {
            files.sort_by(|(a, _), (b, _)| a.cmp(b));
            files.truncate(SEARCH_RESULT_LIMIT);
        }
        (!superseded()).then_some(RankedFiles {
            files,
            total_matches,
        })
    }
}

//! The best matches in their order. `SearchHooks` says what decides.

use crate::{Corpus, EntryId, MatchClass, NameId, SearchHooks, SearchResult};
use std::cmp::Ordering;

/// What decides, except for the name. The smallest is the best.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    /// From the most important to the least: pick, class and boost.
    before_place: u64,
    /// The length of the name, then the depth.
    place: u64,
}

/// Where a match belongs among the matches of other corpora: the smallest is the best. Mixed by
/// it, they come in the order that a single corpus would give them.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Standing {
    rank: Rank,
    /// In upper case, because that is how names are compared.
    name: String,
}

impl Standing {
    pub fn new(corpus: &Corpus, result: SearchResult, is_picked: bool, boost: f32) -> Self {
        let name = corpus.entries[result.entry.0 as usize].name;
        let text = corpus.name_text(name).unwrap_or_default();
        Self {
            rank: Rank {
                before_place: before_place(is_picked, result.class, boost),
                place: place(corpus, result.entry, name),
            },
            name: text.chars().flat_map(char::to_uppercase).collect(),
        }
    }
}

fn before_place(is_picked: bool, class: MatchClass, boost: f32) -> u64 {
    let boost = if boost.is_finite() { boost } else { 0.0 };
    (u64::from(!is_picked) << 40) | ((class as u64) << 32) | u64::from(descending(boost))
}

/// The larger the value, the smaller the number: the opposite of `f32::total_cmp`.
fn descending(value: f32) -> u32 {
    const SIGN: u32 = 1 << 31;
    let bits = value.to_bits();
    if bits & SIGN != 0 {
        bits
    } else {
        !(bits | SIGN)
    }
}

fn place(corpus: &Corpus, entry: EntryId, name: NameId) -> u64 {
    // The positions in the text of a corpus are u32, so no name is longer.
    let length = corpus.name_length(name) as u64;
    (length << 32) | u64::from(corpus.depth(entry))
}

#[derive(Clone, Copy)]
struct Row {
    rank: Rank,
    name: NameId,
    result: SearchResult,
}

/// For rows of the same rank.
fn compare_names(corpus: &Corpus, a: &Row, b: &Row) -> Ordering {
    corpus
        .compare_names(a.name, b.name)
        .then_with(|| a.result.entry.cmp(&b.result.entry))
}

fn compare(corpus: &Corpus, a: &Row, b: &Row) -> Ordering {
    a.rank
        .cmp(&b.rank)
        .then_with(|| compare_names(corpus, a, b))
}

/// Moves the best rows to the front, in any order but with the worst of them at the end.
/// Names are slow to compare, so only those that tie for the last places are.
fn put_best_first(corpus: &Corpus, rows: &mut [Row], count: usize) {
    if count == 0 || count >= rows.len() {
        return;
    }
    rows.sort_unstable_by_key(|row| row.rank);
    let last = rows[count - 1].rank;
    let tie_start = rows.partition_point(|row| row.rank < last);
    let tie_end = rows.partition_point(|row| row.rank <= last);
    rows[tie_start..tie_end]
        .select_nth_unstable_by(count - 1 - tie_start, |a, b| compare_names(corpus, a, b));
}

/// Never holds many more rows than wanted. Most matches are worse than all of them, and to
/// see that takes one or two comparisons of numbers.
struct Best<'a> {
    corpus: &'a Corpus,
    wanted: usize,
    rows: Vec<Row>,
    /// The worst row that is still wanted, as soon as there are enough.
    last: Option<Row>,
}

impl<'a> Best<'a> {
    fn new(corpus: &'a Corpus, wanted: usize) -> Self {
        Self {
            corpus,
            wanted,
            rows: Vec::new(),
            last: None,
        }
    }

    fn add(&mut self, result: SearchResult, before_place: u64) {
        let is_worse = |last: Row| before_place > last.rank.before_place;
        if self.last.is_some_and(is_worse) {
            return;
        }
        let name = self.corpus.entries[result.entry.0 as usize].name;
        let place = place(self.corpus, result.entry, name);
        let row = Row {
            rank: Rank {
                before_place,
                place,
            },
            name,
            result,
        };
        let is_worse = |last: Row| compare(self.corpus, &row, &last).is_gt();
        if self.last.is_some_and(is_worse) {
            return;
        }
        self.rows.push(row);
        if self.rows.len() == self.wanted.saturating_mul(2) {
            self.drop_the_rest();
        }
    }

    fn drop_the_rest(&mut self) {
        if self.rows.len() > self.wanted {
            put_best_first(self.corpus, &mut self.rows, self.wanted);
            self.rows.truncate(self.wanted);
            self.last = self.rows.last().copied();
        }
    }

    fn into_rows(mut self) -> Vec<Row> {
        self.drop_the_rest();
        self.rows
    }
}

pub(crate) fn best_matches(
    corpus: &Corpus,
    matches: &[SearchResult],
    picked: Option<EntryId>,
    hooks: &SearchHooks<'_>,
) -> Vec<SearchResult> {
    if hooks.limit == 0 {
        return Vec::new();
    }
    let mut best = Best::new(corpus, hooks.limit);
    for &result in matches {
        let is_picked = picked == Some(result.entry);
        let boost = (hooks.boost)(result.entry);
        best.add(result, before_place(is_picked, result.class, boost));
    }
    let mut rows = best.into_rows();
    let ranked = hooks.ranked.min(rows.len());
    put_best_first(corpus, &mut rows, ranked);
    rows[..ranked].sort_unstable_by(|a, b| compare(corpus, a, b));
    rows[ranked..].sort_unstable_by_key(|row| (row.result.class, row.result.entry));
    // With ranked=0 the pick still has the specified first-overall priority.
    if ranked == 0 {
        if let Some(index) = rows.iter().position(|row| picked == Some(row.result.entry)) {
            rows[..=index].rotate_right(1);
        }
    }
    rows.into_iter().map(|row| row.result).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppendEntry, EntryFlags};
    use MatchClass::{Exact, Prefix, Substring, Tolerant, WordStart};

    struct Random(u64);

    impl Random {
        fn below(&mut self, end: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % end as u64) as usize
        }

        fn one_of<T: Copy>(&mut self, values: &[T]) -> T {
            values[self.below(values.len())]
        }
    }

    struct Search {
        corpus: Corpus,
        matches: Vec<SearchResult>,
        boosts: Vec<f32>,
    }

    impl Search {
        /// Many entries are equal except for one of the things that decide.
        fn random(random: &mut Random, entries: usize) -> Self {
            const NAMES: [&str; 9] = [
                "report",
                "Report",
                "REPORT",
                "reporu",
                "\u{62a5}\u{544a}",
                "\u{e9}t\u{e9}",
                "\u{c9}T\u{c9}",
                "a",
                "a longer name",
            ];
            const BOOSTS: [f32; 8] = [0.0, -0.0, 0.0, 1.5, 7.25, -3.0, f32::NAN, f32::INFINITY];
            const CLASSES: [MatchClass; 5] = [Exact, Prefix, WordStart, Substring, Tolerant];
            let mut search = Self {
                corpus: Corpus::default(),
                matches: Vec::new(),
                boosts: Vec::new(),
            };
            for index in 0..entries {
                let parent =
                    (index > 0 && random.below(4) > 0).then(|| EntryId(random.below(index) as u32));
                let mut entry = AppendEntry::new(random.one_of(&NAMES), parent);
                entry.flags = EntryFlags::DIRECTORY;
                let ids = search.corpus.append_batch([entry]).unwrap();
                search.boosts.push(random.one_of(&BOOSTS));
                if random.below(5) > 0 {
                    search.matches.push(SearchResult {
                        entry: ids[0],
                        class: random.one_of(&CLASSES),
                    });
                }
            }
            search
        }

        fn best(&self, picked: Option<EntryId>, limit: usize, ranked: usize) -> Vec<SearchResult> {
            let hooks = SearchHooks {
                boost: &|entry| self.boosts[entry.0 as usize],
                limit,
                ranked,
                ..SearchHooks::default()
            };
            best_matches(&self.corpus, &self.matches, picked, &hooks)
        }

        /// The same, but slow and simple: it puts all matches in order.
        fn expected(
            &self,
            picked: Option<EntryId>,
            limit: usize,
            ranked: usize,
        ) -> Vec<SearchResult> {
            let mut all = self.matches.clone();
            all.sort_by(|a, b| self.compare(picked, a, b));
            all.truncate(limit);
            let ranked = ranked.min(all.len());
            all[ranked..].sort_by_key(|result| (result.class, result.entry));
            let place = all.iter().position(|r| picked == Some(r.entry));
            if let (0, Some(place)) = (ranked, place) {
                let pick = all.remove(place);
                all.insert(0, pick);
            }
            all
        }

        fn compare(&self, picked: Option<EntryId>, a: &SearchResult, b: &SearchResult) -> Ordering {
            self.compare_contents(picked, a, b)
                .then_with(|| a.entry.cmp(&b.entry))
        }

        /// Everything that decides, except for the place in the corpus.
        fn compare_contents(
            &self,
            picked: Option<EntryId>,
            a: &SearchResult,
            b: &SearchResult,
        ) -> Ordering {
            let boost = |result: &SearchResult| {
                let boost = self.boosts[result.entry.0 as usize];
                if boost.is_finite() {
                    boost
                } else {
                    0.0
                }
            };
            let (is_a, is_b) = (picked == Some(a.entry), picked == Some(b.entry));
            let name = |result: &SearchResult| {
                let id = self.corpus.entry(result.entry).unwrap().name;
                self.corpus.name_text(id).unwrap()
            };
            let length = |result| name(result).chars().count();
            let depth = |result: &SearchResult| {
                let path = self.corpus.entry_path(result.entry, '/');
                path.matches('/').count()
            };
            let uppercase = |result| name(result).to_uppercase();
            is_b.cmp(&is_a)
                .then_with(|| a.class.cmp(&b.class))
                .then_with(|| boost(b).total_cmp(&boost(a)))
                .then_with(|| length(a).cmp(&length(b)))
                .then_with(|| depth(a).cmp(&depth(b)))
                .then_with(|| uppercase(a).cmp(&uppercase(b)))
        }
    }

    #[test]
    fn the_best_are_the_first_of_all_in_order() {
        let mut random = Random(20_261_225);
        for entries in [0, 1, 2, 7, 40, 300] {
            for _ in 0..12 {
                let search = Search::random(&mut random, entries);
                for limit in [0, 1, 2, 5, 39, 1000, usize::MAX] {
                    for ranked in [0, 1, 4, limit] {
                        let one = EntryId(random.below(entries.max(1)) as u32);
                        for picked in [None, Some(one)] {
                            assert_eq!(
                                search.best(picked, limit, ranked),
                                search.expected(picked, limit, ranked),
                                "{entries} entries, limit {limit}, ranked {ranked}, {picked:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn matches_of_different_corpora_compare_like_those_of_one() {
        let search = Search::random(&mut Random(17), 80);
        let picked = Some(search.matches[0].entry);
        let standing = |result: &SearchResult| {
            // The corpus of the other index has nothing in common with this one.
            let boost = search.boosts[result.entry.0 as usize];
            Standing::new(&search.corpus, *result, picked == Some(result.entry), boost)
        };
        for a in &search.matches {
            for b in &search.matches {
                let expected = search.compare_contents(picked, a, b);
                assert_eq!(standing(a).cmp(&standing(b)), expected, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn a_larger_boost_has_a_smaller_number() {
        let from_large_to_small = [f32::MAX, 7.0, 1.0, f32::MIN_POSITIVE, 0.0, -0.0, -1.0, -7.0];
        for pair in from_large_to_small.windows(2) {
            assert!(descending(pair[0]) < descending(pair[1]), "{pair:?}");
        }
    }

    /// Otherwise a search in a million files needs room for all matches again.
    #[test]
    fn not_all_matches_are_kept() {
        let search = Search::random(&mut Random(7), 3000);
        let mut best = Best::new(&search.corpus, 10);
        for &result in &search.matches {
            best.add(result, before_place(false, result.class, 0.0));
            assert!(best.rows.len() < 20);
        }
    }
}

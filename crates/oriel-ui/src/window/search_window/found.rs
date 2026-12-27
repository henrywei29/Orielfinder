//! Puts the results from the index, the programs and the settings into one list.

use super::{rows::Row, SEARCH_RESULT_LIMIT};
use oriel_search::MatchClass;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Found {
    pub row: Row,
    pub class: MatchClass,
    /// The user opened this one the last time they searched for the same text.
    pub is_picked: bool,
}

/// First rows that are good enough to stay, the weakest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Steadiness {
    Prefix,
    Exact,
    Picked,
}

impl Found {
    fn steadiness(&self) -> Option<Steadiness> {
        match self.class {
            _ if self.is_picked => Some(Steadiness::Picked),
            MatchClass::Exact => Some(Steadiness::Exact),
            MatchClass::Prefix => Some(Steadiness::Prefix),
            _ => None,
        }
    }
}

/// Each list is already in order. Where two results are equally good, the one from the
/// earlier list comes first.
pub(super) fn merged<const LISTS: usize>(lists: [Vec<Found>; LISTS]) -> Vec<Found> {
    let mut all: Vec<_> = lists.into_iter().flatten().collect();
    all.sort_by_key(|found| (!found.is_picked, found.class));
    all.truncate(SEARCH_RESULT_LIMIT);
    all
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct FirstRow {
    /// Pass it on with the next results for the same text.
    pub kept: Option<Found>,
    /// No other row takes its place unless it is clearly better.
    pub is_settled: bool,
}

/// While results are still arriving, a good first row stays the first until a clearly
/// better one comes. The user may be about to press Enter. With everything there, the
/// normal order counts.
pub(super) fn settle_first_row(
    all: &mut Vec<Found>,
    is_complete: bool,
    previous: Option<Found>,
) -> FirstRow {
    if is_complete {
        return FirstRow {
            kept: None,
            is_settled: true,
        };
    }
    let Some(best) = all.first() else {
        return FirstRow::default();
    };
    let kept = match previous {
        Some(previous) if best.steadiness() <= previous.steadiness() => {
            put_first(all, &previous);
            Some(previous)
        }
        _ => best.steadiness().map(|_| best.clone()),
    };
    FirstRow {
        is_settled: kept.is_some(),
        kept,
    }
}

fn put_first(all: &mut Vec<Found>, first: &Found) {
    let address = first.row.address();
    match all.iter().position(|found| found.row.address() == address) {
        Some(position) => all[..=position].rotate_right(1),
        None => {
            all.insert(0, first.clone());
            all.truncate(SEARCH_RESULT_LIMIT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, class: MatchClass) -> Found {
        Found {
            row: Row::at(&format!(r"D:\{name}"), 0),
            class,
            is_picked: false,
        }
    }

    fn picked(name: &str, class: MatchClass) -> Found {
        Found {
            is_picked: true,
            ..found(name, class)
        }
    }

    fn names(all: &[Found]) -> Vec<&str> {
        all.iter().map(|found| found.row.name.as_str()).collect()
    }

    #[test]
    fn better_matches_come_first_and_then_the_order_of_the_lists_counts() {
        let programs = vec![
            found("program a", MatchClass::Prefix),
            found("program b", MatchClass::Substring),
        ];
        let files = vec![
            found("file a", MatchClass::Exact),
            found("file b", MatchClass::Prefix),
            found("file c", MatchClass::Substring),
        ];
        assert_eq!(
            names(&merged([programs, files])),
            ["file a", "program a", "file b", "program b", "file c"]
        );
    }

    #[test]
    fn what_was_chosen_the_last_time_comes_before_everything() {
        let programs = vec![found("program", MatchClass::Exact)];
        let files = vec![picked("file", MatchClass::Tolerant)];
        assert_eq!(names(&merged([programs, files])), ["file", "program"]);
    }

    #[test]
    fn the_list_has_an_end() {
        let many = |name: &str| {
            let one = |number| found(&format!("{name}{number}"), MatchClass::Prefix);
            (0..SEARCH_RESULT_LIMIT).map(one).collect::<Vec<_>>()
        };
        let all = merged([many("program"), many("file")]);
        assert_eq!(all.len(), SEARCH_RESULT_LIMIT);
        assert!(all[SEARCH_RESULT_LIMIT - 1].row.name.starts_with("program"));
    }

    #[test]
    fn a_weak_first_row_is_not_settled() {
        assert_eq!(
            settle_first_row(&mut Vec::new(), false, None),
            FirstRow::default()
        );
        for class in [
            MatchClass::WordStart,
            MatchClass::Substring,
            MatchClass::Tolerant,
        ] {
            let first = settle_first_row(&mut vec![found("a", class)], false, None);
            assert_eq!(first, FirstRow::default());
        }
    }

    #[test]
    fn a_settled_row_stays_ahead_of_equally_good_ones() {
        let mut all = vec![found("late", MatchClass::Prefix)];
        let early = settle_first_row(&mut all, false, None);
        assert!(early.is_settled);

        let mut all = vec![
            found("better", MatchClass::Prefix),
            found("other", MatchClass::Prefix),
            found("late", MatchClass::Prefix),
        ];
        let next = settle_first_row(&mut all, false, early.kept);
        assert!(next.is_settled);
        assert_eq!(names(&all), ["late", "better", "other"]);
    }

    #[test]
    fn a_settled_row_stays_even_if_it_would_be_behind_the_end_of_the_list() {
        let settled = found("settled", MatchClass::Prefix);
        let one = |number| found(&format!("other {number}"), MatchClass::Prefix);
        let mut all: Vec<_> = (0..SEARCH_RESULT_LIMIT).map(one).collect();
        settle_first_row(&mut all, false, Some(settled));
        assert_eq!(all.len(), SEARCH_RESULT_LIMIT);
        assert_eq!(names(&all[..2]), ["settled", "other 0"]);
    }

    #[test]
    fn only_a_clearly_better_match_takes_the_first_place() {
        let prefix = || found("prefix", MatchClass::Prefix);
        let exact = || found("exact", MatchClass::Exact);
        let chosen = || picked("chosen", MatchClass::Substring);
        for (old, new) in [(prefix(), exact()), (exact(), chosen())] {
            let mut all = vec![new.clone(), old.clone()];
            let first = settle_first_row(&mut all, false, Some(old));
            assert_eq!(first.kept, Some(new.clone()));
            assert_eq!(all[0], new);
        }
        let mut all = vec![exact()];
        let other = found("other", MatchClass::Exact);
        let first = settle_first_row(&mut all, false, Some(other.clone()));
        assert_eq!(first.kept, Some(other));
    }

    #[test]
    fn with_everything_there_the_normal_order_counts() {
        let mut all = vec![
            found("better", MatchClass::Prefix),
            found("late", MatchClass::Prefix),
        ];
        let first = settle_first_row(&mut all, true, Some(found("late", MatchClass::Prefix)));
        assert!(first.is_settled);
        assert_eq!(first.kept, None);
        assert_eq!(names(&all), ["better", "late"]);
    }
}

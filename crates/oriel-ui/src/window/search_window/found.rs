//! Puts the results from the index, the programs and the settings into one list.

use super::{rows::Row, SEARCH_RESULT_LIMIT};
use oriel_search::MatchClass;

/// Where a matching program stands before considering what was picked last time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ProgramRank {
    /// Its name is the same as the whole search text.
    ExactName,
    /// Its name contains the search text (including pinyin or initials).
    Matching,
    /// Installers and uninstallers follow the application itself.
    SetupOrRemoval,
    /// Matched only by tolerating a typo: stays in the normal order with files.
    Tolerant,
}

/// Overall order of results from top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Priority {
    PickedExactProgram,
    ExactProgram,
    Picked,
    Program,
    SetupOrRemoval,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Found {
    pub row: Row,
    pub class: MatchClass,
    /// The user opened this one the last time they searched for the same text.
    pub is_picked: bool,
    pub program: Option<ProgramRank>,
}

/// First rows that are good enough to stay, the weakest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Steadiness {
    Prefix,
    Exact,
    SetupOrRemoval,
    Program,
    Picked,
    ExactProgram,
}

impl Found {
    fn priority(&self) -> Priority {
        match self.program {
            Some(ProgramRank::ExactName) if self.is_picked => Priority::PickedExactProgram,
            Some(ProgramRank::ExactName) => Priority::ExactProgram,
            _ if self.is_picked => Priority::Picked,
            Some(ProgramRank::Matching) => Priority::Program,
            Some(ProgramRank::SetupOrRemoval) => Priority::SetupOrRemoval,
            Some(ProgramRank::Tolerant) | None => Priority::Other,
        }
    }

    fn steadiness(&self) -> Option<Steadiness> {
        match self.priority() {
            Priority::PickedExactProgram | Priority::ExactProgram => Some(Steadiness::ExactProgram),
            Priority::Picked => Some(Steadiness::Picked),
            Priority::Program => Some(Steadiness::Program),
            Priority::SetupOrRemoval => Some(Steadiness::SetupOrRemoval),
            Priority::Other => match self.class {
                MatchClass::Exact => Some(Steadiness::Exact),
                MatchClass::Prefix => Some(Steadiness::Prefix),
                _ => None,
            },
        }
    }
}

/// Each list is already in order. Where two results are equally good, the one from the
/// earlier list comes first.
pub(super) fn merged<const LISTS: usize>(lists: [Vec<Found>; LISTS]) -> Vec<Found> {
    let mut all: Vec<_> = lists.into_iter().flatten().collect();
    all.sort_by_key(|found| (found.priority(), found.class));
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
            program: None,
        }
    }

    fn program(name: &str, rank: ProgramRank, class: MatchClass) -> Found {
        Found {
            program: Some(rank),
            ..found(name, class)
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

    #[test]
    fn program_ranks_follow_the_named_priority_order() {
        let exact_program = program("Listary", ProgramRank::ExactName, MatchClass::Exact);
        let picked_file = picked("Listary-Setup.exe", MatchClass::Prefix);
        let matching_sub = program("企业微信", ProgramRank::Matching, MatchClass::Substring);
        let matching_pre = program("微信输入法", ProgramRank::Matching, MatchClass::Prefix);
        let uninstaller = program(
            "Uninstall Listary",
            ProgramRank::SetupOrRemoval,
            MatchClass::Exact,
        );
        let exact_file = found("微信", MatchClass::Exact);
        let tolerant_program = program("Listry", ProgramRank::Tolerant, MatchClass::Tolerant);

        let all = merged([
            vec![
                tolerant_program,
                uninstaller,
                matching_sub,
                matching_pre,
                exact_program,
            ],
            vec![exact_file, picked_file],
        ]);
        assert_eq!(
            names(&all),
            [
                "Listary",
                "Listary-Setup.exe",
                "微信输入法",
                "企业微信",
                "Uninstall Listary",
                "微信",
                "Listry",
            ]
        );
    }

    #[test]
    fn of_two_programs_with_the_same_name_the_picked_one_comes_first() {
        let same_name = |folder: &str, is_picked| Found {
            row: Row::at(&format!(r"D:\{folder}\Code"), 0),
            is_picked,
            ..program("Code", ProgramRank::ExactName, MatchClass::Exact)
        };
        let all = merged([vec![same_name("first", false), same_name("second", true)]]);
        assert!(all[0].is_picked && !all[1].is_picked);
    }

    #[test]
    fn an_exact_program_replaces_even_a_picked_file_in_the_first_row() {
        let picked_installer = picked("Listary-Setup.exe", MatchClass::Prefix);
        let exact_program = program("Listary", ProgramRank::ExactName, MatchClass::Exact);
        let mut all = vec![exact_program.clone(), picked_installer.clone()];
        let first = settle_first_row(&mut all, false, Some(picked_installer));
        assert!(first.is_settled);
        assert_eq!(first.kept, Some(exact_program.clone()));
        assert_eq!(all[0], exact_program);
    }
}

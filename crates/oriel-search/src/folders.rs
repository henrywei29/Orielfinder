//! Which entries are inside the folders that a query names.

use crate::{
    ranking::{evaluate, Candidate},
    scoring::NameScorer,
    Corpus, EntryId, PreparedName, Threading,
};

/// Every folder of a query has a bit of its own.
pub(crate) const MOST_FOLDERS: usize = u64::BITS as usize;

/// `D:\work\`: such a path is meant from the drive down, wherever the search begins.
pub(crate) fn starts_with_drive(path: &[String]) -> bool {
    path.first().is_some_and(
        |first| matches!(first.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic()),
    )
}

/// Keeps what it knows about the corpus, so that an entry is only looked at once while the
/// corpus grows. The folders of a path have to follow each other from the top down, with others
/// between them or not. Different paths are independent.
#[derive(Default)]
pub(crate) struct FolderFilter {
    /// What to look for, in the order of the bits: the first folder has the lowest one.
    scorers: Vec<NameScorer>,
    /// The first folder of every path.
    path_starts: u64,
    /// The folders of the query that are found in what holds the corpus.
    found_above_root: u64,
    /// For each name of a folder: the folders of the query that have such a name.
    matches_of_name: Vec<u64>,
    names_seen: usize,
    /// For each entry: the folders of the query that are found on the way down to it, itself
    /// included. In a path they are found one after the other.
    found_down_to: Vec<u64>,
}

impl FolderFilter {
    pub fn new(paths: &[Vec<String>], ancestors: &[PreparedName]) -> Self {
        let mut filter = Self::default();
        for path in paths {
            let start = filter.scorers.len();
            filter.path_starts |= 1 << start;
            filter
                .scorers
                .extend(path.iter().map(|folder| NameScorer::for_folder(folder)));
            if starts_with_drive(path) {
                filter.match_ancestors(start, ancestors);
            }
        }
        filter
    }

    fn match_ancestors(&mut self, mut next: usize, ancestors: &[PreparedName]) {
        for folder in ancestors {
            let Some(scorer) = self.scorers.get(next) else {
                break;
            };
            if scorer.score(folder).is_some() {
                self.found_above_root |= 1 << next;
                next += 1;
            }
        }
    }

    pub fn read_new_names(&mut self, corpus: &Corpus, threading: Threading) {
        if self.scorers.is_empty() {
            return;
        }
        let names = &corpus.folder_names[self.names_seen..];
        self.matches_of_name.resize(corpus.name_count(), 0);
        for (folder, scorer) in self.scorers.iter().enumerate() {
            let evaluated = evaluate(corpus, scorer, names, threading, None);
            for Candidate { name, class } in evaluated.into_iter().flatten() {
                self.matches_of_name[name.0 as usize] |= u64::from(class.is_some()) << folder;
            }
        }
        self.names_seen = corpus.folder_names.len();
    }

    /// A folder always comes before what is in it, so one pass is enough.
    pub fn read_new_entries(&mut self, corpus: &Corpus) {
        if self.scorers.is_empty() {
            return;
        }
        for row in &corpus.entries[self.found_down_to.len()..] {
            let found_above = self.found_above(row.parent());
            // The next one of each path. A folder never counts for two of the same path.
            let expected = (found_above << 1) | self.path_starts;
            let found_here = if row.flags().is_dir() {
                self.matches_of_name[row.name.0 as usize] & expected
            } else {
                0
            };
            self.found_down_to.push(found_above | found_here);
        }
    }

    /// Whether an entry with this parent is inside all folders of the query.
    pub fn is_inside(&self, parent: Option<EntryId>) -> bool {
        self.scorers.is_empty()
            || self.found_above(parent).count_ones() as usize == self.scorers.len()
    }

    fn found_above(&self, parent: Option<EntryId>) -> u64 {
        parent.map_or(self.found_above_root, |parent| {
            self.found_down_to[parent.0 as usize]
        })
    }
}

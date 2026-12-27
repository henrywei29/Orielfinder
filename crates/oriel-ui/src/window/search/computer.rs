//! A search of the whole computer: it only asks the indexes and never reads the disks itself.

use crate::{
    strings::Strings,
    window::index::{self, StatusLine},
};
use oriel_core::{catalogue::Key, settings::SettingsStore};
use oriel_fs::{
    index::{IndexSnapshot, Subtree},
    search::WalkEntry,
    CancellationToken,
};
use oriel_shell::wsearch::{ContentHit, ContentSearchResult};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// The page shows no more rows than this. Each hit costs several looks at the disk, and Windows
/// Search only gets three seconds for all of them.
pub(super) const MOST_CONTENT_HITS_ON_A_DRIVE: usize = 10_000;

type FullSnapshots = dyn Fn(&CancellationToken) -> Option<Vec<Arc<IndexSnapshot>>> + Send + Sync;
type IndexStatus = dyn Fn() -> StatusLine + Send + Sync;
type ContentOnDrive =
    dyn Fn(&Path, &str, bool, &CancellationToken) -> ContentSearchResult + Send + Sync;

/// Where the search thread gets its data. Tests put their own in place of the indexes.
#[derive(Clone)]
pub(super) struct Sources {
    pub store: SettingsStore,
    pub full_snapshots: Arc<FullSnapshots>,
    pub index_status: Arc<IndexStatus>,
    pub content_on_drive: Arc<ContentOnDrive>,
    /// Between two looks at an index that is not ready.
    pub index_check_interval: Duration,
}

impl Sources {
    pub(super) fn live(store: SettingsStore) -> Self {
        Self {
            store,
            full_snapshots: Arc::new(index::full_snapshots),
            index_status: Arc::new(index::status_line),
            content_on_drive: Arc::new(indexed_content_on_drive),
            index_check_interval: Duration::from_millis(500),
        }
    }

    /// The indexes that cover the whole computer, or why there are none.
    pub(super) fn computer_indexes(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<Arc<IndexSnapshot>>, IndexNotice> {
        // After the user has switched it off, the index can stay in memory for a moment.
        if (self.index_status)().state == "disabled" {
            return Err(IndexNotice::Disabled);
        }
        (self.full_snapshots)(cancel).ok_or_else(|| IndexNotice::from((self.index_status)()))
    }

    pub(super) fn computer_content(
        &self,
        indexes: &[Arc<IndexSnapshot>],
        term: &str,
        hidden: bool,
        cancel: &CancellationToken,
    ) -> ComputerContent {
        let mut found = ComputerContent {
            is_incomplete: indexes.iter().any(|index| index.is_network()),
            ..Default::default()
        };
        for drive in drives_in(indexes) {
            if cancel.is_cancelled() {
                break;
            }
            let started = Instant::now();
            let result = (self.content_on_drive)(&drive, term, hidden, cancel);
            super::worker::report_content_search(started, &result);
            found.is_incomplete |=
                result.reason.is_some() || result.hits.len() >= MOST_CONTENT_HITS_ON_A_DRIVE;
            found.hits.extend(result.hits);
        }
        found
    }
}

/// The rows of all indexes, one index after the other. They are numbered as if there was only one.
pub(super) struct ComputerRows {
    waiting: std::vec::IntoIter<Arc<IndexSnapshot>>,
    reading: Option<Reading>,
    show_hidden: bool,
    rows_read: usize,
}

struct Reading {
    snapshot: Arc<IndexSnapshot>,
    cursor: Subtree,
    /// The indexes before this one have so many rows.
    first_id: usize,
}

impl ComputerRows {
    pub(super) fn new(indexes: Vec<Arc<IndexSnapshot>>, show_hidden: bool) -> Self {
        Self {
            waiting: indexes.into_iter(),
            reading: None,
            show_hidden,
            rows_read: 0,
        }
    }

    pub(super) fn rows_read(&self) -> usize {
        self.rows_read
    }

    pub(super) fn next_batch(&mut self) -> Option<Vec<WalkEntry>> {
        loop {
            if let Some(rows) = self.reading.as_mut().and_then(Reading::next_batch) {
                self.rows_read += rows.len();
                return Some(rows);
            }
            let snapshot = self.waiting.next()?;
            self.reading = Some(Reading {
                cursor: snapshot.everything(self.show_hidden),
                snapshot,
                first_id: self.rows_read,
            });
        }
    }

    /// For the rows of the last batch.
    pub(super) fn is_path_only(&self, row_id: usize) -> bool {
        let reading = self.reading.as_ref();
        reading.is_some_and(|index| index.cursor.is_path_only(row_id - index.first_id))
    }
}

impl Reading {
    fn next_batch(&mut self) -> Option<Vec<WalkEntry>> {
        let mut rows = self.cursor.next_batch(&self.snapshot)?;
        for row in &mut rows {
            row.id += self.first_id;
            row.parent = row.parent.map(|parent| parent + self.first_id);
        }
        Some(rows)
    }
}

#[derive(Default)]
pub(super) struct ComputerContent {
    pub hits: Vec<ContentHit>,
    /// Windows Search gave no answer for a drive, or had more than was read.
    pub is_incomplete: bool,
}

/// Two indexes can cover different folders of the same drive.
fn drives_in(indexes: &[Arc<IndexSnapshot>]) -> Vec<PathBuf> {
    let mut drives = Vec::new();
    for drive in indexes.iter().flat_map(|index| index.indexed_drives()) {
        if !drives.contains(&drive) {
            drives.push(drive);
        }
    }
    drives
}

fn indexed_content_on_drive(
    drive: &Path,
    term: &str,
    hidden: bool,
    cancel: &CancellationToken,
) -> ContentSearchResult {
    let cancel = cancel.clone();
    oriel_shell::wsearch::search_indexed_only(
        drive,
        term,
        hidden,
        MOST_CONTENT_HITS_ON_A_DRIVE,
        Arc::new(move || cancel.is_cancelled()),
    )
}

/// Why the index cannot be searched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndexNotice {
    /// It has not been started or loaded yet.
    NotReady,
    Building {
        entries: usize,
    },
    Disabled,
    Error,
}

impl From<StatusLine> for IndexNotice {
    fn from(status: StatusLine) -> Self {
        match status.state {
            "building" => Self::Building {
                entries: status.entries,
            },
            "disabled" => Self::Disabled,
            "error" => Self::Error,
            _ => Self::NotReady,
        }
    }
}

impl IndexNotice {
    /// Waiting does not help: the user has to do something about it.
    pub(super) fn is_final(self) -> bool {
        matches!(self, Self::Disabled | Self::Error)
    }

    pub(crate) fn status_text(self, strings: &Strings) -> String {
        match self {
            Self::NotReady => strings.search_status(false, 0, 0, false),
            Self::Building { entries } => strings.fmt(Key::Settings_IndexBuilding, &[&entries]),
            Self::Disabled => strings.t(Key::Settings_IndexDisabled).to_owned(),
            Self::Error => strings.t(Key::Settings_IndexError).to_owned(),
        }
    }
}

//! A search of the whole computer: it only asks the indexes and never reads the disks itself.

use crate::{
    strings::Strings,
    window::index::{self, StatusLine},
};
use oriel_core::{catalogue::Key, settings::SettingsStore};
use oriel_fs::{index::IndexSnapshot, CancellationToken};
use oriel_shell::wsearch::{ContentHit, ContentSearchResult};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

/// The page shows no more rows than this. Each hit costs several looks at the disk, and Windows
/// Search only gets three seconds for all of them.
pub(super) const MOST_CONTENT_HITS_ON_A_DRIVE: usize = 10_000;

type FullSnapshot = dyn Fn(&CancellationToken) -> Option<Arc<IndexSnapshot>> + Send + Sync;
type IndexStatus = dyn Fn() -> StatusLine + Send + Sync;
type ContentOnDrive =
    dyn Fn(&Path, &str, bool, &CancellationToken) -> ContentSearchResult + Send + Sync;

/// Where the search thread gets its data. Tests put their own in place of the indexes.
#[derive(Clone)]
pub(super) struct Sources {
    pub store: SettingsStore,
    pub full_snapshot: Arc<FullSnapshot>,
    pub index_status: Arc<IndexStatus>,
    pub content_on_drive: Arc<ContentOnDrive>,
    /// Between two looks at an index that is not ready.
    pub index_check_interval: Duration,
}

impl Sources {
    pub(super) fn live(store: SettingsStore) -> Self {
        Self {
            store,
            full_snapshot: Arc::new(index::full_snapshot_until),
            index_status: Arc::new(index::status_line),
            content_on_drive: Arc::new(indexed_content_on_drive),
            index_check_interval: Duration::from_millis(500),
        }
    }

    /// The index of the whole computer, or why there is none.
    pub(super) fn computer_index(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Arc<IndexSnapshot>, IndexNotice> {
        // After the user has switched it off, the index can stay in memory for a moment.
        if (self.index_status)().state == "disabled" {
            return Err(IndexNotice::Disabled);
        }
        (self.full_snapshot)(cancel).ok_or_else(|| IndexNotice::from((self.index_status)()))
    }

    pub(super) fn computer_content(
        &self,
        index: &IndexSnapshot,
        term: &str,
        hidden: bool,
        cancel: &CancellationToken,
    ) -> ComputerContent {
        let mut found = ComputerContent::default();
        for drive in index.indexed_drives() {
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

#[derive(Default)]
pub(super) struct ComputerContent {
    pub hits: Vec<ContentHit>,
    /// Windows Search gave no answer for a drive, or had more than was read.
    pub is_incomplete: bool,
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

//! Result rows and status returned to the search window UI thread.

use crate::window::index::StatusLine;
use oriel_core::settings::RecentItem;
use oriel_search::{matched_ranges, Corpus, EntryId, SearchQuery};
use std::{
    ops::Range,
    path::{Path, PathBuf},
};

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

/// Index availability state, mirroring `window::index::StatusLine` without separate copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IndexStatus {
    Ready,
    Building { entries: usize },
    Disabled,
    Error,
    Idle,
}

impl IndexStatus {
    pub(super) fn from_status_line(status: StatusLine, has_catalog: bool) -> Self {
        if has_catalog {
            return Self::Ready;
        }
        match status.state {
            "building" => Self::Building {
                entries: status.entries,
            },
            "disabled" => Self::Disabled,
            "error" => Self::Error,
            _ => Self::Idle,
        }
    }
}

/// One ready-to-paint row in the search window result list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub name: String,
    pub path: PathBuf,
    pub folder_display: String,
    pub is_dir: bool,
    pub extension: String,
    pub attributes: u32,
    /// Matched character spans in `name`, converted to UTF-16 code-unit offsets for DirectWrite.
    pub matched_utf16: Vec<Range<usize>>,
}

/// Snapshot published by the background engine for the UI thread to `take()`.
#[derive(Clone, Debug)]
pub(super) struct Results {
    pub generation: u64,
    pub text: String,
    pub rows: Vec<Row>,
    pub total_matches: usize,
    pub status: IndexStatus,
    pub complete: bool,
    pub first_is_settled: bool,
    pub elapsed_ms: f64,
}

impl Results {
    pub(super) fn recent(
        generation: u64,
        text: String,
        rows: Vec<Row>,
        status: IndexStatus,
        elapsed_ms: f64,
    ) -> Self {
        let total_matches = rows.len();
        Self {
            generation,
            text,
            rows,
            total_matches,
            status,
            complete: true,
            first_is_settled: true,
            elapsed_ms,
        }
    }

    pub(super) fn indexed(
        generation: u64,
        text: String,
        eval: super::catalog::QueryEvaluation,
        complete: bool,
        elapsed_ms: f64,
    ) -> Self {
        Self {
            generation,
            text,
            rows: eval.rows,
            total_matches: eval.total_matches,
            status: IndexStatus::Ready,
            complete,
            first_is_settled: eval.first_is_settled,
            elapsed_ms,
        }
    }

    pub(super) fn unavailable(
        generation: u64,
        text: String,
        status: IndexStatus,
        elapsed_ms: f64,
    ) -> Self {
        Self {
            generation,
            text,
            rows: Vec::new(),
            total_matches: 0,
            status,
            complete: true,
            first_is_settled: true,
            elapsed_ms,
        }
    }
}

pub(super) fn row_from_corpus(
    corpus: &Corpus,
    id: EntryId,
    attributes: u32,
    query: &SearchQuery,
) -> Option<Row> {
    let entry = corpus.entry(id)?;
    let name = corpus.name_text(entry.name)?;
    let raw_path = corpus.entry_path(id, '\\');
    let (path, folder_display) = split_corpus_path(&raw_path);
    let is_dir = entry.flags.is_dir();
    let byte_ranges = matched_ranges(query, name);
    let matched_utf16 = utf8_ranges_to_utf16(name, &byte_ranges);
    Some(Row {
        name: name.to_owned(),
        path,
        folder_display,
        is_dir,
        extension: file_extension(name, is_dir),
        attributes,
        matched_utf16,
    })
}

/// Convert a `RecentItem` lexically without touching the disk (may point to an offline share).
pub(super) fn row_from_recent(item: &RecentItem) -> Row {
    let name = recent_display_name(&item.path);
    let folder_display = item
        .path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| parent.to_string_lossy().into_owned())
        .unwrap_or_default();
    let is_dir = item.is_dir;
    Row {
        extension: file_extension(&name, is_dir),
        name,
        path: item.path.clone(),
        folder_display,
        is_dir,
        attributes: if is_dir { FILE_ATTRIBUTE_DIRECTORY } else { 0 },
        matched_utf16: Vec::new(),
    }
}

/// Convert sorted UTF-8 byte ranges in `text` into UTF-16 code-unit ranges.
pub(super) fn utf8_ranges_to_utf16(text: &str, byte_ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    if byte_ranges.is_empty() {
        return Vec::new();
    }
    if text.is_ascii() {
        return byte_ranges.to_vec();
    }
    let mut out = Vec::with_capacity(byte_ranges.len());
    let mut utf16_offset = 0usize;
    let mut current_byte = 0usize;
    let mut chars = text.char_indices().peekable();
    for range in byte_ranges {
        while let Some(&(byte_idx, ch)) = chars.peek() {
            if byte_idx >= range.start {
                break;
            }
            utf16_offset += ch.len_utf16();
            current_byte = byte_idx + ch.len_utf8();
            chars.next();
        }
        if current_byte != range.start {
            continue;
        }
        let start_utf16 = utf16_offset;
        while let Some(&(byte_idx, ch)) = chars.peek() {
            if byte_idx >= range.end {
                break;
            }
            utf16_offset += ch.len_utf16();
            current_byte = byte_idx + ch.len_utf8();
            chars.next();
        }
        if current_byte == range.end && start_utf16 < utf16_offset {
            out.push(start_utf16..utf16_offset);
        }
    }
    out
}

fn is_drive_prefix(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn split_corpus_path(raw_path: &str) -> (PathBuf, String) {
    // Synthetic drive-root rows store `"D:"` in the corpus; complete them to `"D:\"`.
    if is_drive_prefix(raw_path) {
        return (PathBuf::from(format!("{raw_path}\\")), String::new());
    }
    let folder_display = match raw_path.rfind('\\') {
        Some(slash) => {
            let parent = &raw_path[..slash];
            if is_drive_prefix(parent) {
                format!("{parent}\\")
            } else {
                parent.to_owned()
            }
        }
        None => String::new(),
    };
    (PathBuf::from(raw_path), folder_display)
}

fn recent_display_name(path: &Path) -> String {
    let raw = path.to_string_lossy();
    raw.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .filter(|segment| !segment.is_empty())
        .unwrap_or(&raw)
        .to_owned()
}

fn file_extension(name: &str, is_dir: bool) -> String {
    if is_dir {
        return String::new();
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < name.len() => name[dot + 1..].to_owned(),
        _ => String::new(),
    }
}

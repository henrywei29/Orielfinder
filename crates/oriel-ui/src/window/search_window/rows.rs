//! Result rows and status returned to the search window UI thread.

use crate::{strings::Strings, window::index::StatusLine};
use oriel_core::{catalogue::Key, command_line::ReadyCommand, settings::RecentItem};
use oriel_search::{matched_ranges, Corpus, EntryId, SearchQuery};
use oriel_shell::{
    system_items::{ControlPanelItem, Program, WindowsSetting},
    ItemId,
};
use std::{
    borrow::Cow,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

/// The gear that Windows itself uses for its settings.
pub(super) const SETTINGS_GLYPH: char = '\u{E713}';

const GLOBE_GLYPH: char = '\u{E774}';

const TERMINAL_GLYPH: char = '\u{E756}';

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
    /// Matched character spans in `name`, converted to UTF-16 code-unit offsets for DirectWrite.
    pub matched_utf16: Vec<Range<usize>>,
    pub target: Target,
}

/// What the row stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Target {
    /// Also a folder or a drive.
    File(FileTarget),
    Program(Arc<Program>),
    Setting(Arc<Setting>),
    /// Its address.
    Website(String),
    Command(Arc<CommandTarget>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FileTarget {
    pub path: PathBuf,
    pub folder_display: String,
    pub is_dir: bool,
    pub extension: String,
    pub attributes: u32,
}

/// One of the user's own commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CommandTarget {
    pub command: ReadyCommand,
    /// What starts. `None` if it was not found, or not yet.
    pub file: Option<FileTarget>,
}

impl FileTarget {
    pub fn is_local(&self) -> bool {
        oriel_core::location::VirtualLocation::from_path(&self.path).is_none()
    }

    pub fn in_folder(&self) -> bool {
        oriel_core::launch::select_parent(&self.path).is_some()
    }

    /// Where the file is. A folder stands for itself.
    pub fn folder(&self) -> &Path {
        let parent = self.path.parent().filter(|_| !self.is_dir);
        parent.unwrap_or(&self.path)
    }

    /// Only from the text: the path can be on a server that is gone.
    pub fn at(path: PathBuf, is_dir: bool) -> Self {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty());
        let folder_display = parent.map(|parent| parent.to_string_lossy().into_owned());
        Self {
            folder_display: folder_display.unwrap_or_default(),
            is_dir,
            extension: file_extension(&name_in_path(&path), is_dir),
            attributes: if is_dir { FILE_ATTRIBUTE_DIRECTORY } else { 0 },
            path,
        }
    }
}

/// Windows has two programs for settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Setting {
    Windows(WindowsSetting),
    ControlPanel(ControlPanelItem),
}

impl Setting {
    pub fn name(&self) -> &str {
        match self {
            Self::Windows(setting) => &setting.name,
            Self::ControlPanel(item) => &item.name,
        }
    }

    /// Many settings are on the same page and have the same link.
    fn address(&self) -> Cow<'_, str> {
        match self {
            Self::Windows(setting) => format!("{}#{}", setting.link, setting.name).into(),
            Self::ControlPanel(item) => item.address.as_str().into(),
        }
    }
}

impl Row {
    pub fn program(program: Arc<Program>, query: &SearchQuery) -> Self {
        Self {
            name: program.name.clone(),
            matched_utf16: matched_in(&program.name, query),
            target: Target::Program(program),
        }
    }

    pub fn setting(setting: Arc<Setting>, query: &SearchQuery) -> Self {
        Self {
            name: setting.name().to_owned(),
            matched_utf16: matched_in(setting.name(), query),
            target: Target::Setting(setting),
        }
    }

    pub fn website(name: String, address: String) -> Self {
        Self {
            name,
            matched_utf16: Vec::new(),
            target: Target::Website(address),
        }
    }

    pub fn command(command: ReadyCommand, file: Option<FileTarget>) -> Self {
        Self {
            name: command.shown(),
            matched_utf16: Vec::new(),
            target: Target::Command(Arc::new(CommandTarget { command, file })),
        }
    }

    /// Tells the rows of a list apart. What the user chose is remembered with it, too.
    pub fn address(&self) -> Cow<'_, str> {
        match &self.target {
            Target::File(file) => file.path.to_string_lossy(),
            Target::Program(program) => format!(r"shell:AppsFolder\{}", program.app_id).into(),
            Target::Setting(setting) => setting.address(),
            Target::Website(address) => address.into(),
            Target::Command(_) => format!("command:{}", self.name).into(),
        }
    }

    /// Second line below the name: where a file is, or which settings program owns it.
    /// Empty for programs, websites, commands and drives, which show only one centered line.
    pub fn place(&self, strings: &Strings) -> &str {
        match &self.target {
            Target::File(file) => &file.folder_display,
            Target::Program(_) | Target::Website(_) | Target::Command(_) => "",
            Target::Setting(setting) => match **setting {
                Setting::Windows(_) => strings.t(Key::Settings_Title),
                Setting::ControlPanel(_) => strings.t(Key::SearchWindow_ControlPanel),
            },
        }
    }

    /// The sign in front of rows that have no icon.
    pub fn glyph(&self) -> Option<char> {
        match &self.target {
            Target::Setting(setting) => match &**setting {
                Setting::Windows(setting) => Some(setting.glyph.unwrap_or(SETTINGS_GLYPH)),
                Setting::ControlPanel(_) => None,
            },
            Target::Website(_) => Some(GLOBE_GLYPH),
            Target::Command(target) => target.file.is_none().then_some(TERMINAL_GLYPH),
            _ => None,
        }
    }

    pub fn file(&self) -> Option<&FileTarget> {
        match &self.target {
            Target::File(file) => Some(file),
            _ => None,
        }
    }

    /// Whose icon stands in front of the row, as far as that is a file.
    pub fn icon_file(&self) -> Option<&FileTarget> {
        match &self.target {
            Target::File(file) => Some(file),
            Target::Command(command) => command.file.as_ref(),
            _ => None,
        }
    }

    /// What has no path but an icon and can be opened.
    pub fn item(&self) -> Option<&ItemId> {
        match &self.target {
            Target::File(_) | Target::Website(_) | Target::Command(_) => None,
            Target::Program(program) => Some(&program.item),
            Target::Setting(setting) => match &**setting {
                Setting::Windows(_) => None,
                Setting::ControlPanel(item) => Some(&item.item),
            },
        }
    }

    pub fn as_program(&self) -> Option<&Program> {
        match &self.target {
            Target::Program(program) => Some(program),
            _ => None,
        }
    }
}

/// A run of website rows starts with the original search. Only the rest came
/// from the network. A command sharing the keyword never requests suggestions.
pub(super) fn suggestion_count(rows: &[Row]) -> usize {
    rows.iter()
        .take_while(|row| matches!(row.target, Target::Website(_)))
        .count()
        .saturating_sub(1)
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
    pub fn remove_suggestions(&mut self) {
        let count = suggestion_count(&self.rows);
        if count > 0 {
            self.rows.drain(1..=count);
        }
    }

    /// Choosing a file below a website must not put the web query in saved picks.
    pub fn query_for_history(&self) -> Option<&str> {
        let web_search = self
            .rows
            .iter()
            .take(2)
            .any(|row| matches!(row.target, Target::Website(_)));
        (!web_search).then_some(&self.text)
    }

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
    Some(Row {
        name: name.to_owned(),
        matched_utf16: matched_in(name, query),
        target: Target::File(FileTarget {
            path,
            folder_display,
            is_dir,
            extension: file_extension(name, is_dir),
            attributes,
        }),
    })
}

fn matched_in(name: &str, query: &SearchQuery) -> Vec<Range<usize>> {
    utf8_ranges_to_utf16(name, &matched_ranges(query, name))
}

/// Convert a `RecentItem` lexically without touching the disk (may point to an offline share).
pub(super) fn row_from_recent(item: &RecentItem) -> Row {
    Row {
        name: name_in_path(&item.path),
        matched_utf16: Vec::new(),
        target: Target::File(FileTarget::at(item.path.clone(), item.is_dir)),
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

pub(super) fn name_in_path(path: &Path) -> String {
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

#[cfg(test)]
impl Row {
    /// A file or folder. It does not have to exist.
    pub fn at(path: &str, attributes: u32) -> Self {
        let path = PathBuf::from(path);
        let is_dir = attributes & FILE_ATTRIBUTE_DIRECTORY != 0;
        let name = name_in_path(&path);
        let target = FileTarget {
            folder_display: String::new(),
            is_dir,
            extension: file_extension(&name, is_dir),
            attributes,
            path,
        };
        Self {
            name,
            matched_utf16: Vec::new(),
            target: Target::File(target),
        }
    }
}

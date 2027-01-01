//! Owned job inputs and backend boundary. Construct/run only after the first frame.
use crate::{action_log::LogEntry, progress::Progress, rename::RenameRecord};
use std::{
    path::{Path, PathBuf},
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime},
};
pub(crate) fn lock<T>(v: &Mutex<T>) -> MutexGuard<'_, T> {
    v.lock().unwrap_or_else(|e| e.into_inner())
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewFileTemplate {
    Empty,
    Copy(PathBuf),
    Data(Vec<u8>),
    Command(String),
}
/// One item of a batch rename: its current path and the validated new name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchItem {
    pub source: PathBuf,
    pub new_name: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobSpec {
    Compress {
        sources: Vec<PathBuf>,
    },
    Extract {
        source: PathBuf,
        parent: Option<PathBuf>,
        code_page: u32,
    },
    /// Adapts M3.6 rename records to the common worker/undo/redo path.
    Rename {
        source: PathBuf,
        new_name: String,
    },
    Copy {
        sources: Vec<PathBuf>,
        dest: PathBuf,
    },
    Move {
        sources: Vec<PathBuf>,
        dest: PathBuf,
    },
    Delete {
        paths: Vec<PathBuf>,
        recycle: bool,
    },
    NewFolder {
        parent: PathBuf,
        base_name: String,
    },
    NewFile {
        parent: PathBuf,
        template: NewFileTemplate,
        display_name: String,
        ext: String,
    },
    Duplicate {
        paths: Vec<PathBuf>,
        suffix: String,
    },
    Shortcut {
        targets: Vec<PathBuf>,
        dest: PathBuf,
        suffix: String,
    },
    /// Batch rename (M4.4): two-phase through temporary names in each item's folder.
    BatchRename {
        items: Vec<BatchItem>,
    },
    /// Writes the clipboard's virtual files (`FileGroupDescriptorW`) into `dest`.
    PasteVirtual {
        dest: PathBuf,
    },
    Undo(Box<Record>),
    Redo(Box<Record>),
}
impl JobSpec {
    pub fn operation(&self) -> &'static str {
        match self {
            Self::Compress { .. } => "Compress",
            Self::Extract { .. } => "Extract",
            Self::Rename { .. } => "Rename",
            Self::Copy { .. } => "Copy",
            Self::Move { .. } => "Move",
            Self::Delete { .. } => "Delete",
            Self::NewFolder { .. } => "NewFolder",
            Self::NewFile { .. } => "NewFile",
            Self::Duplicate { .. } => "Duplicate",
            Self::Shortcut { .. } => "Shortcut",
            Self::PasteVirtual { .. } => "Copy",
            Self::BatchRename { .. } => "BatchRename",
            Self::Undo(_) => "Undo",
            Self::Redo(_) => "Redo",
        }
    }
    pub fn sources(&self) -> Vec<PathBuf> {
        match self {
            Self::Compress { sources } => sources.clone(),
            Self::Extract { source, .. } | Self::Rename { source, .. } => vec![source.clone()],
            Self::Copy { sources, .. } | Self::Move { sources, .. } => sources.clone(),
            Self::Delete { paths, .. } | Self::Duplicate { paths, .. } => paths.clone(),
            Self::Shortcut { targets, .. } => targets.clone(),
            Self::BatchRename { items } => items.iter().map(|i| i.source.clone()).collect(),
            Self::Undo(r) | Self::Redo(r) => r.spec.sources(),
            _ => vec![],
        }
    }
    pub fn destination(&self) -> Option<PathBuf> {
        match self {
            Self::Compress { sources } => sources.first()?.parent().map(Path::to_owned),
            Self::Extract { source, parent, .. } => parent
                .clone()
                .or_else(|| source.parent().map(Path::to_owned)),
            Self::Rename { source, new_name } => {
                crate::remote::parent(source).and_then(|p| crate::remote::child(&p, new_name).ok())
            }
            Self::Copy { dest, .. } | Self::Move { dest, .. } | Self::Shortcut { dest, .. } => {
                Some(dest.clone())
            }
            Self::NewFolder { parent, .. } | Self::NewFile { parent, .. } => Some(parent.clone()),
            Self::PasteVirtual { dest } => Some(dest.clone()),
            Self::BatchRename { items } => items
                .first()
                .and_then(|i| i.source.parent())
                .map(Path::to_path_buf),
            Self::Undo(r) | Self::Redo(r) => r.spec.destination(),
            _ => None,
        }
    }
    pub fn pausable(&self) -> bool {
        matches!(
            self,
            Self::Copy { .. } | Self::Move { .. } | Self::Duplicate { .. } | Self::Compress { .. }
        ) || matches!(self,Self::Extract {source,..} if crate::executor::archive::own_zip(source))
            || matches!(self,Self::Redo(r) if r.spec.pausable())
    }
}
/// UI supplies all localized text, including operation descriptions and error prefixes.
#[derive(Clone, Debug, Default)]
pub struct Texts {
    pub description: String,
    pub partial_failure: String,
    pub self_target: String,
    pub modified: String,
    pub nonempty: String,
}
#[derive(Clone, Debug)]
pub struct Options {
    pub skip_office_temporary: bool,
    pub verify_after_copy: bool,
    pub force_cross_volume: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            skip_office_temporary: true,
            verify_after_copy: false,
            force_cross_volume: false,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    ArchivePasswordRequired,
    NotFound,
    AccessDenied,
    SharingViolation,
    Exists,
    PathTooLong,
    Cancelled,
    Invalid,
    Modified,
    ContentMismatch,
    VerificationRead,
    VerificationFlush,
    Other,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpError {
    pub kind: ErrorKind,
    pub code: u32,
    pub path: PathBuf,
    pub message: String,
}
#[derive(Debug)]
pub(crate) struct ArchivePasswordRequired;
impl std::fmt::Display for ArchivePasswordRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(oriel_core::catalogue::current(
            oriel_core::catalogue::Key::Op_ArchivePasswordRequired,
        ))
    }
}
impl std::error::Error for ArchivePasswordRequired {}

impl OpError {
    pub fn new(code: u32, path: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self {
            kind: match code {
                2 | 3 => ErrorKind::NotFound,
                5 => ErrorKind::AccessDenied,
                32 | 33 => ErrorKind::SharingViolation,
                80 | 183 => ErrorKind::Exists,
                206 => ErrorKind::PathTooLong,
                1235 => ErrorKind::Cancelled,
                87 | 123 => ErrorKind::Invalid,
                _ => ErrorKind::Other,
            },
            code,
            path: path.into(),
            message: message.into(),
        }
    }
    pub(crate) fn io(e: std::io::Error, p: &Path) -> Self {
        let mut error = Self::new(e.raw_os_error().unwrap_or(1) as u32, p, e.to_string());
        if e.get_ref()
            .is_some_and(|cause| cause.is::<ArchivePasswordRequired>())
        {
            error.kind = ErrorKind::ArchivePasswordRequired;
        }
        error
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    pub modified: SystemTime,
    pub is_dir: bool,
}
impl Stamp {
    pub fn read(p: &Path) -> Result<Self, OpError> {
        let m = std::fs::symlink_metadata(p).map_err(|e| OpError::io(e, p))?;
        Self::from_metadata(&m, p)
    }
    /// Stamp from metadata already in hand (e.g. a directory entry's own data).
    pub fn from_metadata(m: &std::fs::Metadata, p: &Path) -> Result<Self, OpError> {
        Ok(Self {
            size: m.len(),
            modified: m.modified().map_err(|e| OpError::io(e, p))?,
            is_dir: m.is_dir(),
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// Entries in creation order relative to a freshly created root. None denotes a directory.
    Extracted {
        root: PathBuf,
        entries: std::sync::Arc<[(PathBuf, Option<Stamp>)]>,
    },
    RemovedDirectory {
        path: PathBuf,
    },
    Created {
        path: PathBuf,
        stamp: Stamp,
        empty_only: bool,
    },
    Moved {
        from: PathBuf,
        to: PathBuf,
    },
    Recycled {
        path: PathBuf,
        id: Vec<u8>,
    },
    Replaced {
        path: PathBuf,
        id: Vec<u8>,
    },
    Rename(RenameRecord),
    BatchRename(Vec<RenameRecord>),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub spec: Box<JobSpec>,
    pub changes: Vec<Change>,
    /// The conflict answers the job ran with: a redo re-runs the spec with them
    /// and asks only about conflicts they do not cover (legacy redo kept the
    /// original conflict strategy).
    pub answers: Vec<crate::planner::Answer>,
}
impl From<RenameRecord> for Record {
    fn from(r: RenameRecord) -> Self {
        Self {
            spec: Box::new(JobSpec::Rename {
                source: r.old_path.clone(),
                new_name: r.new_name().to_string_lossy().into_owned(),
            }),
            changes: vec![Change::Rename(r)],
            answers: vec![],
        }
    }
}
/// Private operation code: the item survived and needs a separate user decision.
pub const NOT_RECYCLABLE: u32 = 0xA007_0001;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeleteResult {
    Deleted { bin_id: Option<Vec<u8>> },
    NotRecyclable,
    Missing,
    Failed { code: u32, message: String },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreResult {
    pub id: Vec<u8>,
    pub result: Result<PathBuf, OpError>,
}
/// No COM object crosses this interface. Results are in input order, one per item.
pub trait ShellOps: Send + Sync + 'static {
    fn remote_connections(&self) -> Option<std::sync::Arc<oriel_fs::remote::Table>> {
        oriel_fs::remote::Service::connections()
    }
    fn copy_sources(
        &self,
        sources: Vec<PathBuf>,
        _control: &Control,
    ) -> Result<Vec<PathBuf>, OpError> {
        Ok(sources)
    }
    fn delete(
        &self,
        paths: &[PathBuf],
        recycle: bool,
        progress: &mut dyn FnMut(Progress),
        cancel: &dyn Fn() -> bool,
    ) -> Vec<DeleteResult>;
    fn recycle_only(
        &self,
        paths: &[PathBuf],
        progress: &mut dyn FnMut(Progress),
        cancel: &dyn Fn() -> bool,
    ) -> Vec<DeleteResult> {
        self.delete(paths, true, progress, cancel)
    }
    fn restore(&self, ids: &[Vec<u8>]) -> Vec<RestoreResult>;
    fn create_shortcut(&self, target: &Path, lnk: &Path, working_dir: &Path)
        -> Result<(), OpError>;
    fn can_recycle(&self, path: &Path) -> bool;
    /// Virtual-file paste (RDP / Outlook): created paths (folders first) and the
    /// per-file failures. Default: unsupported (test backends).
    fn paste_virtual(
        &self,
        dest: &Path,
        progress: &mut dyn FnMut(Progress),
        cancel: &dyn Fn() -> bool,
    ) -> Result<(Vec<PathBuf>, Vec<OpError>), OpError> {
        let _ = (progress, cancel);
        Err(OpError::new(
            50,
            dest,
            "virtual files are not supported here",
        ))
    }
}
#[derive(Default)]
struct State {
    paused: bool,
    cancelled: bool,
    paused_at: Option<Instant>,
    paused_time: Duration,
}
#[derive(Default)]
pub struct Control {
    state: Mutex<State>,
    changed: Condvar,
    token: oriel_fs::CancellationToken,
}
impl Control {
    pub fn pause(&self) {
        let mut s = lock(&self.state);
        if !s.paused && !s.cancelled {
            s.paused = true;
            s.paused_at = Some(Instant::now());
        }
    }
    pub fn resume(&self) {
        let mut s = lock(&self.state);
        if let Some(t) = s.paused_at.take() {
            s.paused_time += t.elapsed();
        }
        s.paused = false;
        self.changed.notify_all();
    }
    pub fn cancel(&self) {
        self.token.cancel();
        lock(&self.state).cancelled = true;
        self.resume();
    }
    pub fn cancelled(&self) -> bool {
        lock(&self.state).cancelled
    }
    pub(crate) fn token(&self) -> &oriel_fs::CancellationToken {
        &self.token
    }
    pub fn paused(&self) -> bool {
        lock(&self.state).paused
    }
    pub fn paused_time(&self) -> Duration {
        let s = lock(&self.state);
        s.paused_time + s.paused_at.map_or(Duration::ZERO, |t| t.elapsed())
    }
    pub fn checkpoint(&self) -> bool {
        let mut s = lock(&self.state);
        while s.paused && !s.cancelled {
            s = self.changed.wait(s).unwrap_or_else(|e| e.into_inner());
        }
        !s.cancelled
    }
}
#[derive(Clone, Debug)]
pub struct Outcome {
    pub success: bool,
    pub affected_paths: Vec<PathBuf>,
    pub errors: Vec<OpError>,
    pub error_summary: Option<String>,
    pub cancelled: bool,
    pub record: Option<Record>,
    /// Incomplete undo: replace the undo stack top with these remaining changes.
    pub undo_remaining: Option<Record>,
    pub log: LogEntry,
}
pub fn panel_visible(delete: bool, items: usize, folder: bool, bytes: u64) -> bool {
    items > 10 || folder || (!delete && bytes > 50 * 1024 * 1024)
}
pub fn auto_remove_delay(files: usize, percent: f64) -> Duration {
    Duration::from_millis(if files <= 10 && percent >= 100.0 {
        300
    } else {
        1000
    })
}
pub fn summarize(errors: &[OpError], partial: bool, prefix: &str) -> Option<String> {
    let failures = errors.iter().filter(|e| e.code != NOT_RECYCLABLE);
    let count = failures.clone().count();
    if count == 0 {
        return None;
    }
    let mut s = failures
        .take(3)
        .map(|e| format!("{}: {} ({})", e.path.display(), e.message, e.code))
        .collect::<Vec<_>>()
        .join("\n");
    if count > 3 {
        s.push_str(&format!("\n... (+{})", count - 3));
    }
    Some(if partial {
        format!("{prefix}:\n{s}")
    } else {
        s
    })
}

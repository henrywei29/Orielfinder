use super::*;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::Read,
    os::windows::fs::OpenOptionsExt,
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 8 * 1024 * 1024;

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn lock(paths: &AppPaths) -> io::Result<File> {
    fs::create_dir_all(&paths.data)?;
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(paths.data.join("download-tasks.lock"))
        .map_err(|e| match e.raw_os_error() {
            Some(32) => io::Error::new(
                io::ErrorKind::AlreadyExists,
                "download service already running",
            ),
            _ => e,
        })
}

#[derive(Clone, Debug)]
pub(super) struct Record {
    pub path: PathBuf,
    pub id: FileId,
    pub size: u64,
    pub modified: u64,
    pub marked: bool,
}

// Deadlines use the monotonic clock and deliberately never enter the journal.
#[derive(Clone, Copy, Debug)]
pub(super) struct Retry {
    pub started: Instant,
    pub due: Instant,
    attempt: usize,
}

impl Retry {
    pub fn schedule(state: &mut Option<Self>) -> bool {
        let now = Instant::now();
        let retry = state.get_or_insert(Self {
            started: now,
            due: now,
            attempt: 0,
        });
        let limit = retry.started + std::time::Duration::from_secs(1800);
        if now >= limit {
            *state = None;
            return false;
        }
        let seconds = [1, 5, 30, 120, 300][retry.attempt.min(4)];
        retry.attempt += 1;
        retry.due = limit.min(now + std::time::Duration::from_secs(seconds));
        true
    }
}

#[derive(Clone, Debug)]
pub(super) struct Place {
    pub folder: PathBuf,
    pub phase: Phase,
    pub issue: Option<Issue>,
    // Set before publishing. A matching final identity proves the rename happened.
    pub output: Option<Record>,
    pub temp: Option<PathBuf>,
    pub owned: Option<FileId>,
    pub retry: Option<Retry>,
}

impl Place {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            phase: Phase::Waiting,
            issue: None,
            output: None,
            temp: None,
            owned: None,
            retry: None,
        }
    }

    pub fn ready(&self) -> bool {
        self.phase == Phase::Waiting && self.retry.is_none_or(|r| Instant::now() >= r.due)
    }

    pub fn fail(&mut self, issue: Issue) {
        self.phase = if issue == Issue::Busy && Retry::schedule(&mut self.retry) {
            Phase::Waiting
        } else if matches!(
            issue,
            Issue::Disconnected
                | Issue::WrongVolume
                | Issue::UnknownVolume
                | Issue::AmbiguousVolume
        ) {
            self.retry = None;
            Phase::Offline
        } else {
            Phase::Failed
        };
        self.issue = Some(issue);
    }

    pub fn finish(&mut self) {
        self.retry = None;
        self.temp = None;
        self.owned = None;
        self.phase = Phase::Done;
        self.issue = None;
    }
}

#[derive(Debug)]
pub(super) struct Task {
    pub original: Record,
    pub places: Vec<Place>,
    pub moved: bool,
    pub deleting: bool,
    pub retry_delete: Option<Retry>,
    pub notified_failure: bool,
    pub retained: Option<Issue>,
    // Present from the undo request until history expires.
    pub back: Option<Place>,
    pub ended: Option<u64>,
}

impl Task {
    pub fn current(&self) -> &Record {
        if self.moved {
            self.places[0].output.as_ref().expect("published primary")
        } else {
            &self.original
        }
    }

    pub fn place(&self, slot: usize) -> &Place {
        self.places
            .get(slot)
            .unwrap_or_else(|| self.back.as_ref().expect("undo slot"))
    }

    pub fn place_mut(&mut self, slot: usize) -> &mut Place {
        self.places
            .get_mut(slot)
            .unwrap_or_else(|| self.back.as_mut().expect("undo slot"))
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            id: self.original.id,
            name: self
                .original
                .path
                .file_name()
                .unwrap_or_default()
                .to_owned(),
            original: self.original.path.clone(),
            size: self.original.size,
            targets: self.places.iter().map(Destination::from).collect(),
            retained: self.retained,
            moved: self.moved,
            finished: self.ended.is_some(),
            restore: self.back.as_ref().map(Destination::from),
        }
    }
}

#[derive(Default)]
pub(super) struct Book {
    pub bindings: BTreeMap<PathBuf, (u32, PathBuf)>,
    pub tasks: Vec<Task>,
}

// Keep only file facts and operation state. Never serialize Download, Rule or ADS data.
type Identity = (u64, [u8; 16]);
type FileRow = (PathBuf, Identity, u64, u64, bool);
type PlaceRow = (
    PathBuf,
    String,
    Option<String>,
    Option<FileRow>,
    Option<PathBuf>,
    Option<Identity>,
);
type TaskRow = (
    FileRow,
    Vec<PlaceRow>,
    bool,
    bool,
    Option<String>,
    Option<PlaceRow>,
    Option<u64>,
);

fn identity(id: FileId) -> Identity {
    (id.volume, id.number)
}
fn decode_id((volume, number): Identity) -> FileId {
    FileId { volume, number }
}

impl Record {
    fn row(&self) -> FileRow {
        (
            self.path.clone(),
            identity(self.id),
            self.size,
            self.modified,
            self.marked,
        )
    }

    fn decode((path, id, size, modified, marked): FileRow) -> Self {
        Self {
            path,
            id: decode_id(id),
            size,
            modified,
            marked,
        }
    }
}

fn issue_name(issue: Option<Issue>) -> Option<String> {
    issue.map(|e| format!("{e:?}"))
}

fn read_issue(name: Option<String>) -> Option<Option<Issue>> {
    use Issue::*;
    let Some(name) = name else { return Some(None) };
    [
        Busy,
        Disconnected,
        WrongVolume,
        AmbiguousVolume,
        UnknownVolume,
        Folder,
        SourceChanged,
        NoSpace,
        Copy,
        Unmarked,
        Verification,
        Cleanup,
        Restore,
        Recycle,
        ChangedCopy,
        Journal,
    ]
    .into_iter()
    .find(|v| format!("{v:?}") == name)
    .map(Some)
}

impl Place {
    fn row(&self) -> PlaceRow {
        (
            self.folder.clone(),
            format!("{:?}", self.phase),
            issue_name(self.issue),
            self.output.as_ref().map(Record::row),
            self.temp.clone(),
            self.owned.map(identity),
        )
    }

    fn decode((folder, state, reason, output, temp, owned): PlaceRow) -> Option<Self> {
        use Phase::*;
        let phase = [
            Waiting, Copying, Done, Offline, Failed, Paused, Cancelled, Recycling, Recycled, Kept,
            Returned,
        ]
        .into_iter()
        .find(|v| format!("{v:?}") == state)?;
        if !folder.is_absolute()
            || (owned.is_some() && temp.is_none())
            || temp.as_ref().is_some_and(|p| !is_temp(p))
            || (matches!(phase, Done | Recycling | Recycled | Kept | Returned) && output.is_none())
        {
            return None;
        }
        Some(Self {
            folder,
            phase,
            issue: read_issue(reason)?,
            output: output.map(Record::decode),
            temp,
            owned: owned.map(decode_id),
            retry: None,
        })
    }
}

pub(super) fn is_temp(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with(".oriel-") && n.ends_with(".tmp"))
}

impl Book {
    pub fn load(paths: &AppPaths) -> io::Result<Self> {
        for delay in [2, 8, 32] {
            match Self::read(paths) {
                Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                    thread::sleep(std::time::Duration::from_millis(delay));
                }
                result => return result,
            }
        }
        Self::read(paths)
    }

    fn read(paths: &AppPaths) -> io::Result<Self> {
        let mut bytes = Vec::new();
        match File::open(paths.download_tasks()) {
            Ok(file) => {
                file.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        }
        let mut book = Self::decode(&bytes).unwrap_or_default();
        for t in &mut book.tasks {
            t.notified_failure = t.needs_attention();
        }
        Ok(book)
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > LIMIT {
            return None;
        }
        let mut value: Value = serde_json::from_slice(bytes).ok()?;
        let bindings: BTreeMap<PathBuf, (u32, PathBuf)> =
            serde_json::from_value(value.get_mut("folders")?.take()).ok()?;
        if bindings.values().any(|(serial, rel)| {
            *serial == 0
                || rel
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
        }) {
            return None;
        }
        let rows: Vec<TaskRow> = serde_json::from_value(value.get_mut("tasks")?.take()).ok()?;
        let mut tasks = Vec::new();
        for (file, targets, moved, deleting, reason, undo, ended) in rows {
            let original = Record::decode(file);
            let places: Vec<_> = targets
                .into_iter()
                .map(Place::decode)
                .collect::<Option<_>>()?;
            if original.path.file_name().is_none()
                || !original.path.is_absolute()
                || places.is_empty()
                || ((moved || deleting) && places[0].output.is_none())
            {
                return None;
            }
            let back = match undo {
                Some(p) => Some(Place::decode(p)?),
                None => None,
            };
            tasks.push(Task {
                original,
                places,
                moved,
                deleting,
                retry_delete: None,
                notified_failure: false,
                retained: read_issue(reason)?,
                back,
                ended,
            });
        }
        Some(Self { bindings, tasks })
    }

    fn encode(&self) -> io::Result<Vec<u8>> {
        let rows: Vec<TaskRow> = self
            .tasks
            .iter()
            .map(|t| {
                (
                    t.original.row(),
                    t.places.iter().map(Place::row).collect(),
                    t.moved,
                    t.deleting,
                    issue_name(t.retained),
                    t.back.as_ref().map(Place::row),
                    t.ended,
                )
            })
            .collect();
        Ok(serde_json::to_vec(
            &json!({"folders": self.bindings, "tasks": rows}),
        )?)
    }

    pub fn make_room(&mut self) -> io::Result<bool> {
        const SOFT_LIMIT: usize = LIMIT - 1024 * 1024;
        while self.encode()?.len() > SOFT_LIMIT {
            let oldest = self
                .tasks
                .iter()
                .enumerate()
                .filter_map(|(i, t)| Some((t.ended?, i)))
                .min();
            let Some((_, i)) = oldest else {
                return Ok(false);
            };
            self.tasks.remove(i);
        }
        Ok(true)
    }

    pub fn save(&self, paths: &AppPaths) -> io::Result<()> {
        let bytes = self.encode()?;
        if bytes.len() > LIMIT {
            return Err(io::Error::other("download history full"));
        }
        // ReplaceFile can briefly report ERROR_UNABLE_TO_REMOVE_REPLACED
        // immediately after reopening the journal. Keep the same atomic writer.
        for delay in [2, 8, 32] {
            match paths.save_download_tasks(&bytes) {
                Err(e)
                    if e.get_ref()
                        .and_then(|cause| cause.downcast_ref::<windows::core::Error>())
                        .is_some_and(|error| {
                            matches!(error.code().0 as u32, 0x80070497 | 0x80070020)
                        }) =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(delay));
                }
                result => return result,
            }
        }
        paths.save_download_tasks(&bytes)
    }

    pub fn prune(&mut self, days: u32) {
        let cutoff = now().saturating_sub(u64::from(days.clamp(1, 90)) * 86400);
        self.tasks
            .retain(|task| task.ended.is_none_or(|time| time > cutoff));
    }
}

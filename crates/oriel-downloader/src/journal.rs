use super::*;
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::Instant,
};

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_READ_ATTRIBUTES: u32 = 0x80;
const FILE_SHARE_READ_WRITE_DELETE: u32 = 7;

pub(super) type ExistingStamp = (FileId, u64, u64);

#[derive(Clone, Copy)]
pub(super) struct CandidateWatch {
    pub stamp: ExistingStamp,
    since: Instant,
    pub verified: bool,
}

pub(super) struct CandidatePoll {
    pub id: u64,
    path: PathBuf,
    pre_existing: Option<ExistingStamp>,
    watch: Option<CandidateWatch>,
    missing_since: Option<Instant>,
}

pub(super) fn file_stamp_shared(path: &Path) -> Option<ExistingStamp> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ_WRITE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    stamp_from_file(&file)
}

pub(super) fn file_stamp_exclusive(path: &Path) -> Option<ExistingStamp> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    stamp_from_file(&file)
}

fn stamp_from_file(file: &File) -> Option<ExistingStamp> {
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return None;
    }
    let id = oriel_downloads::file_id(file).ok()?;
    Some((id, meta.len(), meta.last_write_time()))
}

pub(super) fn has_sidecar_temp(path: &Path) -> bool {
    [path.file_name(), path.file_stem()]
        .into_iter()
        .flatten()
        .any(|base| {
            [".mdm.json", ".aria2", ".crdownload", ".part", ".tmp"]
                .iter()
                .any(|ext| {
                    let mut name = base.to_owned();
                    name.push(ext);
                    !path
                        .file_name()
                        .is_some_and(|leaf| leaf.eq_ignore_ascii_case(&name))
                        && !matches!(path.with_file_name(name).try_exists(), Ok(false))
                })
        })
}

#[derive(Default, Clone)]
pub(super) struct Task {
    pub id: u64,
    pub folder: PathBuf,
    pub site: String,
    pub name: Option<String>,
    pub size: u64,
    pub phase: Phase,
    pub ended: u64,
    pub marked: bool,
    pub owned: Option<FileId>,
    pub adopted: Option<FileId>,
    pub host: String,
    pub hint: Option<String>,
    pub link: Vec<u8>,
    pub checkpoint: Vec<u8>,
    pub total: Option<u64>,
    pub resumable: bool,
    pub replacing: bool,
    pub generation: u64,
    pub publishing: Option<PathBuf>,
    pub volume: Option<u64>,
    pub network_delay: u64,
    pub from_browser: bool,
    pub form: bool,
    pub backend: Selection,
    pub external_id: Option<String>,
    pub external_accepted: bool,
    pub external_paused: bool,
    pub external_retry: u64,
    pub backend_wait: Option<Failure>,
    pub pre_existing: Option<ExistingStamp>,
    pub candidate: Option<CandidateWatch>,
    pub candidate_due: Option<Instant>,
    pub candidate_missing_since: Option<Instant>,
    /// Only here, never in a row of the journal.
    pub identity: Option<Arc<fetch::Identity>>,
    /// The earlier task that began the part, see `continue_as`.
    pub part_id: Option<u64>,
}

impl Task {
    pub fn new(request: Request) -> io::Result<Self> {
        if !request.folder.is_absolute() || request.folder.to_str().is_none() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let host = host(&request.url)?;
        let site = match request.site {
            Some(site) => {
                oriel_downloads::normalize_host(&site).map_err(|_| io::ErrorKind::InvalidInput)?
            }
            None => host.clone(),
        };
        let hint = request.name.as_deref().and_then(fetch::safe_leaf);
        Ok(Self {
            id: request.id,
            host,
            site,
            folder: request.folder,
            link: fetch::protect(request.url.as_bytes())?,
            name: hint.clone(),
            hint,
            ..Default::default()
        })
    }

    /// A broken or expired journal can leave unrelated parts behind.
    pub fn skip_foreign_parts(&mut self) -> io::Result<()> {
        while self.part().try_exists()? {
            self.generation = self.generation.wrapping_add(1);
        }
        Ok(())
    }

    pub fn part(&self) -> PathBuf {
        self.folder.join(format!(
            ".{}-{}.oriel.part",
            self.part_id.unwrap_or(self.id),
            self.generation
        ))
    }

    pub fn path(&self) -> PathBuf {
        self.folder.join(self.name.as_deref().unwrap_or_default())
    }

    pub fn plain_link(&self) -> Option<String> {
        String::from_utf8(fetch::unprotect(&self.link).ok()?).ok()
    }

    pub fn is_handoff_receipt(&self) -> bool {
        matches!(self.phase, Phase::HandedOff { .. }) && self.ended != 0
    }

    pub fn is_remote_cancellation(&self) -> bool {
        self.phase == Phase::Cancelling && !matches!(self.backend, Selection::BuiltIn)
    }

    fn restore_reservation(&self) -> Option<PathBuf> {
        self.name.as_ref()?;
        let external = !matches!(self.backend, Selection::BuiltIn);
        let needs_path = self.watches_candidate()
            || external && self.phase == Phase::Complete && self.owned.is_some()
            || self.external_id.is_some()
                && matches!(
                    self.phase,
                    Phase::Queued | Phase::RetryAt(_) | Phase::Paused
                );
        needs_path.then(|| self.path())
    }

    fn keeps_reservation(&self) -> bool {
        !matches!(self.backend, Selection::BuiltIn)
            && !matches!(self.phase, Phase::Failed(_) | Phase::Cancelling)
            && !self.is_handoff_receipt()
            && (self.phase != Phase::Complete || self.owned.is_some())
    }

    pub fn discard(&mut self) -> io::Result<()> {
        if let Some(id) = self.owned {
            match oriel_downloads::discard_part(&self.part(), id) {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                    ) => {}
                result => result?,
            }
        }
        self.reset_part();
        Ok(())
    }

    pub fn requeue(&mut self) {
        self.network_delay = 0;
        self.external_retry = 0;
        self.phase = Phase::Queued;
    }

    /// Nothing will ask the site again unless the user does something.
    fn is_over(&self) -> bool {
        matches!(
            self.phase,
            Phase::Complete | Phase::Failed(_) | Phase::Cancelling | Phase::HandedOff { .. }
        )
    }

    pub(super) fn candidate_poll(&self, at: Instant) -> Option<CandidatePoll> {
        if !self.watches_candidate() || self.candidate_due.is_some_and(|due| due > at) {
            return None;
        }
        Some(CandidatePoll {
            id: self.id,
            path: self.path(),
            pre_existing: self.pre_existing,
            watch: self.candidate,
            missing_since: self.candidate_missing_since,
        })
    }

    pub(super) fn watches_candidate(&self) -> bool {
        matches!(self.phase, Phase::HandedOff { .. })
            && !self.is_handoff_receipt()
            && self.name.is_some()
    }

    pub fn waits_for_click(&self) -> bool {
        self.from_browser
            && matches!(
                self.phase,
                Phase::Failed(Failure::ClickAgain) | Phase::WaitingForBrowser
            )
    }

    /// Takes over everything from a new click, but keeps the bytes.
    pub fn continue_as(&mut self, new: Task) {
        self.part_id = Some(self.part_id.unwrap_or(self.id));
        self.id = new.id;
        self.link = new.link;
        self.host = new.host;
        self.identity = new.identity;
        self.replacing = true;
        self.network_delay = 0;
        self.phase = new.phase;
    }

    /// The scheduler removes the part and then the row.
    pub fn give_up(&mut self) {
        self.publishing = None;
        self.link.clear();
        self.checkpoint.clear();
        self.phase = Phase::Cancelling;
    }

    pub fn reset_part(&mut self) {
        self.owned = None;
        self.generation = self.generation.wrapping_add(1);
        self.replacing = false;
        self.publishing = None;
        self.size = 0;
        self.total = None;
        self.resumable = false;
        self.checkpoint.clear();
    }

    pub fn complete(&mut self, path: PathBuf) -> io::Result<()> {
        let (id, size) = self.published_file(&path)?;
        self.record_completion(&path, id, size);
        Ok(())
    }

    pub(super) fn record_completion(&mut self, path: &Path, id: FileId, size: u64) {
        self.owned = Some(id);
        self.name = path.file_name().and_then(|s| s.to_str()).map(str::to_owned);
        self.size = size;
        self.total = Some(size);
        self.phase = Phase::Complete;
        self.ended = now();
        self.publishing = None;
        self.link.clear();
        self.checkpoint.clear();
    }

    pub(super) fn published_file(&self, path: &Path) -> io::Result<(FileId, u64)> {
        let file = File::open(path)?;
        let id = oriel_downloads::file_id(&file)?;
        let size = file.metadata()?.len();
        if self
            .owned
            .is_some_and(|owned| owned != id || self.size != size)
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok((id, size))
    }

    fn row(&self) -> Value {
        let mut row = json!({
            "id": self.id, "folder": self.folder, "name": self.name,
            "site": self.site, "size": self.size,
        });
        if let Some(id) = self.owned {
            row["file"] = json!((id.volume, id.number, self.marked));
        }
        if let Some(backend) = self.backend.row() {
            row["backend"] = backend;
        }
        if self.form {
            row["form"] = json!(true);
        }
        if self.from_browser {
            row["browser"] = json!(true);
        }
        if self.phase == Phase::Complete {
            if let Some(id) = self.adopted {
                row["adopted"] = json!((id.volume, id.number));
            }
            row["finished"] = json!(self.ended);
            return row;
        }
        // Local process backoff resets on restart; HTTP Retry-After deadlines survive.
        row["phase"] = match self.phase {
            // A process can exit after spawning the command but before recording its result.
            Phase::Downloading
                if matches!(self.backend, Selection::Idm(_) | Selection::Custom(_)) =>
            {
                phase_row(Phase::Failed(Failure::ExternalUncertain))
            }
            Phase::RetryAt(_) if self.network_delay != 0 || self.external_retry != 0 => {
                phase_row(Phase::Queued)
            }
            phase => phase_row(phase),
        };
        row["link"] = json!(self.link);
        row["resume"] = json!(self.checkpoint);
        row["host"] = json!(self.host);
        row["hint"] = json!(self.hint);
        row["total"] = json!(self.total);
        row["resumable"] = json!(self.resumable);
        row["replacing"] = json!(self.replacing);
        row["generation"] = json!(self.generation);
        row["publishing"] = json!(self.publishing);
        row["volume"] = json!(self.volume);
        if let Some(id) = self.part_id {
            row["part"] = json!(id);
        }
        if let Some(id) = &self.external_id {
            row["gid"] = json!(id);
            row["accepted"] = json!(self.external_accepted);
            row["remote_paused"] = json!(self.external_paused);
        }
        if self.is_remote_cancellation() {
            row["cancelled_at"] = json!(self.ended);
        }
        if matches!(self.phase, Phase::HandedOff { .. }) {
            if let Some((id, size, modified)) = self.pre_existing {
                row["pre_existing"] = json!((id.volume, id.number, size, modified));
            }
            if self.is_handoff_receipt() {
                row["handed_off_at"] = json!(self.ended);
            }
        }
        row
    }

    fn decode(mut row: Value) -> Option<Self> {
        macro_rules! read {
            ($field:literal) => {
                serde_json::from_value(row.get_mut($field)?.take()).ok()?
            };
        }
        let mut task = Task {
            id: read!("id"),
            folder: read!("folder"),
            name: read!("name"),
            site: read!("site"),
            size: read!("size"),
            backend: Selection::decode(row.get("backend"))?,
            form: row.get("form").and_then(Value::as_bool).unwrap_or(false),
            from_browser: row.get("browser").is_some(),
            ..Default::default()
        };
        if !task.folder.is_absolute()
            || task.site.contains(['/', '?', '\\', '#', '@'])
            || task
                .name
                .as_ref()
                .is_some_and(|n| fetch::safe_leaf(n).as_ref() != Some(n))
        {
            return None;
        }
        if let Some(value) = row.get_mut("file") {
            let (volume, number, marked) = serde_json::from_value(value.take()).ok()?;
            task.owned = Some(FileId { volume, number });
            task.marked = marked;
        }
        if let Some(ended) = row.get("finished") {
            task.name.as_ref()?;
            if let Some(value) = row.get("adopted") {
                let (volume, number) = serde_json::from_value(value.clone()).ok()?;
                task.adopted = Some(FileId { volume, number });
            }
            task.ended = ended.as_u64()?;
            task.phase = Phase::Complete;
            task.total = Some(task.size);
            return Some(task);
        }
        task.phase = decode_phase(row.get("phase")?)?;
        task.host = read!("host");
        task.hint = read!("hint");
        task.link = read!("link");
        task.checkpoint = read!("resume");
        task.total = read!("total");
        task.resumable = read!("resumable");
        task.replacing = read!("replacing");
        task.generation = read!("generation");
        task.volume = read!("volume");
        task.publishing = read!("publishing");
        task.part_id = row.get("part").and_then(Value::as_u64);
        if let Some(gid) = row.get("gid") {
            let gid = gid.as_str()?;
            if !matches!(task.backend, Selection::Aria2(_)) || !aria2::valid_gid(gid) {
                return None;
            }
            task.external_id = Some(gid.to_owned());
            task.external_accepted = row.get("accepted")?.as_bool()?;
            task.external_paused = row.get("remote_paused")?.as_bool()?;
        }
        if matches!(task.phase, Phase::HandedOff { .. }) {
            if let Some(value) = row.get_mut("pre_existing") {
                let (volume, number, size, modified) = serde_json::from_value(value.take()).ok()?;
                task.pre_existing = Some((FileId { volume, number }, size, modified));
            }
            task.ended = row
                .get("handed_off_at")
                .and_then(Value::as_u64)
                .unwrap_or(0);
        }
        if task.is_remote_cancellation() {
            task.ended = row
                .get("cancelled_at")
                .and_then(Value::as_u64)
                .filter(|&at| at != 0)
                .unwrap_or_else(now);
        }
        if task
            .publishing
            .as_ref()
            .is_some_and(|p| p.parent() != Some(&task.folder) || task.owned.is_none())
            || task
                .hint
                .as_ref()
                .is_some_and(|n| fetch::safe_leaf(n).as_ref() != Some(n))
            || task.host.contains(['/', '?', '\\', '#', '@'])
            || (matches!(task.phase, Phase::HandedOff { .. })
                && matches!(task.backend, Selection::BuiltIn | Selection::Aria2(_)))
        {
            return None;
        }
        if task.form && task.phase != Phase::Cancelling {
            task.phase = Phase::Failed(match task.phase {
                Phase::Failed(reason) => reason.for_form(),
                _ => Failure::ClickAgain,
            });
            task.resumable = false;
        }
        Some(task)
    }
}

impl CandidatePoll {
    pub(super) fn check(
        &mut self,
        at: Instant,
        stable_for: Duration,
        interval: Duration,
    ) -> Instant {
        let Some(stamp) = file_stamp_shared(&self.path) else {
            self.watch = None;
            let since = *self.missing_since.get_or_insert(at);
            let delay = if at.duration_since(since) < Duration::from_secs(600) {
                interval * 2
            } else {
                Duration::from_secs(30)
            };
            return at + delay;
        };
        self.missing_since = None;
        if self.pre_existing == Some(stamp) || has_sidecar_temp(&self.path) {
            self.watch = None;
            return at + interval;
        }
        let mut watch = self
            .watch
            .filter(|watch| watch.stamp == stamp)
            .unwrap_or(CandidateWatch {
                stamp,
                since: at,
                verified: false,
            });
        if !watch.verified && at.duration_since(watch.since) >= stable_for {
            watch.verified = file_stamp_exclusive(&self.path) == Some(stamp);
            if !watch.verified {
                watch.since = at;
            }
        }
        self.watch = Some(watch);
        at + interval
    }

    pub(super) fn apply(self, task: &mut Task, due: Instant) {
        if task.watches_candidate() && task.path() == self.path {
            task.candidate = self.watch;
            task.candidate_due = Some(due);
            task.candidate_missing_since = self.missing_since;
            task.phase = Phase::HandedOff {
                likely_complete: self.watch.is_some_and(|watch| watch.verified),
            };
        }
    }
}

fn phase_row(phase: Phase) -> Value {
    match phase {
        // The next process has no sign-in, so it finds out again that it must wait.
        Phase::Queued | Phase::Downloading | Phase::WaitingForBrowser => json!("queued"),
        Phase::HandedOff { .. } => json!("handed_off"),
        Phase::Paused => json!("paused"),
        Phase::Cancelling => json!("cancelling"),
        Phase::RetryAt(at) => json!({"retry":at}),
        Phase::Failed(Failure::Http(code)) => json!({"http":code}),
        Phase::Failed(reason) => json!(format!("{reason:?}")),
        Phase::Complete => unreachable!(),
    }
}

fn decode_phase(value: &Value) -> Option<Phase> {
    if let Some(time) = value.get("retry") {
        return Some(Phase::RetryAt(time.as_u64()?));
    }
    if let Some(code) = value.get("http") {
        return Some(Phase::Failed(Failure::Http(
            code.as_u64()?.try_into().ok()?,
        )));
    }
    Some(match value.as_str()? {
        "queued" => Phase::Queued,
        "handed_off" => Phase::HandedOff {
            likely_complete: false,
        },
        "paused" => Phase::Paused,
        "cancelling" => Phase::Cancelling,
        "DiskFull" => Phase::Failed(Failure::DiskFull),
        "Denied" => Phase::Failed(Failure::Denied),
        "AttachmentBlocked" => Phase::Failed(Failure::AttachmentBlocked),
        "Expired" => Phase::Failed(Failure::Expired),
        "Changed" => Phase::Failed(Failure::Changed),
        "Network" => Phase::Queued,
        "Missing" => Phase::Failed(Failure::Missing),
        "Browser" => Phase::Failed(Failure::Browser),
        "ClickAgain" => Phase::Failed(Failure::ClickAgain),
        "Response" => Phase::Failed(Failure::Response),
        "Io" => Phase::Failed(Failure::Io),
        "ExternalUnavailable" => Phase::Failed(Failure::ExternalUnavailable),
        "ExternalAuthentication" => Phase::Failed(Failure::ExternalAuthentication),
        "ExternalUncertain" => Phase::Failed(Failure::ExternalUncertain),
        _ => return None,
    })
}

impl State {
    pub fn acquire(&mut self) -> io::Result<bool> {
        if self.guard.is_some() {
            return Ok(true);
        }
        fs::create_dir_all(&self.paths.data)?;
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(self.paths.data.join("downloader.lock"));
        let guard = match file {
            Err(e) if e.raw_os_error() == Some(32) => return Ok(false),
            result => result?,
        };
        let path = self.paths.downloader_queue();
        let mut tasks = match fs::read(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            result => match decode(&result?) {
                Some(tasks) => tasks,
                None => {
                    // Never use a corrupt record to identify files to remove.
                    let backup = path.with_extension(format!(
                        "broken-{}",
                        SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_nanos()
                    ));
                    fs::rename(path, backup)?;
                    Vec::new()
                }
            },
        };
        let mut expired = false;
        for task in &mut tasks {
            if task.form
                || matches!(
                    task.phase,
                    Phase::Cancelling | Phase::Complete | Phase::Failed(Failure::Expired)
                )
                || task.is_handoff_receipt()
            {
                continue;
            }
            match fetch::unprotect(&task.link) {
                Err(_) => {
                    task.phase = Phase::Failed(Failure::Expired);
                    expired = true;
                }
                Ok(link) if task.external_id.is_some() && task.name.is_none() => {
                    // Older queue rows can have a GID but no explicit filename.
                    task.name = std::str::from_utf8(&link).ok().and_then(fetch::url_leaf);
                }
                Ok(_) => {}
            }
        }
        self.guard = Some(guard);
        self.tasks = tasks;
        let reservations = self
            .tasks
            .iter()
            .filter_map(|task| task.restore_reservation().map(|path| (task.id, path)))
            .collect::<Vec<_>>();
        for (id, path) in reservations {
            self.reserve_path(id, path);
        }
        if self.prune() || expired {
            self.save()?;
        }
        Ok(true)
    }

    pub fn prune(&mut self) -> bool {
        let cutoff = now().saturating_sub(u64::from(self.config.days.clamp(1, 90)) * 86400);
        let before = self.tasks.len();
        self.tasks.retain(|t| {
            if t.phase == Phase::Complete || t.is_handoff_receipt() {
                t.owned.is_some() || t.ended > cutoff
            } else if t.is_remote_cancellation() {
                t.ended > cutoff || self.active.contains_key(&t.id)
            } else {
                true
            }
        });
        before != self.tasks.len()
    }

    pub fn save(&mut self) -> io::Result<()> {
        // Every change of phase passes through here, so no sign-in outlives its task.
        for task in self.tasks.iter_mut().filter(|t| t.is_over()) {
            task.identity = None;
        }
        let released = self
            .reservations
            .keys()
            .copied()
            .filter(|id| {
                !self
                    .tasks
                    .iter()
                    .any(|task| task.id == *id && task.keeps_reservation())
            })
            .collect::<Vec<_>>();
        for id in released {
            self.release_path(id);
        }
        let rows = self.tasks.iter().map(Task::row).collect::<Vec<_>>();
        let bytes = serde_json::to_vec(&json!({"tasks":rows}))?;
        for delay in [2, 8, 32] {
            if self.paths.save_downloader_queue(&bytes).is_ok() {
                self.dirty = false;
                return Ok(());
            }
            thread::sleep(Duration::from_millis(delay));
        }
        let result = self.paths.save_downloader_queue(&bytes);
        self.dirty = result.is_err();
        result
    }
}

fn decode(bytes: &[u8]) -> Option<Vec<Task>> {
    let mut doc: Value = serde_json::from_slice(bytes).ok()?;
    let mut tasks = Vec::new();
    let mut ids = std::collections::HashSet::new();
    for value in doc.get_mut("tasks")?.as_array_mut()? {
        let task = Task::decode(value.take())?;
        if !ids.insert(task.id) {
            return None;
        }
        tasks.push(task);
    }
    Some(tasks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_command_dispatch_is_not_queued_again() {
        let task = Task {
            folder: PathBuf::from(r"D:\fixture"),
            backend: Selection::Idm(
                Idm::new(PathBuf::from(r"D:\fixture\recorder.exe"), false).unwrap(),
            ),
            phase: Phase::Downloading,
            ..Task::default()
        };
        let restored = Task::decode(task.row()).unwrap();
        assert_eq!(restored.phase, Phase::Failed(Failure::ExternalUncertain));
    }

    #[test]
    fn legacy_row_defaults_to_built_in_and_aria2_credentials_stay_protected() {
        let folder = PathBuf::from(r"D:\fixture");
        let old = Task {
            folder,
            ..Task::default()
        }
        .row();
        assert!(old.get("backend").is_none());
        let mut task = Task::decode(old).unwrap();
        assert!(matches!(task.backend, Selection::BuiltIn));
        assert!(!task.form);

        let secret = "fixture-rpc-secret";
        task.backend = Selection::Aria2(Aria2::new(false, 6800, secret).unwrap());
        task.external_id = Some("123456789abcdef0".into());
        let row = task.row();
        assert!(!row.to_string().contains(secret));
        let restored = Task::decode(row).unwrap();
        assert_eq!(restored.external_id, task.external_id);
        assert_eq!(restored.backend.label(), "aria2");
    }

    #[test]
    fn interrupted_form_download_reopens_as_click_again() {
        let task = Task {
            folder: PathBuf::from(r"D:\fixture"),
            phase: Phase::Downloading,
            from_browser: true,
            form: true,
            ..Task::default()
        };
        let row = task.row();
        assert_eq!(row["form"], true);
        let restored = Task::decode(row).unwrap();
        assert_eq!(restored.phase, Phase::Failed(Failure::ClickAgain));
        assert!(!restored.resumable);
        assert!(restored.identity.is_none());
    }
}

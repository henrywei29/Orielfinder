use super::*;
use fetch::{Answer, Connections, Error};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
};
use trial::{Hold, Link, OnTrial};

pub(super) struct Launcher(Option<JoinHandle<Result<PathBuf, Failure>>>);

impl Launcher {
    pub(super) fn start(
        name: &str,
        launch: impl FnOnce() -> Result<PathBuf, Failure> + Send + 'static,
    ) -> io::Result<Box<dyn Running>> {
        let worker = thread::Builder::new().name(name.into()).spawn(launch)?;
        Ok(Box::new(Self(Some(worker))))
    }
}

impl Running for Launcher {
    fn pause(&mut self) {}
    fn cancel(&mut self) {}
    fn shutdown(&mut self) {}
    fn progress(&self) -> Progress {
        Progress::default()
    }

    fn finish(&mut self) -> Option<Result<PathBuf, Failure>> {
        if !self.0.as_ref()?.is_finished() {
            return None;
        }
        Some(self.0.take()?.join().unwrap_or(Err(Failure::Io)))
    }
}

pub(super) fn external_command(program: &Path) -> Command {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new(program);
    command
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub pause: bool,
    pub resume: bool,
    pub cancel: bool,
    pub progress: bool,
    pub confirm_completion: bool,
}

pub trait Backend: Send + Sync {
    fn capabilities(&self) -> Capabilities;
    fn submit(&self, task: Work) -> io::Result<Box<dyn Running>>;
    fn resume(&self, task: Work) -> io::Result<Box<dyn Running>>;
}

pub trait Running: Send {
    fn pause(&mut self);
    fn cancel(&mut self);
    fn shutdown(&mut self) {
        self.pause();
    }
    fn progress(&self) -> Progress;
    fn set_limit(&self, _bytes_per_second: u64) {}
    fn retry_at(&self) -> Option<u64> {
        None
    }
    /// An attachment check can be left to publication recovery at shutdown.
    fn is_checking_attachment(&self) -> bool {
        false
    }
    /// Non-blocking. Only a confirmed file may be returned as success.
    fn finish(&mut self) -> Option<Result<PathBuf, Failure>>;
}

pub struct Work {
    pub id: u64,
    pub url: String,
    pub part: PathBuf,
    pub name: Option<String>,
    pub limit: u64,
    pub checkpoint: Vec<u8>,
    pub replacing: bool,
    /// For the built-in downloader only. Never hand it to another program.
    pub(crate) identity: Option<Arc<fetch::Identity>>,
    pub(crate) trial: Option<OnTrial>,
    pub(crate) state: Arc<Mutex<State>>,
    #[cfg(test)]
    pub(crate) allow_loopback: bool,
}

impl std::fmt::Debug for Work {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Work")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
pub struct BuiltIn(fetch::Control);

impl Backend for BuiltIn {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            pause: true,
            resume: true,
            cancel: true,
            progress: true,
            confirm_completion: true,
        }
    }

    fn submit(&self, task: Work) -> io::Result<Box<dyn Running>> {
        Fetch::start(task, self.0.sharing_limit())
    }

    fn resume(&self, task: Work) -> io::Result<Box<dyn Running>> {
        Fetch::start(task, self.0.sharing_limit())
    }
}

pub(super) struct Fetch {
    control: Arc<fetch::Control>,
    progress: Arc<Mutex<Progress>>,
    worker: Option<JoinHandle<Result<PathBuf, Failure>>>,
    checking_attachment: Arc<AtomicBool>,
}

impl Fetch {
    fn start(task: Work, control: fetch::Control) -> io::Result<Box<dyn Running>> {
        control.set_limit(task.limit);
        let checking = Arc::new(AtomicBool::new(false));
        let flag = checking.clone();
        Self::spawn(control, checking, move |stop, view| {
            download(task, stop, view, flag)
        })
    }

    pub(super) fn recover_attachment(
        path: PathBuf,
        checkpoint: Vec<u8>,
    ) -> io::Result<Box<dyn Running>> {
        Self::spawn(
            fetch::Control::default(),
            Arc::new(AtomicBool::new(true)),
            move |_, _| {
                let resume = fetch::Resume::decode(&checkpoint).map_err(|_| Failure::Io)?;
                fetch::check_published_attachment(&path, &resume)?;
                Ok(path)
            },
        )
    }

    fn spawn(
        control: fetch::Control,
        checking_attachment: Arc<AtomicBool>,
        work: impl FnOnce(&fetch::Control, &Mutex<Progress>) -> Result<PathBuf, Failure>
            + Send
            + 'static,
    ) -> io::Result<Box<dyn Running>> {
        let control = Arc::new(control);
        let progress = Arc::new(Mutex::new(Progress::default()));
        let stop = control.clone();
        let view = progress.clone();
        let worker = thread::Builder::new()
            .name("direct-download".into())
            .spawn(move || work(&stop, &view))?;
        Ok(Box::new(Self {
            control,
            progress,
            worker: Some(worker),
            checking_attachment,
        }))
    }
}

fn download(
    mut task: Work,
    stop: &fetch::Control,
    view: &Mutex<Progress>,
    checking_attachment: Arc<AtomicBool>,
) -> Result<PathBuf, Failure> {
    let trial = task.trial.take();
    if let Some(trial) = &trial {
        if probe_external(
            &trial.external_urls,
            task.name.as_deref(),
            &trial.hold,
            stop,
        ) {
            return Err(Failure::Stopped);
        }
        if !trial.hold.is_asking() || stop.is_stopped() {
            trial.hold.decline();
            return Err(Failure::Stopped);
        }
    }
    let mut log = Log {
        state: task.state.clone(),
        id: task.id,
        hold: trial.as_ref().map(|trial| trial.hold.clone()),
        link: 0,
        checking_attachment: task.identity.is_some().then_some(checking_attachment),
    };
    let mut result = task.request(&mut log, stop, view);
    if let Some(trial) = trial {
        for link in trial.other_links {
            if !trial.hold.is_asking() {
                break;
            }
            log.link += 1;
            task.use_link(link);
            result = task.request(&mut log, stop, view);
        }
        trial.hold.decline();
    }
    result
}

fn probe_external(urls: &[String], hint: Option<&str>, hold: &Hold, stop: &fetch::Control) -> bool {
    if urls.is_empty() {
        return false;
    }
    let probe_control = fetch::Control::default();
    thread::scope(|scope| {
        scope.spawn(|| {
            if hold.probe_should_stop(Duration::from_secs(2)) {
                probe_control.cancel();
            }
        });
        for url in urls {
            if !hold.is_asking() || stop.is_stopped() || probe_control.is_stopped() {
                break;
            }
            let _ = fetch::probe_public(url, hint, &probe_control, |answer| {
                hold.wait_external(answer, url)
            });
        }
        hold.finish_probe();
        !hold.is_asking()
    })
}

impl Work {
    pub(super) fn snapshot_target(&self, name: Option<&str>) -> Option<journal::ExistingStamp> {
        let folder = self.part.parent()?;
        let path = folder.join(name?);
        journal::file_stamp_shared(&path)
    }

    pub(super) fn launch_command(
        &self,
        spawn: impl FnOnce() -> io::Result<()>,
        knows_folder: bool,
        expected_name: Option<String>,
        pre_existing: Option<journal::ExistingStamp>,
    ) -> Result<PathBuf, Failure> {
        let needs_copy = {
            let mut state = self.state.lock().unwrap();
            // The scheduler writes the dispatch to disk before releasing this lock.
            if state.dirty {
                return Err(Failure::Io);
            }
            let config = &state.config;
            let task = state
                .tasks
                .iter()
                .find(|t| t.id == self.id)
                .ok_or(Failure::Stopped)?;
            if task.phase != Phase::Downloading {
                return Err(Failure::Stopped);
            }
            let needs_copy = knows_folder && config.needs_secondary_copy(&task.site, &task.folder);
            if let Some(name) = expected_name.as_ref().filter(|_| needs_copy) {
                let path = task.folder.join(name);
                state.reserve_path(self.id, path);
            }
            needs_copy
        };
        let launched = spawn().map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => Failure::Missing,
            io::ErrorKind::PermissionDenied => Failure::Denied,
            _ => Failure::Io,
        });
        let mut state = self.state.lock().unwrap();
        let task = state.task(self.id).map_err(|_| Failure::Stopped)?;
        let cancelled = task.phase == Phase::Cancelling;
        if !cancelled {
            launched?;
        }
        task.backend_wait = None;
        task.phase = Phase::HandedOff {
            likely_complete: false,
        };
        if needs_copy && !cancelled {
            task.name = expected_name;
            task.pre_existing = pre_existing;
            task.candidate = None;
            task.candidate_due = None;
            task.candidate_missing_since = None;
        } else {
            // A cancel during spawn cannot take the request back from the process.
            // Keep a receipt for repeated submissions and browser confirmations.
            task.ended = now();
            task.link.clear();
        }
        state.save().map_err(|_| Failure::Io)?;
        Err(Failure::Stopped)
    }

    pub(super) fn complete_external(&self, reported: &Path, size: u64) -> Result<PathBuf, Failure> {
        let path = verify_external_file(
            self.part.parent().ok_or(Failure::Response)?,
            reported,
            Some(size),
            &self.url,
        )?;
        let file = File::open(&path).map_err(|_| Failure::Missing)?;
        let actual_size = file.metadata().map_err(|_| Failure::Io)?.len();
        if actual_size != size {
            return Err(Failure::Response);
        }
        let id = oriel_downloads::file_id(&file).map_err(|_| Failure::Io)?;
        drop(file);
        let marked = oriel_downloads::read_source(&path)
            .map_err(|_| Failure::Io)?
            .marked;
        let copier = self.state.lock().unwrap().config.copier.clone();
        let claimed = copier.is_some_and(|copier| copier.claim(id).is_ok());
        if !journal::file_stamp_shared(&path)
            .is_some_and(|(actual, len, _)| (actual, len) == (id, size))
        {
            return Err(Failure::Response);
        }
        let mut state = self.state.lock().unwrap();
        let task = state.task(self.id).map_err(|_| Failure::Stopped)?;
        if task.phase == Phase::Cancelling {
            return Err(Failure::Stopped);
        }
        if task
            .owned
            .is_some_and(|owned| (owned, task.size) != (id, size))
        {
            return Err(Failure::Response);
        }
        let before = task.clone();
        task.marked = marked;
        task.backend_wait = None;
        task.record_completion(&path, id, size);
        if state.save().is_err() {
            *state.task(self.id).map_err(|_| Failure::Io)? = before;
            return Err(Failure::Io);
        }
        if claimed {
            state.release_path(self.id);
        }
        Ok(path)
    }

    fn use_link(&mut self, link: Link) {
        self.url = link.url;
        self.part = link.part;
        self.checkpoint = link.checkpoint;
        self.replacing = link.replacing;
    }

    fn earlier_bytes(&self) -> Result<Option<fetch::Resume>, Failure> {
        if self.checkpoint.is_empty() {
            return Ok(None);
        }
        let mut saved = fetch::Resume::decode(&self.checkpoint).map_err(|err| match err {
            Error::PermissionDenied if self.replacing => Failure::Changed,
            Error::PermissionDenied => Failure::Expired,
            _ => Failure::Stale,
        })?;
        if self.replacing {
            saved
                .replace_link(&self.url)
                .map_err(|_| Failure::Changed)?;
        } else if !saved.can_resume() {
            return Err(Failure::Stale);
        }
        Ok(Some(saved))
    }

    fn request(
        &self,
        log: &mut Log,
        stop: &fetch::Control,
        view: &Mutex<Progress>,
    ) -> Result<PathBuf, Failure> {
        let source = fetch::Source {
            url: &self.url,
            identity: self.identity.as_deref(),
        };
        let result = fetch::download_queued(
            source,
            &self.part,
            self.name.as_deref(),
            self.earlier_bytes()?,
            stop,
            |p| {
                *view.lock().unwrap() = Progress {
                    downloaded: p.downloaded,
                    total: p.total,
                    streams: p.streams,
                    can_resume: p.can_resume,
                }
            },
            log,
        );
        result.map_err(|error| match Failure::from(error) {
            // A login page, a refusal or a link that worked only once.
            Failure::Browser | Failure::Expired if self.identity.is_some() => Failure::ClickAgain,
            failure => failure,
        })
    }
}

impl Running for Fetch {
    fn pause(&mut self) {
        self.control.pause();
    }
    fn cancel(&mut self) {
        self.control.cancel();
    }
    fn progress(&self) -> Progress {
        *self.progress.lock().unwrap()
    }
    fn set_limit(&self, rate: u64) {
        self.control.set_limit(rate);
    }
    fn retry_at(&self) -> Option<u64> {
        Some(
            self.control
                .retry_at()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_secs()
                + 1,
        )
    }
    fn finish(&mut self) -> Option<Result<PathBuf, Failure>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        Some(self.worker.take()?.join().unwrap_or(Err(Failure::Io)))
    }

    fn is_checking_attachment(&self) -> bool {
        self.checking_attachment.load(Ordering::Acquire)
    }
}

impl From<Error> for Failure {
    fn from(err: Error) -> Self {
        match err {
            Error::Changed | Error::RestartRequired => Self::Changed,
            Error::TemporaryChanged | Error::TemporaryExists => Self::Stale,
            Error::Http(401 | 403 | 410) => Self::Expired,
            Error::Http(code) => Self::Http(code),
            Error::DiskFull => Self::DiskFull,
            Error::PermissionDenied => Self::Denied,
            Error::AttachmentBlocked => Self::AttachmentBlocked,
            Error::UseBrowser => Self::Browser,
            Error::Network | Error::Transient => Self::Network,
            Error::RetryAt(at) => {
                Self::Retry(at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() + 1)
            }
            Error::Cancelled => Self::Stopped,
            Error::Io(_) => Self::Io,
            _ => Self::Response,
        }
    }
}

struct Log {
    state: Arc<Mutex<State>>,
    id: u64,
    hold: Option<Arc<Hold>>,
    /// Which link of a trial is being asked.
    link: usize,
    checking_attachment: Option<Arc<AtomicBool>>,
}

impl Log {
    fn has_task(&self) -> bool {
        self.hold.as_ref().is_none_or(|hold| hold.is_taken())
    }
}

impl fetch::Journal for Log {
    fn answered(&mut self, answer: &Answer) -> Result<Connections, Error> {
        match &self.hold {
            Some(hold) => hold.wait(answer, self.link),
            None => Ok(Connections::Several),
        }
    }

    /// Until then, the browser is quicker with its own copy.
    fn may_retry(&self) -> bool {
        self.has_task()
    }

    fn checkpoint(&mut self, file: &File, saved: &fetch::Resume) -> Result<(), Error> {
        if !self.has_task() {
            return Ok(());
        }
        let owned = oriel_downloads::file_id(file)?;
        let mut state = self.state.lock().unwrap();
        let task = state.task(self.id)?;
        task.owned = Some(owned);
        if task.phase == Phase::Cancelling {
            state.save()?;
            return Err(Error::Cancelled);
        }
        task.checkpoint = saved.encode()?;
        task.size = saved.downloaded();
        task.total = saved.total();
        task.resumable = saved.can_resume();
        task.name = task.hint.clone().or_else(|| Some(saved.name().to_owned()));
        task.replacing = false;
        task.publishing = None;
        state.save()?;
        Ok(())
    }

    fn publishing(&mut self, path: &Path, mark: fetch::Mark) -> Result<(), Error> {
        if !self.has_task() {
            return Err(Error::Cancelled);
        }
        let mut state = self.state.lock().unwrap();
        let task = state.task(self.id)?;
        if matches!(task.phase, Phase::Paused | Phase::Cancelling) {
            return Err(Error::Cancelled);
        }
        task.publishing = Some(path.to_owned());
        task.marked = mark == fetch::Mark::Written;
        state.save()?;
        Ok(())
    }

    fn published(&mut self, path: &Path, resume: &fetch::Resume) -> Result<(), Error> {
        if let Some(checking) = &self.checking_attachment {
            // The rename intent is durable, and this worker no longer changes the queue.
            checking.store(true, Ordering::Release);
            fetch::check_published_attachment(path, resume)?;
        }
        Ok(())
    }
}

pub(super) fn verify_external_file(
    folder: &Path,
    reported: &Path,
    expected_size: Option<u64>,
    url: &str,
) -> Result<PathBuf, Failure> {
    let leaf = reported
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| fetch::safe_leaf(name).as_deref() == Some(*name))
        .ok_or(Failure::Response)?;
    let path = folder.join(leaf);
    let canonical_folder = folder.canonicalize().map_err(|_| Failure::Missing)?;
    let actual = reported.canonicalize().map_err(|_| Failure::Missing)?;
    if !reported.is_absolute()
        || actual.parent() != Some(&canonical_folder)
        || path.canonicalize().ok().as_ref() != Some(&actual)
        || std::fs::symlink_metadata(&path)
            .map_err(|_| Failure::Missing)?
            .is_symlink()
    {
        return Err(Failure::Response);
    }
    let file = File::open(&actual).map_err(|_| Failure::Missing)?;
    let metadata = file.metadata().map_err(|_| Failure::Io)?;
    if !metadata.is_file() {
        return Err(Failure::Response);
    }
    let size = metadata.len();
    if expected_size.is_some_and(|expected| expected != size) {
        return Err(Failure::Response);
    }
    drop(file);
    if !oriel_downloads::read_source(&actual)
        .map_err(|_| Failure::Io)?
        .marked
    {
        if !url.is_empty() {
            fetch::check_external_attachment(&actual, url, size).map_err(Failure::from)?;
        }
    } else {
        let _ = fetch::stamp_oriel_download(&actual);
    }
    Ok(path)
}

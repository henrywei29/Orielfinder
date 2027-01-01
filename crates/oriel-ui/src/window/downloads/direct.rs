//! Access the durable queue only on the existing download-events worker.
use super::{
    browser,
    bubble::{self, Linger},
    hub, notice, platform,
    presentation::{self, Stage},
    Alert, Message, Notice, Service, UPDATE,
};
use oriel_core::{paths::AppPaths, settings::Settings};
use oriel_downloader::{
    BrowserLink, Capabilities, Click, Config, Failure, Phase, Queue, Request, Selection, UseBuiltIn,
};
use std::{
    collections::{HashMap, VecDeque},
    io,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use windows::Win32::Foundation::HWND;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Action {
    Pause,
    Resume,
    Cancel,
    Replace,
    Restart,
    Folder,
    ConfirmComplete,
    UseBuiltIn,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TaskState {
    Working,
    Waiting,
    Gone,
}

impl TaskState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Gone => "gone",
        }
    }
}

pub(super) enum Command {
    Restore,
    Settings,
    Submit(Vec<Request>),
    Replace(u64, String),
    Control(u64, Action),
    ConfirmComplete(u64),
    UseBuiltIn(u64, (super::super::registry::WindowNo, isize), bool),
    Select {
        build: Box<dyn FnOnce() -> io::Result<Selection> + Send>,
        reply: Box<dyn FnOnce(io::Result<Selection>) + Send>,
    },
    Offer {
        click: Box<Click>,
        held: mpsc::Sender<()>,
        abandoned: Arc<AtomicBool>,
    },
    Take(u64, mpsc::Sender<bool>),
    Adopt(browser::Adoption, mpsc::Sender<&'static str>),
    Decline(u64, Option<mpsc::Sender<bool>>),
    Tasks(Vec<u64>, mpsc::Sender<Vec<(u64, TaskState)>>),
    /// Which of these downloads the browser could still take back.
    Links(Vec<u64>, mpsc::Sender<Vec<BrowserLink>>),
    Supply(u64, oriel_shell::fetch::Identity, mpsc::Sender<bool>),
    Tick,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Row {
    pub id: u64,
    pub name: String,
    pub folder: PathBuf,
    pub phase: Phase,
    pub form: bool,
    pub pending_copy: bool,
    pub adopted: Option<oriel_downloads::FileId>,
    pub bytes: u64,
    pub total: Option<u64>,
    pub speed: f64,
    pub backend: String,
    pub capabilities: Capabilities,
    pub backend_wait: Option<Failure>,
    pub handoff_receipt: bool,
    pub action_pending: bool,
    pub file_not_found: bool,
    /// It was in the queue when the program started, and has neither finished, failed nor
    /// started again since then.
    pub from_last_run: bool,
    /// Such a file is in no queue. Only the browser extension shows it.
    pub browser_file: Option<BrowserFile>,
}

/// A file that the browser has kept without telling the user.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BrowserFile {
    Finished,
    /// The user wanted to save an open file into the folder where it already is.
    AlreadyThere {
        in_downloads: bool,
    },
}

impl Row {
    pub(crate) fn can_drag_download(&self) -> bool {
        self.phase == Phase::Complete && !self.pending_copy
    }

    pub(crate) fn organized<'a>(
        &self,
        tasks: &'a [oriel_downloads::Snapshot],
    ) -> Option<&'a oriel_downloads::Snapshot> {
        // A move frees the original name for another download, even one of the same size.
        if let Some(id) = self.adopted {
            return tasks.iter().find(|task| task.id == id);
        }
        let path = self.folder.join(&self.name);
        tasks.iter().find(|task| task.original == path)
    }

    fn new(task: oriel_downloader::Snapshot) -> Self {
        Self {
            id: task.id,
            name: task.name.unwrap_or(task.site),
            folder: task.folder,
            phase: task.phase,
            form: task.form,
            pending_copy: task.pending_copy,
            adopted: task.adopted,
            bytes: task.progress.downloaded,
            total: task.progress.total,
            speed: 0.,
            backend: task.backend,
            capabilities: task.capabilities,
            backend_wait: task.backend_wait,
            handoff_receipt: task.finished.is_some()
                && matches!(task.phase, Phase::HandedOff { .. }),
            action_pending: false,
            file_not_found: false,
            from_last_run: false,
            browser_file: None,
        }
    }

    pub(super) fn of_browser(
        file: BrowserFile,
        folder: PathBuf,
        name: String,
        size: Option<u64>,
    ) -> Self {
        Self {
            id: 0,
            name,
            folder,
            phase: Phase::Complete,
            form: false,
            pending_copy: false,
            adopted: None,
            bytes: size.unwrap_or(0),
            total: size,
            speed: 0.,
            backend: String::new(),
            capabilities: Capabilities::default(),
            backend_wait: None,
            handoff_receipt: false,
            action_pending: false,
            file_not_found: false,
            from_last_run: false,
            browser_file: Some(file),
        }
    }
}

#[cfg(test)]
impl Row {
    pub(crate) fn sample(id: u64, phase: Phase) -> Self {
        Self {
            id,
            name: "Atlas.pdf".into(),
            folder: r"D:\Inbox".into(),
            phase,
            form: false,
            pending_copy: false,
            adopted: None,
            bytes: 100,
            total: Some(500),
            speed: 10.,
            backend: "OrielFolder".into(),
            capabilities: Capabilities {
                pause: true,
                resume: true,
                cancel: true,
                progress: true,
                confirm_completion: true,
            },
            backend_wait: None,
            handoff_receipt: false,
            action_pending: false,
            file_not_found: false,
            from_last_run: false,
            browser_file: None,
        }
    }
}

enum PendingAction {
    Complete(mpsc::Receiver<io::Result<()>>),
    Switch(
        (super::super::registry::WindowNo, isize),
        mpsc::Receiver<io::Result<UseBuiltIn>>,
    ),
}

fn check_browser_file(
    paths: &AppPaths,
    settings: &Settings,
    file: &browser::Adoption,
) -> Result<oriel_downloads::FileId, &'static str> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    };

    if !settings
        .bool_value(oriel_core::settings::KEY_DOWNLOAD_TAKEOVER)
        .unwrap_or(false)
    {
        return Err("none");
    }
    let path = &file.path;
    let name = path.file_name().and_then(|s| s.to_str()).ok_or("none")?;
    if oriel_shell::fetch::safe_leaf(name).as_deref() != Some(name) {
        return Err("none");
    }
    // A metadata lookup alone can succeed even while another process holds an exclusive handle.
    // Use a shared handle, never follow the link and never read or modify file contents.
    let opened = std::fs::symlink_metadata(path)
        .and_then(|info| {
            if !info.is_file() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(path)
        })
        .and_then(|handle| Ok((handle.metadata()?, oriel_downloads::file_id(&handle)?)));
    match opened {
        Ok((info, _))
            if !info.is_file() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 =>
        {
            Err("none")
        }
        Ok((info, _)) if info.len() != file.size => Err("busy"),
        Ok((_, id)) => Ok(id),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // snapshot() drains the organizer's events. Consult its persisted history instead.
            let history =
                Service::history(paths, super::retention(settings)).map_err(|_| "none")?;
            history
                .iter()
                .rfind(|task| task.original == *path && task.size == file.size && task.moved)
                .map(|task| task.id)
                .ok_or("none")
        }
        Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => Err("busy"),
        Err(_) => Err("none"),
    }
}

fn config(
    paths: &AppPaths,
    settings: &Settings,
    copier: Option<oriel_downloads::Copier>,
) -> Config {
    Config {
        selection: Selection::load(paths),
        ..Config::from_settings(settings, copier)
    }
}

fn storage_error(error: &io::Error) -> bool {
    !matches!(
        error.kind(),
        io::ErrorKind::WouldBlock
            | io::ErrorKind::NotFound
            | io::ErrorKind::InvalidInput
            | io::ErrorKind::BrokenPipe
    )
}

struct View {
    rows: Mutex<Option<Arc<Vec<Row>>>>,
    active: AtomicBool,
    notice: fn(Notice),
}

impl View {
    const fn new(notice: fn(Notice)) -> Self {
        Self {
            rows: Mutex::new(None),
            active: AtomicBool::new(false),
            notice,
        }
    }

    fn rows(&self) -> Arc<Vec<Row>> {
        self.rows.lock().unwrap().clone().unwrap_or_default()
    }
}

/// Only the program that owns the queue has something to wait for.
static LINGERS: AtomicBool = AtomicBool::new(false);
static VIEW: View = View::new(notice);

pub(crate) fn rows() -> Arc<Vec<Row>> {
    VIEW.rows()
}

pub(in crate::window) fn active() -> bool {
    VIEW.active.load(Ordering::Acquire)
}

fn busy(phase: Phase, pending_copy: bool) -> bool {
    pending_copy
        || matches!(
            phase,
            Phase::Queued | Phase::RetryAt(_) | Phase::Downloading
        )
}

struct Rate {
    samples: VecDeque<(Instant, u64)>,
    last_progress: Instant,
    bytes: u64,
    speed: f64,
}

impl Rate {
    fn new(at: Instant, bytes: u64) -> Self {
        Self {
            samples: VecDeque::from([(at, bytes)]),
            last_progress: at,
            bytes,
            speed: 0.,
        }
    }

    fn sample(&mut self, now: Instant, bytes: u64) -> f64 {
        const WINDOW: Duration = Duration::from_secs(4);
        const STALL: Duration = Duration::from_secs(3);
        let idle = now.duration_since(self.last_progress);
        if bytes < self.bytes || (bytes > self.bytes && idle >= STALL) {
            *self = Self::new(now, bytes);
            return 0.;
        }
        if bytes > self.bytes {
            self.bytes = bytes;
            self.last_progress = now;
        } else if idle >= STALL {
            self.speed = 0.;
            return 0.;
        }

        let &(last, last_bytes) = self.samples.back().unwrap();
        if now.duration_since(last) < Duration::from_secs(1) {
            return self.speed;
        }
        self.samples.push_back((now, bytes));
        while now.duration_since(self.samples[1].0) >= WINDOW {
            self.samples.pop_front();
        }
        let (start, start_bytes) = self.samples[0];
        let elapsed = now.duration_since(start);
        if elapsed >= WINDOW {
            // The worker can sample late. Interpolate at the four-second boundary.
            let (next, next_bytes) = self.samples[1];
            let fraction =
                (elapsed - WINDOW).as_secs_f64() / next.duration_since(start).as_secs_f64();
            let excluded = (next_bytes - start_bytes) as f64 * fraction;
            self.speed = ((bytes - start_bytes) as f64 - excluded) / WINDOW.as_secs_f64();
        } else if bytes != last_bytes {
            // In the first window, keep the last measured rate between bursts.
            self.speed = (bytes - start_bytes) as f64 / elapsed.as_secs_f64();
        }
        self.speed
    }
}

#[derive(Default)]
pub(super) struct Worker {
    queue: Option<Queue>,
    actions: HashMap<u64, PendingAction>,
    missing: std::collections::HashSet<u64>,
    rates: HashMap<u64, Rate>,
    /// What was in the queue when it was opened, and how it stood then.
    last_run: HashMap<u64, Stage>,
    pub next: Option<Instant>,
    copy_active: bool,
    queue_active: bool,
    linger: Linger,
    lingers: bool,
}

impl Worker {
    pub(super) fn prepare_organizer(
        &mut self,
        paths: &AppPaths,
        copier: oriel_downloads::Copier,
    ) -> io::Result<bool> {
        if let Some(queue) = &mut self.queue {
            queue.set_copier(copier)?;
        } else if paths.downloader_queue().try_exists()? {
            let settings = hub::shared()
                .map(|shared| shared.store.snapshot())
                .unwrap_or_default();
            self.open_queue(paths, config(paths, &settings, Some(copier)))?;
        }
        // Only an existing queue owned by another process delays the organizer.
        Ok(!self.queue.as_ref().is_some_and(|queue| !queue.is_owner())
            || !paths.downloader_queue().try_exists()?)
    }

    fn open_queue(&mut self, paths: &AppPaths, config: Config) -> io::Result<()> {
        let queue = Queue::open(paths.clone(), config)?;
        self.last_run = queue
            .panel_snapshot()
            .into_iter()
            .map(|task| (task.id, presentation::stage(&Row::new(task))))
            .collect();
        self.queue = Some(queue);
        Ok(())
    }

    pub fn dispatch(&mut self, paths: &AppPaths, service: Option<&Service>, command: Command) {
        let Some(shared) = hub::shared() else { return };
        let settings = shared.store.snapshot();
        if self.dispatch_with(paths, &settings, service, command, notice) {
            self.sample(&super::current().tasks, &VIEW, true);
        }
    }

    pub(super) fn dispatch_with(
        &mut self,
        paths: &AppPaths,
        settings: &Settings,
        service: Option<&Service>,
        command: Command,
        mut report: impl FnMut(Notice),
    ) -> bool {
        let make_config = || config(paths, settings, service.map(Service::copier));
        let command = match command {
            Command::Select { build, reply } => {
                let result = build().and_then(|selection| {
                    selection.save(paths)?;
                    if let Some(queue) = &mut self.queue {
                        let config = Config {
                            selection: selection.clone(),
                            ..Config::from_settings(settings, service.map(Service::copier))
                        };
                        if queue.configure(config).is_err() {
                            report(Notice::Attention(Alert::Storage));
                        }
                    }
                    Ok(selection)
                });
                reply(result);
                return self.queue.is_some();
            }
            other => other,
        };
        if self.queue.is_none() {
            match command {
                Command::Settings | Command::Tick | Command::Decline(_, None) => return false,
                Command::Offer { ref abandoned, .. } if abandoned.load(Ordering::Acquire) => {
                    return false;
                }
                Command::Tasks(ids, reply) if !paths.downloader_queue().is_file() => {
                    let _ = reply.send(ids.into_iter().map(|id| (id, TaskState::Gone)).collect());
                    return false;
                }
                Command::Links(_, reply) if !paths.downloader_queue().is_file() => {
                    let _ = reply.send(Vec::new());
                    return false;
                }
                Command::Take(_, reply) | Command::Decline(_, Some(reply))
                    if !paths.downloader_queue().is_file() =>
                {
                    let _ = reply.send(false);
                    return false;
                }
                Command::Supply(_, _, reply) if !paths.downloader_queue().is_file() => {
                    let _ = reply.send(false);
                    return false;
                }
                _ => {}
            }
        }
        if self.queue.is_none() && self.open_queue(paths, make_config()).is_err() {
            report(Notice::Attention(Alert::Storage));
            return false;
        }
        let Some(q) = &mut self.queue else {
            return false;
        };
        let mut alert_on_err = true;
        let result = match command {
            Command::Restore => Ok(()),
            Command::Tick => {
                if !q.storage_ok() {
                    report(Notice::Attention(Alert::Storage));
                }
                self.poll_actions(&mut report);
                return true;
            }
            Command::Settings => q.configure(make_config()),
            Command::Submit(requests) => {
                requests.into_iter().try_for_each(|r| q.submit(r).map(drop))
            }
            Command::Replace(id, url) => q.replace_link(id, &url),
            Command::Control(id, action) => match action {
                Action::Pause => q.pause(id),
                Action::Resume => q.resume(id),
                Action::Cancel => q.cancel(id),
                Action::Restart => q.restart(id),
                _ => Err(io::ErrorKind::InvalidInput.into()),
            },
            Command::ConfirmComplete(id) => q.actions().confirm_complete(id).map(|reply| {
                self.missing.remove(&id);
                self.actions.insert(id, PendingAction::Complete(reply));
            }),
            Command::UseBuiltIn(id, owner, confirmed) => {
                q.actions().use_built_in(id, confirmed).map(|reply| {
                    self.actions.insert(id, PendingAction::Switch(owner, reply));
                })
            }
            Command::Select { .. } => unreachable!(),
            Command::Offer {
                click,
                held,
                abandoned,
            } => {
                if !abandoned.load(Ordering::Acquire) {
                    let _ = q.offer(*click, held);
                }
                // An offer only probes the site. A pending storage failure is
                // reported by the command that writes the queue or its next tick.
                return true;
            }
            Command::Adopt(file, reply) => {
                let id = match check_browser_file(paths, settings, &file) {
                    Ok(id) => id,
                    Err(status) => {
                        let _ = reply.send(status);
                        return false;
                    }
                };
                let result = q.adopt(file.id, &file.path, file.size, &file.site, id);
                let _ = reply.send(if result.is_ok() { "adopted" } else { "none" });
                result
            }
            Command::Take(id, reply) => {
                alert_on_err = false;
                let _ = reply.send(q.take(id).is_ok());
                Ok(())
            }
            Command::Decline(id, reply) => {
                alert_on_err = false;
                let taken = q.decline(id);
                if let Some(reply) = reply {
                    let _ = reply.send(taken);
                }
                Ok(())
            }
            Command::Tasks(ids, reply) => {
                alert_on_err = false;
                let snap = q.snapshot();
                let rows = ids
                    .into_iter()
                    .map(|id| {
                        let state = match snap.iter().find(|t| t.id == id).map(|t| t.phase) {
                            Some(Phase::WaitingForBrowser) => TaskState::Waiting,
                            Some(Phase::Complete | Phase::Cancelling | Phase::HandedOff { .. })
                            | None => TaskState::Gone,
                            Some(
                                Phase::Queued
                                | Phase::Downloading
                                | Phase::Paused
                                | Phase::RetryAt(_)
                                | Phase::Failed(_),
                            ) => TaskState::Working,
                        };
                        (id, state)
                    })
                    .collect();
                let _ = reply.send(rows);
                Ok(())
            }
            Command::Links(ids, reply) => {
                alert_on_err = false;
                let _ = reply.send(q.unfinished_links(&ids));
                Ok(())
            }
            Command::Supply(id, identity, reply) => {
                alert_on_err = false;
                let _ = reply.send(q.supply_identity(id, identity).is_ok());
                Ok(())
            }
        };
        if (alert_on_err && result.as_ref().is_err_and(storage_error)) || !q.storage_ok() {
            report(Notice::Attention(Alert::Storage));
        }
        true
    }

    fn poll_actions(&mut self, report: &mut impl FnMut(Notice)) {
        self.actions.retain(|&id, action| {
            let result = match action {
                PendingAction::Complete(reply) => match reply.try_recv() {
                    Ok(Err(error))
                        if matches!(
                            error.kind(),
                            io::ErrorKind::NotFound
                                | io::ErrorKind::WouldBlock
                                | io::ErrorKind::InvalidData
                        ) =>
                    {
                        self.missing.insert(id);
                        return false;
                    }
                    Ok(result) => result,
                    Err(error) => return error == mpsc::TryRecvError::Empty,
                },
                PendingAction::Switch(owner, reply) => match reply.try_recv() {
                    Ok(Ok(UseBuiltIn::ConfirmationRequired)) => {
                        hub::with_settings_targets(|targets| {
                            if targets.contains(owner) {
                                let _ = platform::post_params(
                                    HWND(owner.1 as _),
                                    UPDATE,
                                    Message::ConfirmSwitch as usize,
                                    id as isize,
                                );
                            }
                        });
                        return false;
                    }
                    Ok(result) => result.map(drop),
                    Err(error) => return error == mpsc::TryRecvError::Empty,
                },
            };
            if result.as_ref().is_err_and(storage_error) {
                report(Notice::Attention(Alert::Storage));
            }
            false
        });
    }

    pub fn sync(&mut self, tasks: &[oriel_downloads::Snapshot]) {
        if self.queue.is_some() {
            self.sample(tasks, &VIEW, false);
        } else {
            self.copied(tasks, &VIEW);
        }
    }

    fn sample(&mut self, tasks: &[oriel_downloads::Snapshot], view: &View, post: bool) {
        let Some(q) = &self.queue else { return };
        let now = Instant::now();
        let mut work = !self.actions.is_empty();
        let mut poll = !q.is_owner();
        let mut rows = Vec::new();
        let mut rates = HashMap::new();
        let snapshots = q.panel_snapshot();
        self.missing.retain(|id| {
            snapshots
                .iter()
                .any(|t| t.id == *id && matches!(t.phase, Phase::HandedOff { .. }))
        });
        for task in snapshots {
            let mut row = Row::new(task);
            work |= busy(row.phase, row.pending_copy);
            poll |= work
                || row.phase == Phase::Cancelling
                || !row.handoff_receipt && matches!(row.phase, Phase::HandedOff { .. });
            if row.phase == Phase::Downloading {
                let mut rate = self
                    .rates
                    .remove(&row.id)
                    .unwrap_or_else(|| Rate::new(now, row.bytes));
                row.speed = rate.sample(now, row.bytes);
                rates.insert(row.id, rate);
            }
            row.action_pending = self.actions.contains_key(&row.id);
            row.file_not_found = self.missing.contains(&row.id);
            // Only as long as it stands as it did when the program started.
            self.last_run
                .retain(|&id, stage| id != row.id || *stage == presentation::stage(&row));
            row.from_last_run = self.last_run.contains_key(&row.id);
            rows.push(row);
        }
        self.rates = rates;
        poll |= self.linger(now, work, view);
        self.next = poll.then_some(
            now + if self.actions.is_empty() {
                Duration::from_secs(1)
            } else {
                Duration::from_millis(100)
            },
        );
        self.queue_active = work;
        let mut old = view.rows.lock().unwrap();
        if old.as_deref() == Some(&rows) {
            drop(old);
            self.copied(tasks, view);
            return;
        }
        let structural = old.as_ref().is_none_or(|v| {
            v.len() != rows.len()
                || v.iter().zip(&rows).any(|(a, b)| {
                    a.id != b.id
                        || a.phase != b.phase
                        || a.pending_copy != b.pending_copy
                        || a.backend_wait != b.backend_wait
                        || a.action_pending != b.action_pending
                        || a.file_not_found != b.file_not_found
                        || a.handoff_receipt != b.handoff_receipt
                        || a.capabilities != b.capabilities
                        || a.name != b.name
                })
        });
        *old = Some(Arc::new(rows));
        drop(old);
        // A small download may finish before its first UI sample. Reconcile
        // the organizer's latest snapshot before releasing the tray.
        self.copied(tasks, view);
        if post {
            hub::with_settings_targets(|targets| {
                for (_, hwnd) in targets {
                    let _ = platform::post_params(
                        HWND(hwnd as _),
                        UPDATE,
                        Message::Transfers as usize,
                        structural as isize,
                    );
                }
            });
        }
    }

    /// Whether the program still waits for the browser extension after its last download.
    fn linger(&mut self, now: Instant, is_working: bool, view: &View) -> bool {
        let is_asked = browser::is_running();
        let stays = is_asked && self.linger.stays(now, is_working, bubble::is_open(now));
        let has_lingered = std::mem::replace(&mut self.lingers, stays);
        LINGERS.store(stays, Ordering::Release);
        if has_lingered && !stays {
            (view.notice)(Notice::Tray);
        }
        stays
    }

    fn copied(&mut self, tasks: &[oriel_downloads::Snapshot], view: &View) {
        let rows = view.rows();
        self.copy_active = tasks.iter().any(|task| {
            !task.finished
                && task.targets.iter().any(|t| {
                    matches!(
                        t.phase,
                        oriel_downloads::Phase::Copying | oriel_downloads::Phase::Waiting
                    )
                })
                && rows.iter().any(|r| {
                    r.phase == Phase::Complete && r.organized(std::slice::from_ref(task)).is_some()
                })
        });
        let active = self.queue_active || self.copy_active;
        if view.active.swap(active, Ordering::AcqRel) != active {
            (view.notice)(Notice::Tray);
        }
    }
}

/// Without a window and without the tray, the program only stays for the downloads and until
/// the browser extension knows how they ended.
fn may_exit(is_active: bool, lingers: bool, has_visible_window: bool) -> bool {
    !is_active && !lingers && !has_visible_window
}

pub(super) fn reconcile_tray() {
    let Some(shared) = hub::shared() else { return };
    if active() {
        super::tray::initialize();
        return;
    }
    if shared.store.minimize_to_tray() || hub::takeover_live() {
        return;
    }
    let has_visible_window = hub::visible_main().is_some();
    let lingers = LINGERS.load(Ordering::Acquire);
    if may_exit(active(), lingers, has_visible_window) {
        hub::exit_from_tray();
    } else if has_visible_window {
        super::tray::disable_live();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_selection_only_changes_new_queue_entries() {
        let dir = oriel_core::test_root::TestDir::new("downloads", "program-selection");
        let paths = AppPaths::from_local_app_data(dir.path());
        let mut worker = Worker::default();
        let settings = Settings::default();
        let dispatch = |worker: &mut Worker, command| {
            worker.dispatch_with(&paths, &settings, None, command, |_| {
                panic!("unexpected alert")
            });
        };
        let select = |selection| Command::Select {
            build: Box::new(move || Ok(selection)),
            reply: Box::new(|result| assert!(result.is_ok())),
        };
        let submit = |id| {
            Command::Submit(vec![Request {
                id,
                url: format!("{}://portal.test/sample", "https"),
                // No network request or external launch can start without a target directory.
                folder: dir.path().join("unavailable"),
                name: None,
                site: None,
            }])
        };
        let idm = oriel_downloader::Idm::new(r"D:\Apps\Manager.exe".into(), false).unwrap();
        dispatch(&mut worker, select(Selection::Idm(idm)));
        assert!(worker.queue.is_none());
        dispatch(&mut worker, submit(1));
        dispatch(&mut worker, select(Selection::BuiltIn));
        dispatch(&mut worker, submit(2));
        let queue = worker.queue.take().unwrap();
        let paired = queue
            .snapshot()
            .into_iter()
            .map(|row| (row.id, row.backend))
            .collect::<Vec<_>>();
        queue.shutdown().unwrap();
        assert_eq!(paired, [(1, "IDM".into()), (2, "OrielFolder".into())]);
    }

    #[test]
    fn external_action_results_release_busy_state_without_a_storage_alert() {
        let mut worker = Worker::default();
        let (sent, rejected) = mpsc::channel();
        let (lost, disconnected) = mpsc::channel();
        let (pending, running) = mpsc::channel();
        worker.actions.insert(1, PendingAction::Complete(rejected));
        worker
            .actions
            .insert(2, PendingAction::Switch((1, 0), disconnected));
        worker.actions.insert(3, PendingAction::Complete(running));
        sent.send(Err(io::ErrorKind::WouldBlock.into())).unwrap();
        drop(lost);
        worker.poll_actions(&mut |_| panic!("no storage alert"));
        assert_eq!(worker.missing, std::collections::HashSet::from([1]));
        assert_eq!(worker.actions.keys().copied().collect::<Vec<_>>(), [3]);
        pending.send(Ok(())).unwrap();
        worker.poll_actions(&mut |_| panic!("no storage alert"));
        assert!(worker.actions.is_empty());
    }
    use oriel_downloader::Failure;
    #[test]
    fn downloader_smooths_once_a_second_and_resets_on_pause() {
        let t = Instant::now();
        let mut speed = Rate::new(t, 100);
        assert_eq!(speed.sample(t + Duration::from_millis(999), 1099), 0.);
        assert_eq!(speed.sample(t + Duration::from_secs(1), 1100), 1000.);
        assert_eq!(speed.sample(t + Duration::from_secs(2), 3100), 1500.);
        assert_eq!(speed.sample(t + Duration::from_secs(3), 10), 0.);
    }

    #[test]
    fn two_second_bursts_keep_speed_visible_and_close_to_the_real_rate() {
        let t = Instant::now();
        let mut speed = Rate::new(t, 0);
        assert_eq!(speed.sample(t + Duration::from_secs(1), 0), 0.);
        for second in 2..=12 {
            let rate = speed.sample(t + Duration::from_secs(second), second / 2 * 1024 * 1024);
            assert!(
                (450.0..=600.0).contains(&(rate / 1024.)),
                "second {second}: {rate}"
            );
        }
    }

    #[test]
    fn four_second_bursts_hide_speed_after_three_idle_seconds_and_restart_the_warmup() {
        let t = Instant::now();
        let mut speed = Rate::new(t, 0);
        assert_eq!(
            speed.sample(t + Duration::from_secs(1), 256 * 1024),
            256. * 1024.
        );
        for second in 2..=3 {
            assert!(speed.sample(t + Duration::from_secs(second), 256 * 1024) > 0.);
        }
        for second in 4..=9 {
            let bytes = (1 + (second - 1) / 4) * 256 * 1024;
            assert_eq!(speed.sample(t + Duration::from_secs(second), bytes), 0.);
        }
    }

    #[test]
    fn rate_for_steady_data_excludes_bytes_older_than_four_seconds() {
        let t = Instant::now();
        let mut speed = Rate::new(t, 0);
        speed.sample(t + Duration::from_secs(1), 5000);
        for second in 2..=10 {
            let rate = speed.sample(t + Duration::from_secs(second), 5000 + (second - 1) * 1000);
            if second >= 5 {
                assert!((950.0..=1050.0).contains(&rate), "second {second}: {rate}");
            }
        }
    }

    #[test]
    fn stall_and_restart_discard_old_speed() {
        let t = Instant::now();
        let mut speed = Rate::new(t, 100);
        assert_eq!(speed.sample(t + Duration::from_secs(1), 1100), 1000.);
        assert!(speed.sample(t + Duration::from_secs(3), 1100) > 0.);
        assert_eq!(speed.sample(t + Duration::from_secs(4), 1100), 0.);
        assert_eq!(speed.sample(t + Duration::from_secs(5), 2100), 0.);
        assert_eq!(speed.sample(t + Duration::from_secs(6), 2600), 500.);
        assert_eq!(speed.sample(t + Duration::from_millis(6200), 5), 0.);
        assert_eq!(speed.sample(t + Duration::from_millis(7200), 205), 200.);
    }

    #[test]
    fn downloader_tray_only_keeps_work_that_can_advance() {
        assert!(busy(Phase::RetryAt(100), false));
        assert!(busy(Phase::Queued, false));
        assert!(busy(Phase::Complete, true));
        assert!(!busy(Phase::Complete, false));
        assert!(!busy(Phase::Paused, false));
        assert!(!busy(Phase::Failed(Failure::Expired), false));
    }

    #[test]
    fn a_download_is_from_the_last_run_until_it_ends_or_starts_again() {
        let dir = oriel_core::test_root::TestDir::new("downloads", "last-run");
        let paths = AppPaths::from_local_app_data(dir.path());
        let settings = Settings::default();
        let run = |worker: &mut Worker, command| {
            worker.dispatch_with(&paths, &settings, None, command, |_| {});
        };
        let submit = |id| {
            Command::Submit(vec![Request {
                id,
                url: format!("{}://portal.test/sample", "https"),
                // It waits for this folder, so no request goes out.
                folder: dir.path().join("unavailable"),
                name: None,
                site: None,
            }])
        };
        let ids_and_marks = |worker: &mut Worker| -> Vec<(u64, bool)> {
            let view = View::new(|_| {});
            worker.sample(&[], &view, false);
            let rows = view.rows();
            rows.iter().map(|row| (row.id, row.from_last_run)).collect()
        };

        let mut first_run = Worker::default();
        run(&mut first_run, submit(1));
        assert_eq!(ids_and_marks(&mut first_run), [(1, false)]);
        first_run.queue.take().unwrap().shutdown().unwrap();

        let mut second_run = Worker::default();
        run(&mut second_run, submit(2));
        assert_eq!(ids_and_marks(&mut second_run), [(1, true), (2, false)]);

        // As if the first one had failed before the start and had been tried again now.
        second_run.last_run.insert(1, Stage::Failed);
        assert_eq!(ids_and_marks(&mut second_run), [(1, false), (2, false)]);
        second_run.queue.take().unwrap().shutdown().unwrap();
    }

    #[test]
    fn the_program_does_not_end_before_the_extension_knows() {
        assert!(!may_exit(true, false, false));
        assert!(!may_exit(false, true, false));
        assert!(!may_exit(false, false, true));
        assert!(may_exit(false, false, false));
    }

    #[test]
    fn downloader_change_detection_includes_limits() {
        for key in ["DownloaderMaxActive", "DownloaderSpeedLimit"] {
            assert!(super::super::affects(&[key.into()]));
        }
    }

    #[test]
    fn downloader_syncs_completion_when_organizer_publishes_copy() {
        struct Stub(Arc<AtomicBool>);
        struct Run {
            done: Arc<AtomicBool>,
            target: PathBuf,
            paused: bool,
        }
        impl oriel_downloader::Running for Run {
            fn pause(&mut self) {
                self.paused = true;
            }
            fn cancel(&mut self) {}
            fn progress(&self) -> oriel_downloader::Progress {
                oriel_downloader::Progress {
                    downloaded: 4,
                    total: Some(8),
                    streams: 1,
                    can_resume: true,
                }
            }
            fn finish(&mut self) -> Option<Result<PathBuf, Failure>> {
                if self.paused {
                    return Some(Err(Failure::Stopped));
                }
                if !self.done.load(Ordering::Acquire) {
                    return None;
                }
                std::fs::write(&self.target, b"12345678").unwrap();
                Some(Ok(self.target.clone()))
            }
        }
        impl oriel_downloader::Backend for Stub {
            fn capabilities(&self) -> oriel_downloader::Capabilities {
                oriel_downloader::Capabilities {
                    pause: true,
                    resume: true,
                    cancel: true,
                    progress: true,
                    confirm_completion: true,
                }
            }
            fn submit(
                &self,
                task: oriel_downloader::Work,
            ) -> io::Result<Box<dyn oriel_downloader::Running>> {
                let target = task.part.parent().unwrap().join("Atlas.pdf");
                Ok(Box::new(Run {
                    done: self.0.clone(),
                    target,
                    paused: false,
                }))
            }
            fn resume(
                &self,
                task: oriel_downloader::Work,
            ) -> io::Result<Box<dyn oriel_downloader::Running>> {
                self.submit(task)
            }
        }

        let dir = oriel_core::test_root::TestDir::new("downloads", "sync");
        let paths = AppPaths::from_local_app_data(dir.path());
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(&inbox).unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let mut queue =
            Queue::with_backend(paths, Config::default(), Arc::new(Stub(done.clone()))).unwrap();
        queue
            .submit(Request {
                id: 1,
                url: format!("{}://portal.test/Atlas.pdf", "https"),
                folder: inbox.clone(),
                name: Some("Atlas.pdf".into()),
                site: Some("portal.test".into()),
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !queue
            .snapshot()
            .first()
            .is_some_and(|t| t.phase == Phase::Downloading)
        {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut worker = Worker {
            queue: Some(queue),
            ..Default::default()
        };
        let view = View::new(|_| {});
        worker.sample(&[], &view, false);
        assert_eq!(view.rows()[0].phase, Phase::Downloading);

        let now = Instant::now();
        let mut rate = Rate::new(now - Duration::from_secs(1), 0);
        assert_eq!(rate.sample(now, 4), 4.);
        worker.rates.insert(1, rate);
        worker.queue.as_mut().unwrap().pause(1).unwrap();
        worker.sample(&[], &view, false);
        assert_eq!(view.rows()[0].phase, Phase::Paused);
        assert_eq!(view.rows()[0].speed, 0.);
        assert!(!worker.rates.contains_key(&1));

        worker.queue.as_mut().unwrap().resume(1).unwrap();
        loop {
            worker.sample(&[], &view, false);
            if view.rows()[0].phase == Phase::Downloading {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(view.rows()[0].speed, 0.);

        done.store(true, Ordering::Release);
        while !worker
            .queue
            .as_ref()
            .unwrap()
            .snapshot()
            .first()
            .is_some_and(|t| t.phase == Phase::Complete && !t.pending_copy)
        {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut copy = oriel_downloads::Snapshot {
            id: oriel_downloads::FileId {
                volume: 1,
                number: [9; 16],
            },
            name: "Atlas.pdf".into(),
            original: inbox.join("Atlas.pdf"),
            size: 8,
            targets: vec![oriel_downloads::Destination {
                folder: dir.path().join("backup"),
                phase: oriel_downloads::Phase::Copying,
                issue: None,
                path: None,
                marked: Some(true),
                bytes: 4,
                sampled: Instant::now(),
            }],
            moved: false,
            retained: None,
            restore: None,
            finished: false,
        };
        worker.sample(std::slice::from_ref(&copy), &view, false);
        let synced_phase = view.rows()[0].phase;
        let active_during_copy = view.active.load(Ordering::Acquire);
        copy.targets[0].phase = oriel_downloads::Phase::Done;
        copy.finished = true;
        worker.sample(&[copy], &view, false);
        let active_after_copy = view.active.load(Ordering::Acquire);
        worker.queue.take().unwrap().shutdown().unwrap();

        assert_eq!(synced_phase, Phase::Complete);
        assert!(active_during_copy);
        assert!(!active_after_copy);
    }
}

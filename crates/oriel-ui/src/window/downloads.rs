//! Process lifetime belongs to the hub. No window owns a service or waits for a disk.
pub(in crate::window) mod browser;
mod browser_files;
mod bubble;
pub(crate) mod direct;
pub(in crate::window) mod link;
pub(crate) mod presentation;
use super::{hub, index, language, platform, tray, with_app};
use crate::pane::{known, ops::ShellBackend, toast::ToastKind};
pub(crate) use link::{open_link, transfer};
use oriel_core::{
    catalogue::Key,
    paths::AppPaths,
    settings::{Settings, KEY_DOWNLOAD_RULES_ENABLED, KEY_DOWNLOAD_RULES_JSON},
};
use oriel_downloads::{Action, Event, FileId, Phase, Rules, Service, ServiceStatus, Snapshot};
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::WM_APP};

pub(super) const UPDATE: u32 = WM_APP + 122;
pub(super) const NOTICE: u32 = WM_APP + 123;
pub(super) use oriel_core::download_rules::WM_DOWNLOAD_RELOAD as RELOAD;
#[repr(usize)]
enum Message {
    Update,
    History,
    Transfers,
    Link,
    Restart,
    ConfirmSwitch,
    Eject,
    Attention,
}

#[derive(Clone, Copy)]
#[repr(isize)]
enum Alert {
    Attention,
    Full,
    Storage,
    Missing,
}

impl Alert {
    fn key(self) -> Key {
        match self {
            Self::Full => Key::Downloads_Full,
            Self::Storage => Key::Downloads_Storage,
            Self::Missing => Key::Downloads_Missing,
            Self::Attention => Key::Downloads_Attention,
        }
    }

    fn decode(code: isize) -> Self {
        [Self::Full, Self::Storage, Self::Missing]
            .into_iter()
            .find(|alert| *alert as isize == code)
            .unwrap_or(Self::Attention)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Config {
    rules: Rules,
    days: u32,
}

fn retention(settings: &Settings) -> u32 {
    settings.number_value("DownloadHistoryDays").unwrap_or(7.) as u32
}

impl Config {
    fn enabled(settings: &Settings) -> Option<Self> {
        if !settings
            .bool_value(KEY_DOWNLOAD_RULES_ENABLED)
            .unwrap_or(false)
        {
            return None;
        }
        let rules = settings.download_rules();
        rules.entries().iter().any(|r| r.enabled()).then_some(Self {
            rules,
            days: retention(settings),
        })
    }
}

#[derive(Default)]
struct Owner {
    config: Option<Config>,
    queue: Option<mpsc::Sender<Request>>,
    ready: bool,
}

impl Owner {
    fn drives_changed(&self) {
        if let Some(q) = &self.queue {
            let _ = q.send(Request::Volumes);
        }
    }
    fn configure(&mut self, owner: bool, config: Option<Config>) -> bool {
        if !owner || self.config == config {
            return false;
        }
        self.config = config;
        true
    }
}

static OWNER: Mutex<Owner> = Mutex::new(Owner {
    config: None,
    queue: None,
    ready: false,
});
static CURRENT: Mutex<Option<Arc<Feed>>> = Mutex::new(None);
static NOTICES: Mutex<Vec<Notice>> = Mutex::new(Vec::new());

#[derive(Default)]
pub(crate) struct Feed {
    pub tasks: Vec<Snapshot>,
    pub lines: Vec<Line>,
    pub wrong: Vec<PathBuf>,
    pub status: Option<ServiceStatus>,
    pub problem: Option<Key>,
    pub expanded: bool,
}

pub(crate) fn current() -> Arc<Feed> {
    CURRENT.lock().unwrap().clone().unwrap_or_default()
}

enum Request {
    Direct(direct::Command),
    Inbox,
    Configure(Option<Config>),
    Read(u32),
    Changed,
    Reselect(PathBuf),
    Organize(Vec<oriel_downloads::Download>),
    Volumes,
    Eject(char, isize),
    Control(FileId, Option<usize>, Action),
    Retry,
    Stop(mpsc::Sender<()>),
}

fn send(request: Request) -> bool {
    OWNER
        .lock()
        .unwrap()
        .queue
        .as_ref()
        .is_some_and(|q| q.send(request).is_ok())
}

pub(super) fn affects(keys: &[String]) -> bool {
    keys.iter().any(|k| {
        matches!(
            k.as_str(),
            KEY_DOWNLOAD_RULES_JSON
                | KEY_DOWNLOAD_RULES_ENABLED
                | "DownloadHistoryDays"
                | "DownloaderMaxActive"
                | "DownloaderSpeedLimit"
        )
    })
}

pub(super) fn open_for_site(hwnd: HWND, host: String) {
    hub::open_settings(hwnd, Some(crate::controls::Page::Downloads));
    hub::settings_message(super::settings_window::Message::DownloadSite(host));
}

pub(super) fn browser_root() -> &'static str {
    if oriel_core::identity::instance_scope().as_deref() == Some("m10test") {
        r"Software\OrielFolderDevTest\m10-2"
    } else {
        "Software"
    }
}

pub(super) fn browser_host() -> Option<PathBuf> {
    Some(
        std::env::current_exe()
            .ok()?
            .with_file_name(oriel_core::identity::CURRENT.browserhost_exe_name),
    )
}

static SETUP_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn check_browser_setup(paths: &AppPaths) -> bool {
    // Two metadata probes after first paint. No content reads or registration
    // queries on a machine that never prepared the extension.
    if paths.data.join("browser-host.json").is_file() {
        if let Some(exe) = browser_host() {
            let _ = oriel_browserhost::update(paths, &exe);
        }
    }
    let pending = paths.data.join("browser-setup-pending");
    pending.is_file() && std::fs::remove_file(pending).is_ok()
}

fn take_setup(pending: &std::sync::atomic::AtomicBool, onboarding: bool) -> bool {
    !onboarding && pending.swap(false, std::sync::atomic::Ordering::AcqRel)
}

pub(super) fn show_browser_setup() {
    if !SETUP_PENDING.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let onboarding = hub::tool_entry(super::registry::ToolKind::Onboarding).is_some();
    if take_setup(&SETUP_PENDING, onboarding) {
        if let Some((_, hwnd)) = hub::settings_owner() {
            hub::open_settings(HWND(hwnd as _), Some(crate::controls::Page::Downloads));
            hub::settings_message(super::settings_window::Message::BrowserSetup);
        }
    }
}

fn start_browser_check() {
    let Some(shared) = hub::shared() else { return };
    let _ = std::thread::Builder::new()
        .name("browser-update".into())
        .spawn(move || {
            if shared.paths.downloader_queue().is_file() {
                dispatch(direct::Command::Restore);
            }
            if check_browser_setup(&shared.paths) {
                SETUP_PENDING.store(true, std::sync::atomic::Ordering::Release);
                show_browser_setup();
            }
            browser::ensure_started(&shared.paths);
        });
}

pub(super) fn first_frame(hwnd: HWND) {
    if !hub::is_owner() {
        return;
    }
    let mut owner = OWNER.lock().unwrap();
    if !owner.ready {
        owner.ready = true;
        hub::post(RELOAD);
        start_browser_check();
    }
    drop(owner);
    if CURRENT.lock().unwrap().is_some() || !direct::rows().is_empty() {
        let _ = platform::post_with(hwnd, UPDATE, Message::Update as usize);
    }
}

pub(super) fn reload() {
    if !OWNER.lock().unwrap().ready {
        return;
    }
    let Some(shared) = hub::shared() else { return };
    let settings = shared.store.snapshot();
    let mut owner = OWNER.lock().unwrap();
    if owner.configure(hub::is_owner(), Config::enabled(&settings)) {
        let config = owner.config.clone();
        if let Some(queue) = queue(&mut owner, shared.paths) {
            let _ = queue.send(Request::Configure(config));
        }
    } else if owner.config.is_some() {
        if let Some(queue) = &owner.queue {
            let _ = queue.send(Request::Inbox);
        }
    }
    if let Some(q) = &owner.queue {
        let _ = q.send(Request::Direct(direct::Command::Settings));
    }
    if owner.config.is_none() && CURRENT.lock().unwrap().is_some() {
        if let Some(q) = &owner.queue {
            let _ = q.send(Request::Read(retention(&settings)));
        }
    }
}

pub(super) fn folder(paths: &AppPaths) -> Option<PathBuf> {
    #[cfg(not(feature = "release"))]
    if oriel_core::test_root::is_test_path(&paths.data) {
        return Some(paths.data.join("Downloads"));
    }
    if cfg!(test) {
        return None;
    }
    let _ = paths;
    known::resolve_downloads()
}

fn queue(owner: &mut Owner, paths: AppPaths) -> Option<&mpsc::Sender<Request>> {
    if owner.queue.is_none() {
        let (tx, rx) = mpsc::channel();
        let wake = tx.clone();
        std::thread::Builder::new()
            .name("download-events".into())
            .spawn(move || {
                run(paths, folder, wake, rx);
            })
            .ok()?;
        owner.queue = Some(tx);
    }
    owner.queue.as_ref()
}

fn is_ready() -> bool {
    OWNER.lock().unwrap().ready
}

fn send_direct(command: direct::Command) -> bool {
    let Some(shared) = hub::shared() else {
        return false;
    };
    if !hub::is_owner() || hub::process_exiting() {
        return false;
    }
    let mut owner = OWNER.lock().unwrap();
    if !owner.ready {
        return false;
    }
    queue(&mut owner, shared.paths).is_some_and(|q| q.send(Request::Direct(command)).is_ok())
}

pub(super) fn select_program(
    build: impl FnOnce() -> io::Result<oriel_downloader::Selection> + Send + 'static,
    reply: impl FnOnce(io::Result<oriel_downloader::Selection>) + Send + 'static,
) -> bool {
    send_direct(direct::Command::Select {
        build: Box::new(build),
        reply: Box::new(reply),
    })
}

fn dispatch(command: direct::Command) {
    let Some(shared) = hub::shared() else { return };
    let mut owner = OWNER.lock().unwrap();
    if hub::is_owner() && owner.ready {
        if let Some(q) = queue(&mut owner, shared.paths) {
            if q.send(Request::Direct(command)).is_ok() {
                return;
            }
        }
        notice(Notice::Attention(Alert::Storage));
    }
}

pub(crate) fn history() {
    let Some(shared) = hub::shared().filter(|_| hub::is_owner()) else {
        return;
    };
    let mut owner = OWNER.lock().unwrap();
    if owner.config.is_none() {
        if let Some(q) = queue(&mut owner, shared.paths) {
            let _ = q.send(Request::Read(retention(&shared.store.snapshot())));
        }
    }
}

/// Shows the panel with all downloads and brings the window it is in to the front.
pub(super) fn open_in_front() {
    hub::submit_now(hub::Delivery {
        forward: hub::Forward::OpenDownloads,
        foreground: None,
        received: Instant::now(),
    });
}

/// Only for a window that is already in front.
pub(crate) fn open(hwnd: HWND) {
    history();
    let _ = platform::post_with(hwnd, UPDATE, Message::History as usize);
}

pub(crate) fn control(id: FileId, slot: Option<usize>, action: Action) {
    send(Request::Control(id, slot, action));
}

pub(super) fn organize(items: Vec<oriel_downloads::Download>) {
    history();
    let paths = items.iter().map(|d| d.path.clone()).collect();
    if !send(Request::Organize(items)) {
        super::settings_window::download_page::rejected(paths);
    }
}

pub(super) fn reselect(folder: PathBuf) {
    send(Request::Reselect(folder));
}

pub(crate) fn eject(letter: char, hwnd: HWND) -> bool {
    send(Request::Eject(letter, hwnd.0 as isize))
}

pub(super) fn volumes_changed() {
    OWNER.lock().unwrap().drives_changed();
}

pub(super) fn shutdown() {
    let (tx, rx) = mpsc::channel();
    let mut owner = OWNER.lock().unwrap();
    owner.ready = false;
    let queue = owner.queue.take();
    drop(owner);
    browser::shutdown();
    if queue.is_some_and(|q| q.send(Request::Stop(tx)).is_ok()) {
        let _ = rx.recv_timeout(Duration::from_millis(150));
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Line {
    pub task: usize,
    pub slot: Option<usize>,
    pub top: f32,
    pub bottom: f32,
}

impl Feed {
    pub(crate) fn index(&mut self) {
        self.lines.clear();
        let mut top = 0.;
        let mut push = |task, slot, height| {
            self.lines.push(Line {
                task,
                slot,
                top,
                bottom: top + height,
            });
            top += height;
        };
        let latest = self.tasks.iter().enumerate().rev();
        for (i, task) in latest
            .clone()
            .filter(|(_, t)| !t.finished)
            .chain(latest.filter(|(_, t)| t.finished))
        {
            push(i, None, 36.);
            let restoring = task
                .restore
                .as_ref()
                .is_some_and(|p| p.phase != Phase::Done);
            for slot in 0..task.targets.len() + usize::from(restoring) {
                push(i, Some(slot), 58.);
            }
        }
    }
}

fn publish(mut feed: Feed) {
    feed.index();
    *CURRENT.lock().unwrap() = Some(Arc::new(feed));
    hub::with_settings_targets(|targets| {
        for (_, hwnd) in targets {
            let _ = platform::post(HWND(hwnd as _), UPDATE);
        }
    });
}

fn failure(error: io::Error) {
    let alert = match error.kind() {
        io::ErrorKind::InvalidInput | io::ErrorKind::NotFound => Alert::Missing,
        _ => Alert::Storage,
    };
    publish(Feed {
        problem: Some(alert.key()),
        ..Feed::default()
    });
    notice(Notice::Attention(alert));
}

struct Startup {
    root: fn(&AppPaths) -> Option<PathBuf>,
    paths: AppPaths,
    tx: mpsc::Sender<Request>,
}

impl Startup {
    fn start(
        &self,
        config: &Config,
        direct: &mut direct::Worker,
        report: impl FnOnce(Notice),
    ) -> io::Result<Service> {
        let root = (self.root)(&self.paths).ok_or(io::ErrorKind::NotFound)?;
        let tx = self.tx.clone();
        Service::start_with_reservations(
            root,
            self.paths.clone(),
            config.rules.clone(),
            config.days,
            Arc::new(ShellBackend),
            move || {
                let _ = tx.send(Request::Changed);
            },
            index::eject::download,
            |copier| match direct.prepare_organizer(&self.paths, copier) {
                Ok(true) => Ok(()),
                Ok(false) => Err(io::ErrorKind::AlreadyExists.into()),
                Err(_) => {
                    report(Notice::Attention(Alert::Storage));
                    Ok(())
                }
            },
        )
    }
}

#[derive(Clone, Copy)]
struct Retry {
    due: Instant,
    until: Instant,
}

fn lock_retry(previous: Option<Retry>, kind: io::ErrorKind, now: Instant) -> Option<Retry> {
    let until = previous.map_or(now + Duration::from_secs(60), |r| r.until);
    (kind == io::ErrorKind::AlreadyExists && now < until).then_some(Retry {
        due: (now + Duration::from_secs(3)).min(until),
        until,
    })
}

#[derive(Default)]
struct Visibility {
    failed: HashSet<FileId>,
    paused: HashSet<FileId>,
    held: bool,
    collapse: Option<Instant>,
}

impl Visibility {
    fn update(&mut self, tasks: &[Snapshot], events: &[Event], now: Instant) -> bool {
        let mut brief = false;
        for event in events {
            match event {
                Event::NeedsAttention(task) => {
                    self.failed.insert(task.id);
                }
                Event::Completed(task) if task.restore.is_some() => brief = true,
                Event::Offline => brief = true,
                _ => {}
            }
        }
        let has = |task: &Snapshot, phase| {
            task.targets
                .iter()
                .chain(&task.restore)
                .any(|p| p.phase == phase)
        };
        self.failed
            .retain(|id| tasks.iter().any(|t| t.id == *id && has(t, Phase::Failed)));
        self.paused
            .retain(|id| tasks.iter().any(|t| t.id == *id && has(t, Phase::Paused)));
        let held = !self.failed.is_empty()
            || !self.paused.is_empty()
            || tasks.iter().any(|t| has(t, Phase::Copying));
        if held || tasks.is_empty() {
            self.collapse = None;
        } else if self.held || (brief && self.collapse.is_none_or(|at| now >= at)) {
            self.collapse = Some(now + Duration::from_secs(4));
        }
        self.held = held;
        held || self.collapse.is_some_and(|at| now < at)
    }
}

#[derive(Default)]
struct Session {
    direct: direct::Worker,
    service: Option<Service>,
    config: Option<Config>,
    days: u32,
    retry: Option<Retry>,
    deferred: Vec<Request>,
    panel: Visibility,
    balloon: Option<Instant>,
    completed: usize,
}

impl Session {
    fn disable(&mut self) {
        self.reject_deferred();
        *self = Self {
            days: self.days,
            direct: std::mem::take(&mut self.direct),
            ..Self::default()
        };
    }

    fn configure(&mut self, startup: &Startup, config: Option<Config>) {
        let Some(config) = config else {
            self.disable();
            publish(Feed {
                tasks: current().tasks.clone(),
                ..Feed::default()
            });
            return;
        };
        self.days = config.days;
        if self.config.is_none() {
            self.service.take();
        }
        if let Some(service) = &self.service {
            let _ = service.set_rules(config.rules.clone());
            let _ = service.set_history_days(config.days);
        }
        self.config = Some(config);
        if self.service.is_none() {
            self.start(startup);
        }
    }

    fn start(&mut self, startup: &Startup) {
        let manual = Config {
            rules: Rules::default(),
            days: self.days,
        };
        match startup.start(
            self.config.as_ref().unwrap_or(&manual),
            &mut self.direct,
            notice,
        ) {
            Ok(service) => {
                self.retry = None;
                self.service = Some(service);
                self.direct.dispatch(
                    &startup.paths,
                    self.service.as_ref(),
                    direct::Command::Settings,
                );
                for request in std::mem::take(&mut self.deferred) {
                    self.dispatch(startup, request);
                }
            }
            Err(error) => {
                self.retry = lock_retry(self.retry, error.kind(), Instant::now());
                if self.retry.is_none() {
                    self.reject_deferred();
                    failure(error);
                }
            }
        }
    }

    fn reject_deferred(&mut self) {
        for request in self.deferred.drain(..) {
            if let Request::Organize(items) = request {
                Self::reject(items);
            }
        }
    }

    fn read(&mut self, paths: &AppPaths, days: u32) {
        self.days = days;
        if let Some(service) = &self.service {
            let _ = service.set_history_days(days);
        } else {
            match Service::history(paths, days) {
                Ok(tasks) => publish(Feed {
                    tasks,
                    ..Feed::default()
                }),
                Err(e) => failure(e),
            }
        }
    }

    fn reject(items: Vec<oriel_downloads::Download>) {
        super::settings_window::download_page::rejected(
            items.into_iter().map(|d| d.path).collect(),
        );
    }

    fn organize(&self, items: Vec<oriel_downloads::Download>) {
        if self
            .service
            .as_ref()
            .is_none_or(|s| s.organize(items.clone()).is_err())
        {
            Self::reject(items);
        }
    }

    fn control(&mut self, id: FileId, slot: Option<usize>, action: Action) {
        if let Some(service) = &self.service {
            if service.control(id, slot, action).is_ok() && action == Action::Pause {
                self.panel.paused.insert(id);
            }
        }
    }

    fn eject(&self, letter: char, hwnd: isize) {
        if let Some(service) = &self.service {
            service.prepare_eject(Path::new(&format!("{letter}:\\")));
        }
        let _ = platform::post_params(
            HWND(hwnd as _),
            UPDATE,
            Message::Eject as usize,
            letter as isize,
        );
    }

    fn reselect(&self, folder: PathBuf) {
        if let Some(service) = &self.service {
            let _ = service.reselect(folder);
        }
    }

    fn volumes(&self) {
        if let Some(service) = &self.service {
            let _ = service.volumes_changed();
        }
    }

    fn wake(&mut self) {
        let Some(service) = &self.service else { return };
        let (tasks, events) = service.snapshot();
        self.direct.sync(&tasks);
        let expanded = self.panel.update(&tasks, &events, Instant::now());
        let visible = hub::visible_main().is_some();
        for event in events {
            match event {
                Event::Offline => {}
                Event::Completed(task) => {
                    if !visible
                        && task.restore.is_none()
                        && task.targets.iter().any(|p| p.phase == Phase::Done)
                    {
                        self.completed += 1;
                        self.balloon
                            .get_or_insert(Instant::now() + Duration::from_secs(3));
                    }
                }
                Event::StorageError => notice(Notice::Attention(Alert::Storage)),
                Event::HistoryFull => notice(Notice::Attention(Alert::Full)),
                Event::NeedsAttention(_) => notice(Notice::Attention(Alert::Attention)),
                Event::NotOrganized(paths) => {
                    super::settings_window::download_page::rejected(paths)
                }
            }
        }
        publish(Feed {
            tasks,
            wrong: service.wrong_folders(),
            status: self.config.as_ref().map(|_| service.status()),
            problem: None,
            lines: Vec::new(),
            expanded,
        });
    }

    fn next(&mut self, rx: &mpsc::Receiver<Request>) -> Option<Request> {
        loop {
            let now = Instant::now();
            if self.direct.next.is_some_and(|at| now >= at) {
                return Some(Request::Direct(direct::Command::Tick));
            }
            if self.balloon.is_some_and(|at| now >= at) {
                self.balloon = None;
                notice(Notice::Completed(std::mem::take(&mut self.completed)));
            }
            if self.retry.is_some_and(|r| now >= r.due) {
                return Some(Request::Retry);
            }
            if self.panel.collapse.is_some_and(|at| now >= at) {
                self.panel.collapse = None;
                let old = current();
                publish(Feed {
                    tasks: old.tasks.clone(),
                    status: old.status,
                    wrong: old.wrong.clone(),
                    expanded: false,
                    problem: old.problem,
                    lines: Vec::new(),
                });
            }
            let Some(at) = self
                .panel
                .collapse
                .into_iter()
                .chain(self.balloon)
                .chain(self.direct.next)
                .chain(self.retry.map(|r| r.due))
                .min()
            else {
                return rx.recv().ok();
            };
            match rx.recv_timeout(at.saturating_duration_since(now)) {
                Ok(request) => return Some(request),
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
                Err(_) => {}
            }
        }
    }
    fn dispatch(&mut self, startup: &Startup, request: Request) {
        if self.service.is_none() && matches!(request, Request::Control(..) | Request::Organize(_))
        {
            self.deferred.push(request);
            if self.retry.is_none() {
                self.start(startup);
            }
            return;
        }
        match request {
            Request::Inbox => {
                if let Some(service) = &self.service {
                    let _ = service.inbox();
                }
            }
            Request::Direct(command) => {
                self.direct
                    .dispatch(&startup.paths, self.service.as_ref(), command)
            }
            Request::Configure(config) => self.configure(startup, config),
            Request::Read(days) => self.read(&startup.paths, days),
            Request::Reselect(folder) => self.reselect(folder),
            Request::Organize(items) => self.organize(items),
            Request::Control(id, slot, action) => self.control(id, slot, action),
            Request::Changed => self.wake(),
            Request::Volumes => self.volumes(),
            Request::Eject(letter, hwnd) => self.eject(letter, hwnd),
            Request::Retry => self.start(startup),
            Request::Stop(_) => unreachable!(),
        }
    }
}

fn run(
    paths: AppPaths,
    root: fn(&AppPaths) -> Option<PathBuf>,
    tx: mpsc::Sender<Request>,
    rx: mpsc::Receiver<Request>,
) {
    let startup = Startup { paths, root, tx };
    let mut state = Session::default();
    while let Some(request) = state.next(&rx) {
        if let Request::Stop(done) = request {
            drop(state);
            let _ = done.send(());
            return;
        }
        state.dispatch(&startup, request);
    }
}

enum Notice {
    Tray,
    Attention(Alert),
    Completed(usize),
}
fn notice(item: Notice) {
    NOTICES.lock().unwrap().push(item);
    hub::post(NOTICE);
}

pub(super) fn notify() {
    let items = std::mem::take(&mut *NOTICES.lock().unwrap());
    let Some(shared) = hub::shared() else { return };
    language::initialize(&shared.store.snapshot());
    let strings = language::strings();
    for item in items {
        let visible = hub::archive_windows().into_iter().find(|e| !e.hidden);
        let (kind, body) = match item {
            Notice::Tray => {
                direct::reconcile_tray();
                continue;
            }
            Notice::Attention(alert) => {
                if let Some(entry) = visible {
                    let _ = platform::post_params(
                        HWND(entry.hwnd as _),
                        UPDATE,
                        Message::Attention as usize,
                        alert as isize,
                    );
                    continue;
                }
                (
                    tray::Balloon::DownloadAttention,
                    strings.t(alert.key()).to_owned(),
                )
            }
            Notice::Completed(n) if visible.is_none() => (
                tray::Balloon::Downloads,
                strings.fmt(Key::Downloads_Count, &[&n]),
            ),
            _ => continue,
        };
        tray::show_balloon(kind, strings.t(Key::KnownFolder_Downloads), &body);
    }
}

pub(super) fn receive(kind: usize, value: isize) {
    if kind == Message::Link as usize {
        link::receive();
        return;
    }
    if kind == Message::Restart as usize {
        link::confirm_restart(value as u64);
        return;
    }
    if kind == Message::ConfirmSwitch as usize {
        link::confirm_switch(value as u64);
        return;
    }
    with_app(|app| {
        app.with_pane(|p, ctx| match kind {
            n if n == Message::Eject as usize => {
                if let Some(letter) = u32::try_from(value)
                    .ok()
                    .and_then(char::from_u32)
                    .filter(char::is_ascii_alphabetic)
                {
                    p.eject_drive(PathBuf::from(format!("{letter}:\\")));
                }
            }
            n if n == Message::Transfers as usize => {
                let changed = p.w.ops.panel.transfers(direct::rows(), value != 0);
                if value != 0 {
                    super::uia::progress_changed();
                }
                ctx.changed(changed);
            }
            n if n == Message::Attention as usize => {
                let key = Alert::decode(value).key();
                p.toast(ctx, language::strings().t(key), ToastKind::Error, None);
            }
            _ => {
                p.w.ops.panel.transfers(direct::rows(), true);
                p.w.ops
                    .panel
                    .update_downloads(current(), kind == Message::History as usize);
                super::uia::progress_changed();
                ctx.changed(true);
            }
        })
    });
}

#[cfg(test)]
mod tests;

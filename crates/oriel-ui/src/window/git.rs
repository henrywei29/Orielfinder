//! M8.9. One detached `oriel-git` queue worker per window, started only after
//! first_frame and local-folder demand. WM_APP+84=status/settings/invalidation;
//! +85=bar/last-commit. Timer 43=300 ms bar debounce, 44=150 ms selection debounce.
use super::*;
use crate::{pane::special::Location, views::ViewMode, workspace::PaneId};
use oriel_fs::git::{self as fs, Bar, Control, Event, LastCommit, Service, Status};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{mpsc, Mutex},
    time::Instant,
};

pub(super) const WM_STATUS: u32 = WM_APP + 84;
pub(super) const WM_BAR: u32 = WM_APP + 85;
pub(super) const TIMER_BAR: usize = 43;
pub(super) const TIMER_COMMIT: usize = 44;
thread_local! {
    static READY: Cell<bool> = const { Cell::new(false) };
    static SNAPSHOTS:RefCell<HashMap<String,Option<Arc<Status>>>>=RefCell::new(HashMap::new());
    static GLYPHS:RefCell<Vec<oriel_render::TextLayout>>=const{RefCell::new(Vec::new())};
}
pub(crate) fn snapshot(path: &Path) -> Option<Arc<Status>> {
    if !ready() {
        return None;
    }
    SNAPSHOTS.with_borrow(|s| s.get(&fs::key(path)).cloned().flatten())
}
pub(crate) fn ready() -> bool {
    READY.with(Cell::get)
}
pub(crate) fn invalidate(paths: &[PathBuf]) {
    if paths.iter().any(|p| local(p)) {
        hub::git_invalidated();
    }
}
fn local(path: &Path) -> bool {
    oriel_core::location::VirtualLocation::from_path(path).is_none()
        && oriel_fs::is_local_drive_path(path)
}
#[cfg(not(feature = "release"))]
fn record_badges_applied(
    diag: &SharedDiagnostics,
    model: &mut crate::pane::model::FolderModel,
    pane: PaneId,
) {
    if let Some((repo, entries, ms)) = model.take_git_badges_applied() {
        record(
            diag,
            "git_badges_applied",
            &[
                ("repo", &repo.to_string_lossy()),
                ("folder", &model.root.to_string_lossy()),
                ("pane", &pane.0.to_string()),
                ("entries", &entries.to_string()),
                ("ms_since_list", &format!("{ms:.3}")),
            ],
        );
    }
}
pub(crate) fn draw_badge(
    frame: &oriel_render::Frame<'_>,
    icon: [f32; 4],
    state: Option<fs::State>,
    opacity: f32,
) {
    let Some(state) = state.filter(|s| !s.glyph().is_empty()) else {
        return;
    };
    let r = [icon[2] - 10., icon[3] - 10., icon[2] + 4., icon[3] + 4.];
    frame.rounded_fill_alpha(r, 7., crate::theme::badges::git(state), opacity);
    let i = match state {
        fs::State::Modified => 0,
        fs::State::Added => 1,
        fs::State::Deleted => 2,
        fs::State::Renamed => 3,
        fs::State::Untracked => 4,
        _ => 5,
    };
    GLYPHS.with_borrow(|g| {
        if let Some(layout) = g.get(i) {
            frame.text_layout(
                layout,
                r,
                if crate::theme::palette().is_high_contrast {
                    crate::theme::palette().selected_text.rgb
                } else {
                    crate::theme::badges::WHITE
                },
                opacity,
            );
        }
    });
}

enum Request {
    Watch(Vec<PathBuf>),
    Status(PathBuf, u64),
    Bar(PaneId, PathBuf, u64),
    Commit(PaneId, PathBuf, u64),
    Invalidate(Vec<PathBuf>),
}
enum Result {
    Status {
        path: PathBuf,
        status: Option<Arc<Status>>,
        exe: Option<PathBuf>,
        version: Option<String>,
        generation: u64,
    },
    Bar {
        pane: PaneId,
        path: PathBuf,
        bar: Option<Arc<Bar>>,
        generation: u64,
    },
    Commit {
        pane: PaneId,
        path: PathBuf,
        commit: Option<LastCommit>,
        generation: u64,
    },
}
struct Worker {
    tx: mpsc::Sender<Request>,
    rx: mpsc::Receiver<Result>,
    address: Arc<Mutex<isize>>,
    control: Arc<Control>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.control.stop();
        // Posting and destruction share this very short lock; Git never holds it.
        *self.address.lock().unwrap_or_else(|e| e.into_inner()) = 0;
    }
}
#[derive(Default)]
pub(super) struct State {
    worker: Option<Worker>,
    enabled: Option<bool>,
    generation: u64,
    requested: HashMap<String, Instant>,
    watched: Vec<PathBuf>,
    pending: HashSet<String>,
    bars: HashMap<PaneId, PathBuf>,
    bar_due: HashMap<PaneId, Instant>,
    commits: HashMap<PaneId, PathBuf>,
    commit_due: HashMap<PaneId, Instant>,
    exe: Option<PathBuf>,
    version: Option<String>,
}
impl State {
    pub(super) fn close(&mut self) {
        self.worker = None;
        // Release UI-owned DirectWrite layouts before the window's graphics
        // teardown, rather than leaving COM references to thread-local teardown.
        GLYPHS.with_borrow_mut(Vec::clear);
        SNAPSHOTS.with_borrow_mut(HashMap::clear);
        READY.with(|ready| ready.set(false));
    }
    fn send(&mut self, hwnd: HWND, request: Request) {
        if self.worker.is_none() {
            let (tx, requests) = mpsc::channel();
            let (results, rx) = mpsc::channel();
            let address = Arc::new(Mutex::new(hwnd.0 as isize));
            let window = address.clone();
            let control = Control::new();
            let stopping = control.clone();
            let spawn = std::thread::Builder::new()
                .name("oriel-git".into())
                .spawn(move || {
                    let mut service = Service::new(stopping.clone(), event);
                    while let Ok(request) = requests.recv() {
                        if stopping.stopped() {
                            break;
                        }
                        let (response, message) = match request {
                            Request::Watch(paths) => {
                                if let Err(e) = service.watch_folders(&paths) {
                                    worker_error("watch", &e);
                                }
                                continue;
                            }
                            Request::Invalidate(paths) => {
                                service.invalidate(&paths);
                                continue;
                            }
                            Request::Status(path, generation) => {
                                let status = service.status(&path).unwrap_or_else(|e| {
                                    worker_error("status", &e);
                                    None
                                });
                                (
                                    Result::Status {
                                        path,
                                        status,
                                        exe: service.executable.clone(),
                                        version: service.version.clone(),
                                        generation,
                                    },
                                    WM_STATUS,
                                )
                            }
                            Request::Bar(pane, path, generation) => {
                                let bar = service.bar(&path).unwrap_or_else(|e| {
                                    worker_error("bar", &e);
                                    None
                                });
                                (
                                    Result::Bar {
                                        pane,
                                        path,
                                        bar,
                                        generation,
                                    },
                                    WM_BAR,
                                )
                            }
                            Request::Commit(pane, path, generation) => {
                                let commit = service.last_commit(&path).unwrap_or_else(|e| {
                                    worker_error("commit", &e);
                                    None
                                });
                                (
                                    Result::Commit {
                                        pane,
                                        path,
                                        commit,
                                        generation,
                                    },
                                    WM_BAR,
                                )
                            }
                        };
                        let hwnd = window.lock().unwrap_or_else(|e| e.into_inner());
                        if *hwnd == 0 || results.send(response).is_err() {
                            break;
                        }
                        let _ = platform::post(HWND(*hwnd as *mut _), message);
                    }
                });
            match spawn {
                Ok(_) => {
                    self.worker = Some(Worker {
                        tx,
                        rx,
                        address,
                        control,
                    })
                }
                Err(e) => {
                    worker_error("spawn", &e);
                    return;
                }
            }
        }
        if let Some(worker) = &self.worker {
            let _ = worker.tx.send(request);
        }
    }
}
fn worker_error(kind: &str, e: &std::io::Error) {
    if e.kind() != std::io::ErrorKind::Interrupted {
        hub::hub_event("git_error", &[("kind", kind), ("error", &e.to_string())]);
    }
}
fn event(e: Event) {
    match e {
        Event::Discovery { path, version, ms } => hub::hub_event(
            "git_discovery_done",
            &[
                (
                    "path",
                    &path
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                ),
                ("version", version.as_deref().unwrap_or("")),
                ("ms", &ms.to_string()),
            ],
        ),
        Event::Status { repo, entries, ms } => hub::hub_event(
            "git_status_ready",
            &[
                ("repo", &repo.to_string_lossy()),
                ("entries", &entries.to_string()),
                ("ms", &ms.to_string()),
            ],
        ),
        Event::Bar { repo, folder } => hub::hub_event(
            "git_bar_ready",
            &[
                ("repo", &repo.to_string_lossy()),
                ("folder", &folder.to_string_lossy()),
            ],
        ),
        Event::Killed { pid, reason } => hub::hub_event(
            "git_child_killed",
            &[("pid", &pid.to_string()), ("reason", reason)],
        ),
        Event::Spawned { pid } => hub::hub_event("git_child_started", &[("pid", &pid.to_string())]),
        Event::Invalidated { .. } => hub::git_invalidated(),
    }
}

impl App {
    pub(super) fn git_elements(&self) -> Vec<super::uia::chrome::ElementInfo> {
        use super::uia::chrome::{ElementInfo, Surface};
        use windows::Win32::UI::Accessibility::*;
        let mut out = Vec::new();
        for id in self.win.panes.visible() {
            let Some(p) = self.win.panes.get(id) else {
                continue;
            };
            if p.git_bar.bar.is_none() {
                continue;
            }
            let b = &p.git_bar;
            let root = ElementInfo::new(
                Surface::GitBar,
                0,
                0,
                UIA_ToolBarControlTypeId,
                p.model.strings.t(oriel_core::catalogue::Key::Uia_GitBar),
                b.rect,
            )
            .scoped(id, 0);
            out.push(root);
            let mut summary = ElementInfo::new(
                Surface::GitBar,
                1,
                0,
                UIA_ButtonControlTypeId,
                b.text.clone(),
                b.rect,
            )
            .parent(Surface::GitBar, 0, 0)
            .scoped(id, 0);
            summary.invoke = true;
            summary.focusable = true;
            summary.expanded = Some(b.open);
            out.push(summary);
            if b.open {
                let mut window = ElementInfo::new(
                    Surface::GitBar,
                    2,
                    0,
                    UIA_WindowControlTypeId,
                    p.model.strings.t(oriel_core::catalogue::Key::Uia_GitBar),
                    b.flyout_rect,
                )
                .scoped(id, 0);
                window.focusable = true;
                out.push(window);
                if let Some(bar) = &b.bar {
                    for (i, line) in bar
                        .flyout(p.model.strings.lang())
                        .iter()
                        .flat_map(|s| s.lines())
                        .enumerate()
                    {
                        let y = b.flyout_rect[1] + 8. - b.scroll + i as f32 * 22.;
                        if y + 22. <= b.flyout_rect[1] + 6. || y >= b.flyout_rect[3] - 6. {
                            continue;
                        }
                        out.push(
                            ElementInfo::new(
                                Surface::GitBar,
                                2,
                                i as u32 + 1,
                                UIA_TextControlTypeId,
                                line,
                                [
                                    b.flyout_rect[0] + 12.,
                                    y.max(b.flyout_rect[1] + 6.),
                                    b.flyout_rect[2] - 12.,
                                    (y + 22.).min(b.flyout_rect[3] - 6.),
                                ],
                            )
                            .parent(Surface::GitBar, 2, 0)
                            .scoped(id, 0),
                        );
                    }
                }
            }
        }
        out
    }
    pub(super) fn activate_git_element(&mut self, pane: PaneId) {
        if let Some(p) = self.win.panes.get_mut(pane) {
            let r = p.git_bar.rect;
            let dirty = p.git_bar.click([(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5]);
            super::changed(self, dirty);
            super::uia::chrome::invalidate();
        }
    }
    pub(super) fn git_keyboard(&mut self, chord: crate::command::KeyChord) -> bool {
        let b = &mut self.win.active_mut().git_bar;
        if !b.open {
            return false;
        }
        if chord.vk == 27 {
            b.open = false;
        } else {
            let delta = match chord.vk {
                38 => 1.,
                40 => -1.,
                33 => 8.,
                34 => -8.,
                36 => f32::MAX,
                35 => -f32::MAX,
                _ => return false,
            };
            b.wheel([b.flyout_rect[0] + 16., b.flyout_rect[1] + 16.], delta);
        }
        super::uia::chrome::invalidate_surface(super::uia::chrome::Surface::GitBar);
        super::changed(self, true);
        true
    }
    pub(super) fn sync_git_inputs(&mut self) {
        if !self.first_frame || self.closing || self.tool.is_some() {
            return;
        }
        let enabled = self
            .settings
            .bool_value("ShowGitIntegration")
            .unwrap_or(true);
        if self.git.enabled != Some(enabled) {
            self.git.enabled = Some(enabled);
            self.reset_git();
        }
        if !enabled {
            return;
        }
        #[cfg(not(feature = "release"))]
        self.report_git_badges();
        let mut folders = Vec::new();
        let mut watched = Vec::new();
        let mut bars = Vec::new();
        let mut commits = Vec::new();
        for pane in self.win.panes.iter_mut() {
            let valid =
                pane.location == Location::Folder && !pane.log_page.open && !pane.search.active();
            let current = if pane.views.mode == ViewMode::MillerColumns {
                pane.views.miller.active_model(&pane.model)
            } else {
                &pane.model
            };
            let path = valid.then(|| current.root.clone()).filter(|p| local(p));
            if let Some(path) = path.as_ref().filter(|_| pane.model.listing.is_some()) {
                folders.push(path.clone());
                if pane.visible {
                    watched.push(path.clone());
                }
                if pane.views.mode == ViewMode::MillerColumns {
                    folders.extend(pane.views.miller.paths().into_iter().filter(|p| local(p)));
                    if pane.visible {
                        watched.extend(pane.views.miller.paths().into_iter().filter(|p| local(p)));
                    }
                }
            }
            bars.push((pane.id, pane.visible.then_some(path).flatten()));
            commits.push((
                pane.id,
                (valid && pane.visible)
                    .then(|| pane.preview.git_target())
                    .flatten()
                    .filter(|p| local(p)),
            ));
        }
        folders.sort();
        folders.dedup();
        watched.sort();
        watched.dedup();
        if watched != self.git.watched {
            for path in &watched {
                if !self.git.watched.contains(path) {
                    let key = fs::key(path);
                    self.git.requested.remove(&key);
                    self.git.pending.remove(&key);
                }
            }
            self.git.watched = watched.clone();
            self.git.send(self.hwnd, Request::Watch(watched));
        }
        let now = Instant::now();
        for path in folders {
            let k = fs::key(&path);
            if self.git.pending.contains(&k)
                || self
                    .git
                    .requested
                    .get(&k)
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(30))
            {
                continue;
            }
            if self.git.requested.len() >= 256 {
                self.git
                    .requested
                    .retain(|_, t| t.elapsed() < Duration::from_secs(30));
            }
            if self.git.requested.len() >= 256 {
                if let Some(old) = self
                    .git
                    .requested
                    .iter()
                    .min_by_key(|(_, t)| **t)
                    .map(|(k, _)| k.clone())
                {
                    self.git.requested.remove(&old);
                }
            }
            self.git.requested.insert(k.clone(), now);
            self.git.pending.insert(k);
            self.git
                .send(self.hwnd, Request::Status(path, self.git.generation));
        }
        let mut bar_timer = false;
        let mut commit_timer = false;
        let mut layout = false;
        for (id, path) in bars {
            if self.git.bars.get(&id) == path.as_ref() {
                continue;
            }
            self.git.bar_due.remove(&id);
            self.git.bars.remove(&id);
            if let Some(p) = self.win.panes.get_mut(id) {
                layout |= p.git_bar.clear();
            }
            if let Some(path) = path {
                self.git.bars.insert(id, path);
                self.git
                    .bar_due
                    .insert(id, now + Duration::from_millis(300));
                bar_timer = true;
            }
        }
        for (id, path) in commits {
            if self.git.commits.get(&id) == path.as_ref() {
                continue;
            }
            self.git.commit_due.remove(&id);
            self.git.commits.remove(&id);
            if let Some(p) = self.win.panes.get_mut(id) {
                p.preview.set_git_commit(None);
            }
            if let Some(path) = path {
                self.git.commits.insert(id, path);
                self.git
                    .commit_due
                    .insert(id, now + Duration::from_millis(150));
                commit_timer = true;
            }
        }
        if bar_timer {
            platform::set_timer(self.hwnd, TIMER_BAR, 300);
        }
        if commit_timer {
            platform::set_timer(self.hwnd, TIMER_COMMIT, 150);
        }
        if layout {
            relayout(self);
            changed(self, true);
        }
    }
    pub(super) fn git_timer(&mut self, commit: bool) {
        let timer = if commit { TIMER_COMMIT } else { TIMER_BAR };
        platform::kill_timer(self.hwnd, timer);
        let now = Instant::now();
        let due = if commit {
            &mut self.git.commit_due
        } else {
            &mut self.git.bar_due
        };
        let ready: Vec<_> = due
            .iter()
            .filter(|(_, t)| **t <= now)
            .map(|(&id, _)| id)
            .collect();
        for id in &ready {
            due.remove(id);
        }
        if let Some(next) = due.values().min() {
            platform::set_timer(
                self.hwnd,
                timer,
                next.saturating_duration_since(now).as_millis().max(1) as u32,
            );
        }
        for id in ready {
            let path = if commit {
                self.git.commits.get(&id)
            } else {
                self.git.bars.get(&id)
            }
            .cloned();
            if let Some(path) = path {
                let request = if commit {
                    Request::Commit(id, path, self.git.generation)
                } else {
                    Request::Bar(id, path, self.git.generation)
                };
                self.git.send(self.hwnd, request);
            }
        }
    }
    pub(super) fn git_changed(&mut self, setting: bool) {
        if setting {
            self.settings.set_bool(
                "ShowGitIntegration",
                self.store
                    .snapshot()
                    .bool_value("ShowGitIntegration")
                    .unwrap_or(true),
            );
        }
        self.reset_git();
        self.sync_git_inputs();
    }
    fn reset_git(&mut self) {
        self.git.watched.clear();
        READY.with(|ready| {
            ready.set(
                self.first_frame
                    && self
                        .settings
                        .bool_value("ShowGitIntegration")
                        .unwrap_or(true),
            )
        });
        self.git.generation += 1;
        self.git.requested.clear();
        self.git.pending.clear();
        self.git.bars.clear();
        self.git.bar_due.clear();
        self.git.commits.clear();
        self.git.commit_due.clear();
        SNAPSHOTS.with_borrow_mut(HashMap::clear);
        if let Some(worker) = &self.git.worker {
            let _ = worker.tx.send(Request::Invalidate(Vec::new()));
        }
        if !self
            .settings
            .bool_value("ShowGitIntegration")
            .unwrap_or(true)
        {
            self.git.close();
        }
        for pane in self.win.panes.iter_mut() {
            pane.model.refresh_git();
            pane.views.miller.refresh_git();
            pane.git_bar.clear();
            pane.preview.set_git_commit(None);
        }
        relayout(self);
        changed(self, true);
    }
    pub(super) fn poll_git(&mut self) {
        let results: Vec<_> = self
            .git
            .worker
            .as_ref()
            .map_or_else(Vec::new, |w| w.rx.try_iter().collect());
        let mut layout = false;
        let mut models = false;
        for result in results {
            match result {
                Result::Status {
                    path,
                    status,
                    exe,
                    version,
                    generation,
                } if generation == self.git.generation => {
                    let k = fs::key(&path);
                    self.git.pending.remove(&k);
                    self.git.exe = exe;
                    self.git.version = version;
                    SNAPSHOTS.with_borrow_mut(|s| {
                        if s.len() >= 256 && !s.contains_key(&k) {
                            s.clear();
                        }
                        s.insert(k, status);
                    });
                    models = true;
                }
                Result::Bar {
                    pane,
                    path,
                    bar,
                    generation,
                } if generation == self.git.generation
                    && self.git.bars.get(&pane) == Some(&path) =>
                {
                    if let Some(p) = self.win.panes.get_mut(pane) {
                        p.git_bar.set(bar);
                        layout = true;
                    }
                }
                Result::Commit {
                    pane,
                    path,
                    commit,
                    generation,
                } if generation == self.git.generation
                    && self.git.commits.get(&pane) == Some(&path) =>
                {
                    if let Some(p) = self.win.panes.get_mut(pane) {
                        p.preview.set_git_commit(commit);
                    }
                }
                _ => {}
            }
        }
        if models {
            for pane in self.win.panes.iter_mut() {
                pane.model.refresh_git();
                pane.views.miller.refresh_git();
            }
            #[cfg(not(feature = "release"))]
            self.report_git_badges();
        }
        if layout || models {
            relayout(self);
        }
        changed(self, true);
    }
    #[cfg(not(feature = "release"))]
    fn report_git_badges(&mut self) {
        for pane in self.win.panes.iter_mut() {
            record_badges_applied(&self.diag, &mut pane.model, pane.id);
            for index in 0..pane.views.miller.paths().len() {
                if let Some(model) = pane.views.miller.model_at_mut(&mut pane.model, index) {
                    record_badges_applied(&self.diag, model, pane.id);
                }
            }
        }
    }
    pub(super) fn prepare_git(&mut self) {
        let Some(engine) = &self.text else {
            return;
        };
        if self.git.enabled != Some(true) {
            return;
        }
        GLYPHS.with_borrow_mut(|glyphs| {
            if glyphs.is_empty() {
                for c in *b"MADR?!" {
                    if let Ok(g) = engine.layout_sized(
                        &[c as u16],
                        14.,
                        14.,
                        oriel_render::TextStyle::Name,
                        false,
                        Some(8.),
                    ) {
                        let _ = g.style_span(0..1, true, false, false, true, false);
                        let _ = g.center();
                        glyphs.push(g);
                    }
                }
            }
        });
        for p in self.win.panes.iter_mut().filter(|p| p.visible) {
            p.git_bar.prepare(engine, p.model.strings.lang());
        }
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn test_git(&mut self, step: &str) {
        if step == "toggle" {
            if let Some(entry) = crate::command::entry("span.settings.toggle.git") {
                self.setting_shortcut(
                    entry,
                    crate::command::SettingAction::Toggle("ShowGitIntegration", true),
                );
            }
            return;
        }
        let pane = self.win.active_mut();
        if step == "baropen" {
            pane.git_bar.open = !pane.git_bar.open;
            changed(self, true);
            return;
        }
        if let Some(width) = step
            .strip_prefix("barwidth:")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|w| w.is_finite() && *w > 0.)
        {
            if let Some(bar) = &pane.git_bar.bar {
                let text = bar.text(width, pane.model.strings.lang());
                record(
                    &self.diag,
                    "git_bar_width",
                    &[("width", &width.to_string()), ("text", &text)],
                );
            }
            return;
        }
        let model = if pane.views.mode == ViewMode::MillerColumns {
            pane.views.miller.active_model(&pane.model)
        } else {
            &pane.model
        };
        if step == "state" {
            let snapshot = snapshot(&model.root);
            let mut counts = HashMap::<&str, usize>::new();
            for &id in &model.indices {
                *counts
                    .entry(model.git_state(id).unwrap_or_default().glyph())
                    .or_default() += 1;
            }
            let value = oriel_core::perf::json!({"enabled":self.settings.bool_value("ShowGitIntegration").unwrap_or(true),"path":self.git.exe,"version":self.git.version,"folder":model.root,"repo":snapshot.as_ref().map(|s|&s.repo),"age_ms":snapshot.as_ref().map(|s|s.created.elapsed().as_millis()),"badges":counts,"pending":self.git.pending.len(),"panes":self.win.panes.ids().len()});
            record(&self.diag, "git_state", &[("state", &value.to_string())]);
        } else if step == "bar" {
            let bar = &pane.git_bar;
            let value = oriel_core::perf::json!({"text":bar.text,"visible":bar.bar.is_some(),"rect":bar.rect,"flyout":bar.bar.as_ref().map(|b|b.flyout(model.strings.lang())),"open":bar.open});
            record(&self.diag, "git_bar", &[("state", &value.to_string())]);
        }
    }
}

/// Per-pane presentation; data is immutable and comes exclusively from workers.
#[derive(Default)]
pub(crate) struct PaneBar {
    pub(crate) bar: Option<Arc<Bar>>,
    rect: [f32; 4],
    text: String,
    layout: Option<oriel_render::TextLayout>,
    pub(crate) open: bool,
    flyout: Vec<oriel_render::TextLayout>,
    flyout_rect: [f32; 4],
    scroll: f32,
    prepared: Option<(u32, oriel_core::language::Lang)>,
}
impl PaneBar {
    fn clear(&mut self) -> bool {
        super::uia::chrome::invalidate();
        let had = self.bar.take().is_some();
        self.open = false;
        self.layout = None;
        self.flyout.clear();
        self.prepared = None;
        self.rect = [0.; 4];
        had
    }
    fn set(&mut self, bar: Option<Arc<Bar>>) {
        self.clear();
        self.bar = bar;
    }
    pub(crate) fn layout(&mut self, mut content: [f32; 4], scale: f32) -> [f32; 4] {
        if self.bar.is_some() {
            let y = (content[3] - 24. * scale).max(content[1]);
            self.rect = [
                content[0] / scale,
                y / scale,
                content[2] / scale,
                content[3] / scale,
            ];
            content[3] = y;
        }
        content
    }
    fn prepare(&mut self, engine: &oriel_render::TextEngine, lang: oriel_core::language::Lang) {
        let Some(bar) = &self.bar else {
            return;
        };
        let width = (self.rect[2] - self.rect[0]).max(1.);
        let k = (width.to_bits(), lang);
        if self.prepared == Some(k) {
            return;
        }
        self.prepared = Some(k);
        super::uia::chrome::invalidate();
        self.text = bar.text(width, lang);
        self.layout = engine
            .layout(
                &self.text.encode_utf16().collect::<Vec<_>>(),
                (width - 20.).max(1.),
                24.,
                oriel_render::TextStyle::Status,
                false,
            )
            .ok();
        let w = width.clamp(120., 440.);
        let h = 420.;
        self.flyout_rect = [
            self.rect[0],
            (self.rect[1] - h).max(8.),
            self.rect[0] + w,
            self.rect[1],
        ];
        self.flyout = bar
            .flyout(lang)
            .into_iter()
            .flat_map(|line| line.split('\n').map(str::to_owned).collect::<Vec<_>>())
            .filter_map(|line| {
                engine
                    .layout(
                        &line.encode_utf16().collect::<Vec<_>>(),
                        (w - 24.).max(1.),
                        22.,
                        oriel_render::TextStyle::Secondary,
                        false,
                    )
                    .ok()
            })
            .collect();
    }
    pub(crate) fn draw(&self, frame: &oriel_render::Frame<'_>) {
        let Some(text) = &self.layout else {
            return;
        };
        let r = self.rect;
        frame.fill(r, crate::theme::palette().content.rgb);
        frame.line(
            [r[0], r[1] + 0.5],
            [r[2], r[1] + 0.5],
            crate::theme::palette().border_subtle,
        );
        frame.text_layout(
            text,
            [r[0] + 10., r[1], r[2] - 8., r[3]],
            crate::theme::palette().text_primary.rgb,
            1.,
        );
    }
    pub(crate) fn draw_flyout(&self, frame: &oriel_render::Frame<'_>) {
        if !self.open || self.bar.is_none() {
            return;
        }
        let r = self.flyout_rect;
        frame.rounded_fill(r, 6., crate::theme::palette().content.rgb);
        frame.rounded_outline(r, 6., 1., crate::theme::palette().border_subtle);
        frame.clip([r[0] + 8., r[1] + 6., r[2] - 8., r[3] - 6.]);
        let mut y = r[1] + 8. - self.scroll;
        for line in &self.flyout {
            frame.text_layout(
                line,
                [r[0] + 12., y, r[2] - 12., y + 22.],
                crate::theme::palette().text_primary.rgb,
                1.,
            );
            y += 22.;
        }
        frame.unclip();
    }
    pub(crate) fn click(&mut self, point: [f32; 2]) -> bool {
        if self.bar.is_none() {
            return false;
        }
        if crate::views::scroll::contains(self.rect, point[0], point[1]) {
            self.open = !self.open;
            return true;
        }
        if self.open {
            if crate::views::scroll::contains(self.flyout_rect, point[0], point[1]) {
                return true;
            }
            self.open = false;
        }
        false
    }
    pub(crate) fn wheel(&mut self, point: [f32; 2], delta: f32) -> bool {
        if !self.open || !crate::views::scroll::contains(self.flyout_rect, point[0], point[1]) {
            return false;
        }
        self.scroll = (self.scroll - delta * 44.).clamp(
            0.,
            (self.flyout.len() as f32 * 22. + 16. - (self.flyout_rect[3] - self.flyout_rect[1]))
                .max(0.),
        );
        super::uia::chrome::invalidate_surface(super::uia::chrome::Surface::GitBar);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::model::FolderModel;
    use oriel_fs::{
        git::{Change, State as FileState},
        Entry, FolderListing, SortColumn, SortDirection, SortOrder,
    };
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            SNAPSHOTS.with_borrow_mut(HashMap::clear);
            READY.with(|ready| ready.set(false));
        }
    }
    fn listing(rows: &[(&str, u32)]) -> Arc<FolderListing> {
        Arc::new(FolderListing {
            entries: rows
                .iter()
                .map(|(name, attributes)| {
                    Entry::new(name.encode_utf16().collect(), *attributes, 0, 0).unwrap()
                })
                .collect(),
            directory_mtime: 0,
            timings: Default::default(),
        })
    }
    fn cache(root: &Path, changes: Vec<Change>) {
        READY.with(|ready| ready.set(true));
        SNAPSHOTS.with_borrow_mut(|s| {
            s.insert(
                fs::key(root),
                Some(Arc::new(Status::new(root.into(), changes, true))),
            );
        });
    }
    #[test]
    fn warm_git_navigation_resolves_only_requested_rows_including_clean_hits() {
        let _reset = Reset;
        let root = Path::new(r"D:\fixture");
        cache(root, vec![Change::new("24999.txt", FileState::Modified)]);
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = root.into();
        let names: Vec<_> = (0..25_000).map(|i| format!("{i}.txt")).collect();
        let rows: Vec<_> = names.iter().map(|name| (name.as_str(), 0)).collect();
        model.set_listing(listing(&rows));
        assert_eq!(model.git_lookups.get(), 0);
        for _ in 0..3 {
            assert_eq!(model.git_state(0), None);
            assert_eq!(model.git_state(24_999), Some(FileState::Modified));
        }
        assert_eq!(model.git_lookups.get(), 2);
        cache(root, vec![Change::new("0.txt", FileState::Added)]);
        model.refresh_git();
        assert_eq!(model.git_state(0), Some(FileState::Added));
        assert_eq!(model.git_state(24_999), None);
        assert_eq!(model.git_lookups.get(), 4);
    }
    #[test]
    fn git_sort_reads_incoming_listing_once_and_skips_equivalent_refresh() {
        let _reset = Reset;
        let root = Path::new(r"D:\fixture");
        let changes = vec![Change::new("a", FileState::Modified)];
        cache(root, changes.clone());
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = root.into();
        model.set_listing(listing(&[("x", 0)]));
        model.set_order(SortOrder {
            column: SortColumn::Git,
            direction: SortDirection::Ascending,
        });
        let before = model.git_lookups.get();
        model.set_listing(listing(&[("a", 0), ("c", 0), ("b", 0)]));
        assert_eq!(model.indices, [2, 1, 0]);
        assert_eq!(model.git_state(0), Some(FileState::Modified));
        assert_eq!(model.git_lookups.get() - before, 3);
        let generation = model.text_generation;
        cache(root, changes);
        model.refresh_git();
        assert_eq!(model.text_generation, generation);
        assert_eq!(model.git_lookups.get() - before, 3);
        cache(root, vec![Change::new("b", FileState::Added)]);
        model.refresh_git();
        assert_eq!(model.indices, [0, 1, 2]);
        assert_eq!(model.git_lookups.get() - before, 6);
    }
    #[test]
    fn git_badges_follow_renames_and_skip_search_and_clean_folders() {
        let _reset = Reset;
        let root = Path::new(r"D:\fixture");
        cache(root, vec![Change::new("a", FileState::Modified)]);
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = root.into();
        model.set_listing(listing(&[("a", 0)]));
        assert_eq!(model.git_state(0), Some(FileState::Modified));
        model.rename_item(0, "b", None).unwrap();
        assert_eq!(model.git_state(0), None);
        model.rename_item(0, "a", None).unwrap();
        assert_eq!(model.git_state(0), Some(FileState::Modified));
        let before = model.git_lookups.get();
        model.set_search_snapshot(
            listing(&[("a", 0)]),
            vec![root.join("a")],
            vec![String::new()],
            true,
            None,
        );
        assert_eq!(model.git_state(0), None);
        cache(root, vec![]);
        model.set_listing(listing(&[("a", 0)]));
        assert_eq!(model.git_state(0), None);
        assert_eq!(model.git_lookups.get(), before);
    }
    #[test]
    fn miller_relocation_drops_cached_badges_in_parent_and_current_models() {
        let _reset = Reset;
        let root = Path::new(r"D:\fixture");
        let child = root.join("child");
        let mut model = FolderModel::new(&crate::strings::EN);
        let mut miller = crate::views::miller::Miller::default();
        cache(root, vec![Change::new("child/a", FileState::Modified)]);
        model.root = root.into();
        model.set_listing(listing(&[("child", 16)]));
        assert_eq!(model.git_state(0), Some(FileState::Modified));
        miller.show_path(root, &mut model, None, true, false);
        miller.take_current_model(root, &mut model);
        cache(&child, vec![Change::new("a", FileState::Modified)]);
        model.root = child.clone();
        model.set_listing(listing(&[("a", 0)]));
        miller.show_path(&child, &mut model, Some(root), false, false);
        assert_eq!(model.git_state(0), Some(FileState::Modified));
        miller.relocate(&mut model, root, Path::new(r"D:\renamed"));
        assert_eq!(model.git_state(0), None);
        let parent = miller
            .paths()
            .iter()
            .position(|p| p.ends_with("renamed"))
            .unwrap();
        assert_eq!(miller.model_at(&model, parent).unwrap().git_state(0), None);
    }
    #[test]
    fn snapshot_injection_sorts_git_and_clears_all_loaded_miller_models_without_losing_selection() {
        let _reset = Reset;
        let root = Path::new(r"D:\fixture");
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = root.into();
        model.set_listing(listing(&[
            ("child", 16),
            ("modified.txt", 0),
            ("clean.txt", 0),
        ]));
        model.selection.click(&model.indices, 1, false, false);
        cache(
            root,
            vec![
                Change::new("modified.txt", FileState::Modified),
                Change::new("child/new.txt", FileState::Added),
            ],
        );
        model.refresh_git();
        assert_eq!(model.git_state(0), Some(FileState::Added));
        assert_eq!(model.git_state(1), Some(FileState::Modified));
        assert_eq!(model.git_state(2), None);
        model.set_order(SortOrder {
            column: SortColumn::Git,
            direction: SortDirection::Ascending,
        });
        assert_eq!(model.indices, [0, 2, 1]);
        assert!(model.selection.selected.contains(&1));
        let before = model.text_generation;
        model.refresh_git();
        assert_eq!(
            model.text_generation, before,
            "same immutable snapshot does not rescan the listing"
        );
        let mut miller = crate::views::miller::Miller::default();
        miller.show_path(root, &mut model, None, true, false);
        miller.take_current_model(root, &mut model);
        let child = root.join("child");
        model.root = child.clone();
        model.set_listing(listing(&[("new.txt", 0)]));
        cache(&child, vec![Change::new("new.txt", FileState::Added)]);
        model.refresh_git();
        miller.show_path(&child, &mut model, Some(root), false, false);
        SNAPSHOTS.with_borrow_mut(HashMap::clear);
        model.refresh_git();
        miller.refresh_git();
        assert!(model
            .indices
            .iter()
            .all(|&id| model.git_state(id).is_none()));
        for i in 0..miller.paths().len() {
            if let Some(model) = miller.model_at(&model, i) {
                assert!(model
                    .indices
                    .iter()
                    .all(|&id| model.git_state(id).is_none()));
            }
        }
    }
    #[test]
    fn tree_badges_aggregate_descendants_and_git_sort_applies_inside_expanded_folders() {
        let _reset = Reset;
        let root = Path::new(r"D:\fixture");
        let child = root.join("child");
        cache(
            root,
            vec![
                Change::new("child/z.txt", FileState::Modified),
                Change::new("child/a.txt", FileState::Added),
            ],
        );
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = root.into();
        model.set_tree_enabled(true);
        model.set_listing(listing(&[("child", 16)]));
        assert_eq!(model.toggle_expanded(0), Some(child.clone()));
        assert!(model.tree_loaded(&child, Ok(listing(&[("z.txt", 0), ("a.txt", 0)]))));
        assert_eq!(model.git_lookups.get(), 0);
        assert_eq!(model.git_state(model.indices[1]), Some(FileState::Added));
        assert_eq!(model.git_lookups.get(), 1);
        model.set_order(SortOrder {
            column: SortColumn::Git,
            direction: SortDirection::Ascending,
        });
        assert_eq!(model.git_state(0), Some(FileState::Modified));
        assert_eq!(
            model.entry(model.indices[1]).unwrap().name_string(),
            "a.txt"
        );
        assert_eq!(model.git_state(model.indices[1]), Some(FileState::Added));
    }
    #[test]
    fn each_pane_owns_bar_visibility_click_and_scroll_state() {
        let status = Arc::new(Status::new(r"D:\fixture".into(), vec![], true));
        let bar = Arc::new(Bar {
            repo: status.repo.clone(),
            relative: String::new(),
            branch: "main".into(),
            status,
            commits: vec![],
            folder_commits: vec![],
            created: Instant::now(),
        });
        let (mut left, mut right) = (PaneBar::default(), PaneBar::default());
        left.set(Some(bar.clone()));
        right.set(Some(bar));
        assert_eq!(left.layout([0., 0., 600., 400.], 1.), [0., 0., 600., 376.]);
        right.layout([600., 0., 1200., 400.], 1.);
        assert!(left.click([10., 390.]));
        assert!(left.open);
        assert!(!right.open);
        assert!(left.clear());
        assert!(left.bar.is_none());
        assert!(right.bar.is_some());
        assert_eq!(left.layout([0., 0., 600., 400.], 1.), [0., 0., 600., 400.]);
    }
    #[test]
    fn first_frame_gate_keeps_preloaded_git_data_inert_until_enabled() {
        let _reset = Reset;
        let root = Path::new(r"D:\fixture");
        cache(root, vec![Change::new("a.txt", FileState::Modified)]);
        READY.with(|ready| ready.set(false));
        assert!(snapshot(root).is_none());
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = root.into();
        model.set_listing(listing(&[("a.txt", 0)]));
        assert!(model.git_state(0).is_none());
        READY.with(|ready| ready.set(true));
        model.refresh_git();
        assert_eq!(model.git_state(0), Some(FileState::Modified));
    }
    #[test]
    fn setting_command_and_palette_default_are_on_and_available() {
        let entry = crate::command::entry("span.settings.toggle.git").unwrap();
        let crate::command::Command::Setting(action) = entry.command else {
            panic!("real setting command required");
        };
        let mut settings = oriel_core::settings::Settings::default();
        assert_eq!(action.apply(&mut settings), Some(false));
        assert_eq!(settings.bool_value("ShowGitIntegration"), Some(false));
        assert_eq!(action.apply(&mut settings), Some(true));
    }
    #[test]
    #[cfg(not(feature = "release"))]
    fn r2_badge_measurement_tracks_cached_async_and_refreshed_lists_once() {
        let _reset = Reset;
        let root = Path::new(r"D:\fixture");
        cache(root, vec![Change::new("a.txt", FileState::Modified)]);
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = root.into();
        model.set_listing(listing(&[("a.txt", 0)]));
        let (repo, entries, ms) = model.take_git_badges_applied().unwrap();
        assert_eq!(repo, root);
        assert_eq!(entries, 1);
        assert_eq!(ms, 0.);
        assert!(model.take_git_badges_applied().is_none());
        model.refresh_git();
        assert!(model.take_git_badges_applied().is_none());

        SNAPSHOTS.with_borrow_mut(HashMap::clear);
        model.set_listing(listing(&[("a.txt", 0), ("b.txt", 0)]));
        assert!(model.take_git_badges_applied().is_none());
        std::thread::sleep(Duration::from_millis(20));
        cache(root, vec![Change::new("b.txt", FileState::Added)]);
        model.refresh_git();
        let (repo, entries, ms) = model.take_git_badges_applied().unwrap();
        assert_eq!(repo, root);
        assert_eq!(entries, 2);
        assert!(ms >= 20.);
        assert!(model.take_git_badges_applied().is_none());

        model.sync_listing(listing(&[("b.txt", 0)]), root, root);
        assert_eq!(model.take_git_badges_applied().unwrap().2, 0.);
        model.root = r"D:\other".into();
        model.set_listing(listing(&[("other.txt", 0)]));
        model.refresh_git();
        assert!(model.take_git_badges_applied().is_none());
    }
    #[test]
    fn r2_miller_non_repo_ancestors_do_not_hide_active_repo_badges_or_bar() {
        let _reset = Reset;
        let root = Path::new(r"D:\broken\m8-git\fixture");
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = root.into();
        model.set_listing(listing(&[("changed.txt", 0)]));
        let mut miller = crate::views::miller::Miller::default();
        miller.show_path(root, &mut model, None, true, false);
        READY.with(|ready| ready.set(true));
        SNAPSHOTS.with_borrow_mut(|s| {
            for path in miller.paths() {
                s.insert(fs::key(&path), None);
            }
        });
        cache(root, vec![Change::new("changed.txt", FileState::Modified)]);
        model.refresh_git();
        miller.refresh_git();
        let active = miller.active_model(&model);
        assert_eq!(active.root, root);
        assert_eq!(active.git_state(0), Some(FileState::Modified));
        let status = snapshot(&active.root).unwrap();
        let mut bar = PaneBar::default();
        bar.set(Some(Arc::new(Bar {
            repo: status.repo.clone(),
            relative: String::new(),
            branch: "main".into(),
            status,
            commits: vec![],
            folder_commits: vec![],
            created: Instant::now(),
        })));
        for i in 0..miller.paths().len() {
            let column = miller.model_at(&model, i).unwrap();
            if column.root != root {
                assert!(snapshot(&column.root).is_none());
                assert!(column.git_state(0).is_none());
            }
        }
        assert!(bar.bar.is_some());
        assert_eq!(bar.layout([0., 0., 600., 400.], 1.)[3], 376.);
    }
    #[test]
    #[cfg(not(feature = "release"))]
    fn r2_dev_events_record_shown_toggle_toasts_and_applied_badge_fields() {
        use crate::pane::toast::{Toast, ToastKind};
        let _reset = Reset;
        let root_guard = oriel_core::test_root::TestDir::new("m89-tmp", "r2-dev-events");
        let root = root_guard.path().to_owned();
        let paths = AppPaths::from_local_app_data(&root);
        let clock = ProcessClock::new().unwrap();
        let events_path = root.join("events.jsonl");
        let diag = Rc::new(RefCell::new(diagnostics::Diagnostics::new(
            Logger::open(&paths, clock).unwrap(),
            Some(PerfWriter::create(&events_path).unwrap()),
            clock,
        )));
        let entry = crate::command::entry("span.settings.toggle.git").unwrap();
        let crate::command::Command::Setting(action) = entry.command else {
            panic!("setting");
        };
        let mut settings = oriel_core::settings::Settings::default();
        let mut toast = Toast::default();
        let now = Instant::now();
        for (enabled, suffix) in [(false, "已关闭"), (true, "已开启")] {
            assert_eq!(action.apply(&mut settings), Some(enabled));
            let message = format!("{} {suffix}", entry.display_name(&crate::strings::ZH));
            toast.show(
                &message,
                ToastKind::Success,
                ToastKind::Success.default_duration(),
                now,
            );
            assert_eq!(toast.text(), Some((message.as_str(), ToastKind::Success)));
            assert_eq!(
                toast.visual(now + Duration::from_millis(200)),
                Some((1., 0.))
            );
            super::super::shortcuts::record_git_toast(&diag, &toast);
        }
        let folder = Path::new(r"D:\fixture");
        cache(folder, vec![Change::new("a.txt", FileState::Modified)]);
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = folder.into();
        model.set_listing(listing(&[("a.txt", 0)]));
        record_badges_applied(&diag, &mut model, PaneId(42));
        record_badges_applied(&diag, &mut model, PaneId(42));
        diag.borrow_mut().finish().unwrap();
        let events: Vec<oriel_core::json::Value> = std::fs::read_to_string(events_path)
            .unwrap()
            .lines()
            .map(|line| oriel_core::json::from_str(line).unwrap())
            .collect();
        assert_eq!(events.len(), 3);
        for (event, message) in events[..2]
            .iter()
            .zip(["Git 集成 已关闭", "Git 集成 已开启"])
        {
            assert_eq!(event["event"], "toast");
            assert_eq!(event["command"], "span.settings.toggle.git");
            assert_eq!(event["text"], message);
            assert_eq!(event["kind"], "Success");
        }
        assert_eq!(events[2]["event"], "git_badges_applied");
        assert_eq!(events[2]["repo"], r"D:\fixture");
        assert_eq!(events[2]["folder"], r"D:\fixture");
        assert_eq!(events[2]["entries"], "1");
        assert_eq!(events[2]["pane"], "42");
        assert_eq!(events[2]["ms_since_list"], "0.000");
    }
}

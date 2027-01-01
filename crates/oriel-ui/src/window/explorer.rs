//! Opt-in takeover of newly created Explorer windows. External HWNDs and
//! apartment-bound Shell objects stay out of the Oriel navigation protocol.
mod native;
#[cfg(test)]
mod tests;

use super::{hub, App};
use crate::{
    pane::{model::FolderModel, special::Location, PaneState},
    workspace::PaneId,
};
use std::{
    collections::{HashMap, HashSet},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

pub(super) use native::listen;
pub(crate) use native::AfterQuit;
static EPOCH: AtomicU64 = AtomicU64::new(0);
static LATEST_OPEN: AtomicU64 = AtomicU64::new(0);

pub(super) fn next_open() -> u64 {
    LATEST_OPEN.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
}
static EXPLICIT_OPEN: Mutex<Option<Instant>> = Mutex::new(None);

pub(super) fn cancel_pending() {
    EPOCH.fetch_add(1, Ordering::AcqRel);
    native::restore_cancelled();
}

// Explorer actually creates the window in its own process even for our
// explicit "Open in Explorer". Leave ambiguous opens during that handoff alone.
pub(crate) fn allow_explicit_explorer() {
    *EXPLICIT_OPEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    cancel_pending();
}

#[derive(Debug, Clone)]
struct Lease {
    live: Arc<AtomicBool>,
    destroyed: Arc<AtomicBool>,
    epoch: u64,
    deadline: Instant,
    // Oriel already shows this archive. Explorer only has to be checked and closed.
    displayed: Arc<OnceLock<Target>>,
}
impl Lease {
    // How long Explorer may stay hidden before it has to be given back.
    const TAKEOVER: Duration = Duration::from_secs(4);
    // A large archive can keep Explorer busy for many seconds before it reports
    // its path. By then nobody is waiting for the hidden window any more.
    const CLOSE_LATER: Duration = Duration::from_secs(60);

    fn limit(&self) -> Instant {
        if self.displayed.get().is_some() {
            self.deadline + Self::CLOSE_LATER
        } else {
            self.deadline
        }
    }

    fn native_guard(&self) -> Result<(), &'static str> {
        if !self.live.load(Ordering::Acquire) || self.epoch != EPOCH.load(Ordering::Acquire) {
            Err("revoked")
        } else if Instant::now() >= self.limit() {
            Err("timeout")
        } else if EXPLICIT_OPEN
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some_and(|at| at.elapsed() < Duration::from_secs(3))
        {
            Err("explicit_open")
        } else {
            Ok(())
        }
    }

    fn current(&self) -> bool {
        self.native_guard().is_ok() && hub::takeover_live()
    }
}

// The hook never waits on Shell. Each result belongs to just one initial HWND
// lifetime, even if the same handle is reused or the listener is restarted.
type RegistrationCheck = Arc<OnceLock<Result<u32, &'static str>>>;

// The frame can become visible before its queued SHOW reaches the hub.
// Only the STA can arm this after tagging the original frame.
struct Reshow {
    first_tick: u32,
    preloaded: bool,
    first_view: OnceLock<isize>,
    state: AtomicU8,
}

impl Reshow {
    const CLOSED: u8 = 0;
    const ARMED: u8 = 1;
    const NOTIFIED: u8 = 2;

    fn new(first_tick: u32, preloaded: bool) -> Self {
        Self {
            first_tick,
            preloaded,
            first_view: OnceLock::new(),
            state: AtomicU8::new(Self::CLOSED),
        }
    }

    fn advance(&self, from: u8, to: u8) -> bool {
        self.state
            .compare_exchange(from, to, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    // Explorer shows a new window once while building it and again when done.
    // That took 0.3 s on a quick system and 1.7 s on a busy one, so accept it
    // for as long as the takeover itself may last.
    fn notify(&self, tick: u32) -> bool {
        let since_first = Duration::from_millis(tick.wrapping_sub(self.first_tick).into());
        since_first < Lease::TAKEOVER && self.advance(Self::ARMED, Self::NOTIFIED)
    }

    /// Any further SHOW is a new use of the window. False: one has already been
    /// accepted, so what was read before it needs another check.
    fn stop(&self) -> bool {
        self.advance(Self::ARMED, Self::CLOSED)
    }

    // Wait for the matching event before issuing another HIDE. This also
    // ensures the hook has already consumed the first expected HIDE.
    fn take(&self) -> Result<bool, &'static str> {
        if self.state.load(Ordering::Acquire) == Self::ARMED {
            return Ok(false);
        }
        self.advance(Self::NOTIFIED, Self::CLOSED)
            .then_some(true)
            .ok_or("window_changed")
    }
}

struct Birth {
    pid: u32,
    tid: u32,
    tick: u32,
    hidden: bool,
    initial_check: Option<RegistrationCheck>,
    placeholder: Arc<AtomicBool>,
    epoch: u64,
    tab: Option<isize>,
    view: Option<isize>,
    shown: bool,
    reshow: Option<Arc<Reshow>>,
    expect_hide: Arc<AtomicBool>,
    live: Arc<AtomicBool>,
    destroyed: Arc<AtomicBool>,
    displayed: Arc<OnceLock<Target>>,
}

impl Birth {
    fn revoke(&self) {
        self.live.store(false, Ordering::Release);
    }
}

#[derive(Default)]
struct Events {
    existing: HashSet<isize>,
    births: HashMap<isize, Birth>,
}
impl Events {
    fn initial(
        &mut self,
        id: isize,
        owner: (u32, u32),
        visible: bool,
        iconic: bool,
        tab: Option<isize>,
    ) {
        if !visible && !iconic && tab.is_some() && owner.0 != 0 && owner.1 != 0 {
            self.created(id, owner.0, owner.1, 0);
            if let Some(b) = self.births.get_mut(&id) {
                b.hidden = true;
                b.tab = tab;
                b.initial_check = Some(Arc::default());
            }
        }
        self.existing.insert(id);
    }
    fn block(&mut self, id: isize) {
        if let Some(b) = self.births.remove(&id) {
            b.revoke();
        }
        self.existing.insert(id);
    }
    fn created(&mut self, id: isize, pid: u32, tid: u32, tick: u32) {
        if let Some(b) = self.births.get(&id) {
            // Explorer can finish CREATE after SHOW. Never reset the original
            // lease, deadline, child history or first-show flag.
            if (pid, tid) != (b.pid, b.tid) || (!b.shown && !self.existing.contains(&id)) {
                self.block(id);
            }
            return;
        }
        if self.existing.contains(&id) {
            return;
        }
        self.births.insert(
            id,
            Birth {
                pid,
                tid,
                tick,
                hidden: false,
                initial_check: None,
                placeholder: Arc::new(AtomicBool::new(false)),
                epoch: EPOCH.load(Ordering::Acquire),
                tab: None,
                view: None,
                shown: false,
                reshow: None,
                expect_hide: Arc::default(),
                live: Arc::new(AtomicBool::new(true)),
                destroyed: Arc::default(),
                displayed: Arc::default(),
            },
        );
    }
    // Opening the same archive again makes Explorer raise the window we have hidden
    // instead of creating one. Oriel shows that archive, so this is not a new use.
    fn opened_again(&self, id: isize, owner: (u32, u32)) -> Option<Arc<AtomicBool>> {
        self.births
            .get(&id)
            .filter(|b| {
                b.shown
                    && (b.pid, b.tid) == owner
                    && b.live.load(Ordering::Acquire)
                    && b.displayed.get().is_some()
            })
            .map(|b| b.expect_hide.clone())
    }
    // Reject even transient extra tabs and a replaced folder view. A later
    // return to the original path does not reinstate the right to close.
    fn child_created(&mut self, root: isize, child: isize, tab: bool) {
        if let Some(b) = self.births.get_mut(&root) {
            // Explorer can rebuild its placeholder view while still hidden.
            // Seed the real view at SHOW. Tab changes always disqualify it.
            if !tab && b.hidden && !b.shown {
                return;
            }
            if !tab && !b.hidden {
                if let Some(r) = &b.reshow {
                    let _ = r.first_view.set(child);
                }
            }
            let slot = if tab { &mut b.tab } else { &mut b.view };
            if slot.replace(child).is_some_and(|old| old != child) {
                // A preloaded Explorer frame can swap its empty view once
                // after SHOW. Never allow a tab change or a later navigation.
                if !tab && b.tab.is_some() && b.placeholder.swap(false, Ordering::AcqRel) {
                    return;
                }
                b.revoke();
            }
        }
    }
    fn shown(&mut self, id: isize, pid: u32, tid: u32, tick: u32) -> Option<Arc<AtomicBool>> {
        if !self.births.contains_key(&id) {
            self.created(id, pid, tid, tick);
        }
        let b = self.births.get_mut(&id)?;
        if (pid, tid) != (b.pid, b.tid) {
            self.block(id);
            return None;
        }
        let aged = tick.wrapping_sub(b.tick) > 2000;
        if std::mem::replace(&mut b.shown, true) {
            if b.live.load(Ordering::Acquire)
                && !b.expect_hide.load(Ordering::Acquire)
                && b.reshow.as_ref().is_some_and(|r| r.notify(tick))
            {
                return None;
            }
            b.revoke();
            return None;
        }
        if b.epoch != EPOCH.load(Ordering::Acquire)
            || !b.live.load(Ordering::Acquire)
            || (aged && !b.hidden)
        {
            return None;
        }
        if let Some(check) = &b.initial_check {
            // A queued SHOW may predate the worker result. Equal ticks are
            // ambiguous as well. The first SHOW above is consumed either way.
            let verified = check.get()?.as_ref().ok()?;
            if tick.wrapping_sub(*verified) as i32 <= 0 {
                return None;
            }
        }
        let reshow = Reshow::new(tick, b.hidden);
        if let Some(view) = b.view {
            let _ = reshow.first_view.set(view);
        }
        b.reshow = Some(Arc::new(reshow));
        // The first tab may only be discovered when SHOW enumerates children.
        b.placeholder.store(b.hidden, Ordering::Release);
        Some(b.live.clone())
    }
    fn hidden(&mut self, id: isize, tid: u32) {
        if self
            .births
            .get(&id)
            .is_some_and(|b| b.shown && b.tid == tid && b.expect_hide.swap(false, Ordering::AcqRel))
        {
            return;
        }
        self.block(id);
    }
    fn destroyed(&mut self, id: isize) {
        self.existing.remove(&id);
        if let Some(b) = self.births.remove(&id) {
            // Publish the cause before revocation wakes recovery. Never
            // reclassify a previous fallback when its window later closes.
            if b.live.load(Ordering::Acquire) {
                b.destroyed.store(true, Ordering::Release);
            }
            b.revoke();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    // Navigation identity. Only Shell comparisons use the underlying file.
    folder: PathBuf,
    archive_file: Option<PathBuf>,
    selected: HashSet<Vec<u16>>,
}
fn local_path(path: &Path) -> bool {
    let Some(s) = path.to_str() else { return false };
    matches!(s.as_bytes(),[drive,b':',b'\\',..] if drive.is_ascii_alphabetic())
        && !s[2..].contains([':', '/', '\0'])
        && !s[3..].split('\\').any(|p| matches!(p, "." | ".."))
}

impl Target {
    fn new(folder: PathBuf, items: Vec<PathBuf>) -> Option<Self> {
        if !local_path(&folder) {
            return None;
        }
        let mut selected = HashSet::new();
        for path in items {
            if !local_path(&path)
                || path.parent()? != folder
                || !selected.insert(path.file_name()?.encode_wide().collect())
            {
                return None;
            }
        }
        Some(Self {
            folder,
            archive_file: None,
            selected,
        })
    }

    fn archive(file: PathBuf, selection_count: i32) -> Option<Self> {
        if selection_count != 0 || !local_path(&file) {
            return None;
        }
        Some(Self {
            folder: oriel_core::location::local_zip_root(&file, false)?,
            archive_file: Some(file),
            selected: HashSet::new(),
        })
    }

    fn same_archive(&self, other: &Self) -> bool {
        self.archive_file
            .as_deref()
            .zip(other.archive_file.as_deref())
            .is_some_and(|(a, b)| crate::pane::model::same_folder(a, b))
    }

    fn shell_path(&self) -> &Path {
        self.archive_file.as_deref().unwrap_or(&self.folder)
    }

    fn ready(&self, m: &FolderModel) -> bool {
        m.root == self.folder
            && m.search_paths.is_none()
            && if m.load_error {
                self.archive_file.is_some() && m.panel.encrypted() && !m.panel.password.extract
            } else {
                m.listing.is_some()
            }
    }

    // Match leaf names only inside this exact root and its top-level entries.
    // Never partially replace a selection when hidden rows or filters interfere.
    fn select(&self, m: &mut FolderModel) -> bool {
        if !self.ready(m) {
            return false;
        }
        let mut ids = Vec::new();
        if !self.selected.is_empty() {
            let Some(listing) = m.listing.as_ref() else {
                return false;
            };
            for &id in &m.indices {
                if listing
                    .entries
                    .get(id as usize)
                    .is_some_and(|e| self.selected.contains(e.name()))
                {
                    ids.push(id);
                }
            }
            if ids.len() != self.selected.len() {
                return false;
            }
        }
        m.selection.focus = ids.first().copied();
        m.selection.anchor = m.selection.focus;
        m.selection.selected = ids.into_iter().collect();
        self.matches(m)
    }

    fn matches(&self, m: &FolderModel) -> bool {
        self.ready(m)
            && m.selection.selected.len() == self.selected.len()
            && m.selection.selected.iter().all(|&id| {
                m.listing
                    .as_ref()
                    .and_then(|l| l.entries.get(id as usize))
                    .is_some_and(|e| self.selected.contains(e.name()))
            })
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Snapshot {
    tab: isize,
    view: isize,
    target: Target,
}
impl Snapshot {
    fn selection_arrived(&self, next: &Self) -> bool {
        self.tab == next.tab
            && self.view == next.view
            && self.target.folder == next.target.folder
            && self.target.selected.is_empty()
            && !next.target.selected.is_empty()
    }
}
fn settled(
    first: &Snapshot,
    next: &Snapshot,
    require_selection: bool,
) -> Result<bool, &'static str> {
    if first == next {
        Ok(!require_selection || !next.target.selected.is_empty())
    } else if first.selection_arrived(next) {
        Ok(false)
    } else {
        Err("changed")
    }
}

fn can_close(before: &Snapshot, after: &Snapshot, ack: bool, live: bool) -> bool {
    ack && live && before == after
}

#[derive(Debug)]
pub(crate) struct Request {
    target: Target,
    lease: Lease,
    pub(super) visual_from: Option<isize>,
    painted: mpsc::Sender<Option<Visual>>,
}

#[derive(Debug, PartialEq)]
struct Visual {
    no: super::registry::WindowNo,
    pane: PaneId,
    target: Target,
    source: isize,
}
impl Visual {
    fn matches_pane(&self, active: &PaneState) -> bool {
        // A refresh retains the displayed listing until sync_listing commits.
        // Only the already painted receipt may follow that same listing.
        let folder = &self.target.folder;
        active.id == self.pane
            && active.load.generation != 0
            && showing_folder(active, folder)
            && active.navigation.loading.as_ref().is_none_or(|path| {
                path == folder
                    && active.navigation.pending_kind()
                        == Some(crate::pane::navigation::NavigationKind::Refresh)
            })
            && self.target.matches(&active.model)
    }
}
impl Request {
    pub(super) fn live(&self) -> bool {
        self.lease.current()
    }
}

// Serialize only the bounded UI transfer. Each worker retains its own Shell
// object and its own one-shot receipt. A late frame cannot satisfy another open.
// Err(None) means no receipt, Err(Some) carries the failed `poll`.
fn navigate<E>(
    target: &Target,
    lease: &Lease,
    poll: impl FnMut() -> Result<(), E>,
) -> Result<Option<Visual>, Option<E>> {
    static DELIVERY: Mutex<()> = Mutex::new(());
    let foreground = super::foreground_id();
    let _delivery = DELIVERY.lock().unwrap_or_else(|e| e.into_inner());
    if !lease.current() {
        return Err(None);
    }
    let (painted, rx) = mpsc::channel();
    hub::submit(hub::Delivery {
        received: Instant::now(),
        foreground: Some(foreground),
        forward: hub::Forward::Explorer(Request {
            target: target.clone(),
            lease: lease.clone(),
            visual_from: None,
            painted,
        }),
    });
    receive(&rx, lease, poll)
}

// Keep watching Explorer while the UI loads. It may show its window again.
fn receive<E>(
    rx: &mpsc::Receiver<Option<Visual>>,
    lease: &Lease,
    mut poll: impl FnMut() -> Result<(), E>,
) -> Result<Option<Visual>, Option<E>> {
    loop {
        match rx.recv_timeout(Duration::from_millis(16)) {
            Ok(visual) => return Ok(visual),
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < lease.limit() => {
                poll().map_err(Some)?;
            }
            Err(_) => return Err(None),
        }
    }
}

pub(super) struct Pending {
    pane: PaneId,
    generation: u64,
    request: Request,
    applied: bool,
    retried: bool,
}

impl Pending {
    // Keep the sender alive for one more frame if the restore is still settling.
    fn present(mut self, front: bool, no: super::registry::WindowNo) -> Option<Self> {
        if front {
            let _ = self
                .request
                .painted
                .send(self.request.visual_from.map(|source| Visual {
                    no,
                    pane: self.pane,
                    target: self.request.target,
                    source,
                }));
        } else if !self.retried {
            self.retried = true;
            return Some(self);
        }
        None
    }

    fn matches_frame(&self, s: &PaneState, drawn: PaneId) -> bool {
        let target = &self.request.target;
        self.applied
            && drawn == self.pane
            && s.id == drawn
            && s.load.generation == self.generation
            && folder_pane(s, &target.folder)
            && target.matches(&s.model)
            && (target.selected.is_empty()
                || s.model.focus_position().is_some_and(|pos| {
                    s.views.active().visible_range(&s.model).contains(&pos)
                        && s.model
                            .selection
                            .focus
                            .is_some_and(|id| s.model.selection.selected.contains(&id))
                }))
    }
}

fn folder_pane(s: &PaneState, folder: &Path) -> bool {
    s.navigation.loading.is_none() && showing_folder(s, folder)
}

fn showing_folder(s: &PaneState, folder: &Path) -> bool {
    at_folder(s, folder)
        && (s.views.mode != oriel_core::view_mode::ViewMode::MillerColumns
            || s.views.miller.current_index() == s.views.miller.active_index())
}

fn at_folder(s: &PaneState, folder: &Path) -> bool {
    s.location == Location::Folder
        && !s.log_page.open
        && !s.search.active()
        && s.rename.editor.is_none()
        && (s.views.mode != oriel_core::view_mode::ViewMode::MillerColumns
            || s.views.miller.path(s.views.miller.current_index()) == Some(folder))
        && s.navigation.current == folder
        && s.pending_select.is_none()
}

fn matching_tab(panes: &crate::workspace::Workspaces<PaneState>, folder: &Path) -> Option<usize> {
    // Double-clicking an archive in Miller can leave its parent focused.
    let archive = oriel_core::location::archive_location(folder).is_some();
    std::iter::once(panes.active_tab)
        .chain(0..panes.tabs.len())
        .find(|&i| {
            panes
                .get(panes.tabs[i].workspace.active())
                .is_some_and(|s| {
                    s.navigation.loading.is_none()
                        && if archive {
                            at_folder(s, folder)
                        } else {
                            showing_folder(s, folder)
                        }
                })
        })
}

impl App {
    pub(super) fn open_explorer_target(&mut self, request: Request) {
        if self.closing || self.tool.is_some() || !request.live() {
            return;
        }
        let folder = &request.target.folder;
        if let Some(i) = matching_tab(&self.win.panes, folder) {
            self.switch_tab(i, true);
            if self.win.panes.active_tab != i {
                return;
            }
            self.with_pane(|p, ctx| {
                if request.target.archive_file.is_some() && p.in_miller() {
                    let s = &mut *p.s;
                    let current = s.views.miller.current_index();
                    s.views.miller.focus_column(current, &mut s.model, false);
                }
                p.request_refresh(ctx, true);
            });
            if let Some(file) = &request.target.archive_file {
                crate::pane::shell::note_recent_file(Some(&self.store), file);
            }
        } else {
            let old = self.win.panes.active_id();
            let view = Some(self.win.active().views.mode).filter(|v| v.is_folder_view());
            self.tab_request(super::tabs::TabRequest::OpenForwarded {
                path: folder.clone(),
                view,
            });
            if self.win.panes.active_id() == old {
                return;
            }
        }
        let s = self.win.active();
        if s.load.generation == 0 || s.navigation.loading.as_ref() != Some(folder) {
            return;
        }
        self.tabs.takeover = Some(Pending {
            pane: s.id,
            generation: s.load.generation,
            request,
            applied: false,
            retried: false,
        });
        super::changed(self, true);
    }

    pub(super) fn prepare_takeover(&mut self) {
        let Some(mut pending) = self.tabs.takeover.take() else {
            return;
        };
        let s = self.win.active();
        if pending.pane != s.id
            || pending.generation != s.load.generation
            || !pending.request.live()
        {
            return;
        }
        if pending.applied {
            self.tabs.takeover = Some(pending);
            return;
        }
        let target = &pending.request.target;
        let keep = self.with_pane(|p, ctx| {
            p.poll_folder(ctx);
            let s = &mut *p.s;
            if s.navigation.loading.is_some() {
                return true;
            }
            if !folder_pane(s, &target.folder)
                || s.load.generation != pending.generation
                || !target.select(&mut s.model)
            {
                return false;
            }
            s.views.active_mut().refresh(&s.model);
            s.views.active_mut().selection_changed();
            p.ensure_focus_visible();
            ctx.changed(true);
            pending.applied = true;
            true
        });
        if keep {
            self.tabs.takeover = Some(pending);
        }
    }

    pub(super) fn confirm_takeover(&mut self, drawn: PaneId) {
        if !self.tabs.takeover.as_ref().is_some_and(|p| p.applied) {
            return;
        }
        let Some(mut pending) = self.tabs.takeover.take() else {
            return;
        };
        let s = self.win.active();
        if !self.closing && pending.matches_frame(s, drawn) && pending.request.live() {
            if pending
                .request
                .visual_from
                .is_some_and(|source| source != super::foreground_id())
            {
                pending.request.visual_from = None;
            }
            self.tabs.takeover = pending.present(super::presented_in_front(self.hwnd), self.no);
            if self.tabs.takeover.is_some() {
                super::changed(self, true);
            }
        }
    }
}

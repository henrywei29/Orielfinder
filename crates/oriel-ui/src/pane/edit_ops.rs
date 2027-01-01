//! Edit commands (M4.3): the command target (91 §05 #16), copy / cut / paste with
//! the OLE clipboard (prd decision 7), copy as path, paste as shortcut, delete with
//! confirmation and smart selection, new folder + rename editor, duplicate, select
//! none / invert, properties. `WM_APP+31` = clipboard worker done, `+32` = delete
//! confirmation (shown by the window layer outside the App borrow).
mod search_delete;
use super::*;
use crate::views::ViewMode;
use oriel_core::catalogue::{current as current_text, Key};
use oriel_ops::jobs::JobSpec;
pub(crate) use search_delete::{DeleteAnswer, SearchDelete};
use std::{
    cell::RefCell,
    collections::HashSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(crate) const WM_CLIPBOARD_DONE: u32 = WM_APP + 31;
pub(crate) const WM_EDIT_CONFIRM: u32 = WM_APP + 32;
pub(crate) const WM_CLIPBOARDUPDATE: u32 = 0x031D;

/// One captured item of a command target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: u32,
    pub path: PathBuf,
    pub is_dir: bool,
}
/// Target of a file command, captured at trigger time (prd decision 12): the
/// pane's focused column / folder and its selection in view order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// The pane the command was triggered in; follow-ups go there (M5.1).
    pub pane: crate::workspace::PaneId,
    pub mode: ViewMode,
    pub column: Option<usize>,
    pub folder: PathBuf,
    pub items: Vec<Item>,
    /// View position of the first selected item (smart selection after delete).
    pub first_position: Option<usize>,
}
impl Target {
    pub(crate) fn all_archives(&self) -> bool {
        !self.items.is_empty()
            && self
                .items
                .iter()
                .all(|i| oriel_fs::archive::local_archive(&i.path, i.is_dir))
    }
    pub fn paths(&self) -> Vec<PathBuf> {
        self.items.iter().map(|i| i.path.clone()).collect()
    }
    /// Only the captured items that the worker verified survived a veto.
    fn take_refused(&mut self, errors: &[oriel_ops::jobs::OpError]) -> Option<Self> {
        let refused: HashSet<_> = errors
            .iter()
            .filter(|e| e.code == oriel_ops::jobs::NOT_RECYCLABLE)
            .map(|e| &e.path)
            .collect();
        if refused.is_empty() {
            return None;
        }
        let items: Vec<_> = self
            .items
            .extract_if(.., |i| refused.contains(&i.path))
            .collect();
        if items.is_empty() {
            return None;
        }
        Some(Self {
            pane: self.pane,
            mode: self.mode,
            column: self.column,
            folder: self.folder.clone(),
            first_position: self.first_position,
            items,
        })
    }
    /// Paste destination: a single selected folder (Issue #49), else the folder.
    pub fn paste_folder(&self) -> PathBuf {
        match self.items.as_slice() {
            [one] if one.is_dir => one.path.clone(),
            _ => self.folder.clone(),
        }
    }
}
/// Captures only the supplied model (the focused Miller column's or the folder's);
/// never falls back to another column. Loading / error pages give `None`; an empty
/// folder gives a target without items (paste, new folder).
pub fn capture(
    pane: crate::workspace::PaneId,
    mode: ViewMode,
    miller: Option<(usize, &[PathBuf])>,
    model: &model::FolderModel,
) -> Option<Target> {
    let miller = miller.map(|(i, paths)| (i, paths.get(i).map(PathBuf::as_path)));
    capture_target(pane, mode, miller, model)
}

/// Checks the same loaded target for a toolbar snapshot and a file command.
fn target_column(
    mode: ViewMode,
    miller: Option<(usize, Option<&Path>)>,
    model: &model::FolderModel,
) -> Option<Option<usize>> {
    use crate::pane::state::Page;
    if !mode.is_folder_view() || model.listing.is_none() {
        return None;
    }
    if !matches!(
        model.panel.page(model.indices.len()),
        Page::Rows | Page::Empty
    ) {
        return None;
    }
    if mode == ViewMode::MillerColumns {
        let (i, path) = miller?;
        let path = path?;
        (path == model.root || model::same_folder(path, &model.root)).then_some(Some(i))
    } else {
        Some(None)
    }
}

fn capture_target(
    pane: crate::workspace::PaneId,
    mode: ViewMode,
    miller: Option<(usize, Option<&Path>)>,
    model: &model::FolderModel,
) -> Option<Target> {
    let column = target_column(mode, miller, model)?;
    let folder = if column.is_some() {
        miller?.1?.to_path_buf()
    } else {
        model.root.clone()
    };
    let mut items = vec![];
    let mut first_position = None;
    for (pos, &id) in model.indices.iter().enumerate() {
        if !model.selection.selected.contains(&id) {
            continue;
        }
        let Some(entry) = model.entry(id) else {
            continue;
        };
        if entry.name() == [46, 46] || entry.name() == [46] {
            continue;
        }
        let Some(path) = model.path_of(id) else {
            continue;
        };
        first_position.get_or_insert(pos);
        items.push(Item {
            id,
            path,
            is_dir: entry.is_dir(),
        });
    }
    Some(Target {
        pane,
        mode,
        column,
        folder,
        items,
        first_position,
    })
}

thread_local! {
    /// Lower-cased full paths currently cut (drawn at 50 %; UI thread only).
    static CUT: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}
fn key(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches('\\').to_lowercase()
}
/// Opacity factor for an item: 0.5 when cut, else 1 (no path work when nothing is cut).
pub fn cut_factor(path: impl FnOnce() -> Option<PathBuf>) -> f32 {
    let empty = CUT.with(|c| c.borrow().is_empty());
    if empty {
        return 1.0;
    }
    match path() {
        Some(p) if CUT.with(|c| c.borrow().contains(&key(&p))) => 0.5,
        _ => 1.0,
    }
}
fn set_cut(paths: &[PathBuf]) {
    CUT.with(|c| {
        let mut c = c.borrow_mut();
        c.clear();
        c.extend(paths.iter().map(|p| key(p)));
    });
}

static CLIP_TICKET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static REMOTE_CLIPBOARD: std::sync::Mutex<Option<(Vec<PathBuf>, bool, u32)>> =
    std::sync::Mutex::new(None);
pub(crate) fn remote_clipboard() -> Option<(Vec<PathBuf>, bool)> {
    let mut clipboard = REMOTE_CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    if clipboard
        .as_ref()
        .is_some_and(|(_, _, seq)| *seq != oriel_shell::clipboard::sequence())
    {
        *clipboard = None;
    }
    clipboard
        .as_ref()
        .map(|(paths, cut, _)| (paths.clone(), *cut))
}
fn next_ticket() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
/// What the paste buttons know about the system clipboard. It is kept per sequence
/// number, so that drawing the buttons never reads clipboard data.
#[derive(Clone, Copy)]
struct SystemClip {
    sequence: u32,
    pasteable: bool,
}
struct PendingPaste {
    serial: u64,
    /// The folder on screen when the user pasted.
    folder: PathBuf,
    dest: PathBuf,
    started: Instant,
}
/// The answer arrives later. By then the user may be renaming or in another folder.
fn may_open_link(renaming: bool, current: Option<&Target>, pasted_in: &Path) -> bool {
    !renaming && current.is_some_and(|t| t.folder == pasted_in)
}
enum Done {
    Written {
        serial: u64,
        result: Result<u32, String>,
    },
    Read {
        serial: u64,
        result: Result<oriel_shell::clipboard::Contents, String>,
    },
    Links {
        sequence: u32,
        found: bool,
    },
}
/// What the pane put on the clipboard (internal copy / cut), plus worker plumbing.
pub(crate) struct Clip {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
    /// Clipboard sequence number after our last write (None while writing).
    pub sequence: Option<u32>,
    serial: u64,
    pending_archive: Option<u32>,
    pending_paste: Option<PendingPaste>,
    system: std::cell::Cell<Option<SystemClip>>,
    tx: std::sync::mpsc::Sender<Done>,
    rx: std::sync::mpsc::Receiver<Done>,
    window: Arc<AtomicIsize>,
}
impl Clip {
    pub fn new(window: Arc<AtomicIsize>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            paths: vec![],
            cut: false,
            sequence: None,
            pending_archive: None,
            serial: 0,
            pending_paste: None,
            system: Default::default(),
            tx,
            rx,
            window,
        }
    }
    /// Whether another program left files or download links on the clipboard.
    /// Text counts as "no" until a worker has read it, because the program that owns
    /// it may take its time to hand it over.
    pub(crate) fn system_can_paste(&self, sequence: u32) -> bool {
        if let Some(known) = self.system.get().filter(|k| k.sequence == sequence) {
            return known.pasteable;
        }
        let pasteable = oriel_shell::clipboard::has_files();
        self.system.set(Some(SystemClip {
            sequence,
            pasteable,
        }));
        if !pasteable && oriel_shell::clipboard::has_text() {
            self.spawn(move || Done::Links {
                sequence,
                found: oriel_shell::clipboard::has_links_at(sequence),
            });
        }
        pasteable
    }
    fn links_checked(&self, sequence: u32, found: bool) {
        if let Some(mut known) = self.system.get().filter(|k| k.sequence == sequence) {
            known.pasteable |= found;
            self.system.set(Some(known));
        }
    }
    fn spawn(&self, work: impl FnOnce() -> Done + Send + 'static) {
        let (tx, window) = (self.tx.clone(), self.window.clone());
        let _ = std::thread::Builder::new()
            .name("clipboard".into())
            .spawn(move || {
                let _ = tx.send(work());
                let raw = window.load(Ordering::Acquire);
                if raw != 0 {
                    let _ = platform::post(HWND(raw as *mut _), WM_CLIPBOARD_DONE);
                }
            });
    }
    fn clear(&mut self) {
        let _ = CLIP_TICKET.compare_exchange(self.serial, 0, Ordering::AcqRel, Ordering::Acquire);
        self.serial = 0;
        self.pending_archive = None;
        self.paths.clear();
        self.cut = false;
        set_cut(&[]);
    }
}

/// Smart selection / rename after a job, applied when the new listing arrives.
#[derive(Clone)]
pub(crate) enum Want {
    /// Start the Shell selection deadline only after this navigation commits.
    Reveal(Vec<String>),
    /// Select (and optionally rename) this item once it is listed.
    Path { path: PathBuf, rename: bool },
    /// Select the item at this position (clamped) once every deleted item has
    /// left the listing (an incremental sync keeps the listing generation).
    Position { position: usize, target: Target },
    /// Batch rename: select these items (at their final paths) once every
    /// renamed one (`wait`) is listed.
    Paths {
        select: Vec<PathBuf>,
        wait: Vec<PathBuf>,
    },
}
#[derive(Clone)]
pub(crate) struct PendingSelect {
    /// The pane that issued the command (never the active pane at completion).
    pub pane: crate::workspace::PaneId,
    pub folder: PathBuf,
    pub want: Want,
    pub generation: u64,
    pub deadline: Instant,
}
impl PendingSelect {
    pub(crate) fn reveal(
        pane: crate::workspace::PaneId,
        folder: PathBuf,
        names: Vec<String>,
    ) -> Self {
        Self {
            pane,
            folder,
            want: Want::Reveal(names),
            generation: 0,
            deadline: Instant::now(),
        }
    }

    fn ready(&mut self, listed: bool, now: Instant) -> bool {
        if let Want::Reveal(names) = &self.want {
            if !listed {
                return false;
            }
            self.want = if let [name] = names.as_slice() {
                Want::Path {
                    path: self.folder.join(name),
                    rename: false,
                }
            } else {
                let select: Vec<_> = names.iter().map(|name| self.folder.join(name)).collect();
                Want::Paths {
                    wait: select.clone(),
                    select,
                }
            };
            self.deadline = now + Duration::from_secs(2);
        }
        now <= self.deadline
    }
}

fn listed_ids(m: &model::FolderModel, select: &[PathBuf], wait: &[PathBuf]) -> Option<Vec<u32>> {
    let find = |q: &PathBuf| {
        m.indices
            .iter()
            .copied()
            .find(|&id| m.path_of(id).is_some_and(|x| model::same_folder(&x, q)))
    };
    wait.iter()
        .all(|q| find(q).is_some())
        .then(|| select.iter().filter_map(find).collect())
}

pub(crate) struct Confirm {
    pub serial: u64,
    pub texts: [String; 5],
    pub target: Target,
    pub permanent: bool,
    pub search: Option<SearchDelete>,
}
#[derive(Default)]
pub(crate) struct EditState {
    pub confirm: Option<Confirm>,
    waiting: std::collections::VecDeque<Confirm>,
    pub confirm_serial: u64,
    pub dialog_open: bool,
    /// Job → what to select when it finishes (new folder, delete).
    pub after_job: std::collections::HashMap<oriel_ops::manager::JobId, PendingSelect>,
    search_jobs: std::collections::HashMap<oriel_ops::manager::JobId, SearchDelete>,
}

impl EditState {
    pub(crate) fn take_confirm(&mut self, hwnd: HWND, serial: u64) -> Option<Confirm> {
        self.confirm.as_ref().filter(|c| c.serial == serial)?;
        self.dialog_open = false;
        let current = self.confirm.take();
        self.confirm = self.waiting.pop_front();
        if let Some(next) = &self.confirm {
            let _ = platform::post_with(hwnd, WM_EDIT_CONFIRM, next.serial as usize);
        }
        current
    }
}

impl Pane<'_> {
    /// The command target at trigger time; `None` when there is no clear target.
    pub(crate) fn file_target(&self, ctx: &PaneContext<'_>) -> Option<Target> {
        (ctx.ui.input.focused == Some(ctx.ui.content))
            .then(|| self.toolbar_target())
            .flatten()
    }

    pub(super) fn refuse_write(
        &mut self,
        ctx: &mut PaneContext<'_>,
        target: Option<&Path>,
    ) -> bool {
        let path = target.unwrap_or_else(|| self.write_target());
        if let Err(reason) = oriel_fs::route::write_gate(path) {
            self.toast(
                ctx,
                self.s.model.strings.write_refusal(reason),
                toast::ToastKind::Error,
                None,
            );
            return true;
        }
        false
    }
    fn write_target(&self) -> &Path {
        self.target_miller_column()
            .and_then(|(_, path)| path)
            .unwrap_or(&self.s.navigation.current)
    }

    pub(crate) fn restrict_toolbar_actions(&self, state: &mut crate::command_bar::ToolbarState) {
        // The same provider capabilities as refuse_write. Copy and sort need no write access.
        let writable = oriel_fs::route::write_gate(self.write_target()).is_ok();
        if !writable || self.s.has_no_folder() {
            state.new_folder = false;
            state.new_dropdown = false;
            state.paste = false;
        }
        state.cut &= writable;
        state.delete &= writable;
        state.rename = state.rename && writable && self.can_rename_selection();
    }

    fn target_miller_column(&self) -> Option<(usize, Option<&Path>)> {
        self.in_miller().then(|| {
            let i = self.s.views.miller.active_index();
            (i, self.s.views.miller.path(i))
        })
    }

    pub(crate) fn shelf_destination(&self) -> Option<PathBuf> {
        if self.s.location != special::Location::Folder
            || self.s.log_page.open
            || self.s.search.active()
            || self.category().is_some()
        {
            return None;
        }
        let model = self.interaction_model();
        target_column(self.s.views.mode, self.target_miller_column(), model)?;
        oriel_fs::route::write_gate(&model.root).ok()?;
        Some(model.root.clone())
    }

    pub(crate) fn toolbar_target(&self) -> Option<Target> {
        if self.s.location != special::Location::Folder {
            return None;
        }
        capture_target(
            self.s.id,
            self.s.views.mode,
            self.target_miller_column(),
            self.interaction_model(),
        )
    }

    pub(crate) fn toolbar_input(
        &self,
        clip_seq: Option<u32>,
        system_clip_has_files: bool,
        first_frame: bool,
    ) -> crate::command_bar::ToolbarInput {
        use crate::workspace::tabs::TabKind;
        let tab_kind = self.s.tab_kind();
        let view_mode = self.s.views.mode;
        let model = self.interaction_model();
        let has_target = tab_kind == TabKind::Folder
            && target_column(view_mode, self.target_miller_column(), model).is_some();
        // The model retains only displayed real item IDs; List's parent row
        // lives in the view. A snapshot needs the count, not paths in view order.
        let selected_count = if has_target {
            model.selection.selected.len()
        } else if tab_kind == TabKind::Bin {
            self.s.recycle.selection.selected.len()
        } else {
            0
        };
        crate::command_bar::ToolbarInput {
            tab_kind,
            view_mode,
            has_target,
            selected_count,
            extract: first_frame
                && has_target
                && selected_count != 0
                && model.selection.selected.iter().all(|&id| {
                    model.entry(id).is_some_and(|e| !e.is_dir())
                        && model
                            .path_of(id)
                            .is_some_and(|path| oriel_fs::archive::local_archive(&path, false))
                }),
            internal_clip_has_paths: remote_clipboard().is_some()
                || clip_seq.is_some()
                    && self.w.clip.sequence == clip_seq
                    && !self.w.clip.paths.is_empty(),
            system_clip_has_files,
            sort: self.s.model.effective_order(),
            group_by: self.s.model.group_by(),
            // The window knows the tab's shape (`sync_toolbar_state`).
            split: false,
            multi: None,
        }
    }
    /// Our internal clipboard state is gone (another write, e.g. copy path).
    pub(crate) fn clip_forget(&mut self) {
        self.w.clip.clear();
        self.w.clip.sequence = None;
    }
    pub(crate) fn edit_strings(&self) -> &'static crate::strings::Strings {
        self.s.model.strings
    }
    pub(crate) fn clip_copy(&mut self, ctx: &mut PaneContext<'_>, cut: bool) {
        if cut && self.refuse_write(ctx, None) {
            return;
        }
        if !cut
            && oriel_core::location::VirtualLocation::from_path(&self.interaction_model().root)
                .is_some_and(|l| {
                    l.kind() != oriel_core::location::LocationKind::Archive
                        && l.remote_path().is_none()
                })
        {
            self.copy_as_path(ctx);
            return;
        }
        let Some(t) = self.file_target(ctx) else {
            return;
        };
        if t.items.is_empty() {
            return; // Issue #62: no selection → nothing.
        }
        let paths = t.paths();
        self.w.clip.serial = next_ticket();
        let serial = self.w.clip.serial;
        CLIP_TICKET.store(serial, Ordering::Release);
        self.w.clip.paths = paths.clone();
        self.w.clip.cut = cut;
        self.w.clip.sequence = None;
        set_cut(if cut { &paths } else { &[] });
        let strings = self.edit_strings();
        let name = paths
            .first()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let text = strings.clipboard_done(cut, paths.len(), &name);
        *REMOTE_CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if paths.iter().any(|p| oriel_ops::remote::is_remote(p)) {
            let sequence = oriel_shell::clipboard::sequence();
            *REMOTE_CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((paths, cut, sequence));
            // The process-wide buffer is the sole owner, including across windows.
            // Keeping a second per-window cut would allow a consumed move to paste again.
            self.w.clip.paths.clear();
            self.w.clip.cut = false;
            self.w.clip.sequence = None;
            set_cut(&[]);
            self.toast(ctx, text, toast::ToastKind::Success, None);
            ctx.changed(true);
            return;
        }
        if oriel_fs::archive::staging::contains_archive(&paths) {
            let large = paths.len() > 64
                || t.items.iter().any(|i| i.is_dir)
                || t.items
                    .iter()
                    .filter_map(|i| self.interaction_model().entry(i.id))
                    .map(|e| e.size)
                    .fold(0u64, u64::saturating_add)
                    > 8 * 1024 * 1024;
            let before = oriel_shell::clipboard::sequence();
            self.w.clip.pending_archive = Some(before);
            let (tx, window) = (self.w.clip.tx.clone(), self.w.clip.window.clone());
            let description = strings.archive_staging();
            let job =
                self.w
                    .ops
                    .manager()
                    .stage_clipboard(description.into(), large, move |control| {
                        let current = || {
                            CLIP_TICKET.load(Ordering::Acquire) == serial
                                && !control.cancelled()
                                && window.load(Ordering::Acquire) != 0
                                && oriel_shell::clipboard::sequence() == before
                        };
                        let result =
                            oriel_fs::archive::staging::materialize_entries(&paths, || !current())
                                .map_err(|e| strings.archive_entry_error(e).to_owned())
                                .and_then(|staged| {
                                    if staged.is_empty() {
                                        return Err(String::from(current_text(
                                            Key::Text_edit_ops_1,
                                        )));
                                    }
                                    oriel_shell::clipboard::set_files_checked(
                                        &staged, false, current,
                                    )
                                    .map_err(|e| e.message())
                                });
                        let success = result.is_ok();
                        let _ = tx.send(Done::Written { serial, result });
                        let hwnd = window.load(Ordering::Acquire);
                        if hwnd != 0 {
                            let _ = platform::post(HWND(hwnd as *mut _), WM_CLIPBOARD_DONE);
                        }
                        success
                    });
            if job.is_err() {
                self.clip_forget();
                self.toast(
                    ctx,
                    strings.clipboard_failed(),
                    toast::ToastKind::Error,
                    None,
                );
            } else {
                self.toast(ctx, description, toast::ToastKind::Info, None);
            }
            return;
        }
        self.w.clip.pending_archive = None;
        self.w.clip.spawn(move || Done::Written {
            serial,
            result: oriel_shell::clipboard::set_files_checked(&paths, cut, || {
                CLIP_TICKET.load(Ordering::Acquire) == serial
            })
            .map_err(|e| e.message()),
        });
        self.toast(ctx, text, toast::ToastKind::Success, None);
        ctx.changed(true);
    }
    pub(crate) fn download_link(&self, ctx: &PaneContext<'_>, text: String) {
        let folder =
            if self.s.location == super::special::Location::Folder && !self.s.has_no_folder() {
                self.s.model.root.clone()
            } else {
                PathBuf::new()
            };
        crate::window::downloads::open_link(ctx.hwnd, text, folder);
    }
    pub(crate) fn clip_paste(&mut self, ctx: &mut PaneContext<'_>) {
        if self.refuse_write(ctx, None) {
            return;
        }
        if self.s.has_no_folder() {
            return;
        }
        let Some(t) = self.file_target(ctx) else {
            return;
        };
        let folder = t.folder.clone();
        let dest = t.paste_folder();
        if let Some((paths, cut)) = remote_clipboard() {
            if cut {
                *REMOTE_CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            self.paste_files(ctx, paths, cut, dest, None);
            return;
        }
        // Internal state is valid only while the clipboard still holds our write.
        let ours = self
            .w
            .clip
            .sequence
            .is_some_and(|s| s == oriel_shell::clipboard::sequence());
        let pending = self.w.clip.pending_archive.is_some_and(|seq| {
            seq == oriel_shell::clipboard::sequence()
                && self.w.clip.serial == CLIP_TICKET.load(Ordering::Acquire)
        });
        if (ours || pending) && !self.w.clip.paths.is_empty() {
            let (paths, cut) = (self.w.clip.paths.clone(), self.w.clip.cut);
            let sequence = self.w.clip.sequence;
            self.paste_files(ctx, paths, cut, dest, sequence);
            return;
        }
        self.w.clip.serial = next_ticket();
        let serial = self.w.clip.serial;
        self.w.clip.pending_paste = Some(PendingPaste {
            serial,
            folder,
            dest,
            started: Instant::now(),
        });
        self.w.clip.spawn(move || Done::Read {
            serial,
            result: oriel_shell::clipboard::read().map_err(|e| e.message()),
        });
    }
    fn paste_files(
        &mut self,
        ctx: &mut PaneContext<'_>,
        paths: Vec<PathBuf>,
        cut: bool,
        dest: PathBuf,
        sequence: Option<u32>,
    ) {
        let cut = cut && !oriel_fs::archive::staging::contains_archive(&paths);
        if cut
            && paths.iter().all(|p| {
                p.parent()
                    .is_some_and(|parent| model::same_folder(parent, &dest))
            })
        {
            return; // Cut + paste into the same folder: nothing to do (fixes 91 §06 #3).
        }
        let spec = if cut {
            JobSpec::Move {
                sources: paths,
                dest,
            }
        } else {
            JobSpec::Copy {
                sources: paths,
                dest,
            }
        };
        self.start_job(ctx, spec);
        if cut {
            // A cut pastes once: forget it and empty the clipboard. Nothing is reported
            // to the source (a Shell source deletes its originals on PASTESUCCEEDED —
            // also the ones a conflict "跳过" keeps); our move job does the work.
            self.w.clip.clear();
            if let Some(seq) = sequence {
                std::thread::spawn(move || {
                    let _ = oriel_shell::clipboard::finish_cut_paste(seq);
                });
            }
            ctx.changed(true);
        }
    }
    /// `WM_APP+31`: clipboard worker results.
    pub(crate) fn poll_clipboard(&mut self, ctx: &mut PaneContext<'_>) {
        let strings = self.edit_strings();
        while let Ok(done) = self.w.clip.rx.try_recv() {
            match done {
                Done::Written { serial, result } => {
                    if serial != self.w.clip.serial {
                        continue;
                    }
                    match result {
                        Ok(seq) => {
                            self.w.clip.sequence = Some(seq);
                            if self.w.clip.pending_archive.take().is_some() {
                                #[cfg(not(feature = "release"))]
                                record(
                                    ctx.diag,
                                    "archive_materialise",
                                    &[("sequence", &seq.to_string())],
                                );
                                self.toast(
                                    ctx,
                                    strings.clipboard_done(
                                        false,
                                        self.w.clip.paths.len(),
                                        self.w
                                            .clip
                                            .paths
                                            .first()
                                            .and_then(|p| p.file_name())
                                            .and_then(|s| s.to_str())
                                            .unwrap_or(""),
                                    ),
                                    toast::ToastKind::Success,
                                    None,
                                );
                            }
                        }
                        Err(e) => {
                            error(ctx.diag, &format!("clipboard write: {e}"));
                            self.w.clip.clear();
                            self.toast(
                                ctx,
                                strings.clipboard_failed(),
                                toast::ToastKind::Error,
                                None,
                            );
                        }
                    }
                }
                Done::Links { sequence, found } => self.w.clip.links_checked(sequence, found),
                Done::Read { serial, result } => {
                    let Some(paste) = self.w.clip.pending_paste.take() else {
                        continue;
                    };
                    if paste.serial != serial {
                        self.w.clip.pending_paste = Some(paste);
                        continue;
                    }
                    if paste.started.elapsed() > Duration::from_secs(5) {
                        self.toast(ctx, strings.paste_failed(), toast::ToastKind::Error, None);
                        continue;
                    }
                    match result {
                        Ok(oriel_shell::clipboard::Contents::Files { paths, cut }) => {
                            let seq = oriel_shell::clipboard::sequence();
                            self.paste_files(ctx, paths, cut, paste.dest, Some(seq));
                        }
                        Ok(oriel_shell::clipboard::Contents::Virtual) => {
                            self.start_job(ctx, JobSpec::PasteVirtual { dest: paste.dest });
                        }
                        Ok(oriel_shell::clipboard::Contents::Links(links)) => {
                            let renaming = self.s.rename.editor.is_some();
                            let current = self.file_target(ctx);
                            if may_open_link(renaming, current.as_ref(), &paste.folder) {
                                crate::window::downloads::open_link(ctx.hwnd, links.0, paste.dest);
                            }
                        }
                        Ok(oriel_shell::clipboard::Contents::Nothing) => {}
                        Err(e) => {
                            error(ctx.diag, &format!("clipboard read: {e}"));
                            self.toast(ctx, strings.paste_failed(), toast::ToastKind::Error, None);
                        }
                    }
                }
            }
        }
        ctx.changed(true);
    }
    /// `WM_CLIPBOARDUPDATE`: another writer replaced our data → forget it.
    pub(crate) fn clipboard_changed(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(ours) = self.w.clip.sequence else {
            return; // Our own write is still in flight.
        };
        if ours != oriel_shell::clipboard::sequence() && !self.w.clip.paths.is_empty() {
            self.w.clip.clear();
            self.w.clip.sequence = None;
            ctx.changed(true);
        }
    }
    /// Esc with cut items clears the cut state (and the internal clipboard).
    pub(crate) fn clear_cut(&mut self, ctx: &mut PaneContext<'_>) -> bool {
        if remote_clipboard().is_some_and(|(_, cut)| cut) {
            *REMOTE_CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner()) = None;
            ctx.changed(true);
            return true;
        }
        if !self.w.clip.cut || self.w.clip.paths.is_empty() {
            return false;
        }
        self.w.clip.clear();
        self.w.clip.sequence = None;
        ctx.changed(true);
        true
    }
    pub(crate) fn copy_as_path(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(t) = self.file_target(ctx) else {
            return;
        };
        if t.items.is_empty() {
            return;
        }
        let text = t
            .items
            .iter()
            .map(|i| format!("\"{}\"", super::navigation::display(&i.path)))
            .collect::<Vec<_>>()
            .join("\r\n");
        let strings = self.edit_strings();
        match oriel_shell::clipboard::set_text(ctx.hwnd.0 as isize, &text) {
            Ok(_) => {
                self.w.clip.clear();
                self.w.clip.sequence = None;
                self.toast(
                    ctx,
                    strings.path_copied(),
                    toast::ToastKind::Success,
                    Some(Duration::from_millis(2000)),
                );
            }
            Err(e) => {
                error(ctx.diag, &format!("copy as path: {e}"));
                self.toast(
                    ctx,
                    strings.clipboard_failed(),
                    toast::ToastKind::Error,
                    None,
                );
            }
        }
    }
    /// Ctrl+Shift+V: shortcuts in the focused folder (never into a selected subfolder).
    pub(crate) fn paste_shortcut(&mut self, ctx: &mut PaneContext<'_>) {
        if self.refuse_write(ctx, None) {
            return;
        }
        if self.s.has_no_folder() {
            return;
        }
        let Some(t) = self.file_target(ctx) else {
            return;
        };
        let ours = self
            .w
            .clip
            .sequence
            .is_some_and(|s| s == oriel_shell::clipboard::sequence());
        let targets = if ours && !self.w.clip.paths.is_empty() {
            self.w.clip.paths.clone()
        } else {
            match oriel_shell::clipboard::read() {
                Ok(oriel_shell::clipboard::Contents::Files { paths, .. }) => paths,
                _ => return,
            }
        };
        let suffix = self.edit_strings().shortcut_suffix().to_string();
        self.start_job(
            ctx,
            JobSpec::Shortcut {
                targets,
                dest: t.folder,
                suffix,
            },
        );
    }
    pub(crate) fn duplicate(&mut self, ctx: &mut PaneContext<'_>) {
        if self.refuse_write(ctx, None) {
            return;
        }
        if self.category().is_some() {
            return;
        }
        let Some(t) = self.file_target(ctx) else {
            return;
        };
        if t.items.is_empty() {
            return;
        }
        let suffix = self.edit_strings().duplicate_suffix().to_string();
        self.start_job(
            ctx,
            JobSpec::Duplicate {
                paths: t.paths(),
                suffix,
            },
        );
    }
    /// Ctrl+Shift+N: `新建文件夹` (or `(1)`…) in the target column / folder, then the
    /// F2 editor on it once it is listed.
    pub(crate) fn new_folder(&mut self, ctx: &mut PaneContext<'_>) {
        if self.refuse_write(ctx, None) {
            return;
        }
        if self.s.has_no_folder() {
            return;
        }
        let Some(t) = self.file_target(ctx) else {
            return;
        };
        self.new_folder_at(ctx, t.folder);
    }
    pub(super) fn new_folder_at(&mut self, ctx: &mut PaneContext<'_>, parent: PathBuf) {
        if self.refuse_write(ctx, Some(&parent)) {
            return;
        }
        let base_name = self.edit_strings().new_folder_name().to_string();
        let generation = self.interaction_model().listing_generation;
        if let Some(job) = self.start_job(
            ctx,
            JobSpec::NewFolder {
                parent: parent.clone(),
                base_name,
            },
        ) {
            self.w.edit.after_job.insert(
                job,
                PendingSelect {
                    pane: self.s.id,
                    folder: parent,
                    want: Want::Path {
                        path: PathBuf::new(),
                        rename: true,
                    },
                    generation,
                    deadline: Instant::now() + Duration::from_secs(10),
                },
            );
        }
    }
    /// Delete / Shift+Delete: nothing without a selection (fixes #11); asks per
    /// `ConfirmDelete` (Delete) or always (Shift+Delete).
    pub(crate) fn delete_selection(&mut self, ctx: &mut PaneContext<'_>, permanent: bool) {
        if self.refuse_write(ctx, None) {
            return;
        }
        let Some(t) = self.file_target(ctx) else {
            return;
        };
        if t.items.is_empty() {
            return;
        }
        let permanent = permanent
            || t.items
                .iter()
                .any(|i| oriel_ops::remote::is_remote(&i.path));
        self.confirm_delete_target(ctx, t, permanent);
    }
    pub(crate) fn confirm_delete_target(
        &mut self,
        ctx: &mut PaneContext<'_>,
        t: Target,
        permanent: bool,
    ) {
        let confirm = permanent || ctx.settings.bool_value("ConfirmDelete").unwrap_or(true);
        if !confirm {
            self.start_delete(ctx, t, permanent);
            return;
        }
        self.ask_delete(ctx, t, permanent, false, None);
    }
    fn ask_delete(
        &mut self,
        ctx: &mut PaneContext<'_>,
        t: Target,
        permanent: bool,
        refused: bool,
        search: Option<SearchDelete>,
    ) {
        let strings = self.edit_strings();
        let name = t
            .items
            .first()
            .and_then(|i| i.path.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.w.edit.confirm_serial += 1;
        let serial = self.w.edit.confirm_serial;
        let confirm = Confirm {
            serial,
            texts: strings.delete_prompt(permanent, refused, t.items.len(), &name),
            target: t,
            permanent,
            search,
        };
        if oriel_ops::remote::is_remote(&confirm.target.folder) {
            record(
                ctx.diag,
                "remote_delete_confirmation",
                &[("permanent", "true"), ("content", &confirm.texts[2])],
            );
        }
        // Several jobs can finish during one event drain or a modal dialog.
        if self.w.edit.confirm.is_some() {
            self.w.edit.waiting.push_back(confirm);
        } else {
            self.w.edit.confirm = Some(confirm);
            let _ = platform::post_with(ctx.hwnd, WM_EDIT_CONFIRM, serial as usize);
        }
    }
    #[cfg(not(feature = "release"))]
    pub(crate) fn test_remote_delete(&mut self, ctx: &mut PaneContext<'_>, paths: &[PathBuf]) {
        let Some(mut t) = self.file_target(ctx) else {
            return;
        };
        if !oriel_ops::remote::is_remote(&t.folder)
            || paths.is_empty()
            || paths
                .iter()
                .any(|p| oriel_ops::remote::parent(p).as_ref() != Some(&t.folder))
        {
            return;
        }
        let model = self.interaction_model();
        let items: Vec<_> = model
            .indices
            .iter()
            .filter_map(|id| {
                let path = model.path_of(*id)?;
                paths.contains(&path).then(|| Item {
                    id: *id,
                    path,
                    is_dir: model.entry(*id).is_some_and(|e| e.is_dir()),
                })
            })
            .collect();
        if items.len() != paths.len() {
            return;
        }
        t.items = items;
        self.confirm_delete_target(ctx, t, true);
    }
    pub(crate) fn delete_confirmed(&mut self, ctx: &mut PaneContext<'_>, serial: u64, ok: bool) {
        let Some(c) = self.w.edit.take_confirm(ctx.hwnd, serial) else {
            return;
        };
        if !ok {
            return;
        }
        // The pane / column must still be the captured one (06 §删除 后处理).
        let still = if let Some(disk) = &self.s.disk {
            c.target.folder.starts_with(&disk.root)
        } else {
            self.file_target(ctx)
                .is_some_and(|now| now.folder == c.target.folder && now.column == c.target.column)
        };
        if still {
            self.start_delete(ctx, c.target, c.permanent);
        }
    }
    fn start_delete(&mut self, ctx: &mut PaneContext<'_>, t: Target, permanent: bool) {
        let generation = self.interaction_model().listing_generation;
        let position = t.first_position;
        let folder = t.folder.clone();
        if let Some(job) = self.start_job(
            ctx,
            JobSpec::Delete {
                paths: t.paths(),
                recycle: !permanent,
            },
        ) {
            if let Some(position) = position {
                self.w.edit.after_job.insert(
                    job,
                    PendingSelect {
                        pane: self.s.id,
                        folder,
                        want: Want::Position {
                            position,
                            target: t,
                        },
                        generation,
                        deadline: Instant::now() + Duration::from_secs(10),
                    },
                );
            }
        }
    }
    pub(crate) fn delete_from_search(&mut self, ctx: &mut PaneContext<'_>, request: SearchDelete) {
        if let Some((job, request)) = request.start(|spec| self.start_job(ctx, spec)) {
            self.w.edit.search_jobs.insert(job, request);
        }
    }

    /// A finished job's follow-up selection (called from the job runner).
    pub(crate) fn job_follow_up(
        &mut self,
        ctx: &mut PaneContext<'_>,
        job: oriel_ops::manager::JobId,
        outcome: &oriel_ops::jobs::Outcome,
    ) {
        if let Some(request) = self.w.edit.search_jobs.remove(&job) {
            let retry = request.finish(
                self.s.id,
                self.s.views.mode,
                outcome.success,
                outcome.cancelled,
                &outcome.errors,
            );
            if let Some((target, request)) = retry {
                self.ask_delete(ctx, target, true, true, Some(request));
            }
            return;
        }
        let Some(mut p) = self.w.edit.after_job.remove(&job) else {
            return;
        };
        if outcome.cancelled {
            return;
        }
        if let Want::Position { target, .. } = &mut p.want {
            if let Some(retry) = target.take_refused(&outcome.errors) {
                self.ask_delete(ctx, retry, true, true, None);
            }
        }
        if !outcome.success {
            return;
        }
        if let Want::Path { path, .. } = &mut p.want {
            match outcome.affected_paths.first() {
                Some(created) => *path = created.clone(),
                None => return,
            }
        }
        if let Want::Paths { select, wait } = &mut p.want {
            let rows: Vec<oriel_ops::rename::RenameRecord> = outcome
                .record
                .iter()
                .flat_map(|r| r.changes.iter())
                .filter_map(|c| match c {
                    oriel_ops::jobs::Change::BatchRename(rows) => Some(rows.clone()),
                    _ => None,
                })
                .flatten()
                .collect();
            for path in select.iter_mut() {
                if let Some(r) = rows.iter().find(|r| r.old_path == *path) {
                    *path = r.new_path.clone();
                }
            }
            *wait = rows.into_iter().map(|r| r.new_path).collect();
        }
        // Routed by the window to the pane that issued the command (p.pane).
        self.w
            .outbox
            .push(crate::workspace::route::PaneTask::Select(p));
    }
    /// A routed follow-up selection for this pane (from `job_follow_up`).
    pub(crate) fn accept_select(&mut self, ctx: &mut PaneContext<'_>, p: PendingSelect) {
        debug_assert_eq!(p.pane, self.s.id);
        self.s.pending_select = Some(p);
        self.apply_pending_select(ctx);
    }
    /// Applies the pending selection once the target folder's listing changed.
    pub(crate) fn apply_pending_select(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(p) = &mut self.s.pending_select else {
            return;
        };
        let nav = &self.s.navigation;
        if self.s.location != special::Location::Folder
            || (matches!(p.want, Want::Reveal(_))
                && ((nav.loading.is_none() && self.s.model.load_error)
                    || !model::same_folder(
                        nav.loading.as_ref().unwrap_or(&nav.current),
                        &p.folder,
                    )))
        {
            self.s.pending_select = None;
            return;
        }
        // The initial local load has no navigation ticket.
        let listed = nav.loading.is_none() && self.s.model.listing.is_some();
        if !p.ready(listed, Instant::now()) {
            if !matches!(p.want, Want::Reveal(_)) {
                self.s.pending_select = None;
            }
            return;
        }
        let Some(p) = &self.s.pending_select else {
            return;
        };
        let m = self.interaction_model();
        if !model::same_folder(&m.root, &p.folder) {
            return;
        }
        if let Want::Paths { select, wait } = &p.want {
            let Some(ids) = listed_ids(m, select, wait) else {
                return;
            };
            self.s.pending_select = None;
            let m = self.interaction_model_mut();
            let indices = m.indices.clone();
            for (i, id) in ids.iter().enumerate() {
                m.selection.click(&indices, *id, i > 0, false);
            }
            self.ensure_focus_visible();
            ctx.changed(true);
            return;
        }
        let id = match &p.want {
            Want::Path { path, .. } => m
                .indices
                .iter()
                .copied()
                .find(|&id| m.path_of(id).is_some_and(|q| model::same_folder(&q, path))),
            Want::Position { position, target } => {
                let listed = |q: &PathBuf| {
                    m.indices
                        .iter()
                        .any(|&id| m.path_of(id).is_some_and(|x| model::same_folder(&x, q)))
                };
                if m.listing_generation == p.generation
                    && target.items.iter().any(|i| listed(&i.path))
                {
                    return; // the deleted items are still listed: old listing
                }
                if m.indices.is_empty() {
                    self.s.pending_select = None;
                    return;
                }
                m.indices.get((*position).min(m.indices.len() - 1)).copied()
            }
            Want::Reveal(_) | Want::Paths { .. } => None,
        };
        let Some(id) = id else {
            return;
        };
        let rename = matches!(p.want, Want::Path { rename: true, .. });
        self.s.pending_select = None;
        let m = self.interaction_model_mut();
        let indices = m.indices.clone();
        m.selection.click(&indices, id, false, false);
        self.ensure_focus_visible();
        if rename {
            if self.s.visible {
                ctx.ui
                    .input
                    .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
            }
            self.begin_rename(ctx);
        }
        ctx.changed(true);
    }
    pub(crate) fn select_none(&mut self, ctx: &mut PaneContext<'_>) {
        if self.file_target(ctx).is_none() {
            return;
        }
        let m = self.interaction_model_mut();
        m.selection.selected.clear();
        m.selection.anchor = m.selection.focus;
        ctx.changed(true);
    }
    pub(crate) fn invert_selection(&mut self, ctx: &mut PaneContext<'_>) {
        if self.file_target(ctx).is_none() {
            return;
        }
        let m = self.interaction_model_mut();
        let inverted: std::collections::BTreeSet<u32> = m
            .indices
            .iter()
            .copied()
            .filter(|id| !m.selection.selected.contains(id))
            .collect();
        m.selection.selected = inverted.into();
        if let Some(first) = m
            .indices
            .iter()
            .copied()
            .find(|id| m.selection.selected.contains(id))
        {
            m.selection.focus = Some(first);
            m.selection.anchor = Some(first);
        }
        ctx.changed(true);
    }
    pub(super) fn target_with_properties(&self, ctx: &PaneContext<'_>) -> Option<Target> {
        let target = self.file_target(ctx)?;
        let is_about_the_page = target.items.is_empty();
        (!is_about_the_page || !self.s.has_no_folder()).then_some(target)
    }
    /// Alt+Enter: properties of the selection, or of the folder itself.
    pub(crate) fn properties(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(t) = self.target_with_properties(ctx) else {
            return;
        };
        if oriel_ops::remote::is_remote(&t.folder) {
            let item = t.items.first();
            let entry = item.and_then(|i| self.interaction_model().entry(i.id));
            let path = item.map_or(t.folder, |i| i.path.clone());
            let dir = item.is_none_or(|i| i.is_dir);
            let link = entry.is_some_and(|e| e.is_reparse_point());
            let size = entry.map_or(0, |e| e.size);
            let modified = entry.map_or(0, |e| e.modified);
            crate::window::remote::request_properties(ctx.hwnd, path, dir, link, size, modified);
            return;
        }
        if let Some(loc) = t
            .items
            .first()
            .and_then(|i| oriel_core::location::archive_location(&i.path))
        {
            self.archive_properties(ctx, loc);
            return;
        }
        if oriel_core::location::VirtualLocation::from_path(&t.folder).is_some() {
            let text = if crate::window::remote::is_remote(&t.folder) {
                self.s
                    .model
                    .strings
                    .write_refusal(oriel_fs::route::WriteRefusal::Unsupported)
                    .into()
            } else {
                t.items.first().map_or_else(
                    || super::navigation::display(&t.folder),
                    |i| super::navigation::display(&i.path),
                )
            };
            self.toast(ctx, text, toast::ToastKind::Info, None);
            return;
        }
        let paths = if t.items.is_empty() {
            vec![t.folder]
        } else {
            t.paths()
        };
        if let Err(e) = oriel_shell::fileops::properties(ctx.hwnd.0 as isize, &paths) {
            error(ctx.diag, &format!("properties: {e}"));
        }
    }
}

#[cfg(test)]
impl Clip {
    /// Stands in for files that another program put on the clipboard.
    pub(crate) fn assume_system_can_paste(&self) {
        self.links_checked(oriel_shell::clipboard::sequence(), true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::model::FolderModel;
    use std::sync::Arc;
    #[test]
    fn bug069_reveal_waits_for_listing_then_two_seconds_and_selects_in_order() {
        let folder = PathBuf::from(r"D:\files");
        let pane = crate::workspace::PaneId(1);
        let mut pending = PendingSelect::reveal(pane, folder.clone(), vec!["b".into(), "a".into()]);
        let now = Instant::now();
        assert!(!pending.ready(false, now));
        let loaded = now + Duration::from_secs(7);
        assert!(pending.ready(true, loaded));
        let Want::Paths { select, wait } = &pending.want else {
            panic!("expected multiple paths")
        };
        let missing = model(r"D:\files", &[("a", false)]);
        assert!(listed_ids(&missing, select, wait).is_none());
        let listed = model(r"D:\files", &[("a", false), ("b", false)]);
        assert_eq!(listed_ids(&listed, select, wait), Some(vec![1, 0]));
        assert!(!pending.ready(true, loaded + Duration::from_millis(2001)));
        let mut single = PendingSelect::reveal(pane, folder.clone(), vec!["gone".into()]);
        assert!(single.ready(true, loaded));
        assert!(
            matches!(single.want, Want::Path {path, rename: false} if path == folder.join("gone"))
        );
    }

    fn model(root: &str, names: &[(&str, bool)]) -> FolderModel {
        let mut m = FolderModel::new(&crate::strings::EN);
        m.root = root.into();
        m.set_listing(Arc::new(oriel_fs::FolderListing {
            entries: names
                .iter()
                .map(|(n, dir)| {
                    oriel_fs::Entry::new(
                        n.encode_utf16().collect(),
                        if *dir { 0x10 } else { 0 },
                        3,
                        0,
                    )
                    .unwrap()
                })
                .collect(),
            directory_mtime: 0,
            timings: Default::default(),
        }));
        m
    }
    #[test]
    fn imp007_only_refused_captured_items_get_permanent_wording() {
        use oriel_ops::jobs::{OpError, NOT_RECYCLABLE};
        let mut m = model(
            oriel_core::test_root::ROOT,
            &[("a", false), ("b", false), ("c", false)],
        );
        for &id in &m.indices {
            m.selection.click(&m.indices, id, true, false);
        }
        let mut target = capture(crate::workspace::PaneId(7), ViewMode::Details, None, &m).unwrap();
        let paths = target.paths();
        let errors = [
            OpError::new(5, &paths[1], "denied"),
            OpError::new(NOT_RECYCLABLE, &paths[2], ""),
            OpError::new(NOT_RECYCLABLE, "outside", ""),
        ];
        let retry = target.take_refused(&errors).unwrap();
        assert_eq!(retry.pane, target.pane);
        assert_eq!(retry.paths(), paths[2..]);
        assert_eq!(target.paths(), paths[..2]);
        assert!(target.take_refused(&errors).is_none());
        let text = crate::strings::ZH.delete_prompt(true, true, 1, "c");
        assert_eq!(text[1], "无法将“c”移到回收站。要永久删除吗？");
        assert_eq!(text[2], "此操作无法撤销。");
        assert_eq!(
            crate::strings::ZH.delete_prompt(true, true, 2, "")[1],
            "无法将这 2 项移到回收站。要永久删除吗？"
        );
    }
    #[test]
    fn unc_drag_capture_uses_the_result_path() {
        let mut m = model("computer://", &[("report.txt", false)]);
        let path = PathBuf::from(r"\\localhost\D$\工作\report.txt");
        m.search_paths = Some(vec![path.clone()].into());
        m.selection.click(&m.indices, 0, false, false);
        let target = capture(crate::workspace::PaneId(1), ViewMode::Details, None, &m).unwrap();
        assert_eq!(target.paths(), [path]);
    }

    #[test]
    fn capture_selection_in_view_order_and_paste_folder() {
        let mut m = model(r"C:\t", &[("b.txt", false), ("a", true), ("c.txt", false)]);
        let t = capture(crate::workspace::PaneId(1), ViewMode::Details, None, &m).unwrap();
        assert!(
            t.items.is_empty(),
            "no selection → empty target, folder kept"
        );
        assert_eq!(t.folder, PathBuf::from(r"C:\t"));
        assert_eq!(t.paste_folder(), PathBuf::from(r"C:\t"));
        let indices = m.indices.clone();
        let ids: Vec<u32> = indices.clone();
        m.selection.click(&indices, ids[2], false, false);
        m.selection.click(&indices, ids[0], true, false);
        let t = capture(crate::workspace::PaneId(1), ViewMode::Details, None, &m).unwrap();
        assert_eq!(t.items.len(), 2);
        assert_eq!(t.first_position, Some(0));
        assert!(
            t.items
                .iter()
                .map(|i| &i.path)
                .zip(
                    m.indices
                        .iter()
                        .filter(|i| m.selection.selected.contains(i))
                )
                .count()
                == 2
        );
        // A single selected folder is the paste destination (Issue #49).
        let folder_id = indices
            .iter()
            .copied()
            .find(|&id| m.entry(id).unwrap().is_dir())
            .unwrap();
        m.selection.click(&indices, folder_id, false, false);
        let t = capture(crate::workspace::PaneId(1), ViewMode::Details, None, &m).unwrap();
        assert_eq!(t.paste_folder(), PathBuf::from(r"C:\t\a"));
    }
    #[test]
    fn miller_capture_never_falls_back_to_another_column() {
        let m = model(r"C:\t\sub", &[("x.txt", false)]);
        let paths = vec![
            PathBuf::from(r"C:\t"),
            PathBuf::from(r"C:\t\sub"),
            PathBuf::from(r"C:\t\sub\deeper"),
        ];
        let t = capture(
            crate::workspace::PaneId(1),
            ViewMode::MillerColumns,
            Some((1, &paths)),
            &m,
        )
        .unwrap();
        assert_eq!(t.column, Some(1));
        assert_eq!(t.folder, PathBuf::from(r"C:\t\sub"));
        // The model is not the column at that index → no target, no guessing.
        assert_eq!(
            capture(
                crate::workspace::PaneId(1),
                ViewMode::MillerColumns,
                Some((2, &paths)),
                &m
            ),
            None
        );
        assert_eq!(
            capture(
                crate::workspace::PaneId(1),
                ViewMode::MillerColumns,
                Some((5, &paths)),
                &m
            ),
            None
        );
    }
    #[test]
    fn toolbar_snapshot_tracks_selection_in_every_folder_view() {
        let (_, results) = std::sync::mpsc::channel();
        let wake = browse::Wake::default();
        let load = browse::StartupLoad {
            loader: oriel_fs::FolderLoader::new(|_| {}).unwrap(),
            results,
            wake: wake.clone(),
            generation: 0,
            path: r"D:\folder".into(),
            initial_error: None,
            fallback: None,
        };
        let mut owned = crate::pane::parts::OwnedPane::new(
            &Default::default(),
            &Settings::default(),
            load,
            wake.window,
            PathBuf::new(),
        );
        let mut pane = owned.as_pane();
        pane.s.model = model(r"D:\folder", &[("file.txt", false), ("child", true)]);
        pane.show_miller_path(None, true, false);
        for mode in oriel_core::view_mode::WHEEL_SEQUENCE {
            pane.s.views.set_mode(mode);
            let entries = pane.interaction_model().indices.clone();
            for count in 0..=entries.len() {
                let model = pane.interaction_model_mut();
                model.selection.empty_click(false);
                for id in &entries[..count] {
                    model.selection.click(&entries, *id, true, false);
                }
                let input = pane.toolbar_input(None, false, true);
                assert!(input.has_target, "{mode:?}");
                assert_eq!(input.selected_count, count, "{mode:?}");
                assert_eq!(pane.toolbar_target().unwrap().items.len(), count);
                assert_eq!(crate::command_bar::toolbar_state(input).copy, count > 0);
            }
        }
    }
    #[test]
    fn cut_factor_only_for_cut_items() {
        assert_eq!(
            cut_factor(|| panic!("no path work while nothing is cut")),
            1.0
        );
        set_cut(&[PathBuf::from(r"C:\T\A.txt")]);
        assert_eq!(cut_factor(|| Some(PathBuf::from(r"c:\t\a.txt"))), 0.5);
        assert_eq!(cut_factor(|| Some(PathBuf::from(r"c:\t\b.txt"))), 1.0);
        set_cut(&[]);
        assert_eq!(cut_factor(|| None), 1.0);
    }

    #[test]
    fn downloader_link_paste_ignores_the_selection_but_not_a_new_folder() {
        let mut here = model(r"D:\folder", &[("file.txt", false), ("child", true)]);
        let indices = here.indices.clone();
        let target = |m: &FolderModel| {
            capture(crate::workspace::PaneId(1), ViewMode::Details, None, m).unwrap()
        };
        for index in &indices {
            here.selection.click(&indices, *index, false, false);
            let now = target(&here);
            assert_eq!(now.items.len(), 1);
            assert!(may_open_link(false, Some(&now), Path::new(r"D:\folder")));
            assert!(!may_open_link(true, Some(&now), Path::new(r"D:\folder")));
        }
        let moved = target(&model(r"D:\other", &[("x.txt", false)]));
        assert!(!may_open_link(false, Some(&moved), Path::new(r"D:\folder")));
        assert!(!may_open_link(false, None, Path::new(r"D:\folder")));
    }

    #[test]
    fn downloader_text_enables_paste_only_after_it_proved_to_be_a_link() {
        let clip = Clip::new(Default::default());
        clip.system.set(Some(SystemClip {
            sequence: 7,
            pasteable: false,
        }));
        assert!(!clip.system_can_paste(7));
        clip.links_checked(6, true);
        assert!(!clip.system_can_paste(7), "an answer about older contents");
        clip.links_checked(7, true);
        assert!(clip.system_can_paste(7));
    }
}

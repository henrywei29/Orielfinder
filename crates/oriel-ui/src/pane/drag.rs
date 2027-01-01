//! Drag and drop (M4.6, prd decision 8; 06 §拖放).
//!
//! **Source**: a press on a selected item (any folder view, nested tree rows, Miller
//! items) arms a drag; past `SM_CXDRAG` / `SM_CYDRAG` the window layer runs
//! `SHDoDragDrop` outside the App borrow (`window::drag`). A plain / Ctrl press on an
//! already selected item defers its click to the release, so a multi-selection can be
//! dragged (Explorer); no marquee and no click-open once a drag started.
//!
//! **Target**: the window layer's `IDropTarget` (`oriel_shell::dragdrop`) hands plain
//! data here: the point is hit-tested to a folder (folder row / tile / Miller item →
//! that folder, highlighted; blank → the shown folder / that column's folder; special
//! pages, header, toolbar → nothing), refusals (self / descendant, same-folder move,
//! modal dialog), the effect (`resolve_effect`), the drop description, Miller spring
//! folders (700 ms) and edge auto-scroll. `Drop` only queues the job (`WM_APP+39`), run
//! through the normal job path (conflict dialog, undo, toast, log, refresh).
//! Timers: 22 = spring folder, 23 = drag auto-scroll.
use super::*;
use crate::views::Item;
use oriel_shell::{
    clipboard::{DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE},
    dragdrop::{self as dnd, Description, Feedback, Image, Keys, DROPEFFECT_NONE},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

pub(crate) const WM_DROP_RUN: u32 = WM_APP + 39;
/// Dev smoke: drive the registered drop target with a programmatic data object.
#[cfg(not(feature = "release"))]
pub(crate) const WM_DND_TEST: u32 = WM_APP + 40;
pub(crate) const TIMER_SPRING: usize = 22;
pub(crate) const TIMER_DRAG_SCROLL: usize = 23;
/// Miller spring folders (06 §弹簧加载, `SPRING_LOAD_DELAY_MS`).
pub const SPRING_MS: u64 = 700;
const SCROLL_TICK_MS: u32 = 16;

/// What lies under a drop point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spot {
    /// Not a drop target: Home / bin / log page, header, toolbar, address bar,
    /// loading / error pages.
    Nothing,
    /// The blank area of a view / Miller column that shows `folder`.
    Blank {
        folder: PathBuf,
        column: Option<usize>,
    },
    /// An item (`position` in its model's view order).
    Item {
        id: u32,
        position: usize,
        path: PathBuf,
        is_dir: bool,
        column: Option<usize>,
    },
}
/// The resolved drop destination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropTo {
    pub folder: PathBuf,
    /// The highlighted folder item: (Miller column, id, position).
    pub highlight: Option<Highlight>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Highlight {
    pub column: Option<usize>,
    pub id: u32,
    pub position: usize,
}
/// Folder item → that folder (highlighted); file item → its folder; blank → the
/// shown folder / column folder; nothing → no target.
pub fn resolve_target(spot: &Spot) -> Option<DropTo> {
    match spot {
        Spot::Nothing => None,
        Spot::Blank { folder, .. } => Some(DropTo {
            folder: folder.clone(),
            highlight: None,
        }),
        Spot::Item {
            id,
            position,
            path,
            is_dir: true,
            column,
        } => Some(DropTo {
            folder: path.clone(),
            highlight: Some(Highlight {
                column: *column,
                id: *id,
                position: *position,
            }),
        }),
        Spot::Item { path, .. } => path.parent().map(|parent| DropTo {
            folder: parent.to_path_buf(),
            highlight: None,
        }),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The target is a source or lies under one (`Error_DropIntoSelected`).
    IntoSelected,
    /// A move into the folder the sources already are in.
    SameFolder,
}
fn key(p: &Path) -> String {
    p.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}
/// `target` equals `source` or lies under it (case-insensitive, `\`-separated).
pub fn same_or_under(target: &Path, source: &Path) -> bool {
    let (t, s) = (key(target), key(source));
    t == s || t.starts_with(&format!("{s}\\"))
}
/// Refusal rules: never onto / under a source (any effect); no move into the folder
/// every source is already in. Copy / link into the same folder are allowed (copy =
/// keep-both copy, prd decision 3).
pub fn refusal(sources: &[PathBuf], target: &Path, effect: u32) -> Option<Refusal> {
    if sources.iter().any(|s| same_or_under(target, s)) {
        return Some(Refusal::IntoSelected);
    }
    if effect == DROPEFFECT_MOVE
        && !sources.is_empty()
        && sources
            .iter()
            .all(|s| s.parent().is_some_and(|p| key(p) == key(target)))
    {
        return Some(Refusal::SameFolder);
    }
    None
}
/// A refused drop of a multi-selection onto one of its own folders shows the error
/// toast (a single item released on itself stays silent, like Explorer).
pub fn toast_refusal(refusal: Option<Refusal>, sources: usize) -> bool {
    refusal == Some(Refusal::IntoSelected) && sources >= 2
}
/// Display name for the description's `%1`: the folder name, a drive root as is.
pub fn display_name(folder: &Path) -> String {
    folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.to_string_lossy().into_owned())
}
/// The drop description for an effect / refusal.
pub fn description(
    strings: &crate::strings::Strings,
    effect: u32,
    refusal: Option<Refusal>,
    name: &str,
) -> Description {
    let (image, message, insert) = match (refusal, effect) {
        (Some(Refusal::IntoSelected), _) => (Image::None, strings.drop_into_selected(), ""),
        (Some(Refusal::SameFolder), _) => return Description::cleared(),
        (None, DROPEFFECT_MOVE) => (Image::Move, strings.drop_move(), name),
        (None, DROPEFFECT_COPY) => (Image::Copy, strings.drop_copy(), name),
        (None, DROPEFFECT_LINK) => (Image::Link, strings.drop_link(), name),
        _ => (Image::None, strings.drop_invalid(), ""),
    };
    Description {
        image,
        message: message.to_string(),
        insert: insert.to_string(),
    }
}

// A drive row already provides its root. Compare drive letters without probing
// volumes in DragOver; archive sources still only advertise copy.
fn drive_feedback(
    strings: &crate::strings::Strings,
    paths: &[PathBuf],
    root: &Path,
    keys: Keys,
    allowed: u32,
    archive: bool,
) -> Feedback {
    let Some(first) = paths.first() else {
        return Feedback::refused();
    };
    if oriel_fs::route::write_gate(root).is_err() {
        return Feedback::refused();
    }
    let effect = if archive {
        allowed & DROPEFFECT_COPY
    } else {
        dnd::resolve_effect(keys, same_or_under(first, root), allowed)
    };
    let refused = refusal(paths, root, effect);
    Feedback {
        effect: if refused.is_none() {
            effect
        } else {
            DROPEFFECT_NONE
        },
        description: description(strings, effect, refused, &display_name(root)),
    }
}

/// Spring folder key: the Miller column and the hovered folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpringKey {
    pub column: usize,
    pub path: PathBuf,
}
/// What to do with the spring timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpringTimer {
    Keep,
    /// (Re)start with this delay in ms.
    Start(u64),
    Stop,
}
/// Spring-folder state machine (injected clock, ms): hovering a folder item arms it;
/// a different target restarts; leaving stops; it fires once per hover.
#[derive(Default, Debug)]
pub struct Spring {
    armed: Option<(SpringKey, u64)>,
    fired: Option<SpringKey>,
}
impl Spring {
    pub fn hover(&mut self, key: Option<SpringKey>, now: u64) -> SpringTimer {
        match key {
            None => {
                self.fired = None;
                if self.armed.take().is_some() {
                    SpringTimer::Stop
                } else {
                    SpringTimer::Keep
                }
            }
            Some(k) => {
                if self.armed.as_ref().is_some_and(|(a, _)| *a == k)
                    || self.fired.as_ref() == Some(&k)
                {
                    return SpringTimer::Keep;
                }
                self.fired = None;
                self.armed = Some((k, now + SPRING_MS));
                SpringTimer::Start(SPRING_MS)
            }
        }
    }
    /// Timer tick: the key to open when due (then disarmed), else the remaining delay.
    pub fn tick(&mut self, now: u64) -> (Option<SpringKey>, SpringTimer) {
        match self.armed.take() {
            None => (None, SpringTimer::Stop),
            Some((k, due)) if now >= due => {
                self.fired = Some(k.clone());
                (Some(k), SpringTimer::Stop)
            }
            Some((k, due)) => {
                self.armed = Some((k, due));
                (None, SpringTimer::Start(due - now))
            }
        }
    }
    pub fn stop(&mut self) -> bool {
        self.fired = None;
        self.armed.take().is_some()
    }
}

/// A press that may become a drag.
pub(crate) struct Press {
    start: [i32; 2],
    /// Click deferred to the release: (id, ctrl) of an already selected item.
    deferred: Option<(u32, bool)>,
    column: Option<usize>,
}
/// One drop session (DragEnter … DragLeave / Drop).
struct Session {
    archive: bool,
    paths: Vec<PathBuf>,
    allowed: u32,
    source_volume: Option<Option<u32>>,
    volumes: HashMap<String, Option<u32>>,
    last: Option<([f32; 2], Keys)>,
    refusal: Option<Refusal>,
}
#[derive(Default)]
pub(crate) struct Drag {
    pub(crate) press: Option<Press>,
    /// Paths of a drag to start (taken by the window layer).
    pub(crate) start: Option<DragStart>,
    /// Our own `SHDoDragDrop` is running.
    pub(crate) source: bool,
    pub(crate) archive_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    session: Option<Session>,
    pub(crate) highlight: Option<Highlight>,
    /// The pane whose item `highlight` names (M5.7: two panes share `Drag`).
    pub(crate) highlight_pane: Option<crate::workspace::PaneId>,
    spring: Spring,
    spring_timer: bool,
    /// Auto-scroll: the Miller column (or None = the view) and the point.
    scroll: Option<(Option<usize>, [f32; 2])>,
    scroll_timer: bool,
    pending: std::collections::VecDeque<oriel_ops::jobs::JobSpec>,
    /// Dev smoke: the programmatic drop to run (window layer).
    #[cfg(not(feature = "release"))]
    pub(crate) test: Option<TestDrop>,
}

pub(crate) enum DragStart {
    Selection(Vec<PathBuf>),
    Download(PathBuf),
}
/// Dev smoke: a drop driven through the registered `IDropTarget`.
#[cfg(not(feature = "release"))]
pub(crate) struct TestDrop {
    pub paths: Vec<PathBuf>,
    /// Client px.
    pub point: [f32; 2],
    /// `grfKeyState` modifier bits.
    pub keys: u32,
    /// "drop", "hover" (enter + over, stays), "leave", "over".
    pub stage: String,
}

impl Pane<'_> {
    fn drag_now(ctx: &PaneContext<'_>) -> u64 {
        ctx.diag
            .try_borrow()
            .map_or(0, |d| d.clock.elapsed().as_millis() as u64)
    }
    // ---------------------------------------------------------------- source
    /// Called by the list press handlers: whether a plain / Ctrl press on `item`
    /// (already selected) must defer its click to the release.
    pub(super) fn defer_click(model: &FolderModel, item: Option<Item>, keys: usize) -> bool {
        let (ctrl, shift) = (keys & 8 != 0, keys & 4 != 0);
        matches!(item, Some(Item::Entry(id)) if model.selection.selected.contains(&id))
            && !shift
            && (ctrl || model.selection.selected.len() > 1)
    }
    /// Arms a drag after a press on an item (its selection already applied / deferred).
    pub(super) fn arm_drag(
        &mut self,
        point: POINT,
        item: Option<Item>,
        deferred: Option<(u32, bool)>,
    ) {
        let selected = match item {
            Some(Item::Entry(id)) => {
                deferred.is_some() || self.interaction_model().selection.selected.contains(&id)
            }
            _ => false,
        };
        self.w.drag.press = selected.then(|| Press {
            start: [point.x, point.y],
            deferred,
            column: self.in_miller().then(|| self.s.views.miller.active_index()),
        });
    }
    /// Pointer move with an armed press: past the drag threshold the drag starts
    /// (the window layer takes `drag.start`). Returns true when the move was consumed.
    pub(crate) fn drag_move(&mut self, ctx: &mut PaneContext<'_>, point: POINT) -> bool {
        let Some(press) = &self.w.drag.press else {
            return false;
        };
        let (cx, cy) = platform::drag_threshold(ctx.g.dpi() as u32);
        if (point.x - press.start[0]).abs() < cx && (point.y - press.start[1]).abs() < cy {
            return true;
        }
        self.w.drag.press = None;
        let paths = self.drag_capture().map(|t| t.paths()).unwrap_or_default();
        if paths.is_empty() {
            return false;
        }
        self.finish_marquee(ctx);
        self.hide_tooltip(ctx);
        self.cancel_miller_open(ctx);
        self.interaction_model_mut().double_click = Default::default();
        self.w.drag.start = Some(DragStart::Selection(paths));
        true
    }
    /// The selection to drag (view order, nested rows included; no focus check).
    fn drag_capture(&self) -> Option<edit_ops::Target> {
        if oriel_core::location::VirtualLocation::from_path(&self.interaction_model().root)
            .is_some_and(|l| l.kind() != oriel_core::location::LocationKind::Archive)
        {
            return None;
        }
        let paths = self.s.views.miller.paths();
        let miller = self
            .in_miller()
            .then_some((self.s.views.miller.active_index(), paths.as_slice()));
        edit_ops::capture(
            self.s.id,
            self.s.views.mode,
            miller,
            self.interaction_model(),
        )
    }
    /// Release without a drag: apply the deferred click.
    pub(crate) fn drag_release(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(press) = self.w.drag.press.take() else {
            return;
        };
        let Some((id, ctrl)) = press.deferred else {
            return;
        };
        let miller = self.in_miller();
        if miller && press.column != Some(self.s.views.miller.active_index()) {
            return;
        }
        let m = self.interaction_model_mut();
        let indices = m.indices.clone();
        m.selection.click(&indices, id, ctrl, false);
        if miller {
            if !ctrl {
                self.miller_selection_changed(ctx);
            }
        } else {
            self.s.views.active_mut().selection_changed();
        }
        ctx.changed(true);
    }
    pub(crate) fn drag_cancel_press(&mut self) {
        self.w.drag.press = None;
    }
    /// A tab switch keeps the OLE session, but discards the old content target.
    pub(crate) fn pause_drag_target(&mut self, ctx: &mut PaneContext<'_>) {
        self.w.drag.highlight = None;
        self.w.drag.spring.stop();
        self.apply_spring_timer(ctx, SpringTimer::Stop);
        self.update_drag_scroll(ctx, None);
    }
    /// Our `SHDoDragDrop` returned.
    pub(crate) fn drag_source_done(&mut self, ctx: &mut PaneContext<'_>, effect: u32, ms: f64) {
        self.w.drag.source = false;
        record(
            ctx.diag,
            "drag_source_done",
            &[("effect", &effect.to_string()), ("ms", &format!("{ms:.1}"))],
        );
        ctx.changed(true);
    }

    // ---------------------------------------------------------------- target
    pub(super) fn drop_blocked(&self, ctx: &PaneContext<'_>) -> bool {
        ctx.closing
            || self.s.has_no_folder()
            || self.overlay_modal()
            || self.w.edit.dialog_open
            || self.s.menu.is_open()
            || self.s.location != special::Location::Folder
    }
    /// What lies under client point `p` (physical px).
    pub(crate) fn drop_spot(&self, ctx: &PaneContext<'_>, p: [f32; 2]) -> Spot {
        let spot = self.browse_spot(ctx, p);
        let column = match &spot {
            Spot::Item { column, .. } | Spot::Blank { column, .. } => *column,
            Spot::Nothing => return spot,
        };
        let root = column
            .and_then(|i| self.s.views.miller.path(i))
            .unwrap_or(&self.s.model.root);
        if oriel_fs::route::write_gate(root).is_err() {
            Spot::Nothing
        } else {
            spot
        }
    }

    pub(super) fn browse_spot(&self, ctx: &PaneContext<'_>, p: [f32; 2]) -> Spot {
        if self.s.location != special::Location::Folder {
            return Spot::Nothing;
        }
        let hit = ctx.ui.hit_test(p[0] as i32, p[1] as i32);
        if hit != Some(ctx.ui.content) {
            return Spot::Nothing;
        }
        if self.in_miller() {
            spot_in_miller(&self.s.views.miller, &self.s.model, p)
        } else {
            spot_in_view(self.s.views.active(), &self.s.model, p)
        }
    }
    fn volume_of(session: &mut Session, folder: &Path) -> Option<u32> {
        *session
            .volumes
            .entry(key(folder))
            .or_insert_with(|| dnd::volume_serial(folder))
    }
    pub(crate) fn drag_enter(
        &mut self,
        ctx: &mut PaneContext<'_>,
        paths: &[PathBuf],
        point: [f32; 2],
        keys: Keys,
        allowed: u32,
    ) -> Feedback {
        self.begin_drop_session(ctx, paths, allowed);
        self.drag_feedback(ctx, point, keys, Some(allowed))
    }
    pub(crate) fn begin_drop_session(
        &mut self,
        ctx: &PaneContext<'_>,
        paths: &[PathBuf],
        allowed: u32,
    ) {
        self.w.drag.session = Some(Session {
            archive: oriel_fs::archive::staging::contains_archive(paths),
            paths: paths.to_vec(),
            allowed,
            source_volume: None,
            volumes: HashMap::new(),
            last: None,
            refusal: None,
        });
        record(
            ctx.diag,
            "drop_enter",
            &[
                ("items", &paths.len().to_string()),
                ("allowed", &allowed.to_string()),
                ("internal", &self.w.drag.source.to_string()),
            ],
        );
    }
    pub(crate) fn drag_over(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: [f32; 2],
        keys: Keys,
        allowed: u32,
    ) -> Feedback {
        self.drag_feedback(ctx, point, keys, Some(allowed))
    }
    /// Effect + description at `point`; updates highlight, spring and auto-scroll.
    fn drag_feedback(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: [f32; 2],
        keys: Keys,
        allowed: Option<u32>,
    ) -> Feedback {
        let blocked = self.drop_blocked(ctx);
        let spot = if blocked {
            Spot::Nothing
        } else {
            self.drop_spot(ctx, point)
        };
        let strings = self.s.model.strings;
        let Some(session) = &mut self.w.drag.session else {
            return Feedback::refused();
        };
        if let Some(a) = allowed {
            session.allowed = a;
        }
        session.last = Some((point, keys));
        let target = resolve_target(&spot);
        let mut highlight = None;
        let mut spring = None;
        let feedback = match &target {
            None => {
                session.refusal = None;
                Feedback::refused()
            }
            Some(to) => {
                let effect = if session.archive || oriel_ops::remote::is_remote(&to.folder) {
                    session.allowed & DROPEFFECT_COPY
                } else {
                    let source = *session.source_volume.get_or_insert_with(|| {
                        session.paths.first().and_then(|p| dnd::volume_serial(p))
                    });
                    let same = source.is_some() && Self::volume_of(session, &to.folder) == source;
                    dnd::resolve_effect(keys, same, session.allowed)
                };
                let refused = refusal(&session.paths, &to.folder, effect);
                session.refusal = refused;
                if refused != Some(Refusal::IntoSelected) {
                    if let Some(h) = to.highlight.filter(|h| h.column.is_some()) {
                        spring = Some(SpringKey {
                            column: h.column.unwrap_or(0),
                            path: to.folder.clone(),
                        });
                    }
                }
                let ok = refused.is_none() && effect != DROPEFFECT_NONE;
                if ok {
                    highlight = to.highlight;
                }
                Feedback {
                    effect: if ok { effect } else { DROPEFFECT_NONE },
                    description: description(strings, effect, refused, &display_name(&to.folder)),
                }
            }
        };
        if self.w.drag.highlight != highlight || self.w.drag.highlight_pane != Some(self.s.id) {
            self.w.drag.highlight_pane = Some(self.s.id);
            self.w.drag.highlight = highlight;
            ctx.changed(true);
        }
        #[cfg(not(feature = "release"))]
        if self.w.test_hook.is_some() {
            record(
                ctx.diag,
                "vfs_drop",
                &[
                    ("effect", &feedback.effect.to_string()),
                    ("refused", &(feedback.effect == DROPEFFECT_NONE).to_string()),
                ],
            );
        }
        let now = Self::drag_now(ctx);
        let timer = self.w.drag.spring.hover(spring, now);
        self.apply_spring_timer(ctx, timer);
        self.update_drag_scroll(ctx, if blocked { None } else { Some(point) });
        feedback
    }
    pub(crate) fn drag_leave(&mut self, ctx: &mut PaneContext<'_>, released: bool) {
        if let Some(s) = self.w.drag.session.take() {
            if released && toast_refusal(s.refusal, s.paths.len()) {
                let text = self.s.model.strings.drop_into_selected();
                self.toast(ctx, text, toast::ToastKind::Error, None);
            }
        }
        self.end_drop_session(ctx);
    }
    fn end_drop_session(&mut self, ctx: &mut PaneContext<'_>) {
        self.w.drag.session = None;
        self.drag_outside_pane(ctx);
    }
    pub(crate) fn drag_outside_pane(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(session) = &mut self.w.drag.session {
            session.last = None;
            session.refusal = None;
        }
        if self.w.drag.highlight.take().is_some() {
            ctx.changed(true);
        }
        let stop = self.w.drag.spring.stop();
        if stop {
            self.apply_spring_timer(ctx, SpringTimer::Stop);
        }
        self.update_drag_scroll(ctx, None);
    }
    /// `IDropTarget::Drop`: re-evaluates at the drop point, queues the job and returns
    /// the effect we perform (NONE when refused).
    pub(crate) fn drop_files(
        &mut self,
        ctx: &mut PaneContext<'_>,
        paths: &[PathBuf],
        point: [f32; 2],
        keys: Keys,
        allowed: u32,
    ) -> u32 {
        if let Some(s) = &mut self.w.drag.session {
            s.paths = paths.to_vec();
            s.archive = oriel_fs::archive::staging::contains_archive(paths);
        } else {
            self.drag_enter(ctx, paths, point, keys, allowed);
        }
        let feedback = self.drag_feedback(ctx, point, keys, Some(allowed));
        let target = resolve_target(&self.drop_spot(ctx, point));
        let refused = self.w.drag.session.as_ref().and_then(|s| s.refusal);
        let effect = feedback.effect;
        if effect == DROPEFFECT_NONE || target.is_none() || refused.is_some() {
            if toast_refusal(refused, paths.len()) {
                let text = self.s.model.strings.drop_into_selected();
                self.toast(ctx, text, toast::ToastKind::Error, None);
            }
            self.end_drop_session(ctx);
            return DROPEFFECT_NONE;
        }
        let dest = target.map(|t| t.folder).unwrap_or_default();
        record(
            ctx.diag,
            "drop",
            &[
                ("effect", &effect.to_string()),
                ("items", &paths.len().to_string()),
                ("internal", &self.w.drag.source.to_string()),
            ],
        );
        self.end_drop_session(ctx);
        if drop_spec(effect, paths.to_vec(), dest).is_some_and(|spec| self.queue_drop(ctx, spec)) {
            effect
        } else {
            DROPEFFECT_NONE
        }
    }
    pub(crate) fn sidebar_drive_feedback(&self, root: &Path, keys: Keys, allowed: u32) -> Feedback {
        let Some(s) = &self.w.drag.session else {
            return Feedback::refused();
        };
        drive_feedback(
            self.s.model.strings,
            &s.paths,
            root,
            keys,
            allowed,
            s.archive,
        )
    }
    pub(crate) fn sidebar_drive_drop(
        &mut self,
        ctx: &mut PaneContext<'_>,
        paths: &[PathBuf],
        root: PathBuf,
        keys: Keys,
        allowed: u32,
    ) -> u32 {
        self.end_drop_session(ctx);
        let effect = drive_feedback(
            self.s.model.strings,
            paths,
            &root,
            keys,
            allowed,
            oriel_fs::archive::staging::contains_archive(paths),
        )
        .effect;
        if drop_spec(effect, paths.to_vec(), root).is_some_and(|spec| self.queue_drop(ctx, spec)) {
            effect
        } else {
            DROPEFFECT_NONE
        }
    }
    pub(crate) fn sidebar_recycle(&mut self, ctx: &mut PaneContext<'_>, paths: &[PathBuf]) -> u32 {
        self.end_drop_session(ctx);
        let Some(spec) = crate::sidebar::bin_drop_spec(paths.to_vec()) else {
            return DROPEFFECT_NONE;
        };
        if !self.queue_drop(ctx, spec) {
            return DROPEFFECT_NONE;
        }
        record(
            ctx.diag,
            "sidebar_drop",
            &[("items", &paths.len().to_string())],
        );
        DROPEFFECT_MOVE
    }
    fn queue_drop(&mut self, ctx: &PaneContext<'_>, spec: oriel_ops::jobs::JobSpec) -> bool {
        // PostMessage cannot dispatch before this callback returns to the UI loop.
        if let Err(e) = platform::post(ctx.hwnd, WM_DROP_RUN) {
            error(ctx.diag, &format!("queue drop: {e}"));
            return false;
        }
        self.w.drag.pending.push_back(spec);
        true
    }
    #[cfg(not(feature = "release"))]
    pub(crate) fn test_remote_drop(
        &mut self,
        ctx: &mut PaneContext<'_>,
        paths: Vec<PathBuf>,
        dest: PathBuf,
    ) {
        if !oriel_ops::remote::is_remote(&dest)
            || oriel_fs::route::write_gate(&dest).is_err()
            || paths
                .iter()
                .any(|p| oriel_core::location::VirtualLocation::from_path(p).is_some())
        {
            return;
        }
        let count = paths.len().to_string();
        if drop_spec(DROPEFFECT_COPY, paths, dest).is_some_and(|s| self.queue_drop(ctx, s)) {
            record(
                ctx.diag,
                "remote_drop",
                &[("items", &count), ("effect", "copy")],
            );
        }
    }
    /// `WM_APP+39`: the queued drop runs as a normal job (prd 12: the target was
    /// captured at drop time).
    pub(crate) fn run_drop(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(spec) = self.w.drag.pending.pop_front() else {
            return;
        };
        self.start_job(ctx, spec);
        ctx.changed(true);
    }

    // ------------------------------------------------------- spring / scroll
    fn apply_spring_timer(&mut self, ctx: &PaneContext<'_>, timer: SpringTimer) {
        match timer {
            SpringTimer::Keep => {}
            SpringTimer::Start(ms) => {
                self.w.drag.spring_timer =
                    platform::set_timer(ctx.hwnd, TIMER_SPRING, ms.max(1) as u32) != 0;
            }
            SpringTimer::Stop => {
                if std::mem::take(&mut self.w.drag.spring_timer) {
                    platform::kill_timer(ctx.hwnd, TIMER_SPRING);
                }
            }
        }
    }
    /// Timer 22: open the hovered Miller folder as the next column.
    pub(crate) fn spring_tick(&mut self, ctx: &mut PaneContext<'_>) {
        platform::kill_timer(ctx.hwnd, TIMER_SPRING);
        self.w.drag.spring_timer = false;
        let now = Self::drag_now(ctx);
        let (fire, timer) = self.w.drag.spring.tick(now);
        self.apply_spring_timer(ctx, timer);
        let Some(k) = fire else { return };
        if !self.in_miller() || self.w.drag.session.is_none() || self.drop_blocked(ctx) {
            return;
        }
        let Some(m) = self.s.views.miller.model_at(&self.s.model, k.column) else {
            return;
        };
        let Some(id) = m
            .indices
            .iter()
            .copied()
            .find(|&id| m.path_of(id).is_some_and(|p| key(&p) == key(&k.path)))
        else {
            return;
        };
        if k.column != self.s.views.miller.active_index() {
            self.cancel_miller_load(ctx, None);
            self.w.list_utf16 = Default::default();
            self.s
                .views
                .miller
                .activate_column(k.column, &mut self.s.model);
        }
        {
            let m = self.interaction_model_mut();
            let indices = m.indices.clone();
            m.selection.click(&indices, id, false, false);
        }
        record(
            ctx.diag,
            "drop_spring_open",
            &[("column", &k.column.to_string())],
        );
        self.miller_activate_row(ctx, id, miller::Activation::Spring);
        ctx.changed(true);
    }
    fn scroll_zone(&self, p: [f32; 2]) -> Option<(Option<usize>, [f32; 4], usize)> {
        if self.in_miller() {
            let column = self.s.views.miller.drop_hit(&self.s.model, p)?.0;
            Some((Some(column), self.s.views.miller.column_body(column)?, 1))
        } else {
            let axis = usize::from(self.s.views.mode != crate::views::ViewMode::List);
            Some((None, self.s.views.active().body(), axis))
        }
    }
    fn update_drag_scroll(&mut self, ctx: &PaneContext<'_>, point: Option<[f32; 2]>) {
        let scale = ctx.g.dpi().max(96.0) / 96.0;
        let zone = point.and_then(|p| {
            let (column, body, axis) = self.scroll_zone(p)?;
            let inside = crate::views::scroll::contains(body, p[0], p[1]);
            let step = crate::views::marquee::edge_step(p[axis], body[axis], body[axis + 2], scale);
            (inside && step != 0.0).then_some((column, p))
        });
        self.w.drag.scroll = zone;
        if zone.is_some() && !self.w.drag.scroll_timer {
            self.w.drag.scroll_timer =
                platform::set_timer(ctx.hwnd, TIMER_DRAG_SCROLL, SCROLL_TICK_MS) != 0;
        } else if zone.is_none() && std::mem::take(&mut self.w.drag.scroll_timer) {
            platform::kill_timer(ctx.hwnd, TIMER_DRAG_SCROLL);
        }
    }
    /// Timer 23: scroll near the edge while a drag hovers there.
    pub(crate) fn drag_scroll_tick(&mut self, ctx: &mut PaneContext<'_>) {
        let Some((column, p)) = self.w.drag.scroll else {
            self.update_drag_scroll(ctx, None);
            return;
        };
        if self.w.drag.session.is_none() || self.s.location != special::Location::Folder {
            self.update_drag_scroll(ctx, None);
            return;
        }
        let scale = ctx.g.dpi().max(96.0) / 96.0;
        let Some((_, body, axis)) = self.scroll_zone(p) else {
            self.update_drag_scroll(ctx, None);
            return;
        };
        let step = crate::views::marquee::edge_step(p[axis], body[axis], body[axis + 2], scale);
        match column {
            Some(c) => self
                .s
                .views
                .miller
                .scroll_column_by(&self.s.model, c, step / scale),
            None => self
                .s
                .views
                .active_mut()
                .bench_scroll(&self.s.model, step / scale),
        }
        // The item under the still pointer changed: refresh highlight / spring.
        if let Some((point, keys)) = self.w.drag.session.as_ref().and_then(|s| s.last) {
            let _ = self.drag_feedback(ctx, point, keys, None);
        }
        ctx.changed(true);
    }

    // ------------------------------------------------------------- drawing
    /// Spec 12: a white 8% target fill, or the HC selected colour.
    pub(crate) fn draw_drop_highlight(&self, frame: &Frame<'_>) {
        let Some(h) = self
            .w
            .drag
            .highlight
            .filter(|_| self.w.drag.highlight_pane == Some(self.s.id))
        else {
            return;
        };
        let scale = frame.dpi_scale();
        let (rect, clip) = if let Some(column) = h.column {
            match (
                self.s
                    .views
                    .miller
                    .item_rect(&self.s.model, column, h.id, h.position),
                self.s.views.miller.column_body(column),
            ) {
                (Some(r), Some(b)) => (r, b),
                _ => return,
            }
        } else {
            let view = self.s.views.active();
            let m = &self.s.model;
            let position = if m.indices.get(h.position) == Some(&h.id) {
                h.position
            } else {
                match m.position(h.id) {
                    Some(p) => p,
                    None => return,
                }
            };
            let Some(cell) = view.cell_rect(m, position) else {
                return;
            };
            let (body, offset) = (view.body(), view.scroll_offset());
            (
                [
                    cell[0] + body[0] - offset[0],
                    cell[1] + body[1] - offset[1],
                    cell[2] + body[0] - offset[0],
                    cell[3] + body[1] - offset[1],
                ],
                body,
            )
        };
        let r = rect.map(|v| v / scale);
        frame.clip(clip.map(|v| v / scale));
        let accent =
            crate::theme::marquee_highlight().unwrap_or(crate::theme::palette().accent.rgb);
        // HC's opaque selected fill is drawn by the view before its selected
        // text. Painting it here would erase the folder name and icon.
        if !crate::theme::palette().is_high_contrast {
            frame.rounded_fill(r, 4.0, crate::theme::palette().drag_target_row);
        }
        frame.rounded_outline_alpha(
            [r[0] + 0.5, r[1] + 0.5, r[2] - 0.5, r[3] - 0.5],
            4.0,
            1.0,
            accent,
            0.9,
        );
        frame.unclip();
    }
    /// Dev smoke: centre of a named item in any Miller column (deepest first).
    #[cfg(not(feature = "release"))]
    pub(crate) fn test_miller_point(&self, name: &str) -> Option<[f32; 2]> {
        let name = name.trim().to_lowercase();
        let v = &self.s.views.miller;
        (0..v.paths().len()).rev().find_map(|column| {
            let m = v.model_at(&self.s.model, column)?;
            let (position, id) = m.indices.iter().enumerate().find_map(|(pos, &id)| {
                m.entry(id)
                    .filter(|e| e.name_string().to_lowercase() == name)
                    .map(|_| (pos, id))
            })?;
            let r = v.item_rect(&self.s.model, column, id, position)?;
            Some([r[0] + v.test_checkbox_inset() + 24.0, (r[1] + r[3]) * 0.5])
        })
    }
    pub(crate) fn drag_shutdown(&mut self, ctx: &mut PaneContext<'_>) {
        self.w.drag.press = None;
        self.w.drag.pending.clear();
        self.end_drop_session(ctx);
    }

    /// Dev smoke `dnd:<none|shift|ctrl|alt>:<drop|hover|over|leave>:SRC,SRC>NAME|blank`
    /// (paths under oriel-tests only; NAME = an item of the focused folder / column).
    #[cfg(not(feature = "release"))]
    pub(crate) fn test_dnd_step(&mut self, ctx: &mut PaneContext<'_>, rest: &str) {
        let mut parts = rest.splitn(3, ':');
        let (Some(keys), Some(stage), Some(tail)) = (parts.next(), parts.next(), parts.next())
        else {
            return;
        };
        let (sources, at) = tail.split_once('>').unwrap_or((tail, "blank"));
        let paths: Vec<PathBuf> = sources
            .split(',')
            .filter(|p| !p.trim().is_empty())
            .map(|p| PathBuf::from(p.trim()))
            .collect();
        let safe = |p: &Path| {
            let loc = oriel_core::location::archive_location(p);
            let file = loc.as_ref().map_or(p, |l| Path::new(l.uri_prefix()));
            super::ops::archive_test_path(file)
                && loc.is_none_or(|l| {
                    !l.inner().contains(':') && !l.inner().split('/').any(|c| c == ".." || c == ".")
                })
        };
        if !paths.iter().all(|p| safe(p)) {
            record(ctx.diag, "test_dnd_refused", &[("step", rest)]);
            return;
        }
        let point = if at.trim() == "blank" {
            let b = self.s.views.active().body();
            Some([b[0] + 12.0, b[3] - 12.0])
        } else if self.in_miller() {
            self.test_miller_point(at)
        } else {
            self.test_item_point(at)
        };
        let Some(point) = point else {
            record(ctx.diag, "test_dnd_missing", &[("step", rest)]);
            return;
        };
        let keys = match keys {
            "shift" => 4,
            "ctrl" => 8,
            "alt" => 32,
            _ => 0,
        } | 1;
        record(
            ctx.diag,
            "test_dnd_point",
            &[("x", &point[0].to_string()), ("y", &point[1].to_string())],
        );
        self.w.drag.test = Some(TestDrop {
            paths,
            point,
            keys,
            stage: stage.to_string(),
        });
        let _ = platform::post(ctx.hwnd, WM_DND_TEST);
    }
}

fn listed(m: &FolderModel) -> bool {
    use crate::pane::state::Page;
    m.listing.is_some() && matches!(m.panel.page(m.indices.len()), Page::Rows | Page::Empty)
}
/// Drop hit-test in Details / List / Icon (`p` = client px): an item (nested tree
/// rows included) or the blank area of the shown folder; loading / error pages and
/// the header are nothing.
pub(crate) fn spot_in_view(view: &dyn crate::views::View, m: &FolderModel, p: [f32; 2]) -> Spot {
    if !view.in_body(p[0], p[1]) || !listed(m) {
        return Spot::Nothing;
    }
    match view.item_at(m, p[0], p[1]) {
        Some(Item::Entry(id)) => match (m.entry(id), m.path_of(id), m.position(id)) {
            (Some(entry), Some(path), Some(position)) => Spot::Item {
                id,
                position,
                path,
                is_dir: entry.is_dir(),
                column: None,
            },
            _ => Spot::Nothing,
        },
        // List's `..` and the blank area: the shown folder.
        Some(Item::Up) | None => Spot::Blank {
            folder: m.root.clone(),
            column: None,
        },
    }
}
/// Drop hit-test over every Miller column: an item of that column or its blank area.
pub(crate) fn spot_in_miller(
    miller: &crate::views::miller::Miller,
    current: &FolderModel,
    p: [f32; 2],
) -> Spot {
    let Some((column, item)) = miller.drop_hit(current, p) else {
        return Spot::Nothing;
    };
    let (Some(folder), Some(m)) = (miller.path(column), miller.model_at(current, column)) else {
        return Spot::Nothing;
    };
    if !listed(m) {
        return Spot::Nothing;
    }
    match item {
        Some((position, id)) => match (m.entry(id), m.path_of(id)) {
            (Some(entry), Some(path)) => Spot::Item {
                id,
                position,
                path,
                is_dir: entry.is_dir(),
                column: Some(column),
            },
            _ => Spot::Nothing,
        },
        None => Spot::Blank {
            folder: folder.to_path_buf(),
            column: Some(column),
        },
    }
}

/// The job for a drop: LINK → shortcuts `name.lnk` (`(1)`… on collision, undoable);
/// COPY / MOVE → the normal job (a move skips sources already in `dest`).
fn drop_spec(effect: u32, paths: Vec<PathBuf>, dest: PathBuf) -> Option<oriel_ops::jobs::JobSpec> {
    use oriel_ops::jobs::JobSpec;
    match effect {
        DROPEFFECT_LINK => Some(JobSpec::Shortcut {
            targets: paths,
            dest,
            suffix: String::new(),
        }),
        DROPEFFECT_COPY => Some(JobSpec::Copy {
            sources: paths,
            dest,
        }),
        DROPEFFECT_MOVE => {
            let sources: Vec<PathBuf> = paths
                .into_iter()
                .filter(|p| !p.parent().is_some_and(|parent| key(parent) == key(&dest)))
                .collect();
            (!sources.is_empty()).then_some(JobSpec::Move { sources, dest })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;

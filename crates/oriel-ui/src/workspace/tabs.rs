//! Live tab operations and caption layout. No Win32; all coordinates are DIP.
use super::{geometry::tab_width, HasId, PaneId, Tab, TabId, Workspace, Workspaces};
use crate::geometry::Rect;
pub use oriel_core::session::TabKind;
use oriel_core::{
    session::{Session, TabRecord},
    view_mode::ViewMode,
};
use std::{path::PathBuf, time::Duration};

/// Transfer/session input only; the live pane remains the owner of browse state.
/// `header` / `path` / `view` / `icon_size` / `kind` describe the active pane
/// (legacy DTO); `panes` + `shape` carry the whole workspace (M5.4).
#[derive(Clone, Debug, PartialEq)]
pub struct TabSnapshot {
    pub header: String,
    pub path: Option<String>,
    pub view: ViewMode,
    pub icon_size: u32,
    pub kind: TabKind,
    pub panes: Vec<super::transfer::PaneSnapshot>,
    pub shape: super::transfer::Shape,
    pub(crate) session_id: Option<String>,
    pub(crate) restore_folder: bool,
}
impl TabSnapshot {
    pub(crate) fn from_record(record: &TabRecord) -> Self {
        let mut snapshot = Self {
            header: record.header.clone(),
            path: record.path.clone(),
            view: record.view,
            icon_size: record.icon_size,
            kind: record.kind,
            panes: Vec::new(),
            shape: super::transfer::Shape::Single,
            session_id: Some(record.id.clone()),
            restore_folder: record.kind == TabKind::Folder,
        };
        snapshot.panes.push(snapshot.active_pane());
        snapshot
    }

    /// The active pane's part (what a one-pane window / Ctrl+N uses).
    pub fn active_pane(&self) -> super::transfer::PaneSnapshot {
        super::transfer::PaneSnapshot {
            kind: self.kind,
            path: self.path.clone(),
            view: self.view,
            icon_size: self.icon_size,
        }
    }

    /// Transfers the visible shape. A single tab's parked panes belong to
    /// the source tab's lifetime, including when a copy becomes a new window.
    pub fn capture(tab: &Tab, mut pane: impl FnMut(PaneId) -> Option<Self>) -> Option<Self> {
        if let Workspace::Pending(record) = &tab.workspace {
            return Some(Self::from_record(record));
        }
        let active = tab.workspace.active();
        let mut snapshot = pane(active)?;
        snapshot.session_id.clone_from(&tab.session_id);
        let active_pane = snapshot.active_pane();
        snapshot.panes = tab
            .workspace
            .pane_ids()
            .map(|id| {
                if id == active {
                    Some(active_pane.clone())
                } else {
                    pane(id).map(|snapshot| snapshot.active_pane())
                }
            })
            .collect::<Option<_>>()?;
        snapshot.shape = super::transfer::Shape::of(&tab.workspace);
        Some(snapshot)
    }
}

impl Tab {
    pub(crate) fn release_panes(&self, mut release: impl FnMut(PaneId) -> bool) -> usize {
        self.all_panes()
            .into_iter()
            .filter(|id| release(*id))
            .count()
    }

    pub(crate) fn session_record(
        &self,
        pane: impl FnOnce(PaneId) -> Option<TabSnapshot>,
    ) -> Option<TabRecord> {
        if let Workspace::Pending(record) = &self.workspace {
            return Some(record.clone());
        }
        let snapshot = pane(self.workspace.active())?;
        if matches!(snapshot.view, ViewMode::Settings | ViewMode::ActionLog) {
            return None;
        }
        Some(TabRecord {
            id: self.session_id.clone().unwrap_or_else(|| {
                use std::{
                    sync::OnceLock,
                    time::{SystemTime, UNIX_EPOCH},
                };
                static RUN: OnceLock<String> = OnceLock::new();
                let run = RUN.get_or_init(|| {
                    format!(
                        "{}-{}",
                        std::process::id(),
                        SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_nanos()
                    )
                });
                format!("{run}-{}", self.id.0)
            }),
            header: snapshot.header,
            path: snapshot.path,
            view: if snapshot.kind == TabKind::Folder {
                snapshot.view
            } else {
                snapshot.kind.default_view()
            },
            icon_size: snapshot.icon_size,
            kind: snapshot.kind,
        })
    }
}

impl<P: HasId> Workspaces<P> {
    /// Install the cold-start tabs around the one already created pane.
    pub(crate) fn install_session(&mut self, session: Session) {
        self.swap_session(session, self.active_id());
    }

    pub(crate) fn replace_session(
        &mut self,
        mut session: Session,
        build: impl FnOnce(&TabRecord) -> Option<P>,
    ) -> Option<Vec<Tab>> {
        session.active = session.active.min(session.tabs.len().saturating_sub(1));
        let pane = build(session.tabs.get(session.active)?)?;
        let id = self.insert(pane);
        Some(self.swap_session(session, id))
    }

    fn swap_session(&mut self, session: Session, pane: PaneId) -> Vec<Tab> {
        let mut tabs = Vec::with_capacity(session.tabs.len());
        for (index, record) in session.tabs.into_iter().enumerate() {
            let id = TabId(self.next_tab);
            self.next_tab += 1;
            let tab = if index == session.active {
                let mut tab = Tab::new(id, Workspace::Single(pane));
                tab.session_id = Some(record.id);
                tab
            } else {
                Tab::new(id, Workspace::Pending(record))
            };
            tabs.push(tab);
        }
        self.active_tab = session.active;
        std::mem::replace(&mut self.tabs, tabs)
    }

    pub(crate) fn materialize_tab(
        &mut self,
        index: usize,
        build: impl FnOnce(&TabRecord) -> Option<P>,
    ) -> bool {
        let Some(Workspace::Pending(record)) = self.tabs.get(index).map(|tab| &tab.workspace)
        else {
            return false;
        };
        let Some(pane) = build(record) else {
            return false;
        };
        let session_id = record.id.clone();
        let id = self.insert(pane);
        let tab = &mut self.tabs[index];
        tab.workspace = Workspace::Single(id);
        tab.session_id = Some(session_id);
        true
    }

    pub fn insert_tab(&mut self, index: usize, workspace: Workspace) -> TabId {
        let id = TabId(self.next_tab);
        self.next_tab += 1;
        let index = index.min(self.tabs.len());
        if index <= self.active_tab && !self.tabs.is_empty() {
            self.active_tab += 1;
        }
        self.tabs.insert(index, Tab::new(id, workspace));
        id
    }
    /// Puts a detached tab (M5.4 tear-off cancel / dock back) back at `index`
    /// (clamped) with its id and panes, and makes it active; returns its index.
    pub fn restore_tab(&mut self, index: usize, tab: Tab) -> usize {
        let index = index.min(self.tabs.len());
        self.tabs.insert(index, tab);
        self.active_tab = index;
        index
    }
    pub fn remove_tab(&mut self, index: usize) -> Option<Tab> {
        if index >= self.tabs.len() {
            return None;
        }
        let active = after_close(self.active_tab, index, self.tabs.len());
        let tab = self.tabs.remove(index);
        self.active_tab = active.unwrap_or(0);
        Some(tab)
    }
    pub fn activate_tab(&mut self, index: usize) -> bool {
        if index == self.active_tab
            || self
                .tabs
                .get(index)
                .is_none_or(|tab| matches!(tab.workspace, Workspace::Pending(_)))
        {
            return false;
        }
        self.active_tab = index;
        true
    }
    pub fn tab_index(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }
    pub fn move_tab(&mut self, from: usize, to: usize) -> bool {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return false;
        }
        let active = self.active_tab().id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        if let Some(index) = self.tab_index(active) {
            self.active_tab = index;
        }
        true
    }
}

/// `n` is the count BEFORE removal.
pub fn after_close(active: usize, closed: usize, n: usize) -> Option<usize> {
    if n <= 1 {
        None
    } else if active == closed {
        Some(closed.min(n - 2))
    } else {
        Some(
            active
                .saturating_sub(usize::from(closed < active))
                .min(n - 2),
        )
    }
}
#[derive(Debug, PartialEq, Eq)]
pub struct ClosePlan {
    pub indices: Vec<usize>,
    pub active: usize,
}
pub fn close_others(index: usize, n: usize) -> ClosePlan {
    ClosePlan {
        indices: (0..n).rev().filter(|&i| i != index).collect(),
        active: 0,
    }
}
pub fn close_right(index: usize, active: usize, n: usize) -> ClosePlan {
    ClosePlan {
        indices: (index.saturating_add(1)..n).rev().collect(),
        active: active.min(index),
    }
}
pub fn cycle(active: usize, n: usize, back: bool) -> Option<usize> {
    if n == 0 {
        None
    } else if back {
        Some((active + n - 1) % n)
    } else {
        Some((active + 1) % n)
    }
}

pub fn new_tab_targets(selected: impl IntoIterator<Item = (PathBuf, bool)>) -> Vec<PathBuf> {
    selected
        .into_iter()
        .filter_map(|(p, folder)| folder.then_some(p))
        .collect()
}

pub type DipRect = [f32; 4];
pub fn contains(r: DipRect, x: f32, y: f32) -> bool {
    x >= r[0] && x < r[2] && y >= r[1] && y < r[3]
}
pub(crate) fn clip(r: DipRect, viewport: DipRect) -> DipRect {
    let left = r[0].max(viewport[0]);
    let top = r[1].max(viewport[1]);
    [
        left,
        top,
        r[2].min(viewport[2]).max(left),
        r[3].min(viewport[3]).max(top),
    ]
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripHit {
    Tab(usize),
    Close(usize),
    New,
}
impl StripHit {
    pub fn index(self) -> Option<usize> {
        match self {
            Self::Tab(i) | Self::Close(i) => Some(i),
            Self::New => None,
        }
    }
}
#[derive(Default)]
pub struct StripLayout {
    pub viewport: DipRect,
    pub tabs: Vec<DipRect>,
    pub closes: Vec<DipRect>,
    pub new: DipRect,
    pub width: f32,
    pub content_width: f32,
    pub max_scroll: f32,
    pub scroll: f32,
    pub dpi: u32,
}
impl StripLayout {
    pub fn compute(
        left: f32,
        right: f32,
        count: usize,
        _active: usize,
        scroll: f32,
        dpi: u32,
    ) -> Self {
        let viewport = [left, 0.0, right.max(left), 40.0];
        let available = (right - left).max(0.0);
        let width = tab_width(available as f64, count) as f32;
        let content_width = width * count as f32 + 38.0;
        let max_scroll = (content_width - available).max(0.0);
        let scroll = if scroll.is_finite() {
            scroll.clamp(0.0, max_scroll)
        } else {
            0.0
        };
        let tabs: Vec<_> = (0..count)
            .map(|i| {
                let x = left + i as f32 * width - scroll;
                [x, 8.0, x + width, 40.0]
            })
            .collect();
        let closes = tabs
            .iter()
            .map(|r| [r[2] - 28.0, 12.0, r[2] - 4.0, 36.0])
            .collect();
        let x = if max_scroll > 0.0 {
            right - 38.0
        } else {
            left + width * count as f32
        };
        Self {
            viewport,
            tabs,
            closes,
            new: clip([x + 7.0, 12.0, x + 31.0, 36.0], viewport),
            width,
            content_width,
            max_scroll,
            scroll,
            dpi,
        }
    }
    /// The + button owns the last 38 DIP when overflowing.
    pub fn tab_viewport(&self) -> DipRect {
        let mut r = self.viewport;
        if self.max_scroll > 0.0 {
            r[2] = (r[2] - 38.0).max(r[0]);
        }
        r
    }
    pub fn scroll_into_view(&self, active: usize) -> f32 {
        let Some(r) = self.tabs.get(active) else {
            return self.scroll;
        };
        let viewport = self.tab_viewport();
        let delta = if r[0] < viewport[0] {
            r[0] - viewport[0]
        } else {
            (r[2] - viewport[2]).max(0.0)
        };
        (self.scroll + delta).clamp(0.0, self.max_scroll)
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<StripHit> {
        if !contains(self.viewport, x, y) {
            return None;
        }
        if contains(self.new, x, y) {
            return Some(StripHit::New);
        }
        if !contains(self.tab_viewport(), x, y) {
            return None;
        }
        for (i, r) in self.tabs.iter().enumerate() {
            if contains(*r, x, y) {
                return Some(if contains(self.closes[i], x, y) {
                    StripHit::Close(i)
                } else {
                    StripHit::Tab(i)
                });
            }
        }
        None
    }
    pub fn physical_rects(&self, dragging: bool) -> Vec<Rect> {
        let px = |r: DipRect| {
            let r = r.map(|v| (v * self.dpi.max(96) as f32 / 96.0).round() as i32);
            Rect::new(r[0], r[1], r[2], r[3])
        };
        if dragging {
            return vec![px(self.viewport)];
        }
        self.tabs
            .iter()
            .map(|r| clip(*r, self.tab_viewport()))
            .chain([self.new])
            .filter(|r| r[2] > r[0] && r[3] > r[1])
            .map(px)
            .collect()
    }
}

#[derive(Default)]
pub struct HoverSwitch {
    pending: Option<(usize, Duration)>,
}
impl HoverSwitch {
    pub fn hover(&mut self, tab: Option<usize>, active: usize, now: Duration) -> Option<usize> {
        let Some(tab) = tab.filter(|&t| t != active) else {
            self.leave();
            return None;
        };
        if let Some((old, since)) = self.pending {
            if old == tab {
                if now.saturating_sub(since) >= Duration::from_millis(700) {
                    self.leave();
                    return Some(tab);
                }
                return None;
            }
        }
        self.pending = Some((tab, now));
        None
    }
    pub fn pending(&self) -> Option<usize> {
        self.pending.map(|p| p.0)
    }
    pub fn leave(&mut self) {
        self.pending = None;
    }
    pub fn dropped(&mut self) {
        self.leave();
    }
    /// The 700 ms window timer fired: the timer is the clock (a `WM_TIMER` can
    /// arrive a tick before `Instant` reaches 700 ms), so the pending tab wins.
    pub fn fire(&mut self, active: usize) -> Option<usize> {
        let tab = self.pending()?;
        self.leave();
        (tab != active).then_some(tab)
    }
}

#[cfg(test)]
mod tests;

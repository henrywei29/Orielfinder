//! Window → tabs → workspace → panes (M5.1, prd decision 3; spec 05 §数据模型).
//!
//! A window owns [`Workspaces`]: an arena of pane states keyed by a window-unique
//! [`PaneId`] (never reused in a process run) and the tab list. M5.1 runs one tab
//! with a `Single` workspace; the `Classic` / `Multi` shapes are typed now so M5.2+
//! only add UI. Generic over the pane type so routing is unit-tested with fake panes.
pub mod classic;
pub mod drag;
pub mod geometry;
pub mod multi;
pub(crate) mod route;
pub mod tabs;
pub mod transfer;

use std::sync::{
    atomic::{AtomicIsize, AtomicU32, Ordering},
    Arc,
};

/// Window-unique pane identity; `0` is reserved for "the window itself".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(pub u32);
impl PaneId {
    /// Wake parameter of window-level services (not a pane).
    pub const WINDOW: PaneId = PaneId(0);
    pub fn wparam(self) -> usize {
        self.0 as usize
    }
    /// The pane a posted wake names; `None` for the window / out-of-range values.
    pub fn from_wparam(wparam: usize) -> Option<PaneId> {
        u32::try_from(wparam).ok().filter(|&v| v != 0).map(PaneId)
    }
    /// Process-wide allocator: ids are never reused while the process runs, so a
    /// late result can never reach a newer pane that happens to share an id.
    pub fn next() -> PaneId {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        PaneId(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// A pane-owned worker's way back to its window: the window's HWND slot (one
/// `Arc<AtomicIsize>` per window) plus the pane the result belongs to.
#[derive(Clone)]
pub(crate) struct Wake {
    pub(crate) window: Arc<AtomicIsize>,
    pub(crate) pane: PaneId,
}
impl Wake {
    pub(crate) fn new(window: Arc<AtomicIsize>, pane: PaneId) -> Self {
        Self { window, pane }
    }
    /// Payload-free post of `message` with this pane's id in `WPARAM`; false when
    /// the window is gone or the post failed.
    pub(crate) fn post(&self, message: u32) -> bool {
        let raw = self.window.load(Ordering::Acquire);
        raw != 0
            && crate::window::platform::post_with(
                windows::Win32::Foundation::HWND(raw as *mut _),
                message,
                self.pane.wparam(),
            )
            .is_ok()
    }
}

/// A wake whose window is never published (unit tests: posts are no-ops).
#[cfg(test)]
pub(crate) fn test_wake() -> Wake {
    Wake::new(Arc::new(AtomicIsize::new(0)), PaneId(1))
}

/// Tiled arrangement (spec 05 `MultiPaneTileArrangement`: 0 / 1 / 2 = default).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Arrangement {
    Horizontal,
    Vertical,
    #[default]
    Grid,
}
impl Arrangement {
    pub fn from_setting(value: Option<f64>) -> Self {
        match value.map_or(2, |v| v.clamp(0.0, 2.0) as i64) {
            0 => Self::Horizontal,
            1 => Self::Vertical,
            _ => Self::Grid,
        }
    }
    pub const fn setting(self) -> u8 {
        match self {
            Self::Horizontal => 0,
            Self::Vertical => 1,
            Self::Grid => 2,
        }
    }
}
/// Multi-pane layout (spec 05 `MultiPaneLayoutMode` 1 / 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    Tiled,
    Floating,
}
/// Side of a classic split.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}
/// One pane of a multi-pane workspace with its floating bounds (DIP).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MultiPane {
    pub id: PaneId,
    pub bounds: geometry::Bounds,
    pub z: i32,
}

/// What a tab shows (prd decision 3).
#[derive(Clone, Debug, PartialEq)]
pub enum Workspace {
    Pending(oriel_core::session::TabRecord),
    Single(PaneId),
    Classic {
        left: PaneId,
        right: PaneId,
        ratio: f64,
        active: Side,
    },
    Multi {
        panes: Vec<MultiPane>,
        active: PaneId,
        layout: Layout,
        arrangement: Arrangement,
        col_weights: Vec<f64>,
        row_weights: Vec<f64>,
    },
}
impl Workspace {
    /// The tab's active pane ("last pointer press / focus").
    pub fn active(&self) -> PaneId {
        match self {
            Self::Pending(_) => PaneId::WINDOW,
            Self::Single(id) => *id,
            Self::Classic {
                left,
                right,
                active,
                ..
            } => match active {
                Side::Left => *left,
                Side::Right => *right,
            },
            Self::Multi { active, .. } => *active,
        }
    }
    /// Every pane of the tab, in layout order.
    pub fn panes(&self) -> Vec<PaneId> {
        self.pane_ids().collect()
    }
    pub fn pane_count(&self) -> usize {
        match self {
            Self::Pending(_) => 0,
            Self::Single(_) => 1,
            Self::Classic { .. } => 2,
            Self::Multi { panes, .. } => panes.len(),
        }
    }
    pub fn pane_at_index(&self, index: usize) -> Option<PaneId> {
        match self {
            Self::Pending(_) => None,
            Self::Single(id) => (index == 0).then_some(*id),
            Self::Classic { left, right, .. } => [*left, *right].get(index).copied(),
            Self::Multi { panes, .. } => panes.get(index).map(|p| p.id),
        }
    }
    pub fn pane_ids(&self) -> impl Iterator<Item = PaneId> + '_ {
        (0..self.pane_count()).map(|index| self.pane_at_index(index).expect("pane index"))
    }
    /// Makes `id` active when it belongs to this workspace (foreign ids ignored).
    pub fn activate(&mut self, id: PaneId) -> bool {
        match self {
            Self::Pending(_) => false,
            Self::Single(own) => *own == id,
            Self::Classic {
                left,
                right,
                active,
                ..
            } => {
                if id == *left {
                    *active = Side::Left;
                } else if id == *right {
                    *active = Side::Right;
                } else {
                    return false;
                }
                true
            }
            Self::Multi { panes, active, .. } => {
                if panes.iter().any(|p| p.id == id) {
                    *active = id;
                    true
                } else {
                    false
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TabId(pub u32);
#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub id: TabId,
    pub workspace: Workspace,
    pub(crate) session_id: Option<String>,
    /// The classic right pane while the split is off (05 §关闭经典分割: "右
    /// explorer 不销毁"), with the tab's ratio, for the next toggle (M5.7).
    pub parked: Option<classic::Parked>,
    pub parked_multi: Option<Workspace>,
}
impl Tab {
    pub fn new(id: TabId, workspace: Workspace) -> Self {
        Self {
            id,
            workspace,
            session_id: None,
            parked: None,
            parked_multi: None,
        }
    }
    /// Every pane the tab owns, including panes parked by either layout.
    pub fn all_panes(&self) -> Vec<PaneId> {
        let mut ids = self.workspace.panes();
        ids.extend(self.parked.map(|p| p.right));
        if let Some(parked) = &self.parked_multi {
            ids.extend(
                parked
                    .pane_ids()
                    .filter(|id| *id != self.workspace.active()),
            );
        }
        ids
    }
}

/// Anything stored in the arena knows its own id.
pub trait HasId {
    fn pane_id(&self) -> PaneId;
}

/// The window's panes and tabs.
pub struct Workspaces<P> {
    panes: Vec<P>,
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
    next_tab: u32,
}
impl<P: HasId> Workspaces<P> {
    /// One tab showing one pane (today's window).
    pub fn single(pane: P) -> Self {
        let id = pane.pane_id();
        Self {
            panes: vec![pane],
            tabs: vec![Tab::new(TabId(1), Workspace::Single(id))],
            active_tab: 0,
            next_tab: 2,
        }
    }
    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active_tab]
    }
    /// The one accessor every command path uses.
    pub fn active_id(&self) -> PaneId {
        self.active_tab().workspace.active()
    }
    pub fn get(&self, id: PaneId) -> Option<&P> {
        self.panes.iter().find(|p| p.pane_id() == id)
    }
    pub fn get_mut(&mut self, id: PaneId) -> Option<&mut P> {
        self.panes.iter_mut().find(|p| p.pane_id() == id)
    }
    pub fn active(&self) -> &P {
        let id = self.active_id();
        self.get(id).expect("active pane is in the arena")
    }
    pub fn active_mut(&mut self) -> &mut P {
        let id = self.active_id();
        self.get_mut(id).expect("active pane is in the arena")
    }
    pub fn contains(&self, id: PaneId) -> bool {
        self.get(id).is_some()
    }
    pub fn ids(&self) -> Vec<PaneId> {
        self.panes.iter().map(HasId::pane_id).collect()
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut P> {
        self.panes.iter_mut()
    }
    /// Panes of the visible (active) tab.
    pub fn visible(&self) -> Vec<PaneId> {
        self.active_tab().workspace.panes()
    }
    /// Adds a pane to the arena (the caller places it in a workspace).
    pub fn insert(&mut self, pane: P) -> PaneId {
        let id = pane.pane_id();
        self.panes.push(pane);
        id
    }
    /// Activates `id` in the active tab (ignored when it is not one of its panes).
    pub fn activate(&mut self, id: PaneId) -> bool {
        let tab = self.active_tab;
        self.tabs[tab].workspace.activate(id)
    }
    /// Removes a pane from the arena; later results for it are dropped.
    pub fn remove(&mut self, id: PaneId) -> Option<P> {
        let i = self.panes.iter().position(|p| p.pane_id() == id)?;
        Some(self.panes.remove(i))
    }
    pub fn push_tab(&mut self, workspace: Workspace) -> TabId {
        let id = TabId(self.next_tab);
        self.next_tab += 1;
        self.tabs.push(Tab::new(id, workspace));
        id
    }
}

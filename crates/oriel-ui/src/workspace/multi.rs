//! Multi-pane transitions and host geometry. All coordinates are in DIP.
use super::{
    classic::{self, LayoutMode},
    geometry::{self, Bounds},
    Arrangement, Layout, MultiPane, PaneId, Side, Tab, TabId, Workspace,
};

pub const LIMIT: usize = 4;
pub const DIVIDER_GRAB: f64 = 3.0;

mod pointer;
pub use pointer::{constrain_workspace, floating_bounds, raise, Edge, PaneDrag, RESIZE_CORNER};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    Refused,
    Enter { right: Option<PaneId> },
    Restore,
    Leave,
}

pub fn toggle(tab: &Tab, in_bin: bool) -> Toggle {
    if in_bin {
        return Toggle::Refused;
    }
    match tab.workspace {
        Workspace::Pending(_) => Toggle::Refused,
        Workspace::Multi { .. } => Toggle::Leave,
        Workspace::Single(_) if tab.parked_multi.is_some() => Toggle::Restore,
        Workspace::Single(_) => Toggle::Enter {
            right: tab.parked.map(|p| p.right),
        },
        Workspace::Classic { right, .. } => Toggle::Enter { right: Some(right) },
    }
}

fn pair(
    left: PaneId,
    right: PaneId,
    active: PaneId,
    layout: Layout,
    arrangement: Arrangement,
) -> Workspace {
    Workspace::Multi {
        panes: vec![
            MultiPane {
                id: left,
                bounds: Bounds::new(24.0, 24.0, 420.0, 300.0),
                z: 0,
            },
            MultiPane {
                id: right,
                bounds: Bounds::new(48.0, 48.0, 420.0, 300.0),
                z: 1,
            },
        ],
        active,
        layout,
        arrangement,
        col_weights: Vec::new(),
        row_weights: Vec::new(),
    }
}

pub fn enter(tab: &mut Tab, layout: Layout, arrangement: Arrangement, right: PaneId) {
    let (left, active) = match tab.workspace {
        Workspace::Single(left) => (left, right),
        Workspace::Classic { left, .. } => (left, tab.workspace.active()),
        Workspace::Pending(_) | Workspace::Multi { .. } => return,
    };
    tab.parked = None;
    tab.workspace = pair(left, right, active, layout, arrangement);
}

pub fn leave(tab: &mut Tab) {
    if matches!(tab.workspace, Workspace::Multi { .. }) {
        let active = tab.workspace.active();
        tab.parked_multi = Some(std::mem::replace(
            &mut tab.workspace,
            Workspace::Single(active),
        ));
    }
}

pub fn restore(tab: &mut Tab) {
    if let Some(parked) = tab.parked_multi.take() {
        tab.workspace = parked;
    }
}

pub fn needs_classic_right(tab: &Tab, mode: LayoutMode) -> bool {
    matches!(&tab.workspace, Workspace::Multi { panes, .. } if panes.len() == 1)
        && mode == LayoutMode::Classic
}

/// Reconcile a tab to the current setting. Return pane ids that lost ownership.
pub fn apply_mode(
    tab: &mut Tab,
    mode: LayoutMode,
    arrangement: Arrangement,
    new_right: Option<PaneId>,
) -> Option<Vec<PaneId>> {
    let layout = mode.layout();
    let mut changed = false;
    let mut retired = Vec::new();
    if layout.is_some() {
        if let Some(parked) = tab.parked.take() {
            retired.push(parked.right);
            changed = true;
        }
    }
    match layout {
        Some(layout) => {
            if let Some(Workspace::Multi { layout: old, .. }) = &mut tab.parked_multi {
                changed |= *old != layout;
                *old = layout;
            }
        }
        None => {
            if let Some(parked) = tab.parked_multi.take() {
                retired.extend(parked.pane_ids().filter(|id| *id != tab.workspace.active()));
                changed = true;
            }
        }
    }
    match (&mut tab.workspace, layout) {
        (Workspace::Classic { right, .. }, Some(layout)) => {
            let right = *right;
            enter(tab, layout, arrangement, right);
            changed = true;
        }
        (Workspace::Multi { layout: old, .. }, Some(layout)) if *old != layout => {
            *old = layout;
            changed = true;
        }
        (Workspace::Multi { panes, active, .. }, None) => {
            let left = panes[0].id;
            if let Some(right) = panes.get(1).map(|p| p.id).or(new_right) {
                let active = if *active == right {
                    Side::Right
                } else {
                    Side::Left
                };
                retired.extend(panes.iter().skip(2).map(|p| p.id));
                tab.workspace = Workspace::Classic {
                    left,
                    right,
                    active,
                    ratio: classic::DEFAULT_RATIO,
                };
                changed = true;
            }
        }
        _ => {}
    }
    changed.then_some(retired)
}

pub fn add(workspace: &mut Workspace, id: PaneId) -> bool {
    let Workspace::Multi { panes, active, .. } = workspace else {
        return false;
    };
    if panes.len() >= LIMIT || panes.iter().any(|p| p.id == id) {
        return false;
    }
    let z = panes.iter().map(|p| p.z).max().unwrap_or(-1) + 1;
    panes.push(MultiPane {
        id,
        bounds: geometry::floating_initial(panes.len() + 1),
        z,
    });
    *active = id;
    true
}

pub fn close(workspace: &mut Workspace, id: PaneId) -> bool {
    let Workspace::Multi { panes, active, .. } = workspace else {
        return false;
    };
    if panes.len() <= 1 {
        return false;
    }
    let Some(index) = panes.iter().position(|p| p.id == id) else {
        return false;
    };
    let removed = panes.remove(index);
    for pane in panes.iter_mut().filter(|p| p.z > removed.z) {
        pane.z -= 1;
    }
    if *active == id {
        *active = panes[0].id;
    }
    true
}

pub fn move_before(workspace: &mut Workspace, id: PaneId, target: PaneId) -> bool {
    let Workspace::Multi { panes, .. } = workspace else {
        return false;
    };
    let Some(from) = panes.iter().position(|p| p.id == id) else {
        return false;
    };
    let Some(to) = panes.iter().position(|p| p.id == target) else {
        return false;
    };
    if from == to || from + 1 == to {
        return false;
    }
    let pane = panes.remove(from);
    panes.insert(to - usize::from(from < to), pane);
    true
}

pub fn arrange(workspace: &mut Workspace, value: Arrangement) -> bool {
    let Workspace::Multi {
        layout: Layout::Tiled,
        arrangement,
        col_weights,
        row_weights,
        ..
    } = workspace
    else {
        return false;
    };
    *arrangement = value;
    col_weights.clear();
    row_weights.clear();
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Column,
    Row,
}

impl Axis {
    pub fn coordinate(self, x: f64, y: f64) -> f64 {
        match self {
            Self::Column => x,
            Self::Row => y,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Column => "col",
            Self::Row => "row",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Divider {
    pub axis: Axis,
    pub index: usize,
    pub at: f64,
}

pub fn tiles(
    count: usize,
    arrangement: Arrangement,
    w: f64,
    h: f64,
    col_weights: &[f64],
    row_weights: &[f64],
) -> Vec<Bounds> {
    geometry::tile(
        count,
        geometry::grid_columns(count, arrangement),
        w,
        h,
        col_weights,
        row_weights,
    )
}

pub fn dividers(tiled: &[Bounds], arrangement: Arrangement) -> impl Iterator<Item = Divider> + '_ {
    let cols = geometry::grid_columns(tiled.len(), arrangement);
    let rows = geometry::grid_rows(tiled.len(), cols);
    (1..cols)
        .map(move |i| Divider {
            axis: Axis::Column,
            index: i - 1,
            at: tiled[i].x,
        })
        .chain((1..rows).map(move |i| Divider {
            axis: Axis::Row,
            index: i - 1,
            at: tiled[i * cols].y,
        }))
}

pub fn divider_hit(dividers: &[Divider], w: f64, h: f64, x: f64, y: f64) -> Option<Divider> {
    if !(0.0..w).contains(&x) || !(0.0..h).contains(&y) {
        return None;
    }
    dividers
        .iter()
        .copied()
        .find(|d| (d.axis.coordinate(x, y) - d.at).abs() <= DIVIDER_GRAB)
}

#[derive(Default)]
pub struct DividerDrag(Option<DragStart>);

struct DragStart {
    tab: TabId,
    divider: Divider,
    start: f64,
    available: f64,
    weights: Vec<f64>,
}

impl DividerDrag {
    pub fn begin(&mut self, tab: &Tab, divider: Divider, start: f64, available: f64) -> bool {
        let Workspace::Multi {
            panes,
            layout: Layout::Tiled,
            arrangement,
            col_weights,
            row_weights,
            ..
        } = &tab.workspace
        else {
            return false;
        };
        let cols = geometry::grid_columns(panes.len(), *arrangement);
        let (weights, count) = match divider.axis {
            Axis::Column => (col_weights, cols),
            Axis::Row => (row_weights, geometry::grid_rows(panes.len(), cols)),
        };
        if divider.index >= count.saturating_sub(1) || !available.is_finite() || available <= 0.0 {
            return false;
        }
        self.0 = Some(DragStart {
            tab: tab.id,
            divider,
            start,
            available,
            weights: geometry::start_weights(weights, count),
        });
        true
    }

    pub fn divider(&self) -> Option<Divider> {
        self.0.as_ref().map(|d| d.divider)
    }

    pub fn update(&self, tab: &mut Tab, coordinate: f64) -> bool {
        let Some(d) = &self.0 else { return false };
        if tab.id != d.tab {
            return false;
        }
        let Workspace::Multi {
            layout: Layout::Tiled,
            col_weights,
            row_weights,
            ..
        } = &mut tab.workspace
        else {
            return false;
        };
        let (weights, min) = match d.divider.axis {
            Axis::Column => (col_weights, geometry::MIN_COLUMN_PX),
            Axis::Row => (row_weights, geometry::MIN_ROW_PX),
        };
        let new = geometry::adjust_weights(
            &d.weights,
            d.divider.index,
            coordinate - d.start,
            d.available,
            min,
        );
        if *weights == new {
            return false;
        }
        *weights = new;
        true
    }

    pub fn end(&mut self) -> Option<Divider> {
        self.0.take().map(|d| d.divider)
    }
}

#[cfg(test)]
mod tests;

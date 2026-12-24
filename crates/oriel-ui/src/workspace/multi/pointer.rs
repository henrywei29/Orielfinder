use super::*;

pub const RESIZE_CORNER: f64 = 8.0;
const RESIZE_BAND: f64 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    N,
    S,
    W,
    E,
    Nw,
    Ne,
    Sw,
    Se,
}

impl Edge {
    /// Coordinates relative to the pane, in DIP. Corners take precedence.
    pub fn hit([x, y]: [f64; 2], [w, h]: [f64; 2]) -> Option<Self> {
        if !(0.0..w).contains(&x) || !(0.0..h).contains(&y) {
            return None;
        }
        let (right, bottom) = (w - x, h - y);
        let (corners_x, corners_y) = (RESIZE_CORNER.min(w / 2.0), RESIZE_CORNER.min(h / 2.0));
        if y <= corners_y && x < corners_x {
            Some(Self::Nw)
        } else if y <= corners_y && right <= corners_x {
            Some(Self::Ne)
        } else if bottom <= corners_y && x < corners_x {
            Some(Self::Sw)
        } else if bottom <= corners_y && right <= corners_x {
            Some(Self::Se)
        } else if y < RESIZE_BAND {
            Some(Self::N)
        } else if bottom <= RESIZE_BAND {
            Some(Self::S)
        } else if x < RESIZE_BAND {
            Some(Self::W)
        } else if right <= RESIZE_BAND {
            Some(Self::E)
        } else {
            None
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::N => "n",
            Self::S => "s",
            Self::W => "w",
            Self::E => "e",
            Self::Nw => "nw",
            Self::Ne => "ne",
            Self::Sw => "sw",
            Self::Se => "se",
        }
    }

    pub(super) fn resize(self, start: Bounds, [dx, dy]: [f64; 2], [w, h]: [f64; 2]) -> Bounds {
        // The host can shrink during capture. Clamp the starting rectangle
        // first so the opposite edges always remain inside the current host.
        let start = geometry::constrain_floating(start, w, h);
        let (min_w, min_h) = (geometry::MIN_COLUMN_PX.min(w), geometry::MIN_ROW_PX.min(h));
        let (mut l, mut r) = (start.x, start.x + start.w);
        let (mut t, mut b) = (start.y, start.y + start.h);
        match self {
            Self::W | Self::Nw | Self::Sw => l = (l + dx).clamp(0.0, (r - min_w).max(0.0)),
            Self::E | Self::Ne | Self::Se => r = (r + dx).clamp((l + min_w).min(w), w),
            _ => {}
        }
        match self {
            Self::N | Self::Ne | Self::Nw => t = (t + dy).clamp(0.0, (b - min_h).max(0.0)),
            Self::S | Self::Se | Self::Sw => b = (b + dy).clamp((t + min_h).min(h), h),
            _ => {}
        }
        geometry::constrain_floating(Bounds::new(l, t, r - l, b - t), w, h)
    }
}

pub fn constrain_workspace(workspace: &mut Workspace, [w, h]: [f64; 2]) {
    if let Workspace::Multi {
        panes,
        layout: Layout::Floating,
        ..
    } = workspace
    {
        for pane in panes {
            pane.bounds = geometry::constrain_floating(pane.bounds, w, h);
        }
    }
}

pub fn floating_bounds(workspace: &Workspace, id: PaneId) -> Option<Bounds> {
    if let Workspace::Multi {
        panes,
        layout: Layout::Floating,
        ..
    } = workspace
    {
        panes.iter().find(|p| p.id == id).map(|p| p.bounds)
    } else {
        None
    }
}

/// Returns the raised pane's rank and whether paint/hit order changed.
pub fn raise(workspace: &mut Workspace, id: PaneId) -> Option<(i32, bool)> {
    let Workspace::Multi {
        panes,
        layout: Layout::Floating,
        ..
    } = workspace
    else {
        return None;
    };
    panes.iter().find(|p| p.id == id)?;
    let mut visible = [(id, 0); LIMIT];
    for (entry, pane) in visible.iter_mut().zip(panes.iter()) {
        *entry = (pane.id, pane.z);
    }
    let z = geometry::normalize_z(visible.get(..panes.len())?, id);
    let mut changed = false;
    for (id, rank) in &z {
        if let Some(pane) = panes.iter_mut().find(|p| p.id == *id) {
            changed |= pane.z != *rank;
            pane.z = *rank;
        }
    }
    z.last().map(|(_, rank)| (*rank, changed))
}

#[derive(Clone, Copy)]
pub struct PaneDrag {
    pub tab: TabId,
    pub pane: PaneId,
    pub floating: Option<FloatingDrag>,
}

#[derive(Clone, Copy)]
pub struct FloatingDrag {
    pub edge: Option<Edge>,
    point: [f64; 2],
    bounds: Bounds,
}

impl PaneDrag {
    pub fn begin(tab: &Tab, pane: PaneId, edge: Option<Edge>, point: [f64; 2]) -> Option<Self> {
        let Workspace::Multi { panes, layout, .. } = &tab.workspace else {
            return None;
        };
        let bounds = panes.iter().find(|p| p.id == pane)?.bounds;
        Some(Self {
            tab: tab.id,
            pane,
            floating: (*layout == Layout::Floating).then_some(FloatingDrag {
                edge,
                point,
                bounds,
            }),
        })
    }

    pub fn update(self, tab: &mut Tab, [x, y]: [f64; 2], [w, h]: [f64; 2]) -> bool {
        if self.tab != tab.id {
            return false;
        }
        let Some(drag) = self.floating else {
            return false;
        };
        let Workspace::Multi {
            panes,
            layout: Layout::Floating,
            ..
        } = &mut tab.workspace
        else {
            return false;
        };
        let Some(pane) = panes.iter_mut().find(|p| p.id == self.pane) else {
            return false;
        };
        let (dx, dy) = (x - drag.point[0], y - drag.point[1]);
        let mut bounds = drag.bounds;
        if let Some(edge) = drag.edge {
            bounds = edge.resize(bounds, [dx, dy], [w, h]);
        } else {
            bounds.x += dx;
            bounds.y += dy;
            bounds = geometry::constrain_floating(bounds, w, h);
        }
        if pane.bounds == bounds {
            return false;
        }
        pane.bounds = bounds;
        true
    }

    pub fn reorder(self, tab: &mut Tab, target: Option<PaneId>) -> Option<(usize, usize)> {
        if self.tab != tab.id
            || self.floating.is_some()
            || !matches!(
                tab.workspace,
                Workspace::Multi {
                    layout: Layout::Tiled,
                    ..
                }
            )
        {
            return None;
        }
        let target = target?;
        let from = tab.workspace.pane_ids().position(|id| id == self.pane)?;
        let to = tab.workspace.pane_ids().position(|id| id == target)?;
        move_before(&mut tab.workspace, self.pane, target).then_some((from, to))
    }
}

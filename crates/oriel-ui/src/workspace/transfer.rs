//! Tab transfer between windows (M5.4, 02 §3.8, prd decision 6): a tab travels as
//! a snapshot — header, kind and **per pane** location / view / icon size plus the
//! workspace shape (single / classic ratio + active side / multi panes, layout,
//! arrangement, weights, floating bounds). History and selection are not carried
//! (spec). Pure: snapshot ⇄ workspace conversion, no Win32, no pane state.
use super::tabs::TabKind;
use super::{geometry::Bounds, Arrangement, Layout, MultiPane, PaneId, Side, Workspace};
use oriel_core::view_mode::ViewMode;

/// One pane of a transferred tab (the legacy `TabStateDto` fields, per pane).
#[derive(Clone, Debug, PartialEq)]
pub struct PaneSnapshot {
    pub kind: TabKind,
    /// Folder path (`None` for Home / bin / log).
    pub path: Option<String>,
    pub view: ViewMode,
    pub icon_size: u32,
}

/// The workspace shape without pane ids; panes are listed in layout order.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Single,
    Classic {
        ratio: f64,
        active: Side,
    },
    Multi {
        /// Index of the active pane in layout order.
        active: usize,
        layout: Layout,
        arrangement: Arrangement,
        col_weights: Vec<f64>,
        row_weights: Vec<f64>,
        /// Floating bounds per pane (layout order).
        bounds: Vec<Bounds>,
        /// Floating stacking rank per pane (layout order).
        z: Vec<i32>,
    },
}

impl Shape {
    /// The shape of a live workspace (pane ids dropped, order kept).
    pub fn of(workspace: &Workspace) -> Shape {
        match workspace {
            Workspace::Pending(_) | Workspace::Single(_) => Shape::Single,
            Workspace::Classic { ratio, active, .. } => Shape::Classic {
                ratio: *ratio,
                active: *active,
            },
            Workspace::Multi {
                panes,
                active,
                layout,
                arrangement,
                col_weights,
                row_weights,
            } => Shape::Multi {
                active: panes.iter().position(|p| p.id == *active).unwrap_or(0),
                layout: *layout,
                arrangement: *arrangement,
                col_weights: col_weights.clone(),
                row_weights: row_weights.clone(),
                bounds: panes.iter().map(|p| p.bounds).collect(),
                z: panes.iter().map(|p| p.z).collect(),
            },
        }
    }
    /// Panes this shape needs.
    pub fn pane_count(&self) -> usize {
        match self {
            Shape::Single => 1,
            Shape::Classic { .. } => 2,
            Shape::Multi { bounds, .. } => bounds.len(),
        }
    }
    /// Index (layout order) of the active pane.
    pub fn active_index(&self) -> usize {
        match self {
            Shape::Single => 0,
            Shape::Classic { active, .. } => usize::from(*active == Side::Right),
            Shape::Multi { active, bounds, .. } => (*active).min(bounds.len().saturating_sub(1)),
        }
    }
    /// The workspace for freshly built panes `ids` (layout order); `None` when
    /// the count does not match (the receiver then falls back to one pane).
    pub fn build(&self, ids: &[PaneId]) -> Option<Workspace> {
        if ids.len() != self.pane_count() || ids.is_empty() || ids.len() > super::multi::LIMIT {
            return None;
        }
        Some(match self {
            Shape::Single => Workspace::Single(ids[0]),
            Shape::Classic { ratio, active } => Workspace::Classic {
                left: ids[0],
                right: ids[1],
                ratio: *ratio,
                active: *active,
            },
            Shape::Multi {
                layout,
                arrangement,
                col_weights,
                row_weights,
                bounds,
                z,
                ..
            } => Workspace::Multi {
                panes: ids
                    .iter()
                    .zip(bounds)
                    .enumerate()
                    .map(|(index, (id, b))| MultiPane {
                        id: *id,
                        bounds: *b,
                        z: z.get(index).copied().unwrap_or(index as i32),
                    })
                    .collect(),
                active: ids[self.active_index()],
                layout: *layout,
                arrangement: *arrangement,
                col_weights: col_weights.clone(),
                row_weights: row_weights.clone(),
            },
        })
    }
}

/// What a receiving window builds: the panes (layout order) and the shape; a
/// malformed snapshot (pane count ≠ shape) degrades to its active pane alone.
pub fn plan(
    panes: &[PaneSnapshot],
    shape: &Shape,
    active: &PaneSnapshot,
) -> (Vec<PaneSnapshot>, Shape) {
    if !panes.is_empty() && panes.len() == shape.pane_count() && panes.len() <= super::multi::LIMIT
    {
        (panes.to_vec(), shape.clone())
    } else {
        (vec![active.clone()], Shape::Single)
    }
}

/// Icon pixel size of a snapshot → the icon-size preference.
pub fn icon_mode(px: u32) -> ViewMode {
    match px {
        16 => ViewMode::IconSmall,
        96 => ViewMode::IconLarge,
        256 => ViewMode::IconExtraLarge,
        _ => ViewMode::IconMedium,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{multi, tabs::TabSnapshot, Tab, TabId};
    fn ids(n: u32) -> Vec<PaneId> {
        (10..10 + n).map(PaneId).collect()
    }
    fn round_trip(w: Workspace) {
        let shape = Shape::of(&w);
        let fresh = w.panes();
        assert_eq!(shape.pane_count(), fresh.len());
        assert_eq!(shape.build(&fresh), Some(w.clone()));
        // New ids (another window): same shape, the active pane follows its index.
        let other: Vec<PaneId> = fresh.iter().map(|p| PaneId(p.0 + 100)).collect();
        let rebuilt = shape.build(&other).unwrap();
        assert_eq!(Shape::of(&rebuilt), shape);
        let active = fresh.iter().position(|p| *p == w.active()).unwrap();
        assert_eq!(rebuilt.active(), other[active]);
    }
    #[test]
    fn single_round_trip() {
        round_trip(Workspace::Single(PaneId(3)));
        assert_eq!(Shape::Single.active_index(), 0);
    }
    #[test]
    fn classic_round_trip_keeps_ratio_and_active_side() {
        let i = ids(2);
        for active in [Side::Left, Side::Right] {
            round_trip(Workspace::Classic {
                left: i[0],
                right: i[1],
                ratio: 0.37,
                active,
            });
        }
        let s = Shape::Classic {
            ratio: 0.5,
            active: Side::Right,
        };
        assert_eq!(s.active_index(), 1);
    }
    #[test]
    fn multi_round_trip_keeps_paths_views_order_weights_bounds_and_z() {
        for (count, layout, active_index) in [
            (3, Layout::Floating, 2),
            (4, Layout::Tiled, 1),
            (1, Layout::Floating, 0),
        ] {
            let i = ids(count);
            let workspace = Workspace::Multi {
                panes: i
                    .iter()
                    .enumerate()
                    .rev()
                    .map(|(j, &id)| MultiPane {
                        id,
                        bounds: Bounds::new(24.0 * j as f64, 47.0, 400.0 + j as f64, 300.0),
                        z: ((j + count as usize - 1) % count as usize) as i32,
                    })
                    .collect(),
                active: i[count as usize - 1 - active_index],
                layout,
                arrangement: Arrangement::Vertical,
                col_weights: vec![1.0],
                row_weights: (1..=count).map(f64::from).collect(),
            };
            round_trip(workspace.clone());
            let tab = Tab::new(TabId(1), workspace);
            let snapshot = TabSnapshot::capture(&tab, |id| Some(pane_snapshot(id))).unwrap();
            let (panes, shape) = plan(&snapshot.panes, &snapshot.shape, &snapshot.active_pane());
            assert_eq!(shape.active_index(), active_index);
            assert_eq!(shape.pane_count(), count as usize);
            assert_eq!(
                panes,
                i.iter()
                    .rev()
                    .map(|&id| pane_snapshot(id).active_pane())
                    .collect::<Vec<_>>()
            );
            assert_eq!(snapshot.active_pane(), panes[active_index]);
        }
    }

    fn pane_snapshot(id: PaneId) -> TabSnapshot {
        let view = [
            ViewMode::MillerColumns,
            ViewMode::Details,
            ViewMode::List,
            ViewMode::IconLarge,
        ][id.0 as usize % 4];
        TabSnapshot {
            header: id.0.to_string(),
            path: Some(format!(r"D:\fixture\{}", id.0)),
            view,
            icon_size: view.icon_pixel_size(),
            kind: TabKind::Folder,
            panes: vec![],
            shape: Shape::Single,
            session_id: None,
            restore_folder: false,
        }
    }

    #[test]
    fn single_transfer_keeps_its_parked_multi_state_in_the_source_tab() {
        let mut tab = Tab::new(TabId(1), Workspace::Single(PaneId(1)));
        multi::enter(&mut tab, Layout::Floating, Arrangement::Grid, PaneId(2));
        multi::add(&mut tab.workspace, PaneId(3));
        let before = tab.workspace.clone();
        multi::leave(&mut tab);
        let snapshot = TabSnapshot::capture(&tab, |id| {
            assert_eq!(id, PaneId(3));
            Some(pane_snapshot(id))
        })
        .unwrap();
        assert_eq!(snapshot.shape, Shape::Single);
        assert_eq!(snapshot.panes, [pane_snapshot(PaneId(3)).active_pane()]);
        multi::restore(&mut tab);
        assert_eq!(tab.workspace, before);
    }
    #[test]
    fn mismatched_pane_count_builds_nothing_and_plans_one_pane() {
        let shape = Shape::Classic {
            ratio: 0.5,
            active: Side::Left,
        };
        assert_eq!(shape.build(&ids(1)), None);
        assert_eq!(Shape::Single.build(&[]), None);
        let p = PaneSnapshot {
            kind: TabKind::Folder,
            path: Some(r"D:\a".into()),
            view: ViewMode::Details,
            icon_size: 48,
        };
        let (panes, s) = plan(std::slice::from_ref(&p), &shape, &p);
        assert_eq!((panes.len(), s), (1, Shape::Single));
        let two = vec![p.clone(), p.clone()];
        let (panes, s) = plan(&two, &shape, &p);
        assert_eq!((panes.len(), s), (2, shape));
    }
    #[test]
    fn icon_sizes_map_back() {
        assert_eq!(icon_mode(16), ViewMode::IconSmall);
        assert_eq!(icon_mode(48), ViewMode::IconMedium);
        assert_eq!(icon_mode(96), ViewMode::IconLarge);
        assert_eq!(icon_mode(256), ViewMode::IconExtraLarge);
    }
}

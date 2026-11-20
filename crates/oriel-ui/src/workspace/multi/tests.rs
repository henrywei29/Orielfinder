use super::*;
use crate::workspace::{HasId, Workspaces};

const A: PaneId = PaneId(1);
const B: PaneId = PaneId(2);
const C: PaneId = PaneId(3);
const D: PaneId = PaneId(4);

struct FakePane(PaneId);
impl HasId for FakePane {
    fn pane_id(&self) -> PaneId {
        self.0
    }
}

fn tab() -> Tab {
    Tab::new(TabId(1), Workspace::Single(A))
}

#[test]
fn enter_park_restore_preserves_the_entire_shape() {
    let mut t = tab();
    assert_eq!(toggle(&t, true), Toggle::Refused);
    assert_eq!(toggle(&t, false), Toggle::Enter { right: None });
    t.parked = Some(classic::Parked {
        right: B,
        ratio: 0.7,
    });
    assert_eq!(toggle(&t, false), Toggle::Enter { right: Some(B) });
    enter(&mut t, Layout::Tiled, Arrangement::Vertical, B);
    assert!(t.parked.is_none());
    assert_eq!(t.workspace.active(), B);
    assert_eq!(toggle(&t, false), Toggle::Leave);
    assert!(add(&mut t.workspace, C));
    assert!(move_before(&mut t.workspace, C, A));
    assert!(t.workspace.activate(B));
    let Workspace::Multi {
        col_weights,
        row_weights,
        panes,
        ..
    } = &mut t.workspace
    else {
        panic!("multi")
    };
    *col_weights = vec![2.0];
    *row_weights = vec![1.0, 2.0, 1.0];
    assert_eq!(panes[0].bounds, geometry::floating_initial(3));
    assert_eq!(panes[1].bounds, Bounds::new(24.0, 24.0, 420.0, 300.0));
    let before = t.workspace.clone();
    leave(&mut t);
    assert_eq!(t.workspace, Workspace::Single(B));
    assert_eq!(t.all_panes(), [B, C, A]);
    assert_eq!(toggle(&t, false), Toggle::Restore);
    restore(&mut t);
    assert_eq!(t.workspace, before);
    assert!(t.parked_multi.is_none());
}

#[test]
fn setting_reconciles_live_and_retires_only_stale_parked_panes() {
    let mut t = Tab::new(
        TabId(1),
        Workspace::Classic {
            left: A,
            right: B,
            ratio: 0.8,
            active: Side::Left,
        },
    );
    assert_eq!(
        apply_mode(&mut t, LayoutMode::Tiled, Arrangement::Grid, None),
        Some(vec![])
    );
    assert_eq!(t.workspace.active(), A);
    add(&mut t.workspace, C);
    add(&mut t.workspace, D);
    let tiled = t.workspace.clone();
    assert_eq!(
        apply_mode(&mut t, LayoutMode::Floating, Arrangement::Horizontal, None),
        Some(vec![])
    );
    assert_eq!(
        apply_mode(&mut t, LayoutMode::Tiled, Arrangement::Horizontal, None),
        Some(vec![])
    );
    assert_eq!(t.workspace, tiled);
    t.workspace.activate(B);
    assert_eq!(
        apply_mode(&mut t, LayoutMode::Classic, Arrangement::Grid, None),
        Some(vec![C, D])
    );
    assert_eq!(
        t.workspace,
        Workspace::Classic {
            left: A,
            right: B,
            ratio: 0.5,
            active: Side::Right
        }
    );
    apply_mode(&mut t, LayoutMode::Tiled, Arrangement::Grid, None);
    leave(&mut t);
    assert_eq!(
        apply_mode(&mut t, LayoutMode::Classic, Arrangement::Grid, None),
        Some(vec![A])
    );
    assert_eq!(t.all_panes(), [B]);
    t.parked = Some(classic::Parked {
        right: C,
        ratio: 0.7,
    });
    assert_eq!(
        apply_mode(&mut t, LayoutMode::Tiled, Arrangement::Grid, None),
        Some(vec![C])
    );
    assert_eq!(t.all_panes(), [B]);
}

#[test]
fn parked_layout_switch_keeps_full_shape() {
    let mut t = tab();
    enter(&mut t, Layout::Tiled, Arrangement::Horizontal, B);
    add(&mut t.workspace, C);
    move_before(&mut t.workspace, C, A);
    let Workspace::Multi {
        panes,
        col_weights,
        row_weights,
        ..
    } = &mut t.workspace
    else {
        unreachable!();
    };
    panes[0].bounds = Bounds::new(73.0, 30.0, 211.0, 180.0);
    *col_weights = vec![2.0, 1.0, 3.0];
    *row_weights = vec![1.0];
    let tiled = t.workspace.clone();
    leave(&mut t);
    assert_eq!(
        apply_mode(&mut t, LayoutMode::Floating, Arrangement::Grid, None),
        Some(vec![])
    );
    assert_eq!(t.workspace, Workspace::Single(C));
    let mut floating = tiled.clone();
    if let Workspace::Multi { layout, .. } = &mut floating {
        *layout = Layout::Floating;
    }
    assert_eq!(t.parked_multi.as_ref(), Some(&floating));
    restore(&mut t);
    assert_eq!(t.workspace, floating);
    leave(&mut t);
    assert_eq!(
        apply_mode(&mut t, LayoutMode::Tiled, Arrangement::Grid, None),
        Some(vec![])
    );
    restore(&mut t);
    assert_eq!(t.workspace, tiled);
}

#[test]
fn floating_drag_moves_clamps_and_ignores_another_tab() {
    let mut t = tab();
    enter(&mut t, Layout::Floating, Arrangement::Grid, B);
    let drag = PaneDrag::begin(&t, A, None, [30.0, 30.0]).unwrap();
    let mut other = t.clone();
    other.id = TabId(2);
    assert!(!drag.update(&mut other, [150.0, -50.0], [500.0, 400.0]));
    assert_eq!(other.workspace, t.workspace);
    assert!(drag.update(&mut t, [150.0, -50.0], [500.0, 400.0]));
    assert_eq!(
        floating_bounds(&t.workspace, A),
        Some(Bounds::new(80.0, 0.0, 420.0, 300.0))
    );
    assert!(!drag.update(&mut t, [150.0, -50.0], [500.0, 400.0]));
    constrain_workspace(&mut t.workspace, [300.0, 200.0]);
    let small = t.workspace.clone();
    assert_eq!(
        floating_bounds(&small, A),
        Some(Bounds::new(0.0, 0.0, 300.0, 200.0))
    );
    constrain_workspace(&mut t.workspace, [500.0, 400.0]);
    assert_eq!(t.workspace, small);
}

#[test]
fn floating_resize_keeps_the_opposite_edge_at_limits() {
    let start = Bounds::new(48.0, 48.0, 420.0, 300.0);
    for (edge, delta, expected) in [
        (
            Edge::N,
            [99.0, 900.0],
            Bounds::new(48.0, 228.0, 420.0, 120.0),
        ),
        (
            Edge::S,
            [99.0, 900.0],
            Bounds::new(48.0, 48.0, 420.0, 352.0),
        ),
        (
            Edge::W,
            [900.0, 99.0],
            Bounds::new(318.0, 48.0, 150.0, 300.0),
        ),
        (
            Edge::E,
            [900.0, 99.0],
            Bounds::new(48.0, 48.0, 452.0, 300.0),
        ),
        (
            Edge::Nw,
            [-900.0, -900.0],
            Bounds::new(0.0, 0.0, 468.0, 348.0),
        ),
        (
            Edge::Ne,
            [900.0, -900.0],
            Bounds::new(48.0, 0.0, 452.0, 348.0),
        ),
        (
            Edge::Sw,
            [-900.0, 900.0],
            Bounds::new(0.0, 48.0, 468.0, 352.0),
        ),
        (
            Edge::Se,
            [900.0, 900.0],
            Bounds::new(48.0, 48.0, 452.0, 352.0),
        ),
    ] {
        assert_eq!(
            edge.resize(start, delta, [500.0, 400.0]),
            expected,
            "{edge:?}"
        );
    }
    assert_eq!(
        Edge::Nw.resize(start, [300.0, 200.0], [100.0, 80.0]),
        Bounds::new(0.0, 0.0, 100.0, 80.0)
    );
}

#[test]
fn floating_raise_normalizes_visible_order_only() {
    let mut t = tab();
    enter(&mut t, Layout::Floating, Arrangement::Grid, B);
    add(&mut t.workspace, C);
    add(&mut t.workspace, D);
    let hidden = t.clone();
    assert_eq!(raise(&mut t.workspace, PaneId(9)), None);
    for _ in 0..600 {
        for id in [A, C, B, B] {
            assert_eq!(raise(&mut t.workspace, id).map(|(z, _)| z), Some(3));
        }
    }
    let Workspace::Multi { panes, .. } = t.workspace else {
        unreachable!()
    };
    assert_eq!(panes.iter().map(|p| p.z).collect::<Vec<_>>(), [1, 3, 2, 0]);
    let Workspace::Multi { panes, .. } = hidden.workspace else {
        unreachable!()
    };
    assert_eq!(panes.iter().map(|p| p.z).collect::<Vec<_>>(), [0, 1, 2, 3]);
}

#[test]
fn tiled_grip_reorders_only_on_a_valid_release() {
    let mut t = tab();
    enter(&mut t, Layout::Tiled, Arrangement::Grid, B);
    add(&mut t.workspace, C);
    add(&mut t.workspace, D);
    let drag = PaneDrag::begin(&t, D, None, [0.0, 0.0]).unwrap();
    assert!(!drag.update(&mut t, [200.0, 100.0], [500.0, 400.0]));
    assert_eq!(drag.reorder(&mut t, None), None);
    assert_eq!(drag.reorder(&mut t, Some(D)), None);
    assert_eq!(t.workspace.panes(), [A, B, C, D]);
    let mut other = t.clone();
    other.id = TabId(2);
    assert_eq!(drag.reorder(&mut other, Some(A)), None);
    assert_eq!(drag.reorder(&mut t, Some(B)), Some((3, 1)));
    assert_eq!(t.workspace.panes(), [A, D, B, C]);
    assert_eq!(t.workspace.active(), D);
}

#[test]
fn add_close_and_reorder_limits_and_single_pane_conversion() {
    let mut t = tab();
    enter(&mut t, Layout::Tiled, Arrangement::Grid, B);
    assert!(add(&mut t.workspace, C));
    assert!(add(&mut t.workspace, D));
    assert!(!add(&mut t.workspace, PaneId(5)));
    assert!(!t.workspace.activate(PaneId(5)));
    assert!(!move_before(&mut t.workspace, A, B));
    assert!(move_before(&mut t.workspace, D, B));
    assert_eq!(t.workspace.panes(), [A, D, B, C]);
    assert_eq!(t.workspace.active(), D);
    assert!(close(&mut t.workspace, D));
    assert_eq!(t.workspace.active(), A);
    assert!(close(&mut t.workspace, B));
    assert!(close(&mut t.workspace, A));
    assert!(!close(&mut t.workspace, C));
    assert_eq!(t.workspace.active(), C);
    assert!(needs_classic_right(&t, LayoutMode::Classic));
    assert_eq!(
        apply_mode(&mut t, LayoutMode::Classic, Arrangement::Grid, None),
        None
    );
    assert_eq!(
        apply_mode(&mut t, LayoutMode::Classic, Arrangement::Grid, Some(B)),
        Some(vec![])
    );
    assert_eq!(t.workspace.panes(), [C, B]);
    assert_eq!(t.workspace.active(), C);
}

#[test]
fn focus_cycles_in_both_directions_for_every_pane_count() {
    let mut ws = Workspaces::single(FakePane(A));
    enter(&mut ws.tabs[0], Layout::Tiled, Arrangement::Grid, B);
    for count in 2..=LIMIT {
        if count > 2 {
            add(&mut ws.tabs[0].workspace, PaneId(count as u32));
        }
        for i in 0..count {
            ws.activate(PaneId(i as u32 + 1));
            assert_eq!(
                ws.cycle_pane(false),
                Some(PaneId(((i + 1) % count) as u32 + 1))
            );
            assert_eq!(
                ws.cycle_pane(true),
                Some(PaneId(((i + count - 1) % count) as u32 + 1))
            );
        }
    }
}

#[test]
fn tiled_dividers_match_the_grid_and_gap() {
    for arrangement in [
        Arrangement::Horizontal,
        Arrangement::Vertical,
        Arrangement::Grid,
    ] {
        for count in 2..=LIMIT {
            let tiled = tiles(count, arrangement, 1000.0, 800.0, &[], &[]);
            let cols = geometry::grid_columns(count, arrangement);
            let rows = geometry::grid_rows(count, cols);
            assert_eq!(
                tiled[count - 1].x,
                (count.saturating_sub(1) % cols) as f64 * 1000.0 / cols as f64
            );
            let items: Vec<_> = dividers(&tiled, arrangement).collect();
            assert_eq!(items.len(), cols + rows - 2);
            for d in items {
                let (x, y) = match d.axis {
                    Axis::Column => (d.at + 2.5, 10.0),
                    Axis::Row => (10.0, d.at + 2.5),
                };
                assert_eq!(divider_hit(&[d], 1000.0, 800.0, x, y), Some(d));
                assert_eq!(divider_hit(&[d], 1000.0, 800.0, 1000.0, y), None);
            }
        }
    }
    let weighted = tiles(
        4,
        Arrangement::Grid,
        1000.0,
        800.0,
        &[1.0, 3.0],
        &[3.0, 1.0],
    );
    assert_eq!(weighted[3], Bounds::new(250.0, 600.0, 750.0, 200.0));
    assert_eq!(
        tiles(3, Arrangement::Grid, 1000.0, 800.0, &[], &[])[2],
        Bounds::new(0.0, 400.0, 500.0, 400.0)
    );
}

#[test]
fn divider_drag_honors_minimum_and_capture_loss() {
    let mut t = tab();
    enter(&mut t, Layout::Tiled, Arrangement::Grid, B);
    let mut drag = DividerDrag::default();
    let col = Divider {
        axis: Axis::Column,
        index: 0,
        at: 500.0,
    };
    let weights = |tab: &Tab| match &tab.workspace {
        Workspace::Multi { col_weights, .. } => col_weights.clone(),
        _ => panic!("multi"),
    };
    assert!(drag.begin(&t, col, 500.0, 1000.0));
    assert!(drag.update(&mut t, 750.0));
    assert_eq!(weights(&t), [1.5, 0.5]);
    assert!(drag.update(&mut t, -300.0));
    assert_eq!(weights(&t), [0.3, 1.7]);
    let mut other = t.clone();
    other.id = TabId(2);
    assert!(!drag.update(&mut other, 750.0));
    assert_eq!(drag.end(), Some(col));
    assert!(!drag.update(&mut t, 750.0));
    assert_eq!(weights(&t), [0.3, 1.7]);
    assert!(arrange(&mut t.workspace, Arrangement::Vertical));
    assert!(weights(&t).is_empty());
    let row = Divider {
        axis: Axis::Row,
        index: 0,
        at: 400.0,
    };
    assert!(drag.begin(&t, row, 400.0, 800.0));
    assert!(drag.update(&mut t, 799.0));
    let Workspace::Multi { row_weights, .. } = &t.workspace else {
        panic!("multi")
    };
    assert_eq!(row_weights, &[1.7, 0.3 + f64::EPSILON / 4.0]);
}

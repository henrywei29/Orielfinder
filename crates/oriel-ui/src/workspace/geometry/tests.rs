use super::*;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}
fn same(a: Bounds, b: Bounds) -> bool {
    close(a.x, b.x) && close(a.y, b.y) && close(a.w, b.w) && close(a.h, b.h)
}

#[test]
fn split_ratio_locked_examples() {
    assert!(close(clamp_split_ratio(1000.0, 0.3), 0.3));
    assert!(close(clamp_split_ratio(1000.0, 0.01), 0.15));
    assert!(close(clamp_split_ratio(1000.0, 0.99), 0.85));
    assert!(close(clamp_split_ratio(200.0, 0.8), 0.5));
    assert!(close(clamp_split_ratio(300.0, 0.0), 0.5));
    for available in [0.0, -5.0, f64::NAN, f64::INFINITY] {
        assert!(close(clamp_split_ratio(available, 0.3), 0.5), "{available}");
    }
    for desired in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(close(clamp_split_ratio(1000.0, desired), 0.5));
    }
    // Classic divider drag: total 1000, 500 → 700 = 0.7; → 5000 clamps to 0.85.
    assert!(close(
        clamp_split_ratio(1000.0, (500.0 + 200.0) / 1000.0),
        0.7
    ));
    assert!(close(
        clamp_split_ratio(1000.0, (500.0 + 4500.0) / 1000.0),
        0.85
    ));
}

#[test]
fn grid_columns_and_rows_per_arrangement() {
    use Arrangement::*;
    assert_eq!(grid_columns(5, Horizontal), 5);
    assert_eq!(grid_columns(5, Vertical), 1);
    for (n, cols, rows) in [
        (1, 1, 1),
        (2, 2, 1),
        (3, 2, 2),
        (4, 2, 2),
        (5, 3, 2),
        (9, 3, 3),
    ] {
        assert_eq!(grid_columns(n, Grid), cols, "n={n}");
        assert_eq!(grid_rows(n, cols), rows, "n={n}");
    }
    assert_eq!(grid_rows(5, 1), 5);
    assert_eq!(Arrangement::from_setting(None), Grid);
    assert_eq!(Arrangement::from_setting(Some(0.0)), Horizontal);
    assert_eq!(Arrangement::from_setting(Some(1.0)), Vertical);
    assert_eq!(Arrangement::from_setting(Some(9.0)), Grid);
    assert_eq!(Arrangement::from_setting(Some(-3.0)), Horizontal);
}

#[test]
fn tile_locked_weighted_quad() {
    let t = tile(4, 2, 1000.0, 800.0, &[1.0, 3.0], &[3.0, 1.0]);
    let want = [
        Bounds::new(0.0, 0.0, 250.0, 600.0),
        Bounds::new(250.0, 0.0, 750.0, 600.0),
        Bounds::new(0.0, 600.0, 250.0, 200.0),
        Bounds::new(250.0, 600.0, 750.0, 200.0),
    ];
    assert_eq!(t.len(), 4);
    for (a, b) in t.iter().zip(want) {
        assert!(same(*a, b), "{a:?} != {b:?}");
    }
}

#[test]
fn tile_equal_parts_and_edge_cases() {
    assert!(tile(0, 2, 100.0, 100.0, &[], &[]).is_empty());
    // 3 panes in a 2-column grid: the last row has one cell-wide pane (not stretched).
    let t = tile(3, 2, 1000.0, 800.0, &[], &[]);
    assert!(same(t[2], Bounds::new(0.0, 400.0, 500.0, 400.0)));
    // Invalid weights (wrong length, zero, NaN) fall back to equal parts.
    for bad in [vec![1.0], vec![1.0, 0.0], vec![1.0, f64::NAN]] {
        let t = tile(2, 2, 1000.0, 100.0, &bad, &[]);
        assert!(same(t[1], Bounds::new(500.0, 0.0, 500.0, 100.0)), "{bad:?}");
    }
    // Huge weights are normalised (no overflow); columns clamp to [1, count].
    let t = tile(2, 9, 1000.0, 100.0, &[f64::MAX, f64::MAX], &[]);
    assert!(same(t[1], Bounds::new(500.0, 0.0, 500.0, 100.0)));
    let t = tile(2, 0, 1000.0, 100.0, &[], &[]);
    assert!(same(t[1], Bounds::new(0.0, 50.0, 1000.0, 50.0)));
    // Negative / non-finite host sizes count as 0.
    let t = tile(1, 1, -5.0, f64::NAN, &[], &[]);
    assert!(same(t[0], Bounds::new(0.0, 0.0, 0.0, 0.0)));
}

#[test]
fn divider_drag_locked_examples() {
    let start = start_weights(&[], 2);
    assert_eq!(start, vec![1.0, 1.0]);
    // 1000 wide, 2 columns: divider 500 → 750 = (1.5, 0.5).
    let w = adjust_weights(&start, 0, 250.0, 1000.0, MIN_COLUMN_PX);
    assert!(close(w[0], 1.5) && close(w[1], 0.5), "{w:?}");
    // → −300 clamps to 0.3 (= 150 px).
    let w = adjust_weights(&start, 0, -800.0, 1000.0, MIN_COLUMN_PX);
    assert!(close(w[0], 0.3) && close(w[1], 1.7), "{w:?}");
    // Only the adjacent pair changes; the sum is kept.
    let w = adjust_weights(&[1.0, 1.0, 2.0], 1, 1000.0, 1000.0, MIN_ROW_PX);
    assert!(close(w[0], 1.0));
    assert!(close(w.iter().sum::<f64>(), 4.0));
    assert!(close(w[2], 120.0 * 4.0 / 1000.0));
    // A second drag starts from the stored weights, not equal parts.
    assert_eq!(start_weights(&[1.5, 0.5], 2), vec![1.5, 0.5]);
    assert_eq!(start_weights(&[1.5, 0.5], 3), vec![1.0, 1.0, 1.0]);
    // Out-of-range index / no width: unchanged.
    assert_eq!(adjust_weights(&start, 1, 50.0, 1000.0, 150.0), start);
    assert_eq!(adjust_weights(&start, 0, 50.0, 0.0, 150.0), start);
}

#[test]
fn floating_constrain_and_initial_offsets() {
    // Host shrinks: pushed back inside and shrunk.
    let b = constrain_floating(Bounds::new(700.0, 500.0, 420.0, 300.0), 600.0, 400.0);
    assert!(same(b, Bounds::new(180.0, 100.0, 420.0, 300.0)), "{b:?}");
    let b = constrain_floating(Bounds::new(0.0, 0.0, 900.0, 900.0), 600.0, 400.0);
    assert!(same(b, Bounds::new(0.0, 0.0, 600.0, 400.0)));
    // Host grows: position and size kept.
    let orig = Bounds::new(24.0, 24.0, 420.0, 300.0);
    assert!(same(constrain_floating(orig, 3000.0, 2000.0), orig));
    // Minimum size, NaN coordinates, invalid sizes.
    let b = constrain_floating(
        Bounds::new(f64::NAN, f64::INFINITY, 10.0, f64::NAN),
        800.0,
        600.0,
    );
    assert!(same(b, Bounds::new(0.0, 0.0, 150.0, 120.0)), "{b:?}");
    // A host smaller than the minimum: the minimum follows the host.
    let b = constrain_floating(Bounds::new(5.0, 5.0, 10.0, 10.0), 100.0, 50.0);
    assert!(same(b, Bounds::new(0.0, 0.0, 100.0, 50.0)), "{b:?}");
    assert!(same(
        floating_initial(1),
        Bounds::new(48.0, 48.0, 420.0, 300.0)
    ));
    assert!(same(
        floating_initial(5),
        Bounds::new(144.0, 144.0, 420.0, 300.0)
    ));
    assert!(same(
        floating_initial(6),
        Bounds::new(24.0, 24.0, 420.0, 300.0)
    ));
}

#[test]
fn z_order_stays_bounded_after_600_activations() {
    let ids = [PaneId(1), PaneId(2), PaneId(3), PaneId(4)];
    let mut z: Vec<(PaneId, i32)> = ids.iter().map(|&id| (id, 0)).collect();
    for i in 0..600 {
        let activated = ids[(i * 7) % 4];
        z = normalize_z(&z, activated);
        assert_eq!(z.last().unwrap(), &(activated, 3));
    }
    assert!(z.iter().all(|(_, v)| (0..=3).contains(v)));
    // Re-activating the top pane keeps the others' relative order.
    let z = normalize_z(&[(PaneId(1), 0), (PaneId(2), 2), (PaneId(3), 1)], PaneId(2));
    assert_eq!(z, vec![(PaneId(1), 0), (PaneId(3), 1), (PaneId(2), 2)]);
}

#[test]
fn tab_widths_and_index_at_x() {
    assert!(close(tab_width(1000.0, 1), 156.0));
    assert!(close(tab_width(1000.0, 8), 120.25));
    assert!(close(tab_width(1000.0, 40), 60.0));
    assert!(close(tab_width(500.0, 0), 156.0));
    assert_eq!(tab_index_at(0.0, 0.0, 120.0, 3), Some(0));
    assert_eq!(tab_index_at(250.0, 10.0, 120.0, 3), Some(2));
    assert_eq!(tab_index_at(5000.0, 0.0, 120.0, 3), Some(2));
    assert_eq!(tab_index_at(-40.0, 0.0, 120.0, 3), Some(0));
    assert_eq!(tab_index_at(10.0, 0.0, 120.0, 0), None);
    assert_eq!(tab_insert_index(5000.0, 0.0, 120.0, 3), 3);
    assert_eq!(tab_insert_index(130.0, 0.0, 120.0, 3), 1);
    assert_eq!(tab_insert_index(130.0, 0.0, 0.0, 3), 0);
}

//! Pure workspace geometry (spec 05 §分割比例, §平铺几何, §平铺分隔条, §浮动几何,
//! §z-order; 02 §3 tab widths). No Win32: DIP in, DIP out. Used by M5.2 / M5.7 / M5.8.
use super::{Arrangement, PaneId};

/// Rectangle `(x, y, width, height)` in DIP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}
impl Bounds {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }
}

/// Smallest classic pane width (each side).
pub const MIN_SPLIT_PX: f64 = 150.0;
/// Tiled divider minimums: vertical dividers (columns) / horizontal (rows).
pub const MIN_COLUMN_PX: f64 = 150.0;
pub const MIN_ROW_PX: f64 = 120.0;
/// Tab strip (02 §3): the + button's reserve and the width limits.
pub const NEW_TAB_RESERVE: f64 = 38.0;
pub const MIN_TAB_WIDTH: f64 = 60.0;
pub const MAX_TAB_WIDTH: f64 = 156.0;

/// `ClampSplitRatio`: each side at least 150 px; ≤ 300 px available forces 0.5.
pub fn clamp_split_ratio(available: f64, desired: f64) -> f64 {
    if !available.is_finite() || available <= 0.0 {
        return 0.5;
    }
    let minimum = (MIN_SPLIT_PX / available).min(0.5);
    let desired = if desired.is_finite() { desired } else { 0.5 };
    desired.clamp(minimum, 1.0 - minimum)
}

/// Columns for `n` tiled panes (Horizontal = n, Vertical = 1, Grid = ⌈√n⌉).
pub fn grid_columns(n: usize, arrangement: Arrangement) -> usize {
    if n == 0 {
        return 1;
    }
    match arrangement {
        Arrangement::Horizontal => n,
        Arrangement::Vertical => 1,
        Arrangement::Grid => (n as f64).sqrt().ceil() as usize,
    }
}
/// Rows for `n` panes in `columns` columns.
pub fn grid_rows(n: usize, columns: usize) -> usize {
    n.div_ceil(columns.max(1))
}

/// Split points of one axis: weights valid when there is one per cell and every
/// one is finite and > 0 (normalised by the largest first), else equal parts.
fn stops(cells: usize, available: f64, weights: &[f64]) -> Vec<f64> {
    let valid = weights.len() == cells && weights.iter().all(|w| w.is_finite() && *w > 0.0);
    let unit: Vec<f64> = if valid {
        let max = weights.iter().cloned().fold(0.0, f64::max);
        weights.iter().map(|w| w / max).collect()
    } else {
        vec![1.0; cells]
    };
    let total: f64 = unit.iter().sum();
    let mut acc = 0.0;
    let mut out: Vec<f64> = unit
        .iter()
        .map(|w| {
            acc += w;
            available * acc / total
        })
        .collect();
    if let Some(last) = out.last_mut() {
        *last = available;
    }
    out
}
/// `PaneLayoutGeometry.Tile`: pane `i` sits in cell `(i % columns, i / columns)`;
/// the last row is not stretched.
pub fn tile(
    count: usize,
    columns: usize,
    w: f64,
    h: f64,
    col_weights: &[f64],
    row_weights: &[f64],
) -> Vec<Bounds> {
    if count == 0 {
        return vec![];
    }
    let sane = |v: f64| if v.is_finite() && v > 0.0 { v } else { 0.0 };
    let (w, h) = (sane(w), sane(h));
    let columns = columns.clamp(1, count);
    let rows = grid_rows(count, columns);
    let xs = stops(columns, w, col_weights);
    let ys = stops(rows, h, row_weights);
    (0..count)
        .map(|i| {
            let (c, r) = (i % columns, i / columns);
            let x0 = if c == 0 { 0.0 } else { xs[c - 1] };
            let y0 = if r == 0 { 0.0 } else { ys[r - 1] };
            Bounds::new(x0, y0, xs[c] - x0, ys[r] - y0)
        })
        .collect()
}

/// `ConstrainFloating`: minimum `min(150, host)` × `min(120, host)`, size clamped
/// to the host, position pushed back inside; NaN / ∞ coordinates count as 0.
pub fn constrain_floating(b: Bounds, host_w: f64, host_h: f64) -> Bounds {
    let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
    let (host_w, host_h) = (finite(host_w).max(0.0), finite(host_h).max(0.0));
    let (min_w, min_h) = (MIN_COLUMN_PX.min(host_w), MIN_ROW_PX.min(host_h));
    let size = |v: f64| if v.is_finite() && v >= 0.0 { v } else { 0.0 };
    let w = size(b.w).clamp(min_w, host_w.max(min_w));
    let h = size(b.h).clamp(min_h, host_h.max(min_h));
    let x = finite(b.x).clamp(0.0, (host_w - w).max(0.0));
    let y = finite(b.y).clamp(0.0, (host_h - h).max(0.0));
    Bounds::new(x, y, w, h)
}

/// Initial floating bounds of a newly added pane; `n` = pane count after adding.
pub fn floating_initial(n: usize) -> Bounds {
    let offset = 24.0 + (n % 6) as f64 * 24.0;
    Bounds::new(offset, offset, 420.0, 300.0)
}

/// Weights at the start of a divider drag: the existing ones when there is one
/// per cell, else all 1.
pub fn start_weights(existing: &[f64], cells: usize) -> Vec<f64> {
    if existing.len() == cells {
        existing.to_vec()
    } else {
        vec![1.0; cells]
    }
}
/// Tiled divider drag between cells `index` and `index + 1`: only that pair
/// changes, the sum is kept, and neither side drops under `min_px`.
pub fn adjust_weights(
    start: &[f64],
    index: usize,
    delta_px: f64,
    available: f64,
    min_px: f64,
) -> Vec<f64> {
    let mut out = start.to_vec();
    if index + 1 >= start.len() || !available.is_finite() || available <= 0.0 {
        return out;
    }
    let sum: f64 = start.iter().sum();
    let pair = start[index] + start[index + 1];
    let delta = if delta_px.is_finite() {
        delta_px * sum / available
    } else {
        0.0
    };
    let min = (min_px * sum / available).min(pair / 2.0);
    out[index] = (start[index] + delta).clamp(min, pair - min);
    out[index + 1] = pair - out[index];
    out
}

/// Floating z-order normalisation on activation: the other visible panes keep
/// their relative order (ascending z), the activated one goes on top, values are
/// renumbered 0, 1, 2… so z stays bounded by the visible pane count.
pub fn normalize_z(visible: &[(PaneId, i32)], activated: PaneId) -> Vec<(PaneId, i32)> {
    let mut others: Vec<(PaneId, i32)> = visible
        .iter()
        .copied()
        .filter(|(id, _)| *id != activated)
        .collect();
    others.sort_by_key(|(_, z)| *z);
    others
        .into_iter()
        .map(|(id, _)| id)
        .chain(std::iter::once(activated))
        .enumerate()
        .map(|(z, id)| (id, z as i32))
        .collect()
}

/// Chrome-style tab width: `clamp((strip − 38) / n, 60, 156)`.
pub fn tab_width(strip: f64, count: usize) -> f64 {
    if count == 0 || !strip.is_finite() {
        return MAX_TAB_WIDTH;
    }
    ((strip - NEW_TAB_RESERVE) / count as f64).clamp(MIN_TAB_WIDTH, MAX_TAB_WIDTH)
}
/// Tab under `x` (`GetTabIndexAtPoint`): `(x − origin) / width` clamped to
/// `[0, count − 1]`; `None` without tabs.
pub fn tab_index_at(x: f64, origin: f64, width: f64, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(slot(x, origin, width).min(count - 1))
}
/// Insertion index for a dragged / docked tab: clamped to `[0, count]`.
pub fn tab_insert_index(x: f64, origin: f64, width: f64, count: usize) -> usize {
    slot(x, origin, width).min(count)
}
fn slot(x: f64, origin: f64, width: f64) -> usize {
    if !width.is_finite() || width <= 0.0 || !x.is_finite() {
        return 0;
    }
    ((x - origin) / width).floor().max(0.0) as usize
}

#[cfg(test)]
mod tests;

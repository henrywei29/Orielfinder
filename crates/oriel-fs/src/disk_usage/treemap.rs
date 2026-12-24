use super::{NodeId, Rect, Row, Tile, ViewRequest};

const LIMIT: usize = 2000;
const TITLE: f64 = 20.;
const MIN_AREA: f64 = 36.;

pub(super) fn layout(
    request: ViewRequest,
    rows: &[Row],
    mut children: impl FnMut(NodeId) -> Vec<Row>,
) -> Vec<Tile> {
    let mut out = Vec::new();
    let bounds = Rect {
        x: 0.,
        y: 0.,
        width: request.width.into(),
        height: request.height.into(),
    };
    if !bounds.width.is_finite()
        || !bounds.height.is_finite()
        || bounds.width <= 0.
        || bounds.height <= 0.
    {
        return out;
    }
    layer(&mut out, request, rows, None, bounds);
    for i in 0..out.len() {
        if out.len() == LIMIT {
            break;
        }
        let Some(row) = out[i].item.as_ref().filter(|r| r.is_dir) else {
            continue;
        };
        let id = row.id;
        let mut r = out[i].rect;
        if r.width < 48. || r.height < TITLE + 20. {
            continue;
        }
        r.y += TITLE;
        r.height -= TITLE;
        layer(&mut out, request, &children(id), Some(id), r);
    }
    out
}

fn layer(
    out: &mut Vec<Tile>,
    request: ViewRequest,
    rows: &[Row],
    parent: Option<NodeId>,
    bounds: Rect,
) {
    let weight = |r: &Row| r.summary.bytes(request.metric);
    let rows = &rows[..rows.partition_point(|r| weight(r) > 0)];
    if rows.is_empty() {
        return;
    }
    let total: f64 = rows.iter().map(|r| weight(r) as f64).sum();
    let scale = bounds.width * bounds.height / total;
    let left = LIMIT - out.len();
    let visible = rows
        .partition_point(|r| weight(r) as f64 * scale >= MIN_AREA)
        .min(if rows.len() > left { left - 1 } else { left });
    let mut items: Vec<_> = rows[..visible]
        .iter()
        .map(|r| (weight(r) as u128, Some(r)))
        .collect();
    let other = rows.len() - visible;
    if other > 0 {
        let sum = rows[visible..].iter().map(|r| weight(r) as u128).sum();
        let pos = items.partition_point(|(w, _)| *w >= sum);
        items.insert(pos, (sum, None));
    }
    let mut remaining: u128 = items.iter().map(|i| i.0).sum();
    let mut rect = bounds;
    let mut rest = &items[..];
    while !rest.is_empty() {
        let vertical = rect.width >= rect.height;
        let side = rect.width.min(rect.height);
        let long = rect.width.max(rect.height);
        if side <= 0. {
            break;
        }
        // Greedily extend a strip while the worst aspect ratio improves.
        let factor = side / long * remaining as f64;
        let worst = |sum: u128, last: u128| {
            let q = (sum as f64).powi(2) / factor;
            (rest[0].0 as f64 / q).max(q / last as f64)
        };
        let mut sum = rest[0].0;
        let mut best = worst(sum, sum);
        let mut n = 1;
        for &(w, _) in &rest[1..] {
            let score = worst(sum + w, w);
            if score > best {
                break;
            }
            sum += w;
            n += 1;
            best = score;
        }
        let length = long * (sum as f64 / remaining as f64);
        let mut start = 0.;
        let mut used = 0;
        for &(w, row) in &rest[..n] {
            used += w;
            let end = side * (used as f64 / sum as f64);
            let r = if vertical {
                Rect {
                    x: rect.x,
                    y: rect.y + start,
                    width: length,
                    height: end - start,
                }
            } else {
                Rect {
                    x: rect.x + start,
                    y: rect.y,
                    width: end - start,
                    height: length,
                }
            };
            out.push(Tile {
                rect: r,
                parent,
                item: row.cloned(),
                bytes: w.min(u64::MAX as u128) as u64,
                other_count: if row.is_none() { other } else { 0 },
            });
            start = end;
        }
        if vertical {
            rect.x += length;
            rect.width -= length;
        } else {
            rect.y += length;
            rect.height -= length;
        }
        remaining -= sum;
        rest = &rest[n..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk_usage::Summary;
    fn rows(weights: &[u64]) -> Vec<Row> {
        weights
            .iter()
            .enumerate()
            .map(|(i, &size)| Row {
                id: NodeId(i as u32 + 1),
                name: i.to_string().into(),
                is_dir: false,
                is_link: false,
                cloud_only: false,
                inaccessible: false,
                summary: Summary {
                    size,
                    ..Default::default()
                },
                fraction: 0.,
            })
            .collect()
    }
    fn check(bounds: Rect, tiles: &[Tile]) {
        let mut area = 0.;
        let total: f64 = tiles.iter().map(|t| t.bytes as f64).sum();
        let eps = 1e-7;
        for (i, tile) in tiles.iter().enumerate() {
            let r = tile.rect;
            assert!(r.width >= 0. && r.height >= 0. && r.x >= bounds.x && r.y >= bounds.y);
            assert!(
                r.x + r.width <= bounds.x + bounds.width + eps
                    && r.y + r.height <= bounds.y + bounds.height + eps
            );
            let fraction = r.width * r.height / (bounds.width * bounds.height);
            assert!((fraction - tile.bytes as f64 / total).abs() < eps);
            area += fraction;
            for prev in &tiles[..i] {
                let p = prev.rect;
                assert!(
                    p.x + p.width <= r.x + eps
                        || r.x + r.width <= p.x + eps
                        || p.y + p.height <= r.y + eps
                        || r.y + r.height <= p.y + eps
                );
            }
        }
        assert!((area - 1.).abs() < eps);
    }
    #[test]
    fn squarified_random_and_nested() {
        let mut seed = 71u64;
        let mut random = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            seed >> 32
        };
        for _ in 0..80 {
            let width = (random() % 1100 + 10) as f32;
            let height = (random() % 800 + 1) as f32;
            let mut weights: Vec<_> = (0..random() % 100 + 2)
                .map(|_| random() % 12345 + 1)
                .collect();
            weights.sort_unstable_by(|a, b| b.cmp(a));
            let r = ViewRequest {
                width,
                height,
                ..Default::default()
            };
            let tiles = layout(r, &rows(&weights), |_| unreachable!());
            check(
                Rect {
                    x: 0.,
                    y: 0.,
                    width: width.into(),
                    height: height.into(),
                },
                &tiles,
            );
        }
        let mut parent = rows(&[100, 50]);
        parent[0].is_dir = true;
        let tiles = layout(
            ViewRequest {
                width: 500.,
                height: 400.,
                ..Default::default()
            },
            &parent,
            |_| rows(&[70, 25, 5]),
        );
        assert_eq!(tiles.len(), 5);
        let mut inner = tiles[0].rect;
        inner.y += TITLE;
        inner.height -= TITLE;
        assert!(tiles[2..].iter().all(|t| t.parent == Some(parent[0].id)));
        check(inner, &tiles[2..]);
    }
    #[test]
    fn extreme_sizes_and_aggregation() {
        let mut req = ViewRequest {
            width: 2000.,
            height: 2000.,
            ..Default::default()
        };
        let plot = |req, w: &[u64]| layout(req, &rows(w), |_| unreachable!());
        assert!(plot(req, &[0, 0]).is_empty());
        let many = plot(req, &vec![1; 4000]);
        assert_eq!(many.len(), LIMIT);
        assert_eq!(
            many.iter().map(|t| t.other_count.max(1)).sum::<usize>(),
            4000
        );
        for width in [0., f32::MIN_POSITIVE, 0.01, 1200., f32::MAX] {
            req.width = width;
            let boxes = plot(req, &[u64::MAX, u64::MAX - 1, 1, 0]);
            for b in boxes {
                let r = b.rect;
                assert!([r.x, r.y, r.width, r.height]
                    .into_iter()
                    .all(f64::is_finite));
            }
        }
    }
}

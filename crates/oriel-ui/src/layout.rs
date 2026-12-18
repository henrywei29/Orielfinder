//! DIP properties; all edges are rounded once to physical pixels after layout.
use crate::{
    geometry::Rect,
    tree::{ElementId, Tree},
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Size {
    Fixed(f32),
    #[default]
    Fill,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    #[default]
    Vertical,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Layout {
    pub width: Size,
    pub height: Size,
    pub min_width: f32,
    pub min_height: f32,
    pub axis: Axis,
    pub padding: f32,
    pub padding_y: Option<f32>,
    pub spacing: f32,
}
#[derive(Default)]
pub struct Rects(HashMap<ElementId, Rect>);
impl Rects {
    pub fn get(&self, id: ElementId) -> Option<Rect> {
        self.0.get(&id).copied()
    }
    pub(crate) fn set(&mut self, id: ElementId, rect: Rect) {
        self.0.insert(id, rect);
    }
}

pub fn layout(tree: &Tree, client_size_px: (i32, i32), dpi: u32) -> Rects {
    fn visit(tree: &Tree, id: ElementId, r: [f32; 4], scale: f32, out: &mut Rects) {
        let Some(e) = tree.get(id).filter(|e| e.visible) else {
            return;
        };
        let px = |v: f32| (v * scale).round() as i32;
        out.0
            .insert(id, Rect::new(px(r[0]), px(r[1]), px(r[2]), px(r[3])));
        let p = e.layout.padding.max(0.0);
        let py = e.layout.padding_y.unwrap_or(p).max(0.0);
        let inner = [
            r[0] + p,
            r[1] + py,
            (r[2] - p).max(r[0] + p),
            (r[3] - py).max(r[1] + py),
        ];
        let horizontal = e.layout.axis == Axis::Horizontal;
        let children: Vec<_> = e
            .children()
            .iter()
            .filter_map(|id| tree.get(*id).filter(|e| e.visible).map(|e| (*id, e)))
            .collect();
        let main = |l: Layout| {
            if horizontal {
                (l.width, l.min_width)
            } else {
                (l.height, l.min_height)
            }
        };
        let available = if horizontal {
            inner[2] - inner[0]
        } else {
            inner[3] - inner[1]
        };
        let spacing = e.layout.spacing.max(0.0);
        let gaps = children.len().saturating_sub(1) as f32 * spacing;
        let fixed: f32 = children
            .iter()
            .map(|(_, c)| match main(c.layout) {
                (Size::Fixed(v), min) => v.max(min).max(0.0),
                _ => 0.0,
            })
            .sum();
        let mut remaining = (available - gaps - fixed).max(0.0);
        let mut fills: Vec<_> = children
            .iter()
            .filter_map(|(id, c)| match main(c.layout) {
                (Size::Fill, min) => Some((*id, min.max(0.0))),
                _ => None,
            })
            .collect();
        let mut sizes = HashMap::new();
        // Reserve minima before sharing the remaining space between fill children.
        while !fills.is_empty() {
            let share = remaining / fills.len() as f32;
            if let Some(i) = fills.iter().position(|(_, min)| *min > share) {
                let (id, min) = fills.remove(i);
                sizes.insert(id, min);
                remaining = (remaining - min).max(0.0);
            } else {
                for (id, _) in fills.drain(..) {
                    sizes.insert(id, share);
                }
            }
        }
        let mut cursor = if horizontal { inner[0] } else { inner[1] };
        for (child, c) in children {
            let (size, min) = main(c.layout);
            let length = match size {
                Size::Fixed(v) => v.max(min).max(0.0),
                Size::Fill => sizes.get(&child).copied().unwrap_or(0.0),
            };
            let (cross, cross_min, limit) = if horizontal {
                (c.layout.height, c.layout.min_height, inner[3] - inner[1])
            } else {
                (c.layout.width, c.layout.min_width, inner[2] - inner[0])
            };
            let cross = match cross {
                Size::Fixed(v) => v,
                Size::Fill => limit,
            }
            .max(cross_min)
            .max(0.0);
            let rect = if horizontal {
                [cursor, inner[1], cursor + length, inner[1] + cross]
            } else {
                [inner[0], cursor, inner[0] + cross, cursor + length]
            };
            visit(tree, child, rect, scale, out);
            cursor += length + spacing;
        }
    }
    let scale = dpi.max(96) as f32 / 96.0;
    let mut out = Rects::default();
    visit(
        tree,
        tree.root(),
        [
            0.0,
            0.0,
            client_size_px.0.max(0) as f32 / scale,
            client_size_px.1.max(0) as f32 / scale,
        ],
        scale,
        &mut out,
    );
    out
}

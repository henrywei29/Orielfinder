//! Shared, pure rubber-band selection. Origin/end are content-space physical
//! pixels; the pointer remains client-space for edge scrolling and thresholds.
use crate::pane::selection::Selection;
use std::{collections::BTreeSet, ops::Range};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Inactive,
    Starting,
    Active,
}
#[derive(Clone, Copy)]
pub struct Press {
    pub client: [f32; 2],
    pub content: [f32; 2],
    pub item: Option<u32>,
    pub ctrl: bool,
    pub shift: bool,
    pub content_hit: bool,
    pub selected: bool,
}
#[derive(Default)]
pub struct Marquee {
    phase: Phase,
    start: [f32; 2],
    end: [f32; 2],
    client_start: [f32; 2],
    pub pointer: [f32; 2],
    ctrl: bool,
    snapshot: BTreeSet<u32>,
    item: Option<u32>,
    model_token: Option<[u64; 2]>,
}
impl Marquee {
    pub fn content_point(view: &dyn super::View, p: [f32; 2]) -> [f32; 2] {
        let b = view.body();
        let s = view.scroll_offset();
        [p[0] - b[0] + s[0], p[1] - b[1] + s[1]]
    }
    pub fn press_in_view(
        &mut self,
        view: &dyn super::View,
        m: &crate::pane::model::FolderModel,
        p: [f32; 2],
        ctrl: bool,
        shift: bool,
    ) -> bool {
        if !view.marquee_enabled()
            || !view.in_body(p[0], p[1])
            || m.panel.page(m.indices.len()) != crate::pane::state::Page::Rows
        {
            return false;
        }
        let item = view.item_at(m, p[0], p[1]);
        if item == Some(super::Item::Up) {
            return false;
        }
        let id = item.and_then(super::Item::entry);
        let started = self.press(
            Press {
                client: p,
                content: Self::content_point(view, p),
                item: id,
                ctrl,
                shift,
                content_hit: view.content_hit(m, p[0], p[1]),
                selected: id.is_some_and(|id| m.selection.selected.contains(&id)),
            },
            &m.selection,
        );
        if started {
            self.model_token = Some([m.listing_generation, m.text_generation]);
        }
        started
    }
    pub fn model_changed(&self, m: &crate::pane::model::FolderModel) -> bool {
        self.model_token
            .is_some_and(|t| t != [m.listing_generation, m.text_generation])
    }
    pub fn update_view(
        &mut self,
        view: &dyn super::View,
        m: &mut crate::pane::model::FolderModel,
        p: [f32; 2],
        scale: f32,
    ) -> bool {
        if self.model_changed(m) {
            return self.finish();
        }
        let content = Self::content_point(view, p);
        let unchanged = self.phase == Phase::Active && self.end == content && self.pointer == p;
        self.move_to(p, content, scale);
        if unchanged {
            return false;
        }
        let Some(r) = self.rect() else {
            return false;
        };
        let cells = view.marquee_cells(m, r);
        let nearest = cells
            .positions
            .iter()
            .filter_map(|&position| {
                Some((
                    m.indices[position],
                    distance_squared(content, view.cell_rect(m, position)?),
                ))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|v| v.0);
        self.apply(
            &mut m.selection,
            cells.positions.iter().map(|&p| m.indices[p]),
            nearest,
        );
        true
    }
    pub fn release_in_view(&mut self, m: &mut crate::pane::model::FolderModel) {
        if self.model_changed(m) {
            self.finish();
        } else {
            self.release(&mut m.selection, &m.indices);
        }
    }
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn press(&mut self, p: Press, selection: &Selection) -> bool {
        if p.shift || p.content_hit || p.selected {
            return false;
        }
        self.phase = Phase::Starting;
        self.start = p.content;
        self.end = p.content;
        self.client_start = p.client;
        self.pointer = p.client;
        self.ctrl = p.ctrl;
        self.item = p.item;
        self.snapshot = if p.ctrl {
            selection.selected.clone().into()
        } else {
            BTreeSet::new()
        };
        true
    }
    pub fn move_to(&mut self, client: [f32; 2], content: [f32; 2], scale: f32) {
        if self.phase == Phase::Inactive {
            return;
        }
        self.pointer = client;
        self.end = content;
        let distance =
            (client[0] - self.client_start[0]).powi(2) + (client[1] - self.client_start[1]).powi(2);
        if self.phase == Phase::Starting && distance >= (5.0 * scale).powi(2) {
            self.phase = Phase::Active;
        }
    }
    pub fn rect(&self) -> Option<[f32; 4]> {
        (self.phase == Phase::Active).then(|| {
            [
                self.start[0].min(self.end[0]),
                self.start[1].min(self.end[1]),
                self.start[0].max(self.end[0]),
                self.start[1].max(self.end[1]),
            ]
        })
    }
    pub fn apply(
        &self,
        s: &mut Selection,
        ids: impl IntoIterator<Item = u32>,
        nearest: Option<u32>,
    ) {
        if self.phase != Phase::Active {
            return;
        }
        let hit: BTreeSet<_> = ids.into_iter().collect();
        s.selected = if self.ctrl {
            self.snapshot.symmetric_difference(&hit).copied().collect()
        } else {
            hit.into()
        };
        if let Some(id) = nearest {
            s.focus = Some(id);
        }
        s.anchor = s.focus;
    }
    pub fn release(&mut self, s: &mut Selection, indices: &[u32]) {
        if self.phase == Phase::Starting {
            if let Some(id) = self.item {
                s.click(indices, id, self.ctrl, false);
            } else {
                s.empty_click(self.ctrl);
            }
        }
        self.finish();
    }
    /// Lost capture/focus preserves the active result; Starting does not click.
    pub fn finish(&mut self) -> bool {
        let pending = self.phase != Phase::Inactive;
        self.phase = Phase::Inactive;
        self.snapshot.clear();
        self.model_token = None;
        pending
    }
}
pub fn auto_scroll_step(distance_inside: f32) -> f32 {
    6.0 * (1.0 - distance_inside.clamp(0.0, 30.0) / 30.0)
}
pub fn edge_step(pointer: f32, min: f32, max: f32, scale: f32) -> f32 {
    if pointer < (min + max) * 0.5 {
        -auto_scroll_step((pointer - min) / scale) * scale
    } else {
        auto_scroll_step((max - pointer) / scale) * scale
    }
}
pub fn intersects(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}
pub fn axis_range(start: f32, end: f32, origin: f32, pitch: f32, count: usize) -> Range<usize> {
    if end <= origin || end <= start || pitch <= 0.0 {
        return 0..0;
    }
    let start = ((start - origin).max(0.0) / pitch).floor() as usize;
    let end = ((end - origin).max(0.0) / pitch).ceil() as usize;
    start.min(count)..end.min(count)
}
#[derive(Default, Debug)]
pub struct Cells {
    pub positions: Vec<usize>,
    pub candidates: usize,
}
impl Cells {
    pub fn visit(&mut self, position: usize, cell: [f32; 4], r: [f32; 4]) {
        self.candidates += 1;
        if intersects(cell, r) {
            self.positions.push(position);
        }
    }
}
pub fn translated(r: [f32; 4], offset: [f32; 2], scale: f32) -> [f32; 4] {
    [
        offset[0] + r[0] * scale,
        offset[1] + r[1] * scale,
        offset[0] + r[2] * scale,
        offset[1] + r[3] * scale,
    ]
}
/// Distance to an AABB (zero inside). Used only for intersected candidates.
pub fn distance_squared(point: [f32; 2], r: [f32; 4]) -> f32 {
    let x = point[0] - point[0].clamp(r[0], r[2]);
    let y = point[1] - point[1].clamp(r[1], r[3]);
    x * x + y * y
}

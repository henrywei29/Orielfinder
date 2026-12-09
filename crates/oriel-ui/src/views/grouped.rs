//! Cached geometry shared by grouped List and Icons; grouping stays in group::split.
use crate::pane::{group::Group, model::FolderModel, selection::Move};
use crate::views::{marquee::Cells, scroll::contains};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
use std::{collections::HashMap, ops::Range};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Flow {
    List {
        rows: usize,
        cell: [f32; 2],
    },
    Icons {
        columns: usize,
        cell: [f32; 2],
        margin: f32,
        padding: f32,
    },
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Config {
    pub flow: Flow,
    pub width: f32,
    pub header: f32,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cell {
    pub rect: [f32; 4],
    pub group: usize,
    pub row: usize,
    pub col: usize,
}
pub(crate) struct Block {
    pub header: [f32; 4],
    pub start: usize,
    pub len: usize,
    end: f32,
}
#[derive(Default)]
pub(crate) struct Layout {
    signature: Option<(u64, Config)>,
    pub cells: Vec<Cell>,
    pub blocks: Vec<Block>,
    pub extent: f32,
}
impl Layout {
    pub fn enabled(&self) -> bool {
        !self.blocks.is_empty()
    }
    fn axis(&self) -> usize {
        usize::from(matches!(self.signature.unwrap().1.flow, Flow::Icons { .. }))
    }
    pub fn update(&mut self, groups: &[Group], revision: u64, config: Config) {
        if self.signature == Some((revision, config)) {
            return;
        }
        self.signature = Some((revision, config));
        self.cells.clear();
        self.blocks.clear();
        let mut origin = match config.flow {
            Flow::Icons { padding, .. } => padding,
            _ => 0.,
        };
        for (group, g) in groups.iter().enumerate() {
            let start = self.cells.len();
            let (header, end) = match config.flow {
                Flow::List { rows, cell: [w, h] } => {
                    let columns = g.len.div_ceil(rows).max(1);
                    for p in 0..g.len {
                        let (col, row) = (p / rows, p % rows);
                        let (x, y) = (origin + col as f32 * w, config.header + row as f32 * h);
                        self.cells.push(Cell {
                            rect: [x, y, x + w, y + h],
                            group,
                            row,
                            col,
                        });
                    }
                    let end = origin + columns as f32 * w;
                    ([origin, 0., end, config.header], end)
                }
                Flow::Icons {
                    columns,
                    cell: [w, h],
                    margin,
                    padding,
                } => {
                    for p in 0..g.len {
                        let (col, row) = (p % columns, p / columns);
                        let (x, y) = (
                            padding + margin + col as f32 * (w + 2. * margin),
                            origin + config.header + margin + row as f32 * (h + 2. * margin),
                        );
                        self.cells.push(Cell {
                            rect: [x, y, x + w, y + h],
                            group,
                            row,
                            col,
                        });
                    }
                    (
                        [0., origin, config.width, origin + config.header],
                        origin + config.header + g.len.div_ceil(columns) as f32 * (h + 2. * margin),
                    )
                }
            };
            self.blocks.push(Block {
                header,
                start,
                len: g.len,
                end,
            });
            origin = end;
        }
        self.extent = if groups.is_empty() {
            0.
        } else {
            origin
                + match config.flow {
                    Flow::Icons { padding, .. } => padding,
                    _ => 0.,
                }
        };
    }
    pub fn visible(&self, offset: f32, length: f32) -> Range<usize> {
        if !self.enabled() || length <= 0. {
            return 0..0;
        }
        let a = self.axis();
        let first = self.cells.partition_point(|c| c.rect[a + 2] <= offset);
        first
            ..self
                .cells
                .partition_point(|c| c.rect[a] < offset + length)
                .max(first)
    }
    pub fn visible_headers(&self, offset: f32, length: f32) -> Range<usize> {
        if !self.enabled() {
            return 0..0;
        }
        let a = self.axis();
        let first = self.blocks.partition_point(|b| b.header[a + 2] <= offset);
        first
            ..self
                .blocks
                .partition_point(|b| b.header[a] < offset + length)
                .max(first)
    }
    fn block_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.enabled() {
            return None;
        }
        let a = self.axis();
        let p = [x, y][a];
        let i = self.blocks.partition_point(|b| b.end <= p);
        (i < self.blocks.len()).then_some(i)
    }
    pub fn header_at(&self, x: f32, y: f32) -> Option<usize> {
        let i = self.block_at(x, y)?;
        contains(self.blocks[i].header, x, y).then_some(i)
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let i = self.block_at(x, y)?;
        let b = &self.blocks[i];
        let local = match self.signature?.1.flow {
            Flow::List { rows, cell: [w, h] } => {
                if x < b.header[0] || y < b.header[3] {
                    return None;
                }
                let row = ((y - b.header[3]) / h).floor() as usize;
                if row >= rows {
                    return None;
                }
                ((x - b.header[0]) / w).floor() as usize * rows + row
            }
            Flow::Icons {
                columns,
                cell: [w, h],
                margin,
                padding,
            } => {
                if x < padding || y < b.header[3] {
                    return None;
                }
                let col = ((x - padding) / (w + 2. * margin)).floor() as usize;
                if col >= columns {
                    return None;
                }
                ((y - b.header[3]) / (h + 2. * margin)).floor() as usize * columns + col
            }
        };
        let p = b.start + local;
        (local < b.len && contains(self.cells.get(p)?.rect, x, y)).then_some(p)
    }
    pub fn intersected(&self, r: [f32; 4]) -> Cells {
        let mut out = Cells::default();
        if !self.enabled() {
            return out;
        }
        let a = self.axis();
        for p in self.visible(r[a], (r[a + 2] - r[a]).max(0.)) {
            out.visit(p, self.cells[p].rect, r);
        }
        out
    }
    pub fn keep_visible(&self, offset: f32, length: f32, p: usize) -> f32 {
        let Some(c) = self.cells.get(p) else {
            return offset;
        };
        let a = self.axis();
        let r = c.rect;
        let value = if r[a] < offset || r[a + 2] - r[a] > length {
            r[a]
        } else if r[a + 2] > offset + length {
            r[a + 2] - length
        } else {
            offset
        };
        value.clamp(0., (self.extent - length).max(0.))
    }
    pub fn target(&self, current: Option<usize>, movement: Move, page: f32) -> Option<usize> {
        let last = self.cells.len().checked_sub(1)?;
        let i = current.unwrap_or(0).min(last);
        let c = self.cells[i];
        let b = &self.blocks[c.group];
        let config = self.signature?.1;
        Some(match movement {
            Move::Home => 0,
            Move::End => last,
            _ if current.is_none() => 0,
            Move::PageUp | Move::PageDown => {
                let a = self.axis();
                let sign = if movement == Move::PageUp { -1. } else { 1. };
                let at = c.rect[a] + sign * page.max(1.);
                self.cells.partition_point(|c| c.rect[a] < at).min(last)
            }
            Move::Up if matches!(config.flow, Flow::List { .. }) => i.saturating_sub(1),
            Move::Down if matches!(config.flow, Flow::List { .. }) => (i + 1).min(last),
            Move::Left if matches!(config.flow, Flow::Icons { .. }) => i.saturating_sub(1),
            Move::Right if matches!(config.flow, Flow::Icons { .. }) => (i + 1).min(last),
            Move::Left | Move::Up => {
                let stride = match config.flow {
                    Flow::List { rows, .. } => rows,
                    Flow::Icons { columns, .. } => columns,
                };
                if i - b.start >= stride {
                    i - stride
                } else if b.start > 0 {
                    let prev = self.cells[b.start - 1];
                    let pb = &self.blocks[prev.group];
                    let lane = if matches!(config.flow, Flow::List { .. }) {
                        c.row
                    } else {
                        c.col
                    };
                    (pb.start + (pb.len - 1) / stride * stride + lane).min(b.start - 1)
                } else {
                    i
                }
            }
            Move::Right | Move::Down => {
                let stride = match config.flow {
                    Flow::List { rows, .. } => rows,
                    Flow::Icons { columns, .. } => columns,
                };
                if (i - b.start) / stride < (b.len - 1) / stride {
                    (i + stride).min(b.start + b.len - 1)
                } else if b.start + b.len <= last {
                    let next = self.cells[b.start + b.len];
                    let nb = &self.blocks[next.group];
                    let lane = if matches!(config.flow, Flow::List { .. }) {
                        c.row
                    } else {
                        c.col
                    };
                    (nb.start + lane).min(nb.start + nb.len - 1)
                } else {
                    i
                }
            }
        })
    }
}

/// Only visible header text is shaped; all allocations happen on cache misses.
#[derive(Default)]
pub(crate) struct Headers {
    revision: Option<u64>,
    labels: HashMap<usize, TextLayout>,
}
impl Headers {
    pub fn clear(&mut self) {
        self.revision = None;
        self.labels.clear();
    }
    pub fn prepare(
        &mut self,
        l: &Layout,
        m: &FolderModel,
        engine: &TextEngine,
        offset: f32,
        length: f32,
        scale: f32,
    ) -> windows::core::Result<usize> {
        if self.revision != Some(m.text_generation) {
            self.labels.clear();
            self.revision = Some(m.text_generation);
        }
        let mut created = 0;
        for i in l.visible_headers(offset, length) {
            if self.labels.contains_key(&i) {
                continue;
            }
            let g = &m.groups[i];
            let text = format!(
                "{} {}",
                if m.group_collapsed(i) { "›" } else { "⌄" },
                g.header()
            );
            let h = l.blocks[i].header;
            self.labels.insert(
                i,
                engine.layout_sized(
                    &text.encode_utf16().collect::<Vec<_>>(),
                    ((h[2] - h[0]) / scale - 16.).max(1.),
                    16.,
                    TextStyle::Header,
                    false,
                    Some(12.),
                )?,
            );
            created += 1;
        }
        Ok(created)
    }
    pub fn draw(&self, l: &Layout, frame: &Frame<'_>, body: [f32; 4], offset: f32, scale: f32) {
        if !l.enabled() {
            return;
        }
        let palette = crate::theme::palette();
        let a = l.axis();
        let length = body[a + 2] - body[a];
        for i in l.visible_headers(offset, length) {
            let mut h = l.blocks[i].header;
            for j in 0..4 {
                h[j] += body[j % 2] - if j % 2 == a { offset } else { 0. };
                h[j] /= scale;
            }
            frame.fill(h, palette.bg_layer2.rgb);
            if let Some(text) = self.labels.get(&i) {
                let top = if a == 0 { 4. } else { 6. };
                frame.text_layout(
                    text,
                    [h[0] + 8., h[1] + top, h[2] - 8., h[3] - 2.],
                    palette.text_secondary.rgb,
                    1.,
                );
            }
        }
    }
}
#[cfg(test)]
mod tests;

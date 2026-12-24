//! Row-major icon geometry. All values are physical client pixels.
use crate::{
    pane::selection::Move,
    views::{Metrics, ViewMode},
};
use std::ops::Range;

#[derive(Clone, Copy, Debug)]
pub struct IconGeometry {
    pub count: usize,
    pub columns: usize,
    pub cell: [f32; 2],
    pub margin: f32,
    pub padding: f32,
    pub lines: usize,
    pub area: f32,
}
impl IconGeometry {
    pub fn intersected(&self, r: [f32; 4]) -> crate::views::marquee::Cells {
        use crate::views::marquee::{axis_range, Cells};
        let columns = axis_range(
            r[0],
            r[2],
            self.padding + self.margin,
            self.cell[0] + 2.0 * self.margin,
            self.columns,
        );
        let rows = axis_range(
            r[1],
            r[3],
            self.padding + self.margin,
            self.pitch(),
            self.count.div_ceil(self.columns),
        );
        let mut out = Cells::default();
        for row in rows {
            for col in columns.clone() {
                let p = row * self.columns + col;
                if p < self.count {
                    out.visit(p, self.rect(p), r);
                }
            }
        }
        out
    }
    pub fn new(count: usize, width: f32, mode: ViewMode, m: Metrics, dpi: u32) -> Self {
        let scale = dpi.max(96) as f32 / 96.0;
        let (w, h, area, lines) = match mode {
            ViewMode::IconSmall => (140.0, m.row, m.icon_font, 1),
            ViewMode::IconLarge => (110.0, 120.0, 84.0, 2),
            ViewMode::IconExtraLarge => (240.0, 260.0, 204.0, 3),
            _ => (160.0, 52.0, 44.0, 2),
        };
        let margin = (2.0 + m.spacing) * scale;
        let cell = [w * scale, h * scale];
        let padding = 16.0 * scale;
        Self {
            count,
            columns: (((width - 2.0 * padding).max(0.0) / (cell[0] + 2.0 * margin)).floor()
                as usize)
                .max(1),
            cell,
            margin,
            padding,
            lines,
            area: area * scale,
        }
    }
    pub fn pitch(&self) -> f32 {
        self.cell[1] + 2.0 * self.margin
    }
    pub fn extent(&self) -> f32 {
        if self.count == 0 {
            0.0
        } else {
            2.0 * self.padding + self.count.div_ceil(self.columns) as f32 * self.pitch()
        }
    }
    pub fn rect(&self, position: usize) -> [f32; 4] {
        let x = self.padding
            + self.margin
            + (position % self.columns) as f32 * (self.cell[0] + 2.0 * self.margin);
        let y = self.padding + self.margin + (position / self.columns) as f32 * self.pitch();
        [x, y, x + self.cell[0], y + self.cell[1]]
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if x < self.padding || y < self.padding {
            return None;
        }
        let col = ((x - self.padding) / (self.cell[0] + 2.0 * self.margin)).floor() as usize;
        let row = ((y - self.padding) / self.pitch()).floor() as usize;
        if col >= self.columns {
            return None;
        }
        let p = row * self.columns + col;
        let r = self.rect(p);
        (p < self.count && x >= r[0] && x < r[2] && y >= r[1] && y < r[3]).then_some(p)
    }
    /// Includes entire rows intersecting the viewport (including their margins).
    pub fn visible(&self, offset: f32, height: f32) -> Range<usize> {
        if height <= 0.0 || self.count == 0 {
            return 0..0;
        }
        let first = ((offset - self.padding).max(0.0) / self.pitch()).floor() as usize;
        let last = ((offset + height - self.padding).max(0.0) / self.pitch()).ceil() as usize;
        let start = (first * self.columns).min(self.count);
        start..(last * self.columns).min(self.count).max(start)
    }
    pub fn keep_visible(&self, offset: f32, height: f32, position: usize) -> f32 {
        if self.count == 0 {
            return 0.0;
        }
        let r = self.rect(position.min(self.count - 1));
        let value = if r[1] < offset || height < self.cell[1] {
            r[1]
        } else if r[3] > offset + height {
            r[3] - height
        } else {
            offset
        };
        value.clamp(0.0, (self.extent() - height).max(0.0))
    }
    pub fn target(&self, current: Option<usize>, movement: Move, height: f32) -> Option<usize> {
        let last = self.count.checked_sub(1)?;
        let i = current.unwrap_or(0).min(last);
        let page = ((height / self.pitch()).floor() as usize)
            .saturating_sub(1)
            .max(1)
            * self.columns;
        Some(match movement {
            Move::Home => 0,
            Move::End => last,
            _ if current.is_none() => 0,
            Move::Left => i.saturating_sub(1),
            Move::Right => (i + 1).min(last),
            Move::Up => {
                if i >= self.columns {
                    i - self.columns
                } else {
                    i
                }
            }
            Move::Down => {
                if i / self.columns < last / self.columns {
                    (i + self.columns).min(last)
                } else {
                    i
                }
            }
            Move::PageUp => i.saturating_sub(page),
            Move::PageDown => i.saturating_add(page).min(last),
        })
    }
}

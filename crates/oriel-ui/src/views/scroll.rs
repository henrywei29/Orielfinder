use std::ops::Range;
pub fn keep_visible(offset: f32, height: f32, row: f32, index: usize, count: usize) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let top = index.min(count - 1) as f32 * row;
    let value = if top < offset || height < row {
        top
    } else if top + row > offset + height {
        top + row - height
    } else {
        offset
    };
    value.clamp(0.0, (count as f32 * row - height).max(0.0))
}
pub fn visible_range(offset: f32, height: f32, row: f32, count: usize) -> Range<usize> {
    let start = ((offset.max(0.0) / row).floor() as usize).min(count);
    if height <= 0.0 {
        return start..start;
    }
    let end = (((offset.max(0.0) + height) / row).ceil() as usize).min(count);
    start..end.max(start)
}
pub fn wheel_target(target: f32, delta: i16, lines: u32, row: f32, page: f32, maximum: f32) -> f32 {
    let amount = if lines == u32::MAX {
        page
    } else {
        lines as f32 * row
    };
    (target - delta as f32 / 120.0 * amount).clamp(0.0, maximum.max(0.0))
}
#[derive(Default, Debug)]
pub struct Axis {
    pub position: f32,
    pub target: f32,
    from: f32,
    started: f64,
}
impl Axis {
    pub fn shift(&mut self, delta: f32, maximum: f32) {
        self.position += delta;
        self.target += delta;
        self.from += delta;
        self.clamp(maximum);
    }
    pub fn jump(&mut self, value: f32, maximum: f32) {
        self.position = value.clamp(0.0, maximum.max(0.0));
        self.target = self.position;
        self.from = self.position;
        self.started = f64::NEG_INFINITY;
    }
    pub fn retarget(&mut self, target: f32, now_ms: f64) {
        self.from = self.position;
        self.target = target;
        self.started = now_ms;
    }
    pub fn tick(&mut self, now_ms: f64) -> bool {
        let t = ((now_ms - self.started) / 120.0).clamp(0.0, 1.0) as f32;
        self.position = self.from + (self.target - self.from) * (1.0 - (1.0 - t).powi(3));
        let active = t < 1.0 && (self.position - self.target).abs() > 0.05;
        if !active {
            self.position = self.target;
        }
        active
    }
    pub fn clamp(&mut self, maximum: f32) {
        let maximum = maximum.max(0.0);
        self.position = self.position.clamp(0.0, maximum);
        self.target = self.target.clamp(0.0, maximum);
        self.from = self.from.clamp(0.0, maximum);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Bar {
    pub track: [f32; 4],
    pub thumb: [f32; 4],
    pub horizontal: bool,
}
pub fn contains(r: [f32; 4], x: f32, y: f32) -> bool {
    x >= r[0] && x < r[2] && y >= r[1] && y < r[3]
}
impl Bar {
    pub fn new(
        track: [f32; 4],
        horizontal: bool,
        viewport: f32,
        content: f32,
        offset: f32,
        minimum: f32,
    ) -> Self {
        let a = usize::from(!horizontal);
        let length = (track[a + 2] - track[a]).max(0.0);
        let thumb_length = (length * viewport / content.max(1.0))
            .max(minimum)
            .min(length);
        let travel = length - thumb_length;
        let start = track[a] + travel * offset / (content - viewport).max(1.0);
        let mut thumb = track;
        thumb[a] = start;
        thumb[a + 2] = start + thumb_length;
        Self {
            track,
            thumb,
            horizontal,
        }
    }
    pub fn drag_offset(&self, pointer: f32, grab: f32, maximum: f32) -> f32 {
        let a = usize::from(!self.horizontal);
        let travel =
            (self.track[a + 2] - self.track[a] - (self.thumb[a + 2] - self.thumb[a])).max(1.0);
        ((pointer - grab - self.track[a]) / travel * maximum).clamp(0.0, maximum.max(0.0))
    }
}

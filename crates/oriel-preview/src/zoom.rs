const MIN: f32 = 0.001;
const MAX: f32 = 8.0;
const STEP: f32 = 1.25;

pub fn fit_scale(image: [f32; 2], viewport: [f32; 2]) -> f32 {
    if image.iter().any(|&side| !side.is_finite() || side <= 0.0)
        || viewport.iter().any(|side| side.is_nan())
    {
        return 1.0;
    }
    (viewport[0] / image[0])
        .min(viewport[1] / image[1])
        .clamp(0.0, 1.0)
}

pub fn clamp_zoom(scale: f32) -> f32 {
    if scale.is_nan() {
        1.0
    } else {
        scale.clamp(MIN, MAX)
    }
}

pub fn zoom_origin(origin: [f32; 2], anchor: [f32; 2], previous: f32, next: f32) -> [f32; 2] {
    let ratio = clamp_zoom(next) / clamp_zoom(previous);
    std::array::from_fn(|i| anchor[i] + (origin[i] - anchor[i]) * ratio)
}

pub fn zoom_step(scale: f32, up: bool) -> f32 {
    let scale = clamp_zoom(scale);
    clamp_zoom(if up { scale * STEP } else { scale / STEP })
}

pub fn zoom_modifier(setting: u8, ctrl: bool, alt: bool, shift: bool) -> bool {
    [ctrl, alt, shift]
        == match setting {
            0 => [true, false, false],
            1 => [false, true, false],
            2 => [false, false, true],
            _ => return false,
        }
}

/// Image viewer geometry shared by the preview panel and Quick Look (M6.5).
/// Units: `natural` in source pixels (EXIF-oriented), viewport in DIP; scale 1 =
/// one source pixel per DIP ("1:1", spec 08 §5.6). `None` zoom follows the fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    natural: [f32; 2],
    viewport: [f32; 4],
    zoom: Option<f32>,
    /// Source point shown at the viewport centre.
    center: [f32; 2],
}

impl View {
    pub fn new(natural: [u32; 2]) -> Self {
        let natural = natural.map(|side| side.max(1) as f32);
        Self {
            natural,
            viewport: [0.0; 4],
            zoom: None,
            center: [natural[0] / 2.0, natural[1] / 2.0],
        }
    }

    pub fn natural(&self) -> [f32; 2] {
        self.natural
    }

    pub fn viewport(&self) -> [f32; 4] {
        self.viewport
    }

    /// New viewport rectangle; keeps the zoom, re-centres a fitted image.
    pub fn set_viewport(&mut self, viewport: [f32; 4]) {
        if self.viewport != viewport {
            self.viewport = viewport;
            self.clamp();
        }
    }

    fn size(&self) -> [f32; 2] {
        [
            (self.viewport[2] - self.viewport[0]).max(1.0),
            (self.viewport[3] - self.viewport[1]).max(1.0),
        ]
    }

    pub fn fit(&self) -> f32 {
        fit_scale(self.natural, self.size()).max(MIN)
    }

    pub fn fitted(&self) -> bool {
        self.zoom.is_none()
    }

    pub fn scale(&self) -> f32 {
        self.zoom.unwrap_or_else(|| self.fit())
    }

    /// Back to "fit to the area" (also the state after a new image).
    pub fn reset(&mut self) {
        self.zoom = None;
        self.center = [self.natural[0] / 2.0, self.natural[1] / 2.0];
    }

    /// Zoom to `scale` keeping the source point under `anchor` (DIP) in place;
    /// `None` anchors at the viewport centre.
    pub fn zoom_to(&mut self, scale: f32, anchor: Option<[f32; 2]>) {
        let previous = self.scale();
        let next = clamp_zoom(scale);
        let middle = self.middle();
        let anchor = anchor.unwrap_or(middle);
        for i in 0..2 {
            let point = self.center[i] + (anchor[i] - middle[i]) / previous;
            self.center[i] = point - (anchor[i] - middle[i]) / next;
        }
        self.zoom = Some(next);
        self.clamp();
    }

    /// − / + buttons and wheel notches (×1.25 per step, spec 08 §4.1 / §5.6).
    pub fn step(&mut self, up: bool, anchor: Option<[f32; 2]>) {
        self.zoom_to(zoom_step(self.scale(), up), anchor);
    }

    /// Moves the image by `delta` DIP (middle-button drag).
    pub fn pan(&mut self, delta: [f32; 2]) {
        let scale = self.scale();
        for (center, delta) in self.center.iter_mut().zip(delta) {
            *center -= delta / scale;
        }
        if self.zoom.is_none() {
            self.zoom = Some(scale);
        }
        self.clamp();
    }

    fn middle(&self) -> [f32; 2] {
        [
            (self.viewport[0] + self.viewport[2]) / 2.0,
            (self.viewport[1] + self.viewport[3]) / 2.0,
        ]
    }

    /// Centres an image smaller than the viewport; otherwise keeps its edges outside.
    fn clamp(&mut self) {
        let scale = self.scale();
        let size = self.size();
        for ((center, natural), size) in self.center.iter_mut().zip(self.natural).zip(size) {
            let half = size / 2.0 / scale;
            *center = if half * 2.0 >= natural {
                natural / 2.0
            } else {
                center.clamp(half, natural - half)
            };
        }
    }

    /// Destination rectangle of the whole image in DIP.
    pub fn dest(&self) -> [f32; 4] {
        let scale = self.scale();
        let middle = self.middle();
        let left = middle[0] - self.center[0] * scale;
        let top = middle[1] - self.center[1] * scale;
        [
            left,
            top,
            left + self.natural[0] * scale,
            top + self.natural[1] * scale,
        ]
    }

    /// Pan offset of the image centre from the viewport centre (DIP), for diagnostics.
    pub fn offset(&self) -> [f32; 2] {
        let scale = self.scale();
        [
            (self.natural[0] / 2.0 - self.center[0]) * scale,
            (self.natural[1] / 2.0 - self.center[1]) * scale,
        ]
    }

    /// True when a decode of `decoded` pixels is visibly coarser than the screen at the
    /// current zoom and a larger decode exists (bounded by `cap` pixels).
    pub fn wants_more_pixels(&self, decoded: [u32; 2], dpi_scale: f32, cap: u64) -> bool {
        let shown = self.natural[0] * self.scale() * dpi_scale.max(0.5);
        let decoded_w = decoded[0].max(1) as f32;
        let original = self.natural[0] * self.natural[1];
        let full_w = if original as f64 > cap as f64 {
            self.natural[0] * ((cap as f64 / original as f64).sqrt() as f32)
        } else {
            self.natural[0]
        };
        shown > decoded_w * 1.05 && full_w > decoded_w * 1.05
    }
}

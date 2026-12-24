//! Pure opaque-colour picker state and frame coalescing; no HWND or rendering.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hsv {
    pub h: f64,
    pub s: f64,
    pub v: f64,
}
fn finite(n: f64) -> f64 {
    if n.is_finite() {
        n
    } else {
        0.
    }
}
impl Hsv {
    pub fn new(h: f64, s: f64, v: f64) -> Self {
        Self {
            h: finite(h).rem_euclid(360.),
            s: finite(s).clamp(0., 1.),
            v: finite(v).clamp(0., 1.),
        }
    }
    pub fn rgb(self) -> u32 {
        let a = Self::new(self.h, self.s, self.v);
        let c = a.v * a.s;
        let x = c * (1. - ((a.h / 60.).rem_euclid(2.) - 1.).abs());
        let channels = match (a.h / 60.) as u32 {
            0 => [c, x, 0.],
            1 => [x, c, 0.],
            2 => [0., c, x],
            3 => [0., x, c],
            4 => [x, 0., c],
            _ => [c, 0., x],
        };
        channels.into_iter().fold(0, |rgb, n| {
            (rgb << 8) | ((n + a.v - c) * 255.).round() as u32
        })
    }
    pub fn from_rgb(rgb: u32, preserved_hue: f64) -> Self {
        let [r, g, b] = [16, 8, 0].map(|shift| f64::from((rgb >> shift) & 255) / 255.);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let d = max - min;
        let h = if d == 0. {
            preserved_hue
        } else if max == r {
            60. * ((g - b) / d).rem_euclid(6.)
        } else if max == g {
            60. * ((b - r) / d + 2.)
        } else {
            60. * ((r - g) / d + 4.)
        };
        Self::new(h, if max == 0. { 0. } else { d / max }, max)
    }
    pub fn sync_rgb(&mut self, rgb: u32) {
        if rgb != self.rgb() {
            *self = Self::from_rgb(rgb, self.h);
        }
    }
    /// Normalized S/V coordinates. V grows upwards; y=0 is the bright edge.
    pub fn set_box(&mut self, x: f64, y: f64) {
        self.s = finite(x).clamp(0., 1.);
        self.v = 1. - finite(y).clamp(0., 1.);
    }
}
pub fn parse_hex(raw: &str) -> Option<u32> {
    // M9.1 also accepts existing v2 values without the leading hash.
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(&hex[hex.len() - 6..], 16).ok()
}
pub fn format_hex(rgb: u32) -> String {
    format!("#{:06X}", rgb & 16_777_215)
}

/// The first dirty value arms one frame; later values replace it without rearming.
#[derive(Debug)]
pub struct FrameCoalescer<T> {
    pending: Option<T>,
}
impl<T> Default for FrameCoalescer<T> {
    fn default() -> Self {
        Self { pending: None }
    }
}
impl<T> FrameCoalescer<T> {
    pub fn push(&mut self, value: T) -> bool {
        self.pending.replace(value).is_none()
    }
    pub fn take(&mut self) -> Option<T> {
        self.pending.take()
    }
    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn pending(&self) -> Option<&T> {
        self.pending.as_ref()
    }
}

#[cfg(test)]
mod tests;

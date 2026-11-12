//! Physical pixel layout; rounded edges are converted to DIPs only for drawing.
#[derive(Clone, Debug)]
pub struct Columns {
    pub widths: [f32; 4],
    pub starts: [f32; 4],
    pub total: f32,
    pub row_height: f32,
    pub gap: f32,
}
impl Columns {
    pub fn new(viewport: f32, dpi: u32, secondary: [f32; 3]) -> Self {
        Self::with_row(viewport, dpi, secondary, 28.0)
    }
    /// `row_dip` = the density / zoom row height in DIP (03 §15.1).
    pub fn with_row(viewport: f32, dpi: u32, secondary: [f32; 3], row_dip: f32) -> Self {
        let scale = dpi.max(96) as f32 / 96.0;
        let gap = (2.0 * scale).round();
        let mut widths = [0.0; 4];
        for (i, minimum) in [80.0, 50.0, 50.0].into_iter().enumerate() {
            widths[i + 1] = (secondary[i].max(minimum) * scale).round();
        }
        widths[0] =
            (viewport - widths[1..].iter().sum::<f32>() - gap * 3.0).max((140.0 * scale).round());
        let mut starts = [0.0; 4];
        for i in 1..4 {
            starts[i] = starts[i - 1] + widths[i - 1] + gap;
        }
        Self {
            total: starts[3] + widths[3],
            starts,
            widths,
            row_height: (row_dip * scale).round(),
            gap,
        }
    }
    pub fn hit(&self, x: f32) -> Option<usize> {
        (0..4).find(|&i| x >= self.starts[i] && x < self.starts[i] + self.widths[i])
    }
}

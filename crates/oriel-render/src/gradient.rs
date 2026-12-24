//! UI-owned gradient brush cache. A lost/replaced device drops the old brush.
use super::*;

#[derive(Default)]
pub struct LinearGradient {
    brush: Option<ID2D1LinearGradientBrush>,
    // Keep the old context identity alive until replacement; a recreated COM
    // context cannot reuse its address and accidentally reuse an old-device brush.
    device: Option<ID2D1DeviceContext>,
    size: [f32; 2],
    dpi: f32,
    stops: Vec<(f32, Paint)>,
}
impl Frame<'_> {
    /// Stops and geometry are compared without allocation; rebuild only when changed.
    pub fn gradient(
        &self,
        cache: &mut LinearGradient,
        bounds: [f32; 4],
        vertical: bool,
        stops: &[(f32, Paint)],
    ) -> Result<()> {
        let size = [bounds[2] - bounds[0], bounds[3] - bounds[1]];
        let device = self.dc.as_raw() as usize;
        if cache.brush.is_none()
            || cache
                .device
                .as_ref()
                .is_none_or(|dc| dc.as_raw() as usize != device)
            || cache.size != size
            || cache.dpi != self.dpi_scale
            || cache.stops != stops
        {
            let native: Vec<_> = stops
                .iter()
                .map(|(position, p)| {
                    let mut color = rgb(p.rgb);
                    color.a = p.opacity;
                    D2D1_GRADIENT_STOP {
                        position: *position,
                        color,
                    }
                })
                .collect();
            // SAFETY: frame owns its DC; D2D copies the bounded stop array. The
            // brush is retained only on this UI thread and checked against its DC.
            let brush = unsafe {
                let target: ID2D1RenderTarget = self.dc.cast()?;
                let collection = target.CreateGradientStopCollection(
                    &native,
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                )?;
                self.dc.CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES::default(),
                    None,
                    &collection,
                )?
            };
            cache.brush = Some(brush);
            cache.device = Some(self.dc.clone());
            cache.size = size;
            cache.dpi = self.dpi_scale;
            cache.stops.clear();
            cache.stops.extend_from_slice(stops);
        }
        if let Some(brush) = &cache.brush {
            // SAFETY: own DC/brush, synchronous drawing; translation does not
            // invalidate the cached stop collection or allocate a new brush.
            unsafe {
                brush.SetStartPoint(D2D_POINT_2F {
                    x: bounds[0],
                    y: bounds[1],
                });
                brush.SetEndPoint(D2D_POINT_2F {
                    x: if vertical { bounds[0] } else { bounds[2] },
                    y: if vertical { bounds[3] } else { bounds[1] },
                });
                self.dc.FillRectangle(&rect(bounds), brush);
            }
        }
        Ok(())
    }
}

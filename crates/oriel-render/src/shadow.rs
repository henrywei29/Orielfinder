//! GPU-only blur construction. A separate device context leaves the caller's
//! target, transform and clip stack untouched, even inside a clipped overlay.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key([u32; 5]);
impl Key {
    fn new(r: [f32; 4], radius: f32, blur: f32, scale: f32) -> Option<Self> {
        if r.into_iter()
            .chain([radius, blur, scale])
            .any(|v| !v.is_finite())
            || r[2] <= r[0]
            || r[3] <= r[1]
            || blur <= 0.
            || scale <= 0.
        {
            return None;
        }
        Some(Self([
            ((r[2] - r[0]) * scale).round().max(1.) as u32,
            ((r[3] - r[1]) * scale).round().max(1.) as u32,
            (radius.max(0.) * scale * 16.).round() as u32,
            (blur * scale * 16.).round().max(1.) as u32,
            (scale * 96.).round() as u32,
        ]))
    }
}
#[derive(Default)]
pub(super) struct Cache {
    dc: Option<ID2D1DeviceContext>,
    bitmaps: Vec<(Key, ID2D1Bitmap1)>,
    failed: bool,
}
impl Cache {
    pub(super) fn clear(&mut self) {
        self.bitmaps.clear();
    }
}
pub(super) fn draw(
    dc: &ID2D1DeviceContext,
    cache: &RefCell<Cache>,
    scale: f32,
    r: [f32; 4],
    radius: f32,
    blur: f32,
    opacity: f32,
) -> bool {
    if opacity <= 0. {
        return true;
    }
    let Some(key) = Key::new(r, radius, blur, scale) else {
        return true;
    };
    let mut cache = cache.borrow_mut();
    if cache.failed {
        return false;
    }
    let index = if let Some(i) = cache.bitmaps.iter().position(|(k, _)| *k == key) {
        i
    } else {
        let built = (|| -> Result<ID2D1Bitmap1> {
            if cache.dc.is_none() {
                // SAFETY: this UI thread owns both contexts on the same D2D device.
                cache.dc = Some(unsafe {
                    dc.GetDevice()?
                        .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?
                });
            }
            build(cache.dc.as_ref().ok_or_else(Error::from_win32)?, key)
        })();
        let bitmap = match built {
            Ok(bitmap) => bitmap,
            Err(_) => {
                cache.failed = true;
                return false;
            }
        };
        if cache.bitmaps.len() == 16 {
            cache.bitmaps.remove(0);
        }
        cache.bitmaps.push((key, bitmap));
        cache.bitmaps.len() - 1
    };
    let pad = ((key.0[3] as f32 / 16.).ceil()) / scale;
    let destination = rect([
        r[0] - pad,
        r[1] - pad,
        r[0] + key.0[0] as f32 / scale + pad,
        r[1] + key.0[1] as f32 / scale + pad,
    ]);
    // SAFETY: cached bitmap belongs to this device; one draw, no allocation,
    // effect creation or concentric fills on a hit. The caller's transform applies.
    unsafe {
        dc.DrawBitmap(
            &cache.bitmaps[index].1,
            Some(&destination),
            opacity.clamp(0., 1.),
            D2D1_INTERPOLATION_MODE_LINEAR,
            None,
            None,
        );
    }
    true
}
fn build(dc: &ID2D1DeviceContext, key: Key) -> Result<ID2D1Bitmap1> {
    let [w, h, radius, blur, dpi] = key.0;
    let scale = dpi as f32 / 96.;
    let pad_px = (blur as f32 / 16.).ceil() as u32;
    let size = D2D_SIZE_U {
        width: w.saturating_add(pad_px.saturating_mul(2)),
        height: h.saturating_add(pad_px.saturating_mul(2)),
    };
    // Prevent a pathological UI size from allocating an unbounded GPU surface.
    if size.width > 16384 || size.height > 16384 {
        return Err(Error::from(E_INVALIDARG));
    }
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: dpi as f32,
        dpiY: dpi as f32,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        colorContext: std::mem::ManuallyDrop::new(None),
    };
    // SAFETY: private UI-owned context and bitmaps; every BeginDraw is ended;
    // target/transform restored on both success and failure. No caller clips exist here.
    unsafe {
        let previous = dc.GetTarget().ok();
        let mut transform = Default::default();
        dc.GetTransform(&mut transform);
        dc.SetDpi(dpi as f32, dpi as f32);
        dc.SetTransform(&windows::Foundation::Numerics::Matrix3x2::identity());
        let result = (|| {
            let effect = dc.CreateEffect(&CLSID_D2D1Shadow)?;
            effect.SetValue(
                0,
                D2D1_PROPERTY_TYPE_FLOAT,
                &(blur as f32 / 16. / scale / 3.).to_ne_bytes(),
            )?;
            let mask = dc.CreateBitmap(size, None, 0, &props)?;
            let output = dc.CreateBitmap(size, None, 0, &props)?;
            // The shadow consumes mask alpha; this is an opaque white mask,
            // independent of every UI/theme colour.
            let brush = dc.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.,
                    g: 1.,
                    b: 1.,
                    a: 1.,
                },
                None,
            )?;
            let pad = pad_px as f32 / scale;
            dc.SetTarget(&mask);
            dc.BeginDraw();
            dc.Clear(Some(&D2D1_COLOR_F::default()));
            dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect([pad, pad, pad + w as f32 / scale, pad + h as f32 / scale]),
                    radiusX: radius as f32 / 16. / scale,
                    radiusY: radius as f32 / 16. / scale,
                },
                &brush,
            );
            dc.EndDraw(None, None)?;
            dc.SetTarget(&output);
            effect.SetInput(0, &mask, false);
            let image = effect.GetOutput()?;
            dc.BeginDraw();
            dc.Clear(Some(&D2D1_COLOR_F::default()));
            dc.DrawImage(
                &image,
                None,
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
            dc.EndDraw(None, None)?;
            Ok(output)
        })();
        dc.SetTarget(previous.as_ref());
        dc.SetTransform(&transform);
        result
    }
}
pub(super) fn fallback(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    r: [f32; 4],
    radius: f32,
    blur: f32,
    opacity: f32,
) {
    if opacity <= 0. || blur <= 0. {
        return;
    }
    let opacity = opacity.clamp(0., 1.);
    let mut previous = 0.;
    // SAFETY: software first-frame / unsupported-effect fallback uses the borrowed
    // UI-thread brush synchronously, and restores its opacity.
    unsafe {
        brush.SetColor(&rgb(0));
        for step in (0..18).rev() {
            let spread = blur * step as f32 / 18.;
            let cumulative = opacity * (-4.5 * (spread / blur).powi(2)).exp();
            brush.SetOpacity((cumulative - previous) / (1. - previous).max(0.001));
            dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect([r[0] - spread, r[1] - spread, r[2] + spread, r[3] + spread]),
                    radiusX: radius + spread,
                    radiusY: radius + spread,
                },
                brush,
            );
            previous = cumulative;
        }
        brush.SetOpacity(1.);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn warp_blur_pixels_cache_reuse_bounded_size_and_dpi() {
        let gpu = create_device(HMONITOR::default(), true).unwrap();
        // SAFETY: test-owned D2D device, context and offscreen target on one thread.
        unsafe {
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
            let dxgi: IDXGIDevice = gpu.device.cast().unwrap();
            let device = factory.CreateDevice(&dxgi).unwrap();
            let dc = device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .unwrap();
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                dpiX: 96.,
                dpiY: 96.,
                ..Default::default()
            };
            let target = dc
                .CreateBitmap(
                    D2D_SIZE_U {
                        width: 256,
                        height: 192,
                    },
                    None,
                    0,
                    &props,
                )
                .unwrap();
            dc.SetTarget(&target);
            dc.BeginDraw();
            let cache = RefCell::<Cache>::default();
            for i in 0..30 {
                let x = i as f32 * 0.25;
                assert!(draw(
                    &dc,
                    &cache,
                    1.,
                    [20. + x, 20., 80. + x, 60.],
                    8.,
                    20.,
                    0.1 + i as f32 / 100.
                ));
                assert!(!cache.borrow().failed, "real D2D Shadow effect failed");
                assert_eq!(
                    cache.borrow().bitmaps.len(),
                    1,
                    "translation/fade rebuilt the shadow"
                );
            }
            dc.EndDraw(None, None).unwrap();
            let bitmap = cache.borrow().bitmaps[0].1.clone();
            let size = bitmap.GetPixelSize();
            let read = dc
                .CreateBitmap(
                    size,
                    None,
                    0,
                    &D2D1_BITMAP_PROPERTIES1 {
                        bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ
                            | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                        ..props
                    },
                )
                .unwrap();
            read.CopyFromBitmap(None, &bitmap, None).unwrap();
            let mapped = read.Map(D2D1_MAP_OPTIONS_READ).unwrap();
            let alpha = |x: u32, y: u32| *mapped.bits.add((y * mapped.pitch + x * 4 + 3) as usize);
            assert!(alpha(50, 40) > 240, "mask interior not opaque");
            assert!(
                alpha(15, 40) > 0 && alpha(15, 40) < alpha(20, 40),
                "missing graded Gaussian edge"
            );
            read.Unmap().unwrap();
            dc.BeginDraw();
            for w in 61..80 {
                assert!(draw(&dc, &cache, 1., [0., 0., w as f32, 40.], 8., 20., 0.2));
            }
            assert_eq!(cache.borrow().bitmaps.len(), 16);
            assert!(draw(&dc, &cache, 1.5, [20., 20., 80., 60.], 8., 20., 0.2));
            assert_eq!(cache.borrow().bitmaps.last().unwrap().0 .0[4], 144);
            dc.EndDraw(None, None).unwrap();
            cache.borrow_mut().clear();
            assert!(cache.borrow().bitmaps.is_empty());
        }
    }
}

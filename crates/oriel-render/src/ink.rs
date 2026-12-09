//! Annotation ink (M6.8): the same marks drawn on screen (UI thread, `Frame::ink`) and
//! burned into CPU pixels (any thread, `burn`) for mosaic previews, raster export and
//! "copy image". Coordinates use page-width units: x ∈ [0, 1], y ∈ [0, height / width];
//! widths, radii and text sizes are page-width fractions too, so one uniform scale maps
//! a page to pixels and strokes never distort.
use super::*;
use std::sync::OnceLock;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

const FONT: PCWSTR = w!("Microsoft YaHei");

#[derive(Clone, Debug, PartialEq)]
pub enum InkShape {
    Rect([f32; 4]),
    /// Round-capped polyline of `radius` (discs at every point plus capsules).
    Brush {
        points: Vec<[f32; 2]>,
        radius: f32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum InkMark {
    /// Round caps / joins; one point = a dot of `width` diameter.
    Line {
        points: Vec<[f32; 2]>,
        width: f32,
        color: u32,
        alpha: f32,
        closed: bool,
    },
    /// Microsoft YaHei, top-left aligned at `origin`.
    Text {
        origin: [f32; 2],
        text: String,
        size: f32,
        color: u32,
        alpha: f32,
    },
    Redact(InkShape, u32),
    /// Pixelated in `burn`; on screen the black fill stands in until a burned
    /// composite exists (legacy fallback).
    Mosaic(InkShape, u32),
}

/// Device resources of one mark list on one device context (geometries and layouts),
/// kept parallel to the marks so a 500-mark page does not rebuild them every frame.
#[derive(Default)]
pub struct InkCache {
    entries: Vec<Option<Entry>>,
    stroke: Option<ID2D1StrokeStyle>,
}

enum Entry {
    Geometry(ID2D1PathGeometry),
    Layout(IDWriteTextLayout),
}

impl InkCache {
    /// Keeps the first `len` entries (marks are only appended / removed at the end).
    pub fn truncate(&mut self, len: usize) {
        self.entries.truncate(len);
    }
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

fn point([x, y]: [f32; 2]) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

fn round_stroke(factory: &ID2D1Factory) -> Result<ID2D1StrokeStyle> {
    // SAFETY: plain value properties; the style is a device-independent factory resource.
    unsafe {
        factory.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            },
            None,
        )
    }
}

fn polyline(
    factory: &ID2D1Factory,
    points: &[[f32; 2]],
    closed: bool,
) -> Result<ID2D1PathGeometry> {
    // SAFETY: the sink is opened, filled and closed synchronously on this thread.
    unsafe {
        let geometry = factory.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        if let Some((first, rest)) = points.split_first() {
            sink.BeginFigure(point(*first), D2D1_FIGURE_BEGIN_HOLLOW);
            let rest: Vec<_> = rest.iter().copied().map(point).collect();
            if rest.is_empty() {
                // Zero-length segment: round caps still paint the dot.
                sink.AddLine(point(*first));
            } else {
                sink.AddLines(&rest);
            }
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
        }
        sink.Close()?;
        Ok(geometry)
    }
}

fn text_layout(write: &IDWriteFactory, text: &str, size: f32) -> Result<IDWriteTextLayout> {
    let units: Vec<u16> = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .encode_utf16()
        .collect();
    // SAFETY: shared DirectWrite factory; the buffers outlive the synchronous calls.
    unsafe {
        let format = write.CreateTextFormat(
            FONT,
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size.max(0.01),
            w!("zh-CN"),
        )?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        write.CreateTextLayout(&units, &format, f32::MAX / 4.0, f32::MAX / 4.0)
    }
}

fn shared_write() -> Result<IDWriteFactory> {
    // SAFETY: the shared factory is free-threaded and process-wide.
    unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
}

fn rgba(color: u32, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        a: alpha.clamp(0.0, 1.0),
        ..rgb(color)
    }
}

/// Draws marks on any render target already inside BeginDraw, with `transform`
/// mapping page-width units to the target's coordinates.
fn draw_marks(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    marks: &[InkMark],
    skip: usize,
    cache: &mut InkCache,
    placeholder_mosaic: bool,
) -> Result<()> {
    // SAFETY: target, brush and cached resources belong to this thread's drawing.
    unsafe {
        let factory = target.GetFactory()?;
        if cache.stroke.is_none() {
            cache.stroke = Some(round_stroke(&factory)?);
        }
        let stroke = cache.stroke.clone();
        let write = shared_write()?;
        if cache.entries.len() < marks.len() {
            cache.entries.resize_with(marks.len(), || None);
        }
        for (mark, slot) in marks.iter().zip(cache.entries.iter_mut()).skip(skip) {
            match mark {
                InkMark::Line {
                    points,
                    width,
                    color,
                    alpha,
                    closed,
                } => {
                    if slot.is_none() {
                        *slot = Some(Entry::Geometry(polyline(&factory, points, *closed)?));
                    }
                    if let Some(Entry::Geometry(geometry)) = slot {
                        brush.SetColor(&rgba(*color, *alpha));
                        target.DrawGeometry(&*geometry, brush, *width, stroke.as_ref());
                    }
                }
                InkMark::Text {
                    origin,
                    text,
                    size,
                    color,
                    alpha,
                } => {
                    if slot.is_none() {
                        *slot = Some(Entry::Layout(text_layout(&write, text, *size)?));
                    }
                    if let Some(Entry::Layout(layout)) = slot {
                        brush.SetColor(&rgba(*color, *alpha));
                        target.DrawTextLayout(
                            point(*origin),
                            &*layout,
                            brush,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                }
                InkMark::Redact(shape, color) | InkMark::Mosaic(shape, color) => {
                    if matches!(mark, InkMark::Mosaic(..)) && !placeholder_mosaic {
                        continue;
                    }
                    brush.SetColor(&rgb(*color));
                    match shape {
                        InkShape::Rect(r) => target.FillRectangle(&rect(*r), brush),
                        InkShape::Brush { points, radius } => {
                            if slot.is_none() {
                                *slot = Some(Entry::Geometry(polyline(&factory, points, false)?));
                            }
                            if let Some(Entry::Geometry(geometry)) = slot {
                                target.DrawGeometry(
                                    &*geometry,
                                    brush,
                                    radius * 2.0,
                                    stroke.as_ref(),
                                );
                            }
                        }
                    }
                }
            }
        }
        brush.SetColor(&rgb(0));
    }
    Ok(())
}

impl Frame<'_> {
    /// Draws `marks` (page-width units) onto the page whose unrotated top-left corner
    /// is `origin` (DIP) and whose width is `scale` DIP, turned `turns` clockwise
    /// quarter turns around `centre` (the rotated page's centre). Clipped by the
    /// caller. Marks before `skip` are not drawn (they are in a burned composite);
    /// `cache` stays aligned with the whole slice. `placeholder_mosaic` paints mosaics
    /// as black fills.
    #[allow(clippy::too_many_arguments)]
    pub fn ink(
        &self,
        origin: [f32; 2],
        scale: f32,
        rotation: Option<(u8, [f32; 2])>,
        marks: &[InkMark],
        skip: usize,
        cache: &mut InkCache,
        placeholder_mosaic: bool,
    ) {
        use windows::Foundation::Numerics::Matrix3x2;
        let mut previous = Matrix3x2::default();
        let page = Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: origin[0],
            M32: origin[1],
        };
        let turn = rotation.map(|(turns, [x, y])| {
            let (a, b) = match turns % 4 {
                0 => (1.0, 0.0),
                1 => (0.0, 1.0),
                2 => (-1.0, 0.0),
                _ => (0.0, -1.0),
            };
            Matrix3x2 {
                M11: a,
                M12: b,
                M21: -b,
                M22: a,
                M31: x - a * x + b * y,
                M32: y - b * x - a * y,
            }
        });
        // SAFETY: UI-thread frame; the transform is restored before returning.
        unsafe {
            self.dc.GetTransform(&mut previous);
            let local = turn.map_or(page, |turn| mul(&page, &turn));
            self.dc.SetTransform(&mul(&local, &previous));
            if let Ok(target) = self.dc.cast::<ID2D1RenderTarget>() {
                let _ = draw_marks(&target, self.brush, marks, skip, cache, placeholder_mosaic);
            }
            self.dc.SetTransform(&previous);
        }
    }

    /// Strokes a 24 × 24 SVG icon path (M L H V A Z, absolute / relative) into `r`.
    pub fn icon(&self, path: &str, r: [f32; 4], color: u32, width: f32) {
        use windows::Foundation::Numerics::Matrix3x2;
        let Some(commands) = parse_icon(path) else {
            return;
        };
        let side = (r[2] - r[0]).min(r[3] - r[1]);
        let scale = side / 24.0;
        let x = (r[0] + r[2] - side) * 0.5;
        let y = (r[1] + r[3] - side) * 0.5;
        let mut previous = Matrix3x2::default();
        // SAFETY: UI-thread frame; geometry is built and drawn synchronously, the
        // transform restored afterwards.
        unsafe {
            let Ok(factory) = self.dc.GetFactory() else {
                return;
            };
            let Ok(geometry) = icon_geometry(&factory, &commands) else {
                return;
            };
            let Ok(stroke) = round_stroke(&factory) else {
                return;
            };
            self.dc.GetTransform(&mut previous);
            let local = Matrix3x2 {
                M11: scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: x,
                M32: y,
            };
            let combined = mul(&local, &previous);
            self.dc.SetTransform(&combined);
            self.brush.SetColor(&rgb(color));
            self.dc
                .DrawGeometry(&geometry, self.brush, width / scale, &stroke);
            self.dc.SetTransform(&previous);
        }
    }

    /// Filled circle (colour swatches).
    pub fn disc(&self, centre: [f32; 2], radius: f32, color: u32) {
        // SAFETY: borrowed UI-thread brush and context.
        unsafe {
            self.brush.SetColor(&rgb(color));
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: point(centre),
                    radiusX: radius,
                    radiusY: radius,
                },
                self.brush,
            );
        }
    }

    /// Circle outline (selected swatch ring).
    pub fn ring(&self, centre: [f32; 2], radius: f32, width: f32, color: u32) {
        // SAFETY: borrowed UI-thread brush and context.
        unsafe {
            self.brush.SetColor(&rgb(color));
            self.dc.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: point(centre),
                    radiusX: radius,
                    radiusY: radius,
                },
                self.brush,
                width,
                None::<&ID2D1StrokeStyle>,
            );
        }
    }
}

/// Row-vector 3 × 2 product (`l` applied first, then `r`), the D2D convention.
pub(crate) fn mul(
    l: &windows::Foundation::Numerics::Matrix3x2,
    r: &windows::Foundation::Numerics::Matrix3x2,
) -> windows::Foundation::Numerics::Matrix3x2 {
    windows::Foundation::Numerics::Matrix3x2 {
        M11: l.M11 * r.M11 + l.M12 * r.M21,
        M12: l.M11 * r.M12 + l.M12 * r.M22,
        M21: l.M21 * r.M11 + l.M22 * r.M21,
        M22: l.M21 * r.M12 + l.M22 * r.M22,
        M31: l.M31 * r.M11 + l.M32 * r.M21 + r.M31,
        M32: l.M31 * r.M12 + l.M32 * r.M22 + r.M32,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IconCommand {
    Move([f32; 2]),
    Line([f32; 2]),
    /// End point, radii, x-axis rotation (degrees), large arc, sweep (clockwise).
    Arc([f32; 2], [f32; 2], f32, bool, bool),
    /// Control 1, control 2, end.
    Cubic([f32; 2], [f32; 2], [f32; 2]),
    Close,
}

/// Parses the small SVG path subset used by the tool icons into absolute commands.
pub fn parse_icon(path: &str) -> Option<Vec<IconCommand>> {
    let bytes = path.as_bytes();
    let mut i = 0;
    let number = |i: &mut usize| -> Option<f32> {
        while *i < bytes.len() && (bytes[*i] == b' ' || bytes[*i] == b',') {
            *i += 1;
        }
        let start = *i;
        if *i < bytes.len() && (bytes[*i] == b'-' || bytes[*i] == b'+') {
            *i += 1;
        }
        let mut dot = false;
        while *i < bytes.len() && (bytes[*i].is_ascii_digit() || (bytes[*i] == b'.' && !dot)) {
            dot |= bytes[*i] == b'.';
            *i += 1;
        }
        path.get(start..*i)?.parse().ok()
    };
    let flag = |i: &mut usize| -> Option<bool> {
        while *i < bytes.len() && (bytes[*i] == b' ' || bytes[*i] == b',') {
            *i += 1;
        }
        let value = match bytes.get(*i)? {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        *i += 1;
        Some(value)
    };
    let mut out = Vec::new();
    let mut current = [0.0f32; 2];
    let mut start = [0.0f32; 2];
    let mut command = b'M';
    loop {
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i].is_ascii_alphabetic() {
            command = bytes[i];
            i += 1;
            if command.eq_ignore_ascii_case(&b'z') {
                out.push(IconCommand::Close);
                current = start;
                continue;
            }
        } else if command.eq_ignore_ascii_case(&b'z') {
            return None;
        }
        let relative = command.is_ascii_lowercase();
        let base = if relative { current } else { [0.0, 0.0] };
        match command.to_ascii_uppercase() {
            b'M' | b'L' => {
                let p = [number(&mut i)? + base[0], number(&mut i)? + base[1]];
                if command.eq_ignore_ascii_case(&b'm') {
                    out.push(IconCommand::Move(p));
                    start = p;
                    // Implicit repeats after a move are line-tos.
                    command = if relative { b'l' } else { b'L' };
                } else {
                    out.push(IconCommand::Line(p));
                }
                current = p;
            }
            b'H' => {
                current[0] = number(&mut i)? + base[0];
                out.push(IconCommand::Line(current));
            }
            b'V' => {
                current[1] = number(&mut i)? + base[1];
                out.push(IconCommand::Line(current));
            }
            b'C' => {
                let a = [number(&mut i)? + base[0], number(&mut i)? + base[1]];
                let b = [number(&mut i)? + base[0], number(&mut i)? + base[1]];
                let p = [number(&mut i)? + base[0], number(&mut i)? + base[1]];
                out.push(IconCommand::Cubic(a, b, p));
                current = p;
            }
            b'A' => {
                let radii = [number(&mut i)?, number(&mut i)?];
                let rotation = number(&mut i)?;
                let large = flag(&mut i)?;
                let sweep = flag(&mut i)?;
                let p = [number(&mut i)? + base[0], number(&mut i)? + base[1]];
                out.push(IconCommand::Arc(p, radii, rotation, large, sweep));
                current = p;
            }
            _ => return None,
        }
    }
    Some(out)
}

fn icon_geometry(factory: &ID2D1Factory, commands: &[IconCommand]) -> Result<ID2D1PathGeometry> {
    // SAFETY: the sink is opened, filled and closed synchronously on this thread.
    unsafe {
        let geometry = factory.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        let mut open = false;
        for command in commands {
            match *command {
                IconCommand::Move(p) => {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    sink.BeginFigure(point(p), D2D1_FIGURE_BEGIN_HOLLOW);
                    open = true;
                }
                IconCommand::Line(p) if open => sink.AddLine(point(p)),
                IconCommand::Arc(p, [rx, ry], rotation, large, sweep) if open => {
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: point(p),
                        size: D2D_SIZE_F {
                            width: rx,
                            height: ry,
                        },
                        rotationAngle: rotation,
                        sweepDirection: if sweep {
                            D2D1_SWEEP_DIRECTION_CLOCKWISE
                        } else {
                            D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                        },
                        arcSize: if large {
                            D2D1_ARC_SIZE_LARGE
                        } else {
                            D2D1_ARC_SIZE_SMALL
                        },
                    })
                }
                IconCommand::Cubic(a, b, p) if open => sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: point(a),
                    point2: point(b),
                    point3: point(p),
                }),
                IconCommand::Close if open => {
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    open = false;
                }
                _ => {}
            }
        }
        if open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close()?;
        Ok(geometry)
    }
}

struct Com(bool);

impl Com {
    fn init() -> Self {
        // SAFETY: balanced below; an apartment of another kind is kept (no uninit).
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() })
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

fn wic() -> Result<IWICImagingFactory> {
    // SAFETY: COM is initialised on this thread by the caller's guard.
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn d2d_factory() -> Result<ID2D1Factory> {
    static MULTI: OnceLock<Option<ID2D1Factory1Holder>> = OnceLock::new();
    let holder = MULTI.get_or_init(|| {
        // SAFETY: a multithreaded factory may be used from every burn worker.
        unsafe { D2D1CreateFactory::<ID2D1Factory1>(D2D1_FACTORY_TYPE_MULTI_THREADED, None) }
            .ok()
            .map(ID2D1Factory1Holder)
    });
    holder
        .as_ref()
        .map(|h| h.0.clone().into())
        .ok_or_else(|| Error::from(E_FAIL))
}

/// The multithreaded factory is free-threaded by contract.
struct ID2D1Factory1Holder(ID2D1Factory1);
// SAFETY: D2D1_FACTORY_TYPE_MULTI_THREADED factories serialise access internally.
unsafe impl Send for ID2D1Factory1Holder {}
// SAFETY: as above.
unsafe impl Sync for ID2D1Factory1Holder {}

const PREVIEW_MAX_SIDE: u32 = 1600;

fn preview_size(size: [u32; 2]) -> [u32; 2] {
    let side = size[0].max(size[1]);
    size.map(|n| {
        (u64::from(n) * u64::from(side.min(PREVIEW_MAX_SIDE)) / u64::from(side.max(1))).max(1)
            as u32
    })
}

fn mosaic_block(width: u32) -> u32 {
    (f64::from(width) * 0.012).ceil().max(8.0) as u32
}

fn preview_block([w, h]: [u32; 2]) -> u32 {
    let side = f64::from(w.max(h));
    let reference_width = (f64::from(w) * f64::from(PREVIEW_MAX_SIDE) / side)
        .floor()
        .max(1.0) as u32;
    (f64::from(mosaic_block(reference_width)) * side / f64::from(PREVIEW_MAX_SIDE))
        .round()
        .max(1.0) as u32
}

/// Builds the interactive mosaic composite. Marks are already in page-width units.
/// The capped bitmap and its block grid are scaled to the page during drawing.
pub fn burn_preview(
    pixels: &[u8],
    size: [u32; 2],
    stride: u32,
    marks: &[InkMark],
) -> Result<(Vec<u8>, [u32; 2])> {
    let [w, h] = size;
    let invalid = || Error::from(E_INVALIDARG);
    let row = w.checked_mul(4).ok_or_else(invalid)?;
    let len = stride.checked_mul(h).ok_or_else(invalid)? as usize;
    if size.contains(&0) || row > stride || pixels.len() < len {
        return Err(invalid());
    }
    let pixels = &pixels[..len];
    let bound = preview_size(size);
    let mut packed = if size == bound {
        let mut packed = Vec::with_capacity(row as usize * h as usize);
        for source in pixels.chunks_exact(stride as usize) {
            packed.extend_from_slice(&source[..row as usize]);
        }
        packed
    } else {
        let _com = Com::init();
        let wic = wic()?;
        let pitch = bound[0] * 4;
        let mut scaled = vec![0; (pitch * bound[1]) as usize];
        // SAFETY: the local WIC source copies the validated pixels. The scaler
        // and its packed output buffer are used on this thread and dropped here.
        unsafe {
            let source =
                wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppPBGRA, stride, pixels)?;
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&source, bound[0], bound[1], WICBitmapInterpolationModeFant)?;
            scaler.CopyPixels(std::ptr::null(), pitch, &mut scaled)?;
        }
        scaled
    };
    burn_with_block(&mut packed, bound, marks, preview_block(bound))?;
    Ok((packed, bound))
}

/// Burns `marks` (page-width units) into premultiplied BGRA `pixels` (`size`, stride
/// `width × 4`) in order: vectors and redactions with D2D on a WIC bitmap, mosaics as
/// block averages of the pixels so far (legacy: whole block averaged, written inside
/// the shape only). Redactions are aliased so no partially covered pixel survives.
pub fn burn(pixels: &mut [u8], size: [u32; 2], marks: &[InkMark]) -> Result<()> {
    burn_with_block(pixels, size, marks, mosaic_block(size[0]))
}

fn burn_with_block(pixels: &mut [u8], size: [u32; 2], marks: &[InkMark], block: u32) -> Result<()> {
    let [w, h] = size;
    let stride = w * 4;
    if pixels.len() != (stride * h) as usize || marks.is_empty() {
        return if marks.is_empty() {
            Ok(())
        } else {
            Err(Error::from(E_INVALIDARG))
        };
    }
    let _com = Com::init();
    let scale = w as f32;
    let wic = wic()?;
    let factory = d2d_factory()?;
    // SAFETY: the WIC bitmap owns a copy of the pixels; every lock and the render
    // target live inside this function on this thread.
    unsafe {
        let bitmap =
            wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppPBGRA, stride, pixels)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let target = factory.CreateWicBitmapRenderTarget(&bitmap, &props)?;
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let brush = target.CreateSolidColorBrush(&rgb(0), None)?;
        let transform = windows::Foundation::Numerics::Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: 0.0,
            M32: 0.0,
        };
        let mut cache = InkCache::default();
        let mut start = 0;
        while start < marks.len() {
            let end = marks[start..]
                .iter()
                .position(|m| matches!(m, InkMark::Mosaic(..)))
                .map_or(marks.len(), |offset| start + offset);
            if end > start {
                target.BeginDraw();
                target.SetTransform(&transform);
                for mark in &marks[start..end] {
                    let aliased = matches!(mark, InkMark::Redact(..));
                    target.SetAntialiasMode(if aliased {
                        D2D1_ANTIALIAS_MODE_ALIASED
                    } else {
                        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE
                    });
                    cache.clear();
                    draw_marks(
                        &target,
                        &brush,
                        std::slice::from_ref(mark),
                        0,
                        &mut cache,
                        false,
                    )?;
                }
                target.EndDraw(None, None)?;
            }
            if let Some(InkMark::Mosaic(shape, _)) = marks.get(end) {
                let mask = shape_mask(&wic, &factory, size, shape, scale)?;
                if let Some((mask, bounds)) = mask {
                    let lock = bitmap.Lock(
                        &WICRect {
                            X: 0,
                            Y: 0,
                            Width: w as i32,
                            Height: h as i32,
                        },
                        (WICBitmapLockRead.0 | WICBitmapLockWrite.0) as u32,
                    )?;
                    let mut len = 0;
                    let mut data = std::ptr::null_mut();
                    lock.GetDataPointer(&mut len, &mut data)?;
                    let buffer = std::slice::from_raw_parts_mut(data, len as usize);
                    pixelate(buffer, size, stride as usize, block, &mask, bounds);
                    drop(lock);
                }
            }
            start = end + 1;
        }
        let lock = bitmap.Lock(
            &WICRect {
                X: 0,
                Y: 0,
                Width: w as i32,
                Height: h as i32,
            },
            WICBitmapLockRead.0 as u32,
        )?;
        let lock_stride = lock.GetStride()?;
        let mut len = 0;
        let mut data = std::ptr::null_mut();
        lock.GetDataPointer(&mut len, &mut data)?;
        let source = std::slice::from_raw_parts(data, len as usize);
        for row in 0..h as usize {
            let from = row * lock_stride as usize;
            let to = row * stride as usize;
            pixels[to..to + stride as usize].copy_from_slice(&source[from..from + stride as usize]);
        }
    }
    Ok(())
}

/// Binary coverage of a mask shape over its pixel bounds `[x0, y0, x1, y1)`.
unsafe fn shape_mask(
    wic: &IWICImagingFactory,
    factory: &ID2D1Factory,
    size: [u32; 2],
    shape: &InkShape,
    scale: f32,
) -> Result<Option<(Vec<bool>, [u32; 4])>> {
    let clamp = |v: f32, max: u32| (v.max(0.0) as u32).min(max);
    let (lo, hi, pad) = match shape {
        InkShape::Rect([l, t, r, b]) => {
            // Select exactly the pixels whose centres are inside the rectangle.
            let first = |v: f32, side| clamp((v * scale - 0.5).ceil(), side);
            let end = |v: f32, side| clamp((v * scale - 0.5).floor() + 1.0, side);
            let [x0, y0] = [first(*l, size[0]), first(*t, size[1])];
            let [x1, y1] = [end(*r, size[0]), end(*b, size[1])];
            return Ok((x1 > x0 && y1 > y0).then(|| {
                let len = (x1 - x0) as usize * (y1 - y0) as usize;
                (vec![true; len], [x0, y0, x1, y1])
            }));
        }
        InkShape::Brush { points, radius } => {
            let lo = points
                .iter()
                .fold([f32::MAX; 2], |a, p| [a[0].min(p[0]), a[1].min(p[1])]);
            let hi = points
                .iter()
                .fold([f32::MIN; 2], |a, p| [a[0].max(p[0]), a[1].max(p[1])]);
            (lo, hi, *radius)
        }
    };
    let x0 = clamp(((lo[0] - pad) * scale).floor(), size[0]);
    let y0 = clamp(((lo[1] - pad) * scale).floor(), size[1]);
    let x1 = clamp(((hi[0] + pad) * scale).ceil() + 1.0, size[0]);
    let y1 = clamp(((hi[1] + pad) * scale).ceil() + 1.0, size[1]);
    if x1 <= x0 || y1 <= y0 {
        return Ok(None);
    }
    let [mw, mh] = [x1 - x0, y1 - y0];
    // SAFETY: a private WIC bitmap and render target, released before returning.
    unsafe {
        let bitmap = wic.CreateBitmap(
            mw,
            mh,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapCacheOnDemand,
        )?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let target = factory.CreateWicBitmapRenderTarget(&bitmap, &props)?;
        let brush = target.CreateSolidColorBrush(
            &D2D1_COLOR_F {
                r: 1.,
                g: 1.,
                b: 1.,
                a: 1.,
            },
            None,
        )?;
        target.BeginDraw();
        target.Clear(Some(&D2D1_COLOR_F::default()));
        target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        target.SetTransform(&windows::Foundation::Numerics::Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: -(x0 as f32),
            M32: -(y0 as f32),
        });
        let mut cache = InkCache::default();
        draw_marks(
            &target,
            &brush,
            &[InkMark::Redact(shape.clone(), u32::MAX)],
            0,
            &mut cache,
            false,
        )?;
        target.EndDraw(None, None)?;
        let lock = bitmap.Lock(
            &WICRect {
                X: 0,
                Y: 0,
                Width: mw as i32,
                Height: mh as i32,
            },
            WICBitmapLockRead.0 as u32,
        )?;
        let stride = lock.GetStride()?;
        let mut len = 0;
        let mut data = std::ptr::null_mut();
        lock.GetDataPointer(&mut len, &mut data)?;
        let source = std::slice::from_raw_parts(data, len as usize);
        let mask = (0..mh as usize)
            .flat_map(|y| (0..mw as usize).map(move |x| (x, y)))
            .map(|(x, y)| source[y * stride as usize + x * 4 + 3] > 0)
            .collect();
        Ok(Some((mask, [x0, y0, x1, y1])))
    }
}

/// Legacy mosaic: grid aligned to the bitmap origin; each block intersecting the
/// mask bounds is averaged over the whole block and written where the mask is set.
pub fn pixelate(
    pixels: &mut [u8],
    size: [u32; 2],
    stride: usize,
    block: u32,
    mask: &[bool],
    [x0, y0, x1, y1]: [u32; 4],
) {
    let block = block.max(1);
    let mw = (x1 - x0) as usize;
    let mut by = y0 / block * block;
    while by < y1 {
        let bottom = (by + block).min(size[1]);
        let mut bx = x0 / block * block;
        while bx < x1 {
            let right = (bx + block).min(size[0]);
            let mut sum = [0u64; 4];
            for y in by..bottom {
                let row = y as usize * stride;
                let pixels = &pixels[row + bx as usize * 4..row + right as usize * 4];
                for &[b, g, r, a] in pixels.as_chunks::<4>().0 {
                    sum[0] += u64::from(b);
                    sum[1] += u64::from(g);
                    sum[2] += u64::from(r);
                    sum[3] += u64::from(a);
                }
            }
            let count = u64::from((right - bx) * (bottom - by)).max(1);
            let average = sum.map(|v| (v / count) as u8);
            let left = bx.max(x0) as usize;
            let end = right.min(x1) as usize;
            for y in by.max(y0)..bottom.min(y1) {
                let row = y as usize * stride;
                let mask_row = (y - y0) as usize * mw;
                let mask = &mask[mask_row + left - x0 as usize..mask_row + end - x0 as usize];
                let pixels = &mut pixels[row + left * 4..row + end * 4];
                for (pixel, &inside) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(mask) {
                    if inside {
                        *pixel = average;
                    }
                }
            }
            bx += block;
        }
        by += block;
    }
}

/// Turns `size` BGRA pixels `turns` clockwise quarter turns.
pub fn rotate_quarter(pixels: &[u8], size: [u32; 2], turns: u8) -> (Vec<u8>, [u32; 2]) {
    let [w, h] = size.map(|v| v as usize);
    let turns = turns % 4;
    if turns == 0 {
        return (pixels.to_vec(), size);
    }
    let (ow, oh) = if turns % 2 == 1 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; pixels.len()];
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = match turns {
                1 => (h - 1 - y, x),
                2 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x),
            };
            let from = (y * w + x) * 4;
            let to = (ny * ow + nx) * 4;
            out[to..to + 4].copy_from_slice(&pixels[from..from + 4]);
        }
    }
    (out, [ow as u32, oh as u32])
}

/// Premultiplied → straight alpha in place (PNG / PDF image input).
pub fn unpremultiply(pixels: &mut [u8]) {
    for p in pixels.as_chunks_mut::<4>().0 {
        let a = u16::from(p[3]);
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = ((u16::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OutlineOp {
    Move([f32; 2]),
    Line([f32; 2]),
    Cubic([f32; 2], [f32; 2], [f32; 2]),
    Close,
}

/// Microsoft YaHei glyph outlines of one line of `text` at em `size`, top-left at
/// `origin` (same units as the inputs). YaHei is a TTC that a PDF writer cannot
/// embed cheaply, so vector exports carry the glyphs as filled paths (legacy did the
/// same with GDI+). Any thread; GDI objects are created and freed here.
pub fn text_outline(text: &str, origin: [f32; 2], size: f32) -> Result<Vec<OutlineOp>> {
    const EM: i32 = 2048;
    let units: Vec<u16> = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .encode_utf16()
        .collect();
    if units.is_empty() {
        return Ok(Vec::new());
    }
    // SAFETY: a private memory DC and font, selected out and deleted before return;
    // GetPath buffers are sized from the first call.
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err(Error::from_win32());
        }
        let font = CreateFontW(
            -EM,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_TT_ONLY_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            ANTIALIASED_QUALITY.0 as u32,
            DEFAULT_PITCH.0 as u32,
            FONT,
        );
        let old = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT);
        SetTextAlign(dc, TA_TOP | TA_LEFT);
        let traced = BeginPath(dc).as_bool()
            && TextOutW(dc, 0, 0, &units).as_bool()
            && EndPath(dc).as_bool();
        let mut ops = Vec::new();
        if traced {
            let count = GetPath(dc, None, None, 0);
            if count > 0 {
                let mut points = vec![POINT::default(); count as usize];
                let mut kinds = vec![0u8; count as usize];
                let got = GetPath(
                    dc,
                    Some(points.as_mut_ptr()),
                    Some(kinds.as_mut_ptr()),
                    count,
                );
                let k = size / EM as f32;
                let map = |p: POINT| [origin[0] + p.x as f32 * k, origin[1] + p.y as f32 * k];
                let mut i = 0;
                while i < got.max(0) as usize {
                    let kind = u32::from(kinds[i]);
                    let close = kind & PT_CLOSEFIGURE != 0;
                    match kind & !PT_CLOSEFIGURE {
                        PT_MOVETO => ops.push(OutlineOp::Move(map(points[i]))),
                        PT_LINETO => ops.push(OutlineOp::Line(map(points[i]))),
                        PT_BEZIERTO if i + 2 < got as usize => {
                            ops.push(OutlineOp::Cubic(
                                map(points[i]),
                                map(points[i + 1]),
                                map(points[i + 2]),
                            ));
                            i += 2;
                            if u32::from(kinds[i]) & PT_CLOSEFIGURE != 0 {
                                ops.push(OutlineOp::Close);
                            }
                            i += 1;
                            continue;
                        }
                        _ => {}
                    }
                    if close {
                        ops.push(OutlineOp::Close);
                    }
                    i += 1;
                }
            }
        }
        SelectObject(dc, old);
        let _ = DeleteObject(font);
        let _ = DeleteDC(dc);
        if !traced {
            return Err(Error::from_win32());
        }
        Ok(ops)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mosaic_rectangle_writes_only_inclusive_pixel_centres() {
        let mut pixels = vec![255; 10 * 10 * 4];
        for pixel in pixels.as_chunks_mut::<4>().0.iter_mut().step_by(2) {
            pixel[..3].fill(0);
        }
        let marks = [InkMark::Mosaic(
            InkShape::Rect([0.05, 0.15, 0.25, 0.35]),
            0x111111,
        )];
        burn(&mut pixels, [10, 10], &marks).unwrap();
        for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (i % 10, i / 10);
            let shade = if x <= 2 && (1..=3).contains(&y) {
                127
            } else if x % 2 == 0 {
                0
            } else {
                255
            };
            assert_eq!(*pixel, [shade, shade, shade, 255], "({x}, {y})");
        }
    }

    #[test]
    fn preview_burn_caps_dimensions_and_keeps_marks_in_page_space() {
        assert_eq!(preview_size([2752, 1376]), [1600, 800]);
        assert_eq!(preview_size([1376, 2752]), [800, 1600]);
        assert_eq!(preview_size([400, 800]), [400, 800]);
        assert_eq!(preview_block([800, 1600]), 10);
        assert_eq!(preview_block([400, 800]), 5);
        let size = [1800, 900];
        let stride = size[0] * 4 + 8;
        let source = vec![255; (stride * size[1]) as usize];
        let marks = [
            InkMark::Mosaic(InkShape::Rect([0.0, 0.0, 0.25, 0.25]), 0x111111),
            InkMark::Redact(InkShape::Rect([0.5, 0.1, 0.75, 0.4]), 0x111111),
        ];
        let (pixels, [w, h]) = burn_preview(&source, size, stride, &marks).unwrap();
        assert_eq!([w, h], [1600, 800]);
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        let at = |x, y| {
            let start = ((y * w + x) * 4) as usize;
            &pixels[start..start + 4]
        };
        assert_eq!(at(900, 400), &[0x11, 0x11, 0x11, 255]);
        assert_eq!(at(700, 400), &[255; 4]);
        assert!(burn_preview(&source[..source.len() - 1], size, stride, &marks).is_err());
    }

    use super::*;

    #[test]
    fn icon_paths_parse_relative_implicit_and_arcs() {
        let pen = parse_icon("m4 16 12-12 4 4L8 20l-5 1 1-5m10-10 4 4").unwrap();
        assert_eq!(pen[0], IconCommand::Move([4., 16.]));
        assert_eq!(pen[1], IconCommand::Line([16., 4.]));
        assert_eq!(pen[2], IconCommand::Line([20., 8.]));
        assert_eq!(pen[3], IconCommand::Line([8., 20.]));
        assert_eq!(pen[4], IconCommand::Line([3., 21.]));
        assert_eq!(pen.last(), Some(&IconCommand::Line([18., 10.])));
        let rect = parse_icon("M3 3h18v18H3zM3 9h18").unwrap();
        assert_eq!(rect[1], IconCommand::Line([21., 3.]));
        assert_eq!(rect[4], IconCommand::Close);
        let pan = parse_icon("M8 12V5a2 2 0 0 1 4 0v6-8").unwrap();
        assert_eq!(
            pan[2],
            IconCommand::Arc([12., 5.], [2., 2.], 0., false, true)
        );
        assert_eq!(pan[3], IconCommand::Line([12., 11.]));
        assert_eq!(pan[4], IconCommand::Line([12., 3.]));
        assert!(parse_icon("Q1 2").is_none());
        let hand = parse_icon("M1 1c0 5-3 8-7 8").unwrap();
        assert_eq!(hand[1], IconCommand::Cubic([1., 6.], [-2., 9.], [-6., 9.]));
    }

    #[test]
    fn burn_redacts_pixelates_and_outlines_text() {
        // 100 × 50 white page; left half black stripes for the mosaic.
        let (w, h) = (100u32, 50u32);
        let mut pixels = vec![255u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..50 {
                if x % 2 == 0 {
                    let i = ((y * w + x) * 4) as usize;
                    pixels[i..i + 3].copy_from_slice(&[0, 0, 0]);
                }
            }
        }
        let marks = [
            InkMark::Mosaic(InkShape::Rect([0.0, 0.0, 0.5, 0.5]), 0x111111),
            InkMark::Redact(InkShape::Rect([0.6, 0.1, 0.8, 0.3]), 0x111111),
            InkMark::Line {
                points: vec![[0.6, 0.4], [0.9, 0.4]],
                width: 0.04,
                color: 0xFF0000,
                alpha: 1.0,
                closed: false,
            },
        ];
        burn(&mut pixels, [w, h], &marks).unwrap();
        let at = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
        };
        // Mosaic block 8 px: alternating columns average to grey.
        let grey = at(3, 3);
        assert!((100..160).contains(&grey[0]), "{grey:?}");
        assert_eq!(at(3, 3), at(4, 4));
        assert_eq!(at(70, 20), [0x11, 0x11, 0x11, 255]);
        assert_eq!(at(75, 40)[..3], [0, 0, 255]);
        assert_eq!(at(95, 5), [255; 4]);
        let ops = text_outline("标签 A", [0.1, 0.2], 0.05).unwrap();
        assert!(matches!(ops.first(), Some(OutlineOp::Move(_))));
        assert!(ops.len() > 20);
        assert!(ops.iter().all(|op| match op {
            OutlineOp::Move(p) | OutlineOp::Line(p) => p[0] >= 0.09 && p[1] >= 0.19,
            _ => true,
        }));
    }

    #[test]
    fn quarter_turns_and_alpha() {
        // 2 × 1 "A B" turned clockwise becomes a 1 × 2 column "A" over "B".
        let pixels = [1, 1, 1, 1, 2, 2, 2, 2];
        let (out, size) = rotate_quarter(&pixels, [2, 1], 1);
        assert_eq!(size, [1, 2]);
        assert_eq!(out, [1, 1, 1, 1, 2, 2, 2, 2]);
        let (out, _) = rotate_quarter(&pixels, [2, 1], 2);
        assert_eq!(out, [2, 2, 2, 2, 1, 1, 1, 1]);
        let (out, size) = rotate_quarter(&pixels, [2, 1], 3);
        assert_eq!((out, size), (vec![2, 2, 2, 2, 1, 1, 1, 1], [1, 2]));
        let mut half = [64, 64, 64, 128];
        unpremultiply(&mut half);
        assert_eq!(half, [128, 128, 128, 128]);
    }

    #[test]
    fn pixelate_averages_whole_blocks_inside_the_mask_only() {
        // 4 × 2 pixels, block 2: left block = black + white averaged.
        let mut pixels = vec![
            0, 0, 0, 255, 255, 255, 255, 255, 10, 10, 10, 255, 10, 10, 10, 255, //
            0, 0, 0, 255, 255, 255, 255, 255, 10, 10, 10, 255, 10, 10, 10, 255,
        ];
        let mask = vec![true, false, false, false, true, true, false, false];
        pixelate(&mut pixels, [4, 2], 16, 2, &mask, [0, 0, 4, 2]);
        assert_eq!(pixels[..4], [127, 127, 127, 255]);
        assert_eq!(pixels[4..8], [255, 255, 255, 255], "outside the mask");
        assert_eq!(pixels[20..24], [127, 127, 127, 255]);
        assert_eq!(pixels[8..12], [10, 10, 10, 255]);
    }
}

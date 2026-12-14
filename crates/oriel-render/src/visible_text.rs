//! Keep DirectWrite's shaped glyphs and submit only the part in the preview.
use std::{ffi::c_void, mem::ManuallyDrop, ops::Range, ptr, slice};
use windows::{
    core::*,
    Win32::{
        Foundation::{BOOL, E_FAIL, E_NOTIMPL},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
        },
    },
};

fn visible_range(starts: &[f32], ends: &[f32], clip: [f32; 2]) -> Range<usize> {
    let end = starts.partition_point(|&start| start < clip[1]);
    let first = ends.partition_point(|&end| end <= clip[0]).min(end);
    first..end
}

fn index_bounds(starts: &mut [f32], ends: &mut [f32]) {
    for i in (1..starts.len()).rev() {
        starts[i - 1] = starts[i - 1].min(starts[i]);
    }
    for i in 1..ends.len() {
        ends[i] = ends[i].max(ends[i - 1]);
    }
}

pub(crate) struct VisibleText {
    runs: Vec<GlyphRun>,
    starts: Vec<f32>,
    ends: Vec<f32>,
    reordered: bool,
    has_color: bool,
    color_factory: Option<IDWriteFactory4>,
}

struct GlyphRun {
    face: IDWriteFontFace,
    em: f32,
    origin: [f32; 2],
    measure: DWRITE_MEASURING_MODE,
    bidi: u32,
    color: bool,
    order: usize,
    glyphs: Vec<u16>,
    advances: Vec<f32>,
    offsets: Vec<DWRITE_GLYPH_OFFSET>,
    origins: Vec<f32>,
    starts: Vec<f32>,
    ends: Vec<f32>,
}

impl VisibleText {
    /// Test-only probe of actual shaped faces/glyphs, not just format families.
    #[cfg(test)]
    pub(crate) fn debug_font_runs(&self) -> Vec<(String, Vec<u16>, u16, u16)> {
        self.runs
            .iter()
            .map(|run| {
                // SAFETY: immutable shared face; getters fill bounded local outputs.
                unsafe {
                    let names = run
                        .face
                        .cast::<IDWriteFontFace3>()
                        .unwrap()
                        .GetFamilyNames()
                        .unwrap();
                    let (mut index, mut exists) = (0, BOOL(0));
                    names
                        .FindLocaleName(w!("en-us"), &mut index, &mut exists)
                        .unwrap();
                    if !exists.as_bool() {
                        index = 0;
                    }
                    let mut name = vec![0; names.GetStringLength(index).unwrap() as usize + 1];
                    names.GetString(index, &mut name).unwrap();
                    name.pop();
                    let mut glyphs = [0u16; 2];
                    run.face
                        .GetGlyphIndices([0x5c, 0x20a9].as_ptr(), 2, glyphs.as_mut_ptr())
                        .unwrap();
                    (
                        String::from_utf16_lossy(&name),
                        run.glyphs.clone(),
                        glyphs[0],
                        glyphs[1],
                    )
                }
            })
            .collect()
    }
    pub(crate) fn new(layout: &IDWriteTextLayout, factory: &IDWriteFactory) -> Result<Self> {
        let renderer: IDWriteTextRenderer = Collector.into();
        let mut runs: Vec<GlyphRun> = Vec::new();
        // SAFETY: Draw invokes the collector synchronously. The context is this
        // exclusively borrowed vector, and the collector copies every run.
        unsafe {
            layout.Draw(Some(ptr::from_mut(&mut runs).cast()), &renderer, 0.0, 0.0)?;
        }
        runs.sort_by(|a, b| a.bounds()[0].total_cmp(&b.bounds()[0]));
        let reordered = runs.windows(2).any(|pair| pair[0].order > pair[1].order);
        let has_color = runs.iter().any(|run| run.color);
        let mut starts = Vec::with_capacity(runs.len());
        let mut ends = Vec::with_capacity(runs.len());
        for run in &runs {
            let [left, right] = run.bounds();
            starts.push(left);
            ends.push(right);
        }
        index_bounds(&mut starts, &mut ends);
        Ok(Self {
            runs,
            starts,
            ends,
            reordered,
            has_color,
            color_factory: has_color.then(|| factory.cast().ok()).flatten(),
        })
    }

    pub(crate) fn draw(
        &self,
        frame: &super::Frame<'_>,
        origin: [f32; 2],
        clip: [f32; 2],
        ink: u32,
        monochrome: bool,
    ) -> bool {
        let color = if self.has_color && !monochrome {
            if let Ok(dc) = frame.dc.cast::<ID2D1DeviceContext7>() {
                ColorDraw::Native(dc)
            } else if let (Some(factory), Ok(dc)) =
                (&self.color_factory, frame.dc.cast::<ID2D1DeviceContext4>())
            {
                ColorDraw::Layers(factory, dc)
            } else {
                // Keep native text rendering on targets that cannot draw the
                // font's color format, including the software fallback.
                return false;
            }
        } else {
            ColorDraw::None
        };
        let clip = [clip[0] - origin[0] - 1.0, clip[1] - origin[0] + 1.0];
        let range = visible_range(&self.starts, &self.ends, clip);
        // SAFETY: this is the live frame brush on its owning thread.
        unsafe { frame.brush.SetColor(&super::rgb(ink)) };
        let draw = |run: &GlyphRun| run.draw(frame, origin, clip, &color);
        if self.reordered {
            let mut runs: Vec<_> = self.runs[range].iter().collect();
            runs.sort_unstable_by_key(|run| run.order);
            runs.into_iter().for_each(draw);
        } else {
            self.runs[range].iter().for_each(draw);
        }
        true
    }
}

impl GlyphRun {
    fn direction(&self) -> f32 {
        if self.bidi & 1 == 0 {
            1.0
        } else {
            -1.0
        }
    }

    fn bounds(&self) -> [f32; 2] {
        let start = self.starts[0];
        let end = self.ends[self.ends.len() - 1];
        let x = self.origin[0];
        if self.direction() > 0.0 {
            [x + start, x + end]
        } else {
            [x - end, x - start]
        }
    }

    fn slice(&self, [left, right]: [f32; 2]) -> Range<usize> {
        let x = self.origin[0];
        let along = if self.direction() > 0.0 {
            [left - x, right - x]
        } else {
            [x - right, x - left]
        };
        visible_range(&self.starts, &self.ends, along)
    }

    fn draw(
        &self,
        frame: &super::Frame<'_>,
        origin: [f32; 2],
        clip: [f32; 2],
        color: &ColorDraw<'_>,
    ) {
        let range = self.slice(clip);
        if range.is_empty() {
            return;
        }
        let dpi = frame.dpi_scale();
        let baseline = D2D_POINT_2F {
            x: origin[0] + self.origin[0] + self.origins[range.start] * self.direction(),
            y: ((origin[1] + self.origin[1]) * dpi).round() / dpi,
        };
        let face = Some(self.face.clone());
        let mut run = DWRITE_GLYPH_RUN {
            fontFace: ManuallyDrop::new(face),
            fontEmSize: self.em,
            glyphCount: range.len() as u32,
            glyphIndices: self.glyphs[range.clone()].as_ptr(),
            glyphAdvances: self.advances[range.clone()].as_ptr(),
            glyphOffsets: self.offsets[range].as_ptr(),
            isSideways: BOOL(0),
            bidiLevel: self.bidi,
        };
        // SAFETY: the owned face and the slice backing every run pointer live
        // through the synchronous draw. The frame owns the context and brush.
        unsafe {
            if !self.color || !color.draw(frame, baseline, &run, self.measure) {
                frame
                    .dc
                    .DrawGlyphRun(baseline, &run, None, frame.brush, self.measure);
            }
            ManuallyDrop::drop(&mut run.fontFace);
        }
    }
}

enum ColorDraw<'a> {
    None,
    Native(ID2D1DeviceContext7),
    Layers(&'a IDWriteFactory4, ID2D1DeviceContext4),
}

impl ColorDraw<'_> {
    /// All pointers passed to DirectWrite / D2D belong to the caller's live run.
    unsafe fn draw(
        &self,
        frame: &super::Frame<'_>,
        baseline: D2D_POINT_2F,
        run: &DWRITE_GLYPH_RUN,
        measure: DWRITE_MEASURING_MODE,
    ) -> bool {
        // SAFETY: the input run and frame resources outlive all calls. Each
        // translated layer is consumed before advancing its enumerator.
        unsafe {
            match self {
                Self::None => false,
                Self::Native(dc) => {
                    dc.DrawGlyphRunWithColorSupport(
                        baseline,
                        run,
                        None,
                        frame.brush,
                        None::<&ID2D1SvgGlyphStyle>,
                        0,
                        measure,
                        D2D1_COLOR_BITMAP_GLYPH_SNAP_OPTION_DEFAULT,
                    );
                    true
                }
                Self::Layers(factory, dc) => {
                    let formats = DWRITE_GLYPH_IMAGE_FORMATS_TRUETYPE
                        | DWRITE_GLYPH_IMAGE_FORMATS_CFF
                        | DWRITE_GLYPH_IMAGE_FORMATS_COLR
                        | DWRITE_GLYPH_IMAGE_FORMATS_SVG
                        | DWRITE_GLYPH_IMAGE_FORMATS_PNG
                        | DWRITE_GLYPH_IMAGE_FORMATS_JPEG
                        | DWRITE_GLYPH_IMAGE_FORMATS_TIFF
                        | DWRITE_GLYPH_IMAGE_FORMATS_PREMULTIPLIED_B8G8R8A8;
                    let Ok(layers) = factory
                        .TranslateColorGlyphRun(baseline, run, None, formats, measure, None, 0)
                    else {
                        return false;
                    };
                    let foreground = frame.brush.GetColor();
                    while layers.MoveNext().is_ok_and(|more| more.as_bool()) {
                        let Ok(layer) = layers.GetCurrentRun() else {
                            break;
                        };
                        let layer = &*layer;
                        let base = &layer.Base;
                        let point = D2D_POINT_2F {
                            x: base.baselineOriginX,
                            y: base.baselineOriginY,
                        };
                        match layer.glyphImageFormat {
                            DWRITE_GLYPH_IMAGE_FORMATS_SVG => dc.DrawSvgGlyphRun(
                                point,
                                &base.glyphRun,
                                frame.brush,
                                None::<&ID2D1SvgGlyphStyle>,
                                0,
                                layer.measuringMode,
                            ),
                            DWRITE_GLYPH_IMAGE_FORMATS_PNG
                            | DWRITE_GLYPH_IMAGE_FORMATS_JPEG
                            | DWRITE_GLYPH_IMAGE_FORMATS_TIFF
                            | DWRITE_GLYPH_IMAGE_FORMATS_PREMULTIPLIED_B8G8R8A8 => {
                                dc.DrawColorBitmapGlyphRun(
                                    layer.glyphImageFormat,
                                    point,
                                    &base.glyphRun,
                                    layer.measuringMode,
                                    D2D1_COLOR_BITMAP_GLYPH_SNAP_OPTION_DEFAULT,
                                );
                            }
                            _ => {
                                let c = base.runColor;
                                frame.brush.SetColor(&if base.paletteIndex == u16::MAX {
                                    foreground
                                } else {
                                    D2D1_COLOR_F {
                                        r: c.r,
                                        g: c.g,
                                        b: c.b,
                                        a: c.a,
                                    }
                                });
                                frame.dc.DrawGlyphRun(
                                    point,
                                    &base.glyphRun,
                                    None,
                                    frame.brush,
                                    layer.measuringMode,
                                );
                                frame.brush.SetColor(&foreground);
                            }
                        }
                    }
                    true
                }
            }
        }
    }
}

#[implement(IDWriteTextRenderer)]
struct Collector;

impl IDWritePixelSnapping_Impl for Collector_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const c_void) -> Result<BOOL> {
        Ok(BOOL(1))
    }

    fn GetCurrentTransform(&self, _: *const c_void, transform: *mut DWRITE_MATRIX) -> Result<()> {
        // SAFETY: DirectWrite supplies a writable matrix for this callback.
        unsafe {
            transform.write(DWRITE_MATRIX {
                m11: 1.0,
                m22: 1.0,
                ..Default::default()
            })
        };
        Ok(())
    }

    fn GetPixelsPerDip(&self, _: *const c_void) -> Result<f32> {
        Ok(1.0)
    }
}

impl IDWriteTextRenderer_Impl for Collector_Impl {
    fn DrawGlyphRun(
        &self,
        context: *const c_void,
        x: f32,
        y: f32,
        measure: DWRITE_MEASURING_MODE,
        raw: *const DWRITE_GLYPH_RUN,
        _: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _: Option<&IUnknown>,
    ) -> Result<()> {
        // SAFETY: the layout provides a live run. The caller passed the
        // exclusively borrowed vector in the context for this synchronous draw.
        let (raw, runs) = unsafe { (&*raw, &mut *context.cast_mut().cast::<Vec<GlyphRun>>()) };
        if raw.glyphCount == 0 {
            return Ok(());
        }
        if raw.isSideways.as_bool() {
            return Err(Error::from(E_NOTIMPL));
        }
        let face = raw
            .fontFace
            .as_ref()
            .cloned()
            .ok_or_else(|| Error::from(E_FAIL))?;
        let count = raw.glyphCount as usize;
        let mut font = DWRITE_FONT_METRICS::default();
        let mut metrics = vec![DWRITE_GLYPH_METRICS::default(); count];
        // SAFETY: DirectWrite supplies glyphCount entries for each non-null
        // array. Metrics are written into initialized, correctly sized storage.
        let (glyphs, advances, offsets) = unsafe {
            face.GetMetrics(&mut font);
            face.GetDesignGlyphMetrics(
                raw.glyphIndices,
                raw.glyphCount,
                metrics.as_mut_ptr(),
                false,
            )?;
            let em = raw.fontEmSize / f32::from(font.designUnitsPerEm.max(1));
            let glyphs = slice::from_raw_parts(raw.glyphIndices, count).to_vec();
            let advances = if raw.glyphAdvances.is_null() {
                metrics.iter().map(|m| m.advanceWidth as f32 * em).collect()
            } else {
                slice::from_raw_parts(raw.glyphAdvances, count).to_vec()
            };
            let offsets = if raw.glyphOffsets.is_null() {
                vec![DWRITE_GLYPH_OFFSET::default(); count]
            } else {
                slice::from_raw_parts(raw.glyphOffsets, count).to_vec()
            };
            (glyphs, advances, offsets)
        };
        // SAFETY: the optional face interface refers to the live font of the run.
        let color = face
            .cast::<IDWriteFontFace2>()
            .is_ok_and(|face| unsafe { face.IsColorFont().as_bool() });
        let units_to_dip = raw.fontEmSize / f32::from(font.designUnitsPerEm.max(1));
        let mut origins = Vec::with_capacity(count);
        let mut starts = Vec::with_capacity(count);
        let mut ends = Vec::with_capacity(count);
        let mut at = 0.0_f32;
        for ((&advance, offset), glyph) in advances.iter().zip(&offsets).zip(&metrics) {
            let next = at + advance;
            let left = glyph.leftSideBearing as f32 * units_to_dip;
            let right = (glyph.advanceWidth as f32 - glyph.rightSideBearing as f32) * units_to_dip;
            // Keep overhanging ink at either edge, including positioned marks.
            let mut pad = (-left).max(right - advance.abs()).max(0.0) + offset.advanceOffset.abs();
            if color {
                pad += raw.fontEmSize;
            }
            origins.push(at);
            starts.push(at.min(next) - pad);
            ends.push(at.max(next) + pad);
            at = next;
        }
        index_bounds(&mut starts, &mut ends);
        runs.push(GlyphRun {
            face,
            em: raw.fontEmSize,
            origin: [x, y],
            measure,
            bidi: raw.bidiLevel,
            color,
            order: runs.len(),
            glyphs,
            advances,
            offsets,
            origins,
            starts,
            ends,
        });
        Ok(())
    }

    fn DrawUnderline(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_UNDERLINE,
        _: Option<&IUnknown>,
    ) -> Result<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn DrawStrikethrough(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_STRIKETHROUGH,
        _: Option<&IUnknown>,
    ) -> Result<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn DrawInlineObject(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: Option<&IDWriteInlineObject>,
        _: BOOL,
        _: BOOL,
        _: Option<&IUnknown>,
    ) -> Result<()> {
        Err(Error::from(E_NOTIMPL))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Frame, Placeholder, TextEngine, TextLayout};
    use windows::Win32::{Foundation::RECT, Graphics::Gdi::*};

    #[test]
    fn scrolling_submits_only_the_intersecting_glyphs_in_a_long_run() {
        let starts: Vec<_> = (0..1024).map(|i| 10.0 * i as f32 - 2.0).collect();
        let ends: Vec<_> = starts.iter().map(|x| x + 14.0).collect();
        assert_eq!(visible_range(&starts, &ends, [0.0, 20.0]), 0..3);
        assert_eq!(visible_range(&starts, &ends, [4000.0, 4020.0]), 399..403);
        assert!(visible_range(&starts, &ends, [11000.0, 11020.0]).is_empty());
    }

    #[test]
    fn cached_mixed_names_submit_bounded_glyphs_and_match_native_text_pixels() {
        let engine = TextEngine::new().unwrap();
        let name = "一个很长很长的文件夹名称_with_a_really_long_folder_name_00/非常非常长的文件名称_and_an_even_longer_file_name_for_horizontal_scroll_00.txt";
        for (text, offsets) in [
            (name.to_owned(), &[0.0, 254.25][..]),
            (name.repeat(12), &[0.0, 254.25, 4000.0][..]),
            ("prefix_ שלום עולם العربية_".repeat(8), &[0.0, 254.25][..]),
        ] {
            let units: Vec<_> = text.encode_utf16().collect();
            let mut layout = engine.preview_layout(&units, 280.0, false, false).unwrap();
            layout.cache_visible_glyphs(&engine);
            let cache = layout.visible_glyphs.as_ref().unwrap();
            let full_count: usize = cache.runs.iter().map(|run| run.glyphs.len()).sum();
            assert!(full_count > 100);
            for &offset in offsets {
                let clip = [offset - 1.0, offset + 281.0];
                let visible: usize = cache.runs[visible_range(&cache.starts, &cache.ends, clip)]
                    .iter()
                    .map(|run| run.slice(clip).len())
                    .sum();
                println!("offset {offset}: {visible} of {full_count} glyphs submitted at 280 DIP");
                assert!((1..80).contains(&visible), "{visible} glyphs at {offset}");
                let native = pixels(&layout, offset, false);
                let clipped = pixels(&layout, offset, true);
                assert!(native.iter().any(|&pixel| pixel != 0xFFFFFF));
                let changed = native.iter().zip(&clipped).filter(|(a, b)| a != b).count();
                assert_eq!(changed, 0, "changed pixels at offset {offset}");
            }
        }
    }

    fn pixels(layout: &TextLayout, offset: f32, clipped: bool) -> Vec<u32> {
        const WIDTH: i32 = 450;
        const HEIGHT: i32 = 48;
        const DPI: f32 = 144.0;
        // SAFETY: this test uses a memory DC, a private DIB, and a
        // single-threaded Direct2D target. All objects stay on this thread.
        unsafe {
            let factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
            let resources = crate::soft_resources(&factory, DPI, || {}).unwrap();
            let soft = resources.soft.as_ref().unwrap();
            let dc = resources.dc.as_ref().unwrap();
            let hdc = CreateCompatibleDC(HDC::default());
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: WIDTH,
                    biHeight: -HEIGHT,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = ptr::null_mut();
            let bitmap = CreateDIBSection(hdc, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old = SelectObject(hdc, bitmap);
            soft.BindDC(
                hdc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: WIDTH,
                    bottom: HEIGHT,
                },
            )
            .unwrap();
            let placeholder = Placeholder {
                face: layout.visible_glyphs.as_ref().unwrap().runs[0].face.clone(),
                glyphs: Vec::new(),
                advances: Vec::new(),
                em: 0.0,
                baseline: 0.0,
            };
            let frame = Frame {
                dc,
                brush: resources.brush.as_ref().unwrap(),
                placeholder: &placeholder,
                format: None,
                text_cache: &Default::default(),
                bitmaps: &Default::default(),
                shadows: &Default::default(),
                bitmap_tick: 0,
                panel: None,
                bitmap_missed: Default::default(),
                dpi_scale: DPI / 96.0,
                upload_bytes: &Default::default(),
                upload_count: &Default::default(),
                upload_deferred: &Default::default(),
            };
            dc.BeginDraw();
            dc.Clear(Some(&crate::rgb(0xFFFFFF)));
            frame.clip([8.0, 0.0, 288.0, 28.0]);
            if clipped {
                frame.text_layout_clipped_x(layout, [8.0 - offset, 3.5], [8.0, 288.0], 0x111111);
            } else {
                frame.text_layout(layout, [8.0 - offset, 3.5, 288.0, 28.0], 0x111111, 1.0);
            }
            frame.unclip();
            let result = dc.EndDraw(None, None);
            let _ = GdiFlush();
            let pixels = slice::from_raw_parts(bits.cast::<u32>(), (WIDTH * HEIGHT) as usize)
                .iter()
                .map(|&bgr| bgr & 0xFFFFFF)
                .collect();
            drop(resources);
            SelectObject(hdc, old);
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(hdc);
            result.unwrap();
            pixels
        }
    }
}

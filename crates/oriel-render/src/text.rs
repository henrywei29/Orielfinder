//! Device-independent DirectWrite layouts with the system collection and fallback.
use crate::visible_text::VisibleText;
use std::rc::Rc;
mod assets;
mod settings_path;
pub use assets::{appearance_asset_path, FontRuntimeConfig, LoadedFontSet, LoadedIconFont};
use windows::{
    core::*,
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG},
        Graphics::DirectWrite::*,
    },
};

#[derive(Clone)]
pub struct TextLayout {
    pub(crate) raw: IDWriteTextLayout,
    bounds: [f32; 4],
    width: f32,
    height: f32,
    pub(crate) visible_glyphs: Option<Rc<VisibleText>>,
    /// Draw colour-font glyphs (emoji) with their monochrome outlines in the text colour.
    pub(crate) monochrome: bool,
}
impl TextLayout {
    /// Colour emoji cost 0.5–1 ms per line per frame in D2D; app-generated listings that
    /// use 📁 / 📄 as icons draw them as plain outlines instead (PR-44).
    pub fn set_monochrome(&mut self) {
        self.monochrome = true;
    }
    /// The layout box height (DIP), for centring a line-limited label in a cell.
    pub fn height(&self) -> f32 {
        self.height
    }
    /// Laid-out width in DIP (after trimming), for packing status segments.
    pub fn width(&self) -> f32 {
        self.width
    }
    /// The layout box width (DIP) it was created with.
    pub fn max_width(&self) -> f32 {
        // SAFETY: plain getter on a layout owned by this value.
        unsafe { self.raw.GetMaxWidth() }
    }
    /// Actual shaped text bounds relative to the layout origin (DIP).
    pub fn bounds(&self) -> [f32; 4] {
        self.bounds
    }
    /// Centre the text horizontally inside the layout box (button captions).
    pub fn align_trailing(&self) -> Result<()> {
        // SAFETY: changes alignment of a UI-thread layout.
        unsafe { self.raw.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING) }
    }

    pub fn center(&self) -> Result<()> {
        // SAFETY: UI-thread layout owned by this value; alignment only.
        unsafe { self.raw.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) }
    }

    /// Set character formatting on a native rich-text span.
    pub fn style_span(
        &self,
        range: std::ops::Range<usize>,
        strong: bool,
        italic: bool,
        strike: bool,
        mono: bool,
        underline: bool,
    ) -> Result<()> {
        let range = DWRITE_TEXT_RANGE {
            startPosition: range.start as u32,
            length: range.len() as u32,
        };
        // SAFETY: all formatting changes apply to this UI-thread layout.
        unsafe {
            if strong {
                self.raw.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range)?;
            }
            if italic {
                self.raw.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?;
            }
            if strike {
                self.raw.SetStrikethrough(true, range)?;
            }
            if mono {
                self.raw
                    .SetFontCollection(None::<&IDWriteFontCollection>, range)?;
                self.raw.SetFontFamilyName(w!("Consolas"), range)?;
            }
            if underline {
                self.raw.SetUnderline(true, range)?;
            }
        }
        Ok(())
    }

    /// Change the available width without replacing the device-independent layout.
    pub fn set_width(&self, width: f32) -> Result<()> {
        // SAFETY: the layout belongs to this UI thread.
        unsafe { self.raw.SetMaxWidth(width.max(1.0)) }
    }

    /// Resize a trimmed label's box while keeping its text and formatting.
    pub fn set_box(&self, width: f32, height: f32) -> Result<()> {
        self.set_width(width)?;
        // SAFETY: the layout belongs to this UI thread.
        unsafe { self.raw.SetMaxHeight(height.max(1.0)) }
    }

    /// Update the measured geometry when the width changes the line breaks.
    pub fn reflow(&mut self, width: f32, min_height: f32) -> Result<()> {
        self.set_width(width)?;
        self.measure(min_height)
    }

    /// Measure a full single line. The caller supplies the viewport clip.
    pub fn untrimmed(&mut self, min_height: f32) -> Result<()> {
        // SAFETY: UI-thread layout, with no retained trimming sign.
        unsafe {
            self.raw.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            self.raw.SetTrimming(&DWRITE_TRIMMING::default(), None)?;
        }
        self.measure(min_height)
    }

    /// Keep the original shaping and full metrics for a horizontally clipped preview.
    pub fn cache_visible_glyphs(&mut self, engine: &TextEngine) {
        if self.visible_glyphs.is_none() {
            self.visible_glyphs = VisibleText::new(&self.raw, &engine.factory)
                .ok()
                .map(Rc::new);
        }
    }

    fn measure(&mut self, min_height: f32) -> Result<()> {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: the output is a live metrics struct on the layout's thread.
        unsafe { self.raw.GetMetrics(&mut metrics)? };
        *self = Self::new(self.raw.clone(), metrics, metrics.height.max(min_height));
        Ok(())
    }
    pub fn hit_position(&self, [x, y]: [f32; 2]) -> Option<usize> {
        use windows::Win32::Foundation::BOOL;
        let mut trailing = BOOL::default();
        let mut inside = BOOL::default();
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: the text layout and output values are live on the UI thread.
        unsafe {
            self.raw
                .HitTestPoint(x, y, &mut trailing, &mut inside, &mut metrics)
                .ok()?;
        }
        Some(
            metrics.textPosition as usize
                + if trailing.as_bool() {
                    metrics.length as usize
                } else {
                    0
                },
        )
    }

    pub fn selection_rects(&self, start: usize, length: usize) -> Vec<[f32; 4]> {
        let mut count = 0;
        // SAFETY: the first call queries the required length. The second
        // writes at most that many metrics into an initialized slice.
        unsafe {
            let _ =
                self.raw
                    .HitTestTextRange(start as u32, length as u32, 0.0, 0.0, None, &mut count);
            let mut metrics = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
            if self
                .raw
                .HitTestTextRange(
                    start as u32,
                    length as u32,
                    0.0,
                    0.0,
                    Some(&mut metrics),
                    &mut count,
                )
                .is_err()
            {
                return Vec::new();
            }
            metrics.truncate(count as usize);
            metrics
                .into_iter()
                .map(|m| [m.left, m.top, m.left + m.width, m.top + m.height])
                .collect()
        }
    }

    fn new(raw: IDWriteTextLayout, m: DWRITE_TEXT_METRICS, height: f32) -> Self {
        Self {
            raw,
            bounds: [m.left, m.top, m.left + m.width, m.top + m.height],
            width: m.widthIncludingTrailingWhitespace,
            height,
            visible_glyphs: None,
            monochrome: false,
        }
    }
}
type FormatKey = (u64, usize, u32, bool, i32);
pub struct TextEngine {
    factory: IDWriteFactory,
    formats: [IDWriteTextFormat; 5],
    ellipsis: IDWriteInlineObject,
    icon: [std::cell::OnceCell<IDWriteTextFormat>; 3],
    /// Semibold formats created on first use (dialog title 15, strong 13).
    strong: [std::cell::OnceCell<IDWriteTextFormat>; 2],
    preview_mono: std::cell::OnceCell<IDWriteTextFormat>,
    /// In-memory loader for privately loaded preview fonts, registered on first use.
    memory_fonts: std::cell::OnceCell<IDWriteInMemoryFontFileLoader>,
    pub font_generation: u64,
    config: Option<FontRuntimeConfig>,
    fallback: Option<IDWriteFontFallback>,
    sized_formats: std::cell::RefCell<std::collections::HashMap<FormatKey, IDWriteTextFormat>>,
}
/// A font file loaded privately (never installed) for the font preview.
pub struct PrivateFont {
    collection: IDWriteFontCollection,
    /// Nul-terminated family name inside `collection`.
    family: Vec<u16>,
    faces: u32,
}
impl PrivateFont {
    pub fn family(&self) -> String {
        String::from_utf16_lossy(self.family.strip_suffix(&[0]).unwrap_or(&self.family))
    }
    /// Faces DirectWrite found in the file (a `.ttc` has several).
    pub fn faces(&self) -> u32 {
        self.faces
    }
}
impl Drop for TextEngine {
    fn drop(&mut self) {
        if let Some(loader) = self.memory_fonts.get() {
            // SAFETY: the loader was registered on this factory by `private_font`;
            // font files created from it keep their own references.
            let _ = unsafe { self.factory.UnregisterFontFileLoader(loader) };
        }
    }
}
#[derive(Clone, Copy)]
pub enum TextStyle {
    Name,
    Secondary,
    Header,
    Status,
    Message,
    Icon,
    EmptyIcon,
    ErrorIcon,
    /// Semibold 15 DIP (dialog titles); created lazily.
    Title,
    /// Semibold 13 DIP (dialog paths, progress descriptions); created lazily.
    Strong,
}
impl TextEngine {
    pub fn new() -> Result<Self> {
        Self::new_traced(|_| {})
    }
    pub fn new_traced(mut trace: impl FnMut(&str)) -> Result<Self> {
        // SAFETY: all DirectWrite objects stay on this caller thread. A null
        // collection selects the system collection including font fallback.
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            trace("list_dwrite_factory_ready");
            let mut make = |size, weight, phase| -> Result<IDWriteTextFormat> {
                let f = factory.CreateTextFormat(
                    w!("Segoe UI"),
                    None::<&IDWriteFontCollection>,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!(""),
                )?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                trace(phase);
                Ok(f)
            };
            let formats = [
                make(13.0, DWRITE_FONT_WEIGHT_NORMAL, "list_name_format_ready")?,
                make(
                    12.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    "list_secondary_format_ready",
                )?,
                make(
                    11.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    "list_header_format_ready",
                )?,
                make(11.0, DWRITE_FONT_WEIGHT_NORMAL, "list_status_format_ready")?,
                make(
                    12.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    "state_message_format_ready",
                )?,
            ];
            formats[4].SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            formats[4].SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            let ellipsis = factory.CreateEllipsisTrimmingSign(&formats[0])?;
            Ok(Self {
                factory,
                formats,
                ellipsis,
                icon: std::array::from_fn(|_| std::cell::OnceCell::new()),
                strong: std::array::from_fn(|_| std::cell::OnceCell::new()),
                preview_mono: Default::default(),
                memory_fonts: Default::default(),
                font_generation: 0,
                config: None,
                fallback: None,
                sized_formats: Default::default(),
            })
        }
    }
    pub fn layout(
        &self,
        text: &[u16],
        width: f32,
        height: f32,
        style: TextStyle,
        trailing: bool,
    ) -> Result<TextLayout> {
        self.layout_sized(text, width, height, style, trailing, None)
    }
    /// Like `layout`, with an optional font size (DIP) overriding the style's size
    /// for the whole text (zoom levels); `None` keeps the format's size.
    pub fn layout_sized(
        &self,
        text: &[u16],
        width: f32,
        height: f32,
        style: TextStyle,
        trailing: bool,
        size: Option<f32>,
    ) -> Result<TextLayout> {
        let format = if matches!(
            style,
            TextStyle::Icon | TextStyle::EmptyIcon | TextStyle::ErrorIcon
        ) {
            self.icon_format(style as usize - TextStyle::Icon as usize)?
        } else if matches!(style, TextStyle::Title | TextStyle::Strong) {
            self.strong_format(usize::from(matches!(style, TextStyle::Strong)))?
        } else {
            // Every non-icon style is an index into the fixed ordinary formats.
            &self.formats[style as usize]
        };
        let sized = size
            .filter(|s| s.is_finite() && *s > 0.)
            .map(|size| {
                self.cached_format(
                    format,
                    style as usize,
                    size,
                    false,
                    trailing.then_some(DWRITE_TEXT_ALIGNMENT_TRAILING),
                )
            })
            .transpose()?;
        let format = sized.as_ref().unwrap_or(format);
        // SAFETY: copied UTF-16 input, immutable factory/format owned here; layout
        // owns its format and trimming references, never a device or back buffer.
        unsafe {
            let layout =
                self.factory
                    .CreateTextLayout(text, format, width.max(1.0), height.max(1.0))?;
            layout.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                },
                &self.ellipsis,
            )?;
            if trailing {
                layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
            }
            // Force shaping at cache creation, so failures and cost are outside Draw.
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok(TextLayout::new(layout, metrics, height.max(1.0)))
        }
    }
    /// Shortens a path that is too long in its middle, so that the innermost folder
    /// stays readable: `D:\Projects\…\2026`.
    pub fn trim_as_path(&self, layout: &TextLayout) -> Result<()> {
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: u32::from(b'\\'),
            delimiterCount: 1,
        };
        // SAFETY: the layout and the trimming sign belong to this UI thread.
        unsafe { layout.raw.SetTrimming(&trimming, &self.ellipsis) }
    }
    /// Shape one logical preview row. The caller clips and virtualizes rows.
    pub fn preview_layout(
        &self,
        units: &[u16],
        width: f32,
        mono: bool,
        wrap: bool,
    ) -> Result<TextLayout> {
        self.preview_layout_scaled(units, width, mono, wrap, 1.0)
    }

    pub fn preview_layout_scaled(
        &self,
        units: &[u16],
        width: f32,
        mono: bool,
        wrap: bool,
        scale: f32,
    ) -> Result<TextLayout> {
        // SAFETY: the cached format and resulting layout belong to this UI thread.
        unsafe {
            let format = if mono {
                if self.preview_mono.get().is_none() {
                    let format = self.factory.CreateTextFormat(
                        w!("Consolas"),
                        None::<&IDWriteFontCollection>,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        11.0,
                        w!(""),
                    )?;
                    let _ = self.preview_mono.set(format);
                }
                self.preview_mono.get().unwrap_or(&self.formats[1])
            } else {
                &self.formats[1]
            };
            let layout = self
                .factory
                .CreateTextLayout(units, format, width.max(1.0), 0.0)?;
            layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
            layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            layout.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            })?;
            if scale != 1.0 {
                layout.SetFontSize(
                    (if mono { 11.0 } else { 12.0 }) * scale,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: units.len() as u32,
                    },
                )?;
            }
            let line_height = (if mono { 16.0 } else { 20.0 }) * scale;
            layout.SetLineSpacing(
                DWRITE_LINE_SPACING_METHOD_UNIFORM,
                line_height,
                line_height * 0.8,
            )?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok(TextLayout::new(
                layout,
                metrics,
                metrics.height.max(line_height),
            ))
        }
    }

    /// Loads `bytes` (TTF / OTF / TTC, or WOFF / WOFF2 unpacked by DirectWrite) into a
    /// private collection. DirectWrite copies the data; nothing is installed. `family`
    /// selects that family when the file has several, else the first is used.
    pub fn private_font(&self, bytes: &[u8], family: Option<&str>) -> Result<PrivateFont> {
        let len = u32::try_from(bytes.len()).map_err(|_| Error::from(E_INVALIDARG))?;
        if len == 0 {
            return Err(Error::from(E_INVALIDARG));
        }
        // SAFETY: UI-thread factory; `bytes` outlives every synchronous call that reads it
        // (the in-memory reference copies the data because no owner object is passed).
        unsafe {
            let factory: IDWriteFactory5 = self.factory.cast()?;
            let unpacked;
            let data: &[u8] = match factory.AnalyzeContainerType(bytes.as_ptr().cast(), len) {
                container @ (DWRITE_CONTAINER_TYPE_WOFF | DWRITE_CONTAINER_TYPE_WOFF2) => {
                    let stream = factory.UnpackFontFile(container, bytes.as_ptr().cast(), len)?;
                    let size = stream.GetFileSize()?;
                    if size == 0 || size > 256 * 1024 * 1024 {
                        return Err(Error::from(E_INVALIDARG));
                    }
                    let (mut start, mut context) = (std::ptr::null_mut(), std::ptr::null_mut());
                    stream.ReadFileFragment(&mut start, 0, size, &mut context)?;
                    unpacked =
                        std::slice::from_raw_parts(start.cast::<u8>(), size as usize).to_vec();
                    stream.ReleaseFileFragment(context);
                    &unpacked
                }
                _ => bytes,
            };
            let loader = match self.memory_fonts.get() {
                Some(loader) => loader,
                None => {
                    let loader = factory.CreateInMemoryFontFileLoader()?;
                    self.factory.RegisterFontFileLoader(&loader)?;
                    self.memory_fonts.get_or_init(|| loader)
                }
            };
            let file = loader.CreateInMemoryFontFileReference(
                &self.factory,
                data.as_ptr().cast(),
                data.len() as u32,
                None::<&IUnknown>,
            )?;
            let builder = factory.CreateFontSetBuilder()?;
            builder.AddFontFile(&file)?;
            let set = builder.CreateFontSet()?;
            let faces = set.GetFontCount();
            let collection: IDWriteFontCollection =
                factory.CreateFontCollectionFromFontSet(&set)?.cast()?;
            if collection.GetFontFamilyCount() == 0 || faces == 0 {
                return Err(Error::from(E_FAIL));
            }
            let mut index = 0;
            if let Some(name) = family.filter(|name| !name.is_empty()) {
                let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
                let (mut found, mut exists) = (0, windows::Win32::Foundation::BOOL(0));
                collection.FindFamilyName(PCWSTR(wide.as_ptr()), &mut found, &mut exists)?;
                if exists.as_bool() {
                    index = found;
                }
            }
            let names = collection.GetFontFamily(index)?.GetFamilyNames()?;
            let length = names.GetStringLength(0)?;
            let mut name = vec![0u16; length as usize + 1];
            names.GetString(0, &mut name)?;
            Ok(PrivateFont {
                collection,
                family: name,
                faces,
            })
        }
    }

    /// One wrapped sample line of the font preview: `font` (or Segoe UI) at `size` DIP.
    pub fn sample_layout(
        &self,
        text: &[u16],
        width: f32,
        size: f32,
        font: Option<&PrivateFont>,
        centered: bool,
    ) -> Result<TextLayout> {
        // SAFETY: UI-thread factory; the format keeps its own collection reference.
        unsafe {
            let format = match font {
                Some(font) => self.factory.CreateTextFormat(
                    PCWSTR(font.family.as_ptr()),
                    &font.collection,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!(""),
                )?,
                None => self.factory.CreateTextFormat(
                    w!("Segoe UI"),
                    None::<&IDWriteFontCollection>,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!(""),
                )?,
            };
            let layout = self
                .factory
                .CreateTextLayout(text, &format, width.max(1.0), 0.0)?;
            layout.SetTextAlignment(if centered {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            })?;
            layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok(TextLayout::new(layout, metrics, metrics.height.max(1.0)))
        }
    }

    /// Wrapped, line-limited icon label using the existing name format. No new
    /// format is created; fixed line spacing also bounds the trailing ellipsis.
    pub fn layout_wrapped(
        &self,
        text: &[u16],
        width: f32,
        height: f32,
        size: f32,
        max_lines: usize,
        centered: bool,
    ) -> Result<TextLayout> {
        if max_lines <= 1 {
            let layout =
                self.layout_sized(text, width, height, TextStyle::Name, false, Some(size))?;
            if centered {
                // SAFETY: newly created UI-thread layout, not shared yet.
                unsafe {
                    layout.raw.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                }
            }
            return Ok(layout);
        }
        let max_lines = max_lines.max(1);
        let lines = max_lines as f32;
        let line = (size * 1.2).min(height.max(1.0) / lines);
        let format = self.cached_format(
            &self.formats[0],
            TextStyle::Name as usize,
            size,
            true,
            Some(if centered {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            }),
        )?;
        // SAFETY: factory, format and layout are UI-thread owned. The layout
        // copies the input and uses the already-created ellipsis object.
        unsafe {
            let make = |text: &[u16]| -> Result<(IDWriteTextLayout, DWRITE_TEXT_METRICS)> {
                let layout =
                    self.factory
                        .CreateTextLayout(text, &format, width.max(1.0), line * lines)?;
                layout.SetWordWrapping(if max_lines > 1 {
                    DWRITE_WORD_WRAPPING_WRAP
                } else {
                    DWRITE_WORD_WRAPPING_NO_WRAP
                })?;
                layout.SetTextAlignment(if centered {
                    DWRITE_TEXT_ALIGNMENT_CENTER
                } else {
                    DWRITE_TEXT_ALIGNMENT_LEADING
                })?;
                layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
                layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, line * 0.8)?;
                layout.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        ..Default::default()
                    },
                    &self.ellipsis,
                )?;
                let mut metrics = DWRITE_TEXT_METRICS::default();
                layout.GetMetrics(&mut metrics)?;
                Ok((layout, metrics))
            };
            let (layout, metrics) = make(text)?;
            if metrics.lineCount as usize <= max_lines {
                return Ok(TextLayout::new(layout, metrics, metrics.height));
            }
            // DirectWrite's trimming sign only trims horizontally. MaxHeight
            // does not impose a line limit. Keep the first N lines and find the
            // longest UTF-16 prefix whose final ellipsis still fits in N lines.
            // At most log2(one line's characters) additional cached layouts; no
            // formats or work during drawing.
            let mut line_metrics = vec![DWRITE_LINE_METRICS::default(); metrics.lineCount as usize];
            let mut count = 0;
            layout.GetLineMetrics(Some(&mut line_metrics), &mut count)?;
            let start = line_metrics[..max_lines - 1]
                .iter()
                .map(|l| l.length as usize)
                .sum::<usize>();
            let last = &line_metrics[max_lines - 1];
            let end = (start + (last.length - last.newlineLength) as usize).min(text.len());
            let boundaries: Vec<_> = (start..=end)
                .filter(|&i| {
                    i == 0
                        || i == text.len()
                        || !(0xD800..=0xDBFF).contains(&text[i - 1])
                        || !(0xDC00..=0xDFFF).contains(&text[i])
                })
                .collect();
            let mut low = 0;
            let mut high = boundaries.len().saturating_sub(1);
            let mut best = None;
            while low <= high {
                let mid = low + (high - low) / 2;
                let mut label = text[..boundaries[mid]].to_vec();
                label.push(0x2026);
                let (candidate, m) = make(&label)?;
                if m.lineCount as usize <= max_lines {
                    best = Some((candidate, m));
                    low = mid + 1;
                } else if mid == 0 {
                    break;
                } else {
                    high = mid - 1;
                }
            }
            let (raw, metrics) = best.unwrap_or((layout, metrics));
            Ok(TextLayout::new(raw, metrics, metrics.height))
        }
    }

    /// Invoked only by the navigation glyphs after the software first frame.
    fn strong_format(&self, slot: usize) -> Result<&IDWriteTextFormat> {
        if let Some(format) = self.strong[slot].get() {
            return Ok(format);
        }
        // SAFETY: format owned by this UI-thread engine; created once per slot.
        unsafe {
            let format = self.factory.CreateTextFormat(
                self.active_family(),
                self.config
                    .as_ref()
                    .and_then(|c| c.primary.as_ref())
                    .map(|f| &f.collection),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                if slot == 0 { 15.0 } else { 13.0 },
                self.active_locale(),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            if let Some(fallback) = &self.fallback {
                format
                    .cast::<IDWriteTextFormat1>()?
                    .SetFontFallback(fallback)?;
            }
            let _ = self.strong[slot].set(format);
        }
        self.strong[slot]
            .get()
            .ok_or_else(|| Error::from_hresult(windows::Win32::Foundation::E_FAIL))
    }
    fn icon_format(&self, slot: usize) -> Result<&IDWriteTextFormat> {
        if let Some(format) = self.icon[slot].get() {
            return Ok(format);
        }
        if slot != 0 {
            let base = self.icon_format(0)?;
            let mut family = [0u16; 64];
            // SAFETY: owned format and bounded initialized family-name buffer.
            unsafe {
                base.GetFontFamilyName(&mut family)?;
                let format = self.factory.CreateTextFormat(
                    PCWSTR(family.as_ptr()),
                    None::<&IDWriteFontCollection>,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    if slot == 1 { 24.0 } else { 28.0 },
                    w!(""),
                )?;
                format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                let _ = self.icon[slot].set(format);
            }
            return self.icon[slot]
                .get()
                .ok_or_else(|| Error::from_hresult(windows::Win32::Foundation::E_FAIL));
        }
        // SAFETY: system collection and format stay on this TextEngine's thread;
        // the lookup runs once, with no update scan and no per-frame font lookup.
        unsafe {
            let mut collection = None;
            self.factory
                .GetSystemFontCollection(&mut collection, false)?;
            let mut index = 0;
            let mut exists = windows::Win32::Foundation::BOOL(0);
            if let Some(collection) = &collection {
                collection.FindFamilyName(w!("Segoe Fluent Icons"), &mut index, &mut exists)?;
            }
            let family = if exists.as_bool() {
                w!("Segoe Fluent Icons")
            } else {
                w!("Segoe MDL2 Assets")
            };
            let format = self.factory.CreateTextFormat(
                family,
                collection.as_ref(),
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                16.0,
                w!(""),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            let _ = self.icon[0].set(format);
        }
        self.icon[0]
            .get()
            .ok_or_else(|| Error::from_hresult(windows::Win32::Foundation::E_FAIL))
    }
}

/// Prototype warm-up: no COM object crosses the thread and no join on shutdown.
pub fn spawn_text_warmup() -> std::io::Result<()> {
    spawn_text_warmup_traced(|_| {})
}

pub fn spawn_text_warmup_traced(
    mut trace: impl FnMut(&str) + Send + 'static,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("text-warmup".into())
        .spawn(move || {
            trace("text_warmup_start");
            if let Ok(engine) = TextEngine::new() {
                trace("text_warmup_formats_ready");
                let sample: Vec<u16> = "Warmup 预热 文件夹 😀 2026-11-12 12 KB"
                    .encode_utf16()
                    .collect();
                let _ = engine.layout(&sample, 400.0, 28.0, TextStyle::Name, false);
            }
            trace("text_warmup_done");
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn bundled_font_collections_fallback_and_cached_sizes_keep_protected_faces() {
        fn free_threaded<T: Send + Sync>() {}
        free_threaded::<LoadedFontSet>();
        free_threaded::<LoadedIconFont>();
        free_threaded::<FontRuntimeConfig>();
        let mut engine = TextEngine::new().unwrap();
        assert_eq!(engine.font_generation, 0);
        let code = engine
            .preview_layout(
                &"let x = 1".encode_utf16().collect::<Vec<_>>(),
                200.,
                true,
                false,
            )
            .unwrap();
        for entry in oriel_core::fonts::FONT_CATALOG
            .iter()
            .filter(|e| e.bundled.is_some())
        {
            let font = std::sync::Arc::new(LoadedFontSet::load(entry.bundled.unwrap()).unwrap());
            assert!(font.has_glyph(u32::from('A')).unwrap());
            if entry.key == "Noto Sans SC" {
                assert!(font.has_glyph(u32::from('中')).unwrap());
            }
            let plan = oriel_core::fonts::resolve_font_spec(Some(entry.key), "zh-Hans");
            let extra = plan
                .extra_cjk
                .map(|s| std::sync::Arc::new(LoadedFontSet::load(s).unwrap()));
            let config = FontRuntimeConfig::new(plan, "zh-Hans", Some(font), extra);
            engine.apply_font_config(&config).unwrap();
            let units: Vec<_> = "中文 😀 sample".encode_utf16().collect();
            for _ in 0..4 {
                assert!(
                    engine
                        .layout_sized(&units, 300., 28., TextStyle::Name, false, Some(15.5))
                        .unwrap()
                        .width()
                        > 0.
                );
            }
            assert_eq!(engine.sized_formats.borrow().len(), 1);
            let layout = engine
                .layout(&units, 300., 28., TextStyle::Name, false)
                .unwrap();
            layout
                .style_span(0..2, false, false, false, true, false)
                .unwrap();
            // SAFETY: local layouts and bounded initialized family-name outputs.
            unsafe {
                let mut mono = [0u16; 40];
                code.raw.GetFontFamilyName(0, &mut mono, None).unwrap();
                assert_eq!(String::from_utf16_lossy(&mono[..8]), "Consolas");
                let mut span = [0u16; 40];
                layout.raw.GetFontFamilyName(0, &mut span, None).unwrap();
                assert_eq!(String::from_utf16_lossy(&span[..8]), "Consolas");
            }
        }
        assert_eq!(engine.font_generation, 4);
        for pack in [
            oriel_core::iconpack::IconPackId::Remix,
            oriel_core::iconpack::IconPackId::Phosphor,
            oriel_core::iconpack::IconPackId::Tabler,
        ] {
            let (_, json) = pack.asset_dir_and_json().unwrap();
            let map = oriel_core::iconpack::IconPack::parse(
                pack,
                &std::fs::read_to_string(appearance_asset_path(&format!(
                    "iconpacks/{}/{json}",
                    pack.as_str()
                )))
                .unwrap(),
            )
            .unwrap();
            let font = LoadedIconFont::load(&map).unwrap();
            assert_eq!(
                font.glyph_count(),
                map.codepoints().len(),
                "{} glyph coverage",
                pack.as_str()
            );
        }
    }
    #[test]
    fn every_folder_icon_preset_has_a_glyph_in_its_font() {
        use oriel_core::folder_icons::presets;
        let glyphs = presets::PRESETS.each_ref().map(|preset| preset.glyph);
        let font = LoadedIconFont::load_glyphs(presets::FONT, &glyphs).unwrap();
        assert_eq!(font.glyph_count(), presets::PRESETS.len());
    }
    #[test]
    fn monochrome_archive_layout_keeps_its_visible_glyphs() {
        let engine = TextEngine::new().unwrap();
        let units: Vec<_> = "📄 a long archive name "
            .repeat(12)
            .encode_utf16()
            .collect();
        let mut layout = engine.preview_layout(&units, 120.0, false, false).unwrap();
        layout.set_monochrome();
        layout.cache_visible_glyphs(&engine);
        assert!(layout.visible_glyphs.is_some());
        let before = layout.visible_glyphs.clone().unwrap();
        layout.set_monochrome();
        assert!(Rc::ptr_eq(&before, layout.visible_glyphs.as_ref().unwrap()));
    }

    use super::*;
    #[test]
    fn private_fonts_load_from_memory_and_reject_garbage() {
        let engine = TextEngine::new().unwrap();
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        let bytes = std::fs::read(format!(r"{windir}\Fonts\segoeui.ttf")).unwrap();
        let font = engine.private_font(&bytes, None).unwrap();
        assert_eq!(font.family(), "Segoe UI");
        assert!(font.faces() >= 1);
        let sample: Vec<u16> = "AaBbCc 다람쥐".encode_utf16().collect();
        let layout = engine
            .sample_layout(&sample, 200.0, 24.0, Some(&font), true)
            .unwrap();
        assert!(layout.height() > 20.0);
        // A second load reuses the registered loader.
        assert!(engine.private_font(&bytes, Some("Segoe UI")).is_ok());
        assert!(engine.private_font(&[0, 1, 0, 0, 0, 0], None).is_err());
        assert!(engine.private_font(&[], None).is_err());
    }
    #[test]
    fn wrapped_labels_have_a_bounded_box_alignment_and_trailing_ellipsis() {
        let engine = TextEngine::new().unwrap();
        let text: Vec<_> =
            "A long filename with 中文 and enough words to wrap beyond the last line.jpg"
                .encode_utf16()
                .collect();
        for lines in [1, 2, 3] {
            let layout = engine
                .layout_wrapped(&text, 70.0, 52.0, 13.0, lines, true)
                .unwrap();
            assert!(
                (layout.height()
                    - (if lines == 1 {
                        52.0
                    } else {
                        15.6 * lines as f32
                    }))
                .abs()
                    < 0.01
            );
            // SAFETY: local layout and initialized native metric output buffers.
            unsafe {
                assert_eq!(layout.raw.GetTextAlignment(), DWRITE_TEXT_ALIGNMENT_CENTER);
                assert_eq!(
                    layout.raw.GetParagraphAlignment(),
                    if lines == 1 {
                        DWRITE_PARAGRAPH_ALIGNMENT_CENTER
                    } else {
                        DWRITE_PARAGRAPH_ALIGNMENT_NEAR
                    }
                );
                assert_eq!(
                    layout.raw.GetWordWrapping(),
                    if lines == 1 {
                        DWRITE_WORD_WRAPPING_NO_WRAP
                    } else {
                        DWRITE_WORD_WRAPPING_WRAP
                    }
                );
                let mut trim = DWRITE_TRIMMING::default();
                let mut sign = None;
                layout.raw.GetTrimming(&mut trim, &mut sign).unwrap();
                assert_eq!(trim.granularity, DWRITE_TRIMMING_GRANULARITY_CHARACTER);
                assert!(sign.is_some());
                let mut metrics = DWRITE_TEXT_METRICS::default();
                layout.raw.GetMetrics(&mut metrics).unwrap();
                assert!(
                    metrics.lineCount <= lines as u32,
                    "{} > {lines}",
                    metrics.lineCount
                );
            }
        }
    }
    #[test]
    fn preview_text_wraps_and_hit_tests_in_utf16() {
        let engine = TextEngine::new().unwrap();
        let units: Vec<_> = "abc 中文 abc abc abc abc".encode_utf16().collect();
        let wrapped = engine.preview_layout(&units, 52.0, true, true).unwrap();
        let unwrapped = engine.preview_layout(&units, 52.0, true, false).unwrap();
        assert!(wrapped.height() > 16.0);
        assert_eq!(unwrapped.height(), 16.0);
        assert!(unwrapped.width() > 52.0);
        assert_eq!(wrapped.hit_position([0.0, 0.0]), Some(0));
        assert!(!wrapped.selection_rects(0, units.len()).is_empty());
    }

    #[test]
    fn system_fallback_shapes_cjk_emoji_and_trims_without_wrapping() {
        let engine = TextEngine::new().unwrap();
        let text: Vec<u16> = "中文 😀 emoji العربية long file name.txt"
            .encode_utf16()
            .collect();
        let layout = engine
            .layout(&text, 80.0, 28.0, TextStyle::Name, false)
            .unwrap();
        // SAFETY: live local DirectWrite layout and initialized metrics output.
        unsafe {
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.raw.GetMetrics(&mut metrics).unwrap();
            assert_eq!(metrics.lineCount, 1);
            assert!(metrics.width > 0.0);
            assert_eq!(layout.raw.GetWordWrapping(), DWRITE_WORD_WRAPPING_NO_WRAP);
            let mut trim = DWRITE_TRIMMING::default();
            let mut sign = None;
            layout.raw.GetTrimming(&mut trim, &mut sign).unwrap();
            assert_eq!(trim.granularity, DWRITE_TRIMMING_GRANULARITY_CHARACTER);
            assert!(sign.is_some());
        }
    }
}

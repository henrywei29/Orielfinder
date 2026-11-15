//! Device-independent DirectWrite layouts with the system collection and fallback.
use windows::{core::*, Win32::Graphics::DirectWrite::*};

#[derive(Clone)]
pub struct TextLayout {
    pub(crate) raw: IDWriteTextLayout,
    bounds: [f32; 4],
    width: f32,
    height: f32,
}
impl TextLayout {
    /// The layout box height (DIP), for centring a line-limited label in a cell.
    pub fn height(&self) -> f32 {
        self.height
    }
    /// Laid-out width in DIP (after trimming), for packing status segments.
    pub fn width(&self) -> f32 {
        self.width
    }
    /// Actual shaped text bounds relative to the layout origin (DIP).
    pub fn bounds(&self) -> [f32; 4] {
        self.bounds
    }
    /// Centre the text horizontally inside the layout box (button captions).
    pub fn center(&self) -> Result<()> {
        // SAFETY: UI-thread layout owned by this value; alignment only.
        unsafe { self.raw.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) }
    }
    fn new(raw: IDWriteTextLayout, m: DWRITE_TEXT_METRICS, height: f32) -> Self {
        Self {
            raw,
            bounds: [m.left, m.top, m.left + m.width, m.top + m.height],
            width: m.widthIncludingTrailingWhitespace,
            height,
        }
    }
}
pub struct TextEngine {
    factory: IDWriteFactory,
    formats: [IDWriteTextFormat; 5],
    ellipsis: IDWriteInlineObject,
    icon: [std::cell::OnceCell<IDWriteTextFormat>; 3],
    /// Semibold formats created on first use (dialog title 15, strong 13).
    strong: [std::cell::OnceCell<IDWriteTextFormat>; 2],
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
            if let Some(size) = size.filter(|s| s.is_finite() && *s > 0.0) {
                layout.SetFontSize(
                    size,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: text.len() as u32,
                    },
                )?;
            }
            // Force shaping at cache creation, so failures and cost are outside Draw.
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok(TextLayout::new(layout, metrics, height.max(1.0)))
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
        // SAFETY: factory, format and layout are UI-thread owned. The layout
        // copies the input and uses the already-created ellipsis object.
        unsafe {
            let make = |text: &[u16]| -> Result<(IDWriteTextLayout, DWRITE_TEXT_METRICS)> {
                let layout = self.factory.CreateTextLayout(
                    text,
                    &self.formats[0],
                    width.max(1.0),
                    line * lines,
                )?;
                layout.SetFontSize(
                    size,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: text.len() as u32,
                    },
                )?;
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
                w!("Segoe UI"),
                None::<&IDWriteFontCollection>,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                if slot == 0 { 15.0 } else { 13.0 },
                w!(""),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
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
    std::thread::Builder::new()
        .name("text-warmup".into())
        .spawn(|| {
            if let Ok(engine) = TextEngine::new() {
                let sample: Vec<u16> = "Warmup 预热 文件夹 😀 2026-11-12 12 KB"
                    .encode_utf16()
                    .collect();
                let _ = engine.layout(&sample, 400.0, 28.0, TextStyle::Name, false);
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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

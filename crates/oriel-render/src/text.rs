//! Device-independent DirectWrite layouts with the system collection and fallback.
use windows::{core::*, Win32::Graphics::DirectWrite::*};

#[derive(Clone)]
pub struct TextLayout(pub(crate) IDWriteTextLayout);
impl TextLayout {
    /// Laid-out width in DIP (after trimming), for packing status segments.
    pub fn width(&self) -> f32 {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: owned layout, initialized local output, same thread.
        match unsafe { self.0.GetMetrics(&mut metrics) } {
            Ok(()) => metrics.widthIncludingTrailingWhitespace,
            Err(_) => 0.0,
        }
    }
}
pub struct TextEngine {
    factory: IDWriteFactory,
    formats: [IDWriteTextFormat; 5],
    ellipsis: IDWriteInlineObject,
    icon: [std::cell::OnceCell<IDWriteTextFormat>; 3],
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
            Ok(TextLayout(layout))
        }
    }
    /// Invoked only by the navigation glyphs after the software first frame.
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
            layout.0.GetMetrics(&mut metrics).unwrap();
            assert_eq!(metrics.lineCount, 1);
            assert!(metrics.width > 0.0);
            assert_eq!(layout.0.GetWordWrapping(), DWRITE_WORD_WRAPPING_NO_WRAP);
            let mut trim = DWRITE_TRIMMING::default();
            let mut sign = None;
            layout.0.GetTrimming(&mut trim, &mut sign).unwrap();
            assert_eq!(trim.granularity, DWRITE_TRIMMING_GRANULARITY_CHARACTER);
            assert!(sign.is_some());
        }
    }
}

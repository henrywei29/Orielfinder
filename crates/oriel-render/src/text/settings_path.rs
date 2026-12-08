//! M9.9 diagnostic paths deliberately use the system UI face and en-US locale.
//! This opt-in format does not inherit the application font's CJK fallback map.
use super::*;

impl TextEngine {
    pub fn settings_path_layout(&self, text: &str, width: f32, size: f32) -> Result<TextLayout> {
        let units: Vec<_> = text.encode_utf16().collect();
        // SAFETY: UI-thread factory; fresh format/layout, with system fallback.
        // All existing application formats and font-loading policy are untouched.
        unsafe {
            let format = self.factory.CreateTextFormat(
                w!("Segoe UI"),
                None::<&IDWriteFontCollection>,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-US"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let height = size * 1.6;
            let layout = self
                .factory
                .CreateTextLayout(&units, &format, width.max(1.), height)?;
            let sign = self.factory.CreateEllipsisTrimmingSign(&format)?;
            layout.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                },
                &sign,
            )?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok(TextLayout::new(layout, metrics, height))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagnostic_paths_keep_backslash_in_a_system_ui_face_with_english_locale() {
        let mut engine = TextEngine::new().unwrap();
        let plan = oriel_core::fonts::resolve_font_spec(None, "en");
        let config = FontRuntimeConfig::new(plan, "en", None, None);
        engine.apply_font_config(&config).unwrap();
        let before = engine
            .layout_sized(&[0x5c], 100., 30., TextStyle::Secondary, false, Some(15.))
            .unwrap();
        let after = engine.settings_path_layout("\\", 100., 15.).unwrap();
        let before_runs = crate::visible_text::VisibleText::new(&before.raw, &engine.factory)
            .unwrap()
            .debug_font_runs();
        let after_runs = crate::visible_text::VisibleText::new(&after.raw, &engine.factory)
            .unwrap()
            .debug_font_runs();
        println!("M9.9 English font probe: plan={:?}; existing runs={before_runs:?}; scoped path runs={after_runs:?}",config.plan.families);
        // SAFETY: synchronous getters, adequately sized initialized output arrays.
        unsafe {
            let mut locale = [0u16; 32];
            before.raw.GetLocaleName(0, &mut locale, None).unwrap();
            let end = locale.iter().position(|u| *u == 0).unwrap_or(locale.len());
            println!(
                "M9.9 existing DirectWrite locale={:?}",
                String::from_utf16_lossy(&locale[..end])
            );
            locale.fill(0);
            after.raw.GetLocaleName(0, &mut locale, None).unwrap();
            assert!(String::from_utf16_lossy(&locale[..5]).eq_ignore_ascii_case("en-US"));
        }
        assert!(!after_runs.is_empty());
        assert!(after_runs
            .iter()
            .all(|(family, _, _, _)| family == "Segoe UI"));
        assert!(after_runs
            .iter()
            .all(|(_, glyphs, slash, won)| glyphs == &[*slash] && slash != won));
        // Even an explicitly selected Korean UI face does not bleed into paths.
        let plan = oriel_core::fonts::resolve_font_spec(Some("Malgun Gothic"), "en");
        engine
            .apply_font_config(&FontRuntimeConfig::new(plan, "en", None, None))
            .unwrap();
        let path = engine.settings_path_layout("\\", 100., 15.).unwrap();
        let runs = crate::visible_text::VisibleText::new(&path.raw, &engine.factory)
            .unwrap()
            .debug_font_runs();
        assert!(runs.iter().all(|(family, _, _, _)| family == "Segoe UI"));
    }
}

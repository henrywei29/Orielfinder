//! Diagnostic paths follow the same UI font and locale as other labels.
use super::*;

impl TextEngine {
    pub fn settings_path_layout(&self, text: &str, width: f32, size: f32) -> Result<TextLayout> {
        self.layout_sized(
            &text.encode_utf16().collect::<Vec<_>>(),
            width,
            size * 1.6,
            TextStyle::Secondary,
            false,
            Some(size),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_paths_track_cjk_locale_changes() {
        let mut engine = TextEngine::new().unwrap();
        for (language, text) in [
            ("zh-Hans", "\u{8bbe}\u{7f6e}"),
            ("zh-Hant", "\u{8a2d}\u{5b9a}"),
            ("ja", "\u{30d5}\u{30a9}\u{30eb}\u{30c0}"),
            ("ko", "\u{c124}\u{c815}"),
        ] {
            let plan = oriel_core::fonts::resolve_font_spec(None, language);
            engine
                .apply_font_config(&FontRuntimeConfig::new(plan, language, None, None))
                .unwrap();
            let layout = engine.settings_path_layout(text, 150., 15.).unwrap();
            let mut locale = [0u16; 32];
            // SAFETY: valid layout position and writable locale buffer.
            unsafe { layout.raw.GetLocaleName(0, &mut locale, None).unwrap() };
            let actual = String::from_utf16_lossy(&locale);
            assert!(actual.trim_end_matches('\0').eq_ignore_ascii_case(language));
        }
    }

    #[test]
    fn english_default_uses_ui_locale_and_non_korean_latin_and_backslash() {
        let mut engine = TextEngine::new().unwrap();
        let plan = oriel_core::fonts::resolve_font_spec(None, "en");
        engine
            .apply_font_config(&FontRuntimeConfig::new(plan, "en", None, None))
            .unwrap();
        for text in ["\\", "A", "z"] {
            let layout = engine.settings_path_layout(text, 100., 15.).unwrap();
            let runs = crate::visible_text::VisibleText::new(&layout.raw, &engine.factory)
                .unwrap()
                .debug_font_runs();
            assert!(!runs.is_empty());
            for (face, glyphs, slash, won) in runs {
                assert_ne!(face, "Malgun Gothic", "{text}");
                assert!(!glyphs.contains(&0));
                if text == "\\" {
                    assert_eq!(glyphs, [slash]);
                    assert_ne!(slash, won);
                }
            }
            let mut locale = [0u16; 32];
            // SAFETY: valid layout position and writable locale buffer.
            unsafe { layout.raw.GetLocaleName(0, &mut locale, None).unwrap() };
            assert_eq!(String::from_utf16_lossy(&locale[..2]), "en");
        }
    }
}

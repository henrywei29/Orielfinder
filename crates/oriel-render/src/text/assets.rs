//! Immutable, free-threaded DirectWrite assets. Builders remain local to the loader.
use super::*;
use oriel_core::{
    fonts::{BundledFontSpec, ResolvedFontPlan},
    iconpack::{IconPack, IconPackId},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

pub fn appearance_asset_path(relative: &str) -> PathBuf {
    let installed = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.join(relative)));
    if let Some(path) = installed.filter(|p| p.is_file()) {
        return path;
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets")
        .join(relative)
}
pub struct LoadedFontSet {
    pub(super) collection: IDWriteFontCollection,
    pub family: String,
    family_wide: Vec<u16>,
}
// SAFETY: DirectWrite font collections from a shared factory are free-threaded;
// the published collection and owned family buffers are immutable. No builder crosses threads.
unsafe impl Send for LoadedFontSet {}
// SAFETY: all collection uses are immutable DirectWrite reads with thread-local layouts.
unsafe impl Sync for LoadedFontSet {}
impl LoadedFontSet {
    pub fn load(spec: BundledFontSpec) -> Result<Self> {
        Self::from_path(
            &appearance_asset_path(spec.rel_path),
            Some(spec.family_name),
        )
    }
    pub fn from_path(path: &Path, expected_family: Option<&str>) -> Result<Self> {
        let path: Vec<_> = path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain([0])
            .collect();
        // SAFETY: shared DirectWrite factory; file path stays live through CreateFontFileReference.
        // Only the completed immutable collection escapes this worker-local builder.
        unsafe {
            let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let file = factory.CreateFontFileReference(PCWSTR(path.as_ptr()), None)?;
            let builder = factory.CreateFontSetBuilder()?;
            builder.AddFontFile(&file)?;
            let set = builder.CreateFontSet()?;
            let collection: IDWriteFontCollection = factory
                .cast::<IDWriteFactory3>()?
                .CreateFontCollectionFromFontSet(&set)?
                .cast()?;
            let mut index = 0;
            let mut exists = windows::Win32::Foundation::BOOL::default();
            if let Some(name) = expected_family {
                let name: Vec<_> = name.encode_utf16().chain([0]).collect();
                collection.FindFamilyName(PCWSTR(name.as_ptr()), &mut index, &mut exists)?;
                if !exists.as_bool() {
                    index = 0;
                }
            }
            let names = collection.GetFontFamily(index)?.GetFamilyNames()?;
            let mut family_wide = vec![0; names.GetStringLength(0)? as usize + 1];
            names.GetString(0, &mut family_wide)?;
            let family = String::from_utf16_lossy(&family_wide[..family_wide.len() - 1]);
            Ok(Self {
                collection,
                family,
                family_wide,
            })
        }
    }
    fn face(&self) -> Result<IDWriteFontFace> {
        // SAFETY: immutable free-threaded collection; the resulting face owns its file reference.
        unsafe {
            self.collection
                .GetFontFamily(0)?
                .GetFirstMatchingFont(
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                )?
                .CreateFontFace()
        }
    }
    pub fn has_glyph(&self, codepoint: u32) -> Result<bool> {
        let mut index = 0;
        // SAFETY: one codepoint and one initialized glyph output, valid immutable font face.
        unsafe {
            self.face()?.GetGlyphIndices(&codepoint, 1, &mut index)?;
        }
        Ok(index != 0)
    }
}
#[derive(Clone)]
pub struct FontRuntimeConfig {
    pub plan: ResolvedFontPlan,
    pub language: String,
    locale: Vec<u16>,
    pub primary: Option<Arc<LoadedFontSet>>,
    pub extra_cjk: Option<Arc<LoadedFontSet>>,
    family_wide: Vec<u16>,
}
impl FontRuntimeConfig {
    pub fn new(
        plan: ResolvedFontPlan,
        language: &str,
        primary: Option<Arc<LoadedFontSet>>,
        extra_cjk: Option<Arc<LoadedFontSet>>,
    ) -> Self {
        let family = primary.as_ref().map_or(plan.key, |p| p.family.as_str());
        let family_wide = family.encode_utf16().chain([0]).collect();
        Self {
            plan,
            language: language.into(),
            locale: language.encode_utf16().chain([0]).collect(),
            primary,
            extra_cjk,
            family_wide,
        }
    }
    fn fallback(&self, factory: &IDWriteFactory) -> Result<IDWriteFontFallback> {
        // SAFETY: builder stays on the applying UI thread; names/collections remain
        // live during each copying AddMapping call. The final fallback is immutable.
        unsafe {
            let factory: IDWriteFactory2 = factory.cast()?;
            let builder = factory.CreateFontFallbackBuilder()?;
            let ranges = [DWRITE_UNICODE_RANGE {
                first: 0,
                last: u32::from(char::MAX),
            }];
            let add = |family: &[u16], collection: Option<&IDWriteFontCollection>| {
                builder.AddMapping(
                    &ranges,
                    &[family.as_ptr()],
                    collection,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    1.,
                )
            };
            add(
                &self.family_wide,
                self.primary.as_ref().map(|f| &f.collection),
            )?;
            if let Some(extra) = &self.extra_cjk {
                add(&extra.family_wide, Some(&extra.collection))?;
            }
            for family in oriel_core::fonts::cjk_fallback_order(&self.language) {
                let name: Vec<_> = family.encode_utf16().chain([0]).collect();
                add(&name, None)?;
            }
            builder.AddMappings(&factory.GetSystemFontFallback()?)?;
            builder.CreateFontFallback()
        }
    }
}
pub struct LoadedIconFont {
    pub(crate) face: IDWriteFontFace,
    pub(crate) metrics: DWRITE_FONT_METRICS,
    pub(crate) glyphs: HashMap<u16, (u16, f32)>,
}
// SAFETY: IDWriteFontFace from the shared factory is free-threaded for read-only
// glyph metrics and drawing. The D2D target/brush always stay on their UI thread.
unsafe impl Send for LoadedIconFont {}
// SAFETY: the font face, metrics and precomputed glyph map are immutable after load.
unsafe impl Sync for LoadedIconFont {}
impl LoadedIconFont {
    pub fn load(pack: &IconPack) -> Result<Self> {
        Self::load_glyphs(pack.id, &pack.codepoints())
    }
    /// Only these characters of a pack's font can be drawn afterwards.
    pub fn load_glyphs(id: IconPackId, codepoints: &[u16]) -> Result<Self> {
        let path = appearance_asset_path(&format!("iconpacks/{}/{}", id.as_str(), id.font_file()));
        let font = LoadedFontSet::from_path(&path, None)?;
        let face = font.face()?;
        let mut metrics = DWRITE_FONT_METRICS::default();
        let mut glyphs = HashMap::new();
        // SAFETY: worker-local immutable face and initialized bounded output buffers.
        unsafe {
            face.GetMetrics(&mut metrics);
            for &codepoint in codepoints {
                let cp = u32::from(codepoint);
                let mut glyph = 0;
                face.GetGlyphIndices(&cp, 1, &mut glyph)?;
                let mut design = DWRITE_GLYPH_METRICS::default();
                face.GetDesignGlyphMetrics(&glyph, 1, &mut design, false)?;
                if glyph != 0 {
                    glyphs.insert(
                        codepoint,
                        (
                            glyph,
                            design.advanceWidth as f32 / f32::from(metrics.designUnitsPerEm),
                        ),
                    );
                }
            }
        }
        Ok(Self {
            face,
            metrics,
            glyphs,
        })
    }
    pub fn glyph_count(&self) -> usize {
        self.glyphs.len()
    }
}
impl TextEngine {
    pub(super) fn active_locale(&self) -> PCWSTR {
        self.config
            .as_ref()
            .map_or(w!("en-US"), |c| PCWSTR(c.locale.as_ptr()))
    }
    pub(super) fn active_family(&self) -> PCWSTR {
        self.config
            .as_ref()
            .map_or(w!("Segoe UI"), |c| PCWSTR(c.family_wide.as_ptr()))
    }
    pub fn apply_font_config(&mut self, config: &FontRuntimeConfig) -> Result<()> {
        let fallback = config.fallback(&self.factory)?;
        let collection = config.primary.as_ref().map(|p| &p.collection);
        let family = PCWSTR(config.family_wide.as_ptr());
        // SAFETY: new formats and fallback are created on this window's thread;
        // icon/preview-mono formats and code spans are deliberately untouched.
        let formats = unsafe {
            let make = |slot: usize| -> Result<IDWriteTextFormat> {
                let f = self.factory.CreateTextFormat(
                    family,
                    collection,
                    if slot == 2 {
                        DWRITE_FONT_WEIGHT_SEMI_BOLD
                    } else {
                        DWRITE_FONT_WEIGHT_NORMAL
                    },
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    [13., 12., 11., 11., 12.][slot],
                    PCWSTR(config.locale.as_ptr()),
                )?;
                f.SetWordWrapping(if slot == 4 {
                    DWRITE_WORD_WRAPPING_WRAP
                } else {
                    DWRITE_WORD_WRAPPING_NO_WRAP
                })?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                if slot == 4 {
                    f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                }
                f.cast::<IDWriteTextFormat1>()?.SetFontFallback(&fallback)?;
                Ok(f)
            };
            [make(0)?, make(1)?, make(2)?, make(3)?, make(4)?]
        };
        // SAFETY: format 0 is a valid newly created UI-thread text format.
        let ellipsis = unsafe { self.factory.CreateEllipsisTrimmingSign(&formats[0])? };
        self.formats = formats;
        self.ellipsis = ellipsis;
        self.fallback = Some(fallback);
        self.config = Some(config.clone());
        self.font_generation += 1;
        self.strong = std::array::from_fn(|_| Default::default());
        self.sized_formats.borrow_mut().clear();
        Ok(())
    }
    pub(super) fn cached_format(
        &self,
        base: &IDWriteTextFormat,
        slot: usize,
        size: f32,
        wrap: bool,
        alignment: Option<DWRITE_TEXT_ALIGNMENT>,
    ) -> Result<IDWriteTextFormat> {
        let centi = (size * 100.).round().max(10.) as u32;
        // SAFETY: immutable UI-thread format getter, no retained pointers.
        let alignment = alignment.unwrap_or_else(|| unsafe { base.GetTextAlignment() });
        let key = (self.font_generation, slot, centi, wrap, alignment.0);
        if let Some(format) = self.sized_formats.borrow().get(&key) {
            return Ok(format.clone());
        }
        // SAFETY: base format is UI-thread owned; getters initialize bounded name/collection
        // outputs. Cache owns the new format; layouts retain their own COM references.
        let format = unsafe {
            let mut name = vec![0; base.GetFontFamilyNameLength() as usize + 1];
            base.GetFontFamilyName(&mut name)?;
            let collection = base.GetFontCollection()?;
            let f = self.factory.CreateTextFormat(
                PCWSTR(name.as_ptr()),
                &collection,
                base.GetFontWeight(),
                base.GetFontStyle(),
                base.GetFontStretch(),
                centi as f32 / 100.,
                self.active_locale(),
            )?;
            f.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            })?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            f.SetTextAlignment(alignment)?;
            if !matches!(slot, 5..=7) {
                if let Some(fallback) = &self.fallback {
                    f.cast::<IDWriteTextFormat1>()?.SetFontFallback(fallback)?;
                }
            }
            f
        };
        let mut cache = self.sized_formats.borrow_mut();
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(key, format.clone());
        Ok(format)
    }
}

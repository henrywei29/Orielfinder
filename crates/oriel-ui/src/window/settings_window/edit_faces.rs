//! Native EDIT faces are probed lazily. Only the appearance worker reads font files.
use super::*;
use oriel_core::fonts::{cjk_fallback_order, BundledFontSpec, FONT_CATALOG};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    LazyLock, Mutex,
};
use windows::Win32::Graphics::Gdi::{
    AddFontMemResourceEx, CreateFontIndirectW, DeleteObject, GetDC, GetGlyphIndicesW, GetTextFaceW,
    GetTextMetricsW, ReleaseDC, RemoveFontMemResourceEx, SelectObject, FW_NORMAL,
    GGI_MARK_NONEXISTING_GLYPHS, TEXTMETRICW,
};

struct Face {
    family: String,
    language: &'static str,
    resolved: String,
    generation: u64,
}
thread_local! { static CACHE: RefCell<Vec<Face>> = const { RefCell::new(Vec::new()) }; }

// Process-private, never selected directly into a DC. Windows releases these
// registrations on process exit. Individual EDITs own only their own HFONT.
struct PrivateFont(usize);
impl Drop for PrivateFont {
    fn drop(&mut self) {
        // SAFETY: the unique registration handle is not an HFONT or a kernel handle.
        unsafe {
            let _ = RemoveFontMemResourceEx(HANDLE(self.0 as _));
        }
    }
}
fn register(bytes: &[u8]) -> Option<PrivateFont> {
    let mut count = 0;
    // SAFETY: GDI copies the buffer before returning. The binding declares
    // the writable DWORD output as const, so pass a mutable raw pointer.
    let handle = unsafe {
        AddFontMemResourceEx(
            bytes.as_ptr().cast(),
            bytes.len().try_into().ok()?,
            None,
            &raw mut count,
        )
    };
    if handle.is_invalid() {
        return None;
    }
    (count > 0).then_some(PrivateFont(handle.0 as usize))
}

// A reserved slot also remembers a failed attempt. Do not block another UI
// thread on I/O or retry a missing asset on each layout.
type Registrations = HashMap<&'static str, Option<PrivateFont>>;
static FONTS: LazyLock<Mutex<Registrations>> = LazyLock::new(Mutex::default);
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn reserve(fonts: &mut Registrations, spec: BundledFontSpec) -> bool {
    if let std::collections::hash_map::Entry::Vacant(slot) = fonts.entry(spec.rel_path) {
        slot.insert(None);
        true
    } else {
        false
    }
}
fn request(spec: BundledFontSpec) {
    if !reserve(&mut FONTS.lock().unwrap_or_else(|e| e.into_inner()), spec) {
        return;
    }
    let _ = appearance_assets::font_worker(move || {
        #[cfg(test)]
        let started = Instant::now();
        let Ok(bytes) = std::fs::read(oriel_render::appearance_asset_path(spec.rel_path)) else {
            return;
        };
        #[cfg(test)]
        let read = started.elapsed();
        if let Some(font) = register(&bytes) {
            #[cfg(test)]
            eprintln!(
                "{}: {} bytes, read={read:?}, register={:?}",
                spec.gdi_face,
                bytes.len(),
                started.elapsed() - read
            );
            FONTS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(spec.rel_path, Some(font));
            GENERATION.fetch_add(1, Ordering::Release);
            appearance_assets::notify_windows(appearance_assets::EDIT_FONT_READY);
        }
    });
}

fn bundled(key: &str) -> Option<BundledFontSpec> {
    FONT_CATALOG.iter().find(|f| f.key == key)?.bundled
}
fn cjk_language(language: &str) -> bool {
    language.starts_with("zh") || language.starts_with("ja") || language.starts_with("ko")
}

fn preferred(family: &str, language: &str, acp: u32) -> Option<BundledFontSpec> {
    let spec = bundled(family)?;
    // Linking Latin private faces to Chinese can silently select SimSun.
    if language.starts_with("zh") {
        return (cjk_fallback_order(language)[0] == "Microsoft YaHei UI" && family != "Pretendard")
            .then(|| bundled("Noto Sans SC"))
            .flatten();
    }
    if language.starts_with("ko") {
        return (family == "Pretendard").then_some(spec);
    }
    if language.starts_with("ja") || matches!(acp, 932 | 936 | 949 | 950) {
        return None;
    }
    Some(spec)
}

pub(super) fn candidates<'a>(family: &'a str, language: &str, acp: u32) -> Vec<&'a str> {
    if family == "Cascadia Mono" {
        return vec!["Cascadia Mono", "Consolas"];
    }
    let cjk = cjk_language(language);
    let mut faces = Vec::new();
    if bundled(family).is_some() {
        if let Some(spec) = preferred(family, language, acp) {
            faces.push(spec.gdi_face);
        }
        if cjk {
            faces.extend(cjk_fallback_order(language));
        }
    } else if family == "Segoe UI Variable" {
        faces.push("Segoe UI Variable Text");
    } else {
        faces.push(family);
    }
    for face in ["Segoe UI Variable Text", "Segoe UI"] {
        if !faces.contains(&face) {
            faces.push(face);
        }
    }
    if cjk {
        for face in cjk_fallback_order(language) {
            if !faces.contains(&face) {
                faces.push(face);
            }
        }
    }
    faces
}

fn probe(hwnd: HWND, face: &str, sample: &str) -> Option<(String, i32)> {
    // SAFETY: the DC is borrowed on this thread. Restore the original object
    // before deleting our probe font and releasing the DC, including on failure.
    unsafe {
        let dc = GetDC(hwnd);
        if dc.is_invalid() {
            return None;
        }
        let font = CreateFontIndirectW(&edit::font_descriptor(face, 14., 96));
        let mut result = None;
        if !font.is_invalid() {
            let previous = SelectObject(dc, font);
            if !previous.is_invalid() {
                let mut actual = [0u16; 64];
                let mut metrics = TEXTMETRICW::default();
                let len = GetTextFaceW(dc, Some(&mut actual));
                if len > 0
                    && GetTextMetricsW(dc, &mut metrics).as_bool()
                    && sample.encode_utf16().all(|ch| {
                        let mut index = 0;
                        GetGlyphIndicesW(
                            dc,
                            PCWSTR(&ch),
                            1,
                            &mut index,
                            GGI_MARK_NONEXISTING_GLYPHS,
                        ) == 1
                            && index != 0xffff
                            && index != 0
                    })
                {
                    let end = actual.iter().position(|c| *c == 0).unwrap_or(actual.len());
                    result = Some((String::from_utf16_lossy(&actual[..end]), metrics.tmWeight));
                }
                SelectObject(dc, previous);
            }
            let _ = DeleteObject(font);
        }
        ReleaseDC(hwnd, dc);
        result
    }
}

/// The font of the interface that the user chose, as a native text box needs it.
pub(in crate::window) fn for_settings(
    hwnd: HWND,
    settings: &oriel_core::settings::Settings,
) -> String {
    let family = settings
        .string_value("FontFamily")
        .unwrap_or("Segoe UI Variable");
    resolve(
        hwnd,
        family,
        crate::window::language::strings().lang().code(),
    )
}

pub(in crate::window) fn resolve(hwnd: HWND, family: &str, language: &'static str) -> String {
    let generation = GENERATION.load(Ordering::Acquire);
    if let Some(face) = CACHE.with_borrow(|cache| {
        cache
            .iter()
            .find(|f| f.family == family && f.language == language && f.generation == generation)
            .map(|f| f.resolved.clone())
    }) {
        return face;
    }
    // GetACP reports the manifest's UTF-8 override, not the system ACP.
    let acp = if bundled(family).is_some() && !cjk_language(language) {
        oriel_fs::archive::system_ansi_code_page()
    } else {
        0
    };
    let resolved = select_face(
        hwnd,
        language,
        preferred(family, language, acp),
        &candidates(family, language, acp),
    )
    .unwrap_or_else(|| {
        if family == "Cascadia Mono" {
            "Consolas"
        } else {
            "Segoe UI"
        }
        .into()
    });
    CACHE.with_borrow_mut(|cache| {
        cache.retain(|f| f.generation == generation);
        cache.push(Face {
            family: family.into(),
            language,
            resolved: resolved.clone(),
            generation,
        })
    });
    resolved
}

fn select_face(
    hwnd: HWND,
    language: &str,
    private: Option<BundledFontSpec>,
    faces: &[&str],
) -> Option<String> {
    faces.iter().find_map(|&face| {
        let spec = private.filter(|f| f.gdi_face == face);
        let sample = if spec.is_some() && language.starts_with("ko") {
            "한글"
        } else if spec.is_some() && language.starts_with("zh") {
            "中文"
        } else {
            ""
        };
        if let Some((actual, weight)) = probe(hwnd, face, sample) {
            if actual.eq_ignore_ascii_case(face) && (spec.is_none() || weight == FW_NORMAL.0 as i32)
            {
                return Some(actual);
            }
        }
        if let Some(spec) = spec {
            request(spec);
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplified_chinese_uses_the_same_sc_face_as_directwrite() {
        for family in ["Inter", "Geist", "Noto Sans SC"] {
            for acp in [936, 1252] {
                assert_eq!(
                    &candidates(family, "zh-Hans", acp)[..2],
                    ["Noto Sans SC", "Microsoft YaHei UI"],
                    "{family}"
                );
            }
        }
    }

    #[test]
    fn native_faces_follow_language_and_system_code_page() {
        assert_eq!(
            candidates("Segoe UI Variable", "en", 1252),
            ["Segoe UI Variable Text", "Segoe UI"]
        );
        for entry in FONT_CATALOG {
            let key = entry.key;
            let Some(spec) = entry.bundled else {
                if key != "Segoe UI Variable" {
                    assert_eq!(candidates(key, "en", 1252)[0], key);
                }
                continue;
            };
            for acp in [1252, 65001] {
                assert_eq!(
                    candidates(key, "en", acp),
                    [spec.gdi_face, "Segoe UI Variable Text", "Segoe UI"]
                );
            }
            for acp in [932, 936, 949, 950] {
                assert_eq!(
                    candidates(key, "en", acp),
                    ["Segoe UI Variable Text", "Segoe UI"]
                );
            }
            for lang in ["zh-Hans", "zh-Hant", "zh-TW", "zh-HK", "ja", "ko"] {
                for acp in [1252, 949] {
                    let mut expected = Vec::new();
                    if lang == "ko" && key == "Pretendard" {
                        expected.push("Pretendard Variable");
                    } else if lang == "zh-Hans" && key != "Pretendard" {
                        expected.push("Noto Sans SC");
                    }
                    expected.extend(cjk_fallback_order(lang));
                    expected.extend(["Segoe UI Variable Text", "Segoe UI"]);
                    assert_eq!(candidates(key, lang, acp), expected, "{key}/{lang}/{acp}");
                }
            }
        }
    }

    #[test]
    fn private_faces_register_once_and_resolve_at_regular_weight() {
        let hwnd = HWND::default();
        for entry in FONT_CATALOG {
            let Some(spec) = entry.bundled else { continue };
            let start = Instant::now();
            let before = GENERATION.load(Ordering::Acquire);
            let ui = match entry.key {
                "Noto Sans SC" => Some(("Inter", "zh-Hans")),
                "Pretendard" => Some(("Pretendard", "ko")),
                _ => None,
            };
            if let Some((key, lang)) = ui {
                let first = resolve(hwnd, key, lang);
                eprintln!(
                    "{lang} first EDIT resolution: {first} in {:?}",
                    start.elapsed()
                );
                assert_eq!(
                    FONTS.lock().unwrap().contains_key(spec.rel_path),
                    first != spec.gdi_face,
                    "an installed face should bypass registration"
                );
            }
            // Force a real registration even if the machine already had this face.
            request(spec);
            request(spec);
            while GENERATION.load(Ordering::Acquire) == before {
                assert!(start.elapsed() < Duration::from_secs(5), "{}", entry.key);
                std::thread::sleep(Duration::from_millis(5));
            }
            request(spec);
            assert!(!reserve(&mut FONTS.lock().unwrap(), spec));
            assert_eq!(GENERATION.load(Ordering::Acquire), before + 1);
            if let Some((key, lang)) = ui {
                assert_eq!(resolve(hwnd, key, lang), spec.gdi_face);
            }
            let sample = match entry.key {
                "Noto Sans SC" => "中文文件夹",
                "Pretendard" => "한글가힣",
                _ => "Az",
            };
            let (face, weight) = probe(hwnd, spec.gdi_face, sample).unwrap();
            eprintln!("{face}: weight={weight}");
            assert_eq!(face, spec.gdi_face);
            assert_eq!(weight, 400);
        }
    }

    #[test]
    fn failed_registration_keeps_the_native_fallback_order() {
        let failed = register(b"not a font");
        assert!(failed.is_none());
        // Use an absent face even on machines with all the real fonts installed.
        let missing = BundledFontSpec {
            rel_path: "fonts/bug026-invalid.ttf",
            gdi_face: "Oriel Missing Test Face",
            ..bundled("Inter").unwrap()
        };
        FONTS.lock().unwrap().insert(missing.rel_path, failed);
        let hwnd = HWND::default();
        for (lang, fallback) in [
            ("en", "Segoe UI Variable Text"),
            ("zh-Hans", "Microsoft YaHei UI"),
            ("ko", "Malgun Gothic"),
        ] {
            let family = if lang == "ko" { "Pretendard" } else { "Inter" };
            let mut faces = candidates(family, lang, 1252);
            assert_eq!(faces[1], fallback);
            faces[0] = missing.gdi_face;
            let expected = select_face(hwnd, lang, None, &faces[1..]).unwrap();
            assert_eq!(
                select_face(hwnd, lang, Some(missing), &faces),
                Some(expected)
            );
        }
    }
}

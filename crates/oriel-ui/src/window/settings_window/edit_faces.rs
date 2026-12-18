//! GDI faces differ from DirectWrite family names. Probe only requested faces,
//! lazily on the settings UI thread; never enumerate fonts or load bundled files.
use super::*;
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DeleteObject, GetDC, GetTextFaceW, ReleaseDC, SelectObject,
};

struct Face {
    family: String,
    language: &'static str,
    resolved: String,
}
thread_local! { static CACHE: RefCell<Vec<Face>> = const { RefCell::new(Vec::new()) }; }

pub(super) fn candidates<'a>(family: &'a str, language: &str) -> Vec<&'a str> {
    if family == "Cascadia Mono" {
        return vec!["Cascadia Mono", "Consolas"];
    }
    let bundled = oriel_core::fonts::FONT_CATALOG
        .iter()
        .any(|f| f.key == family && f.bundled.is_some());
    let cjk =
        language.starts_with("zh") || language.starts_with("ja") || language.starts_with("ko");
    let mut faces = Vec::new();
    if !bundled {
        if family == "Segoe UI Variable" {
            faces.push("Segoe UI Variable Text");
        } else {
            faces.push(family);
        }
    }
    if bundled && cjk {
        faces.extend(oriel_core::fonts::cjk_fallback_order(language));
    }
    for face in ["Segoe UI Variable Text", "Segoe UI"] {
        if !faces.contains(&face) {
            faces.push(face);
        }
    }
    if cjk {
        for face in oriel_core::fonts::cjk_fallback_order(language) {
            if !faces.contains(&face) {
                faces.push(face);
            }
        }
    }
    faces
}
pub(in crate::window) fn resolve(hwnd: HWND, family: &str, language: &'static str) -> String {
    if let Some(face) = CACHE.with_borrow(|cache| {
        cache
            .iter()
            .find(|f| f.family == family && f.language == language)
            .map(|f| f.resolved.clone())
    }) {
        return face;
    }
    let choices = candidates(family, language);
    let mut resolved = None;
    // SAFETY: only this settings thread's live HWND/DC. Each candidate font is
    // restored out of the DC before deletion, and the borrowed DC is released.
    unsafe {
        let dc = GetDC(hwnd);
        if !dc.is_invalid() {
            for face in choices {
                let font = CreateFontIndirectW(&edit::font_descriptor(face, 14., 96));
                if font.is_invalid() {
                    continue;
                }
                let previous = SelectObject(dc, font);
                let mut actual = [0u16; 64];
                let len = GetTextFaceW(dc, Some(&mut actual));
                SelectObject(dc, previous);
                let _ = DeleteObject(font);
                if len > 0 {
                    let end = actual.iter().position(|c| *c == 0).unwrap_or(actual.len());
                    let actual = String::from_utf16_lossy(&actual[..end]);
                    if actual.eq_ignore_ascii_case(face) {
                        resolved = Some(actual);
                        break;
                    }
                }
            }
            ReleaseDC(hwnd, dc);
        }
    }
    let resolved = resolved.unwrap_or_else(|| {
        if family == "Cascadia Mono" {
            "Consolas"
        } else {
            "Segoe UI"
        }
        .into()
    });
    CACHE.with_borrow_mut(|cache| {
        cache.push(Face {
            family: family.into(),
            language,
            resolved: resolved.clone(),
        })
    });
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directwrite_variable_family_and_bundled_fonts_have_native_ui_candidates() {
        assert_eq!(
            candidates("Segoe UI Variable", "en"),
            ["Segoe UI Variable Text", "Segoe UI"]
        );
        for entry in oriel_core::fonts::FONT_CATALOG {
            let faces = candidates(entry.key, "en");
            if entry.bundled.is_some() {
                assert!(!faces.contains(&entry.key));
                assert_eq!(faces, ["Segoe UI Variable Text", "Segoe UI"]);
            } else if entry.key != "Segoe UI Variable" {
                assert_eq!(faces[0], entry.key);
            }
        }
    }
    #[test]
    fn bundled_fonts_use_the_cjk_ui_face_for_the_ui_language() {
        for (lang, first) in [
            ("zh-Hans", "Microsoft YaHei UI"),
            ("zh-Hant", "Microsoft JhengHei UI"),
            ("ja", "Yu Gothic UI"),
            ("ko", "Malgun Gothic"),
        ] {
            let faces = candidates("Inter", lang);
            assert_eq!(faces[0], first);
            assert!(faces.contains(&"Segoe UI"));
            let mut distinct = faces.clone();
            distinct.sort_unstable();
            distinct.dedup();
            assert_eq!(distinct.len(), faces.len());
        }
    }
}

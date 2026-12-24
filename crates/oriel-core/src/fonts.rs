//! UI font selection and language fallback policy; no font scans or file I/O.
use std::{
    collections::HashSet,
    sync::{Mutex, OnceLock},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BundledFontSpec {
    pub rel_path: &'static str,
    pub family_name: &'static str,
    /// Regular face as resolved by GDI, which may differ from DirectWrite.
    pub gdi_face: &'static str,
}
#[derive(Clone, Copy, Debug)]
pub struct FontEntry {
    pub key: &'static str,
    pub display_name: &'static str,
    pub bundled: Option<BundledFontSpec>,
}
const fn system(key: &'static str) -> FontEntry {
    FontEntry {
        key,
        display_name: key,
        bundled: None,
    }
}
const fn bundled(
    key: &'static str,
    display_name: &'static str,
    rel_path: &'static str,
    family_name: &'static str,
    gdi_face: &'static str,
) -> FontEntry {
    FontEntry {
        key,
        display_name,
        bundled: Some(BundledFontSpec {
            rel_path,
            family_name,
            gdi_face,
        }),
    }
}
pub const FONT_CATALOG: [FontEntry; 14] = [
    system("Segoe UI Variable"),
    bundled(
        "Inter",
        "Inter",
        "fonts/InterVariable.ttf",
        "Inter Variable",
        "Inter Variable Text",
    ),
    bundled(
        "Geist",
        "Geist",
        "fonts/Geist-Variable.ttf",
        "Geist",
        "Geist",
    ),
    bundled(
        "Noto Sans SC",
        "Noto Sans SC (思源黑体)",
        "fonts/NotoSansSC-VF.ttf",
        "Noto Sans SC",
        "Noto Sans SC",
    ),
    bundled(
        "Pretendard",
        "Pretendard",
        "fonts/PretendardVariable.ttf",
        "Pretendard Variable",
        "Pretendard Variable",
    ),
    system("Arial"),
    system("Verdana"),
    system("Calibri"),
    system("Cascadia Code"),
    system("Consolas"),
    system("Courier New"),
    system("Malgun Gothic"),
    system("Microsoft YaHei UI"),
    system("Yu Gothic UI"),
];
pub fn cjk_fallback_order(ui_language: &str) -> [&'static str; 4] {
    let lang = ui_language.to_ascii_lowercase();
    if ["zh-hant", "zh-tw", "zh-hk"]
        .iter()
        .any(|p| lang.starts_with(p))
    {
        [
            "Microsoft JhengHei UI",
            "Microsoft YaHei UI",
            "Yu Gothic UI",
            "Malgun Gothic",
        ]
    } else if lang.starts_with("ja") {
        [
            "Yu Gothic UI",
            "Malgun Gothic",
            "Microsoft YaHei UI",
            "Microsoft JhengHei UI",
        ]
    } else if lang.starts_with("ko") {
        [
            "Malgun Gothic",
            "Microsoft YaHei UI",
            "Microsoft JhengHei UI",
            "Yu Gothic UI",
        ]
    } else {
        [
            "Microsoft YaHei UI",
            "Microsoft JhengHei UI",
            "Yu Gothic UI",
            "Malgun Gothic",
        ]
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedFontPlan {
    pub key: &'static str,
    pub bundled: Option<BundledFontSpec>,
    pub extra_cjk: Option<BundledFontSpec>,
    pub families: Vec<&'static str>,
    pub spec: String,
}
fn applied_user_specs() -> &'static Mutex<HashSet<String>> {
    static APPLIED_USER_SPECS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    APPLIED_USER_SPECS.get_or_init(Mutex::default)
}
pub fn resolve_font_spec(font_key: Option<&str>, ui_language: &str) -> ResolvedFontPlan {
    let entry = FONT_CATALOG
        .iter()
        .find(|f| Some(f.key) == font_key.map(str::trim))
        .unwrap_or(&FONT_CATALOG[0]);
    let order = cjk_fallback_order(ui_language);
    let extra_cjk = (matches!(entry.key, "Inter" | "Geist")
        && ui_language.to_ascii_lowercase().starts_with("zh")
        && order[0] == "Microsoft YaHei UI")
        .then_some(FONT_CATALOG[3].bundled)
        .flatten();
    let mut families = vec![entry.bundled.map_or(entry.key, |b| b.family_name)];
    if let Some(extra) = extra_cjk {
        families.push(extra.family_name);
    }
    for family in order {
        if !families.contains(&family) {
            families.push(family);
        }
    }
    let spec = families.join(", ");
    let mut applied = applied_user_specs()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    applied.insert(spec.clone());
    applied.insert(entry.key.into());
    ResolvedFontPlan {
        key: entry.key,
        bundled: entry.bundled,
        extra_cjk,
        families,
        spec,
    }
}
pub fn should_replace_font(current_source: &str) -> bool {
    if current_source.is_empty()
        || applied_user_specs()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(current_source)
    {
        return true;
    }
    ![
        "Consolas",
        "Cascadia",
        "Segoe Fluent",
        "Segoe MDL2",
        "remixicon",
        "Phosphor",
        "tabler-icons",
        "/Assets/Fonts/",
        "ms-appx:",
    ]
    .iter()
    .any(|marker| current_source.contains(marker))
}

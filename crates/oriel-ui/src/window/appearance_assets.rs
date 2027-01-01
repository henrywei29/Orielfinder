//! M9.5 immutable process snapshots, lazy detached asset workers, UI-thread application.
use super::*;
use oriel_core::{
    fonts::{resolve_font_spec, BundledFontSpec},
    iconpack::{IconPack, IconPackId, StructuralGlyphs},
    product_icon::ProductIconId,
    view_mode::Metrics,
};
use oriel_render::{appearance_asset_path, FontRuntimeConfig, LoadedFontSet, LoadedIconFont};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::Instant,
};

pub(super) const WM_APPEARANCE_ASSET_READY: u32 = WM_APP + 89;
pub(crate) struct LoadedIconPack {
    pub map: IconPack,
    pub font: LoadedIconFont,
}
#[derive(Clone, Default)]
pub(super) struct Snapshot {
    pub font: Option<Arc<FontRuntimeConfig>>,
    pub font_generation: u64,
    pub icon: Option<Arc<LoadedIconPack>>,
    pub icon_generation: u64,
    pub product: ProductIconId,
    pub product_generation: u64,
    font_event: bool,
    font_started: Option<Instant>,
    icon_started: Option<Instant>,
}
#[derive(Default)]
struct State {
    snapshot: Snapshot,
    font_request: Option<(String, String)>,
    font_serial: u64,
    icon_request: Option<IconPackId>,
    icon_serial: u64,
    fonts: HashMap<&'static str, Arc<LoadedFontSet>>,
    icons: HashMap<IconPackId, Arc<LoadedIconPack>>,
}
fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Mutex::default)
}
pub(super) fn snapshot() -> Snapshot {
    state()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .snapshot
        .clone()
}
thread_local! {
    static ICON:std::cell::RefCell<Option<Arc<LoadedIconPack>>>=const{std::cell::RefCell::new(None)};
    static METRICS:Cell<Metrics>=Cell::new(Metrics::default());
}
pub(crate) fn metrics() -> Metrics {
    METRICS.get()
}
pub(crate) fn chrome_font(base: f32) -> f32 {
    metrics().chrome_font(base)
}
pub(crate) fn has_icon_pack() -> bool {
    ICON.with(|i| i.borrow().is_some())
}
pub(super) fn file_glyph(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" => "\u{eb9f}",
        "mp4" | "mkv" | "avi" | "mov" => "\u{e714}",
        "wav" | "mp3" | "flac" | "m4a" => "\u{e8d6}",
        "zip" | "rar" | "7z" | "tar" | "gz" => "\u{f012}",
        "pdf" => "\u{ea90}",
        "txt" | "md" | "doc" | "docx" => "\u{e8a5}",
        "rs" | "cpp" | "cs" | "js" | "html" | "json" => "\u{e943}",
        _ => "\u{e7c3}",
    }
}

pub(crate) fn file_icon(
    frame: &Frame<'_>,
    extension: &[u16],
    folder: bool,
    open: bool,
    rect: [f32; 4],
    ink: u32,
    opacity: f32,
) -> bool {
    ICON.with(|i| {
        let pack = i.borrow();
        let Some(pack) = pack.as_ref() else {
            return false;
        };
        let palette = crate::theme::palette();
        let light = !palette.is_dark && !palette.is_high_contrast;
        let (glyph, color) = if folder {
            pack.map.folder_style(open, light)
        } else {
            pack.map.lookup_extension_utf16(extension, light)
        };
        frame.icon_glyph(
            &pack.font,
            glyph,
            (rect[2] - rect[0]).min(rect[3] - rect[1]),
            rect,
            if palette.is_high_contrast { ink } else { color },
            opacity,
        )
    })
}
pub(crate) fn structural_icon(
    frame: &Frame<'_>,
    glyph: impl FnOnce(StructuralGlyphs) -> u16,
    size: f32,
    rect: [f32; 4],
    color: u32,
    opacity: f32,
) -> bool {
    ICON.with(|i| {
        let pack = i.borrow();
        let Some(pack) = pack.as_ref() else {
            return false;
        };
        frame.icon_glyph(
            &pack.font,
            glyph(pack.map.id.structural()),
            size,
            rect,
            color,
            opacity,
        )
    })
}
pub(crate) fn folder_icon(
    frame: &Frame<'_>,
    size: f32,
    rect: [f32; 4],
    ink: u32,
    opacity: f32,
) -> bool {
    ICON.with(|i| {
        let pack = i.borrow();
        let Some(pack) = pack.as_ref() else {
            return false;
        };
        let palette = crate::theme::palette();
        let (glyph, color) = pack
            .map
            .folder_style(false, !palette.is_dark && !palette.is_high_contrast);
        frame.icon_glyph(
            &pack.font,
            glyph,
            size,
            rect,
            if palette.is_high_contrast { ink } else { color },
            opacity,
        )
    })
}
fn notify() {
    notify_windows(0);
    tray::appearance_changed();
}
pub(super) const EDIT_FONT_READY: usize = 1;
pub(super) fn notify_windows(reason: usize) {
    hub::notify_pickers(WM_APPEARANCE_ASSET_READY);
    hub::with_settings_targets(|targets| {
        for (_, hwnd) in targets {
            let _ = platform::post_with(HWND(hwnd as _), WM_APPEARANCE_ASSET_READY, reason);
        }
    });
}
// Both private font APIs use the same on-demand worker. An EDIT may first
// appear long after the DirectWrite job has finished and its result is cached.
pub(super) fn font_worker(job: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("appearance-font".into())
        .spawn(job)
        .map(drop)
}
fn load_font(spec: BundledFontSpec) -> Result<Arc<LoadedFontSet>> {
    if let Some(font) = state()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .fonts
        .get(spec.rel_path)
        .cloned()
    {
        return Ok(font);
    }
    let font = Arc::new(LoadedFontSet::load(spec)?);
    state()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .fonts
        .insert(spec.rel_path, font.clone());
    Ok(font)
}
fn request(settings: &Settings, lang: &str, startup: bool) {
    let started = Instant::now();
    let plan = resolve_font_spec(settings.get_string("FontFamily").as_deref(), lang);
    let wanted = (plan.key.to_owned(), lang.to_owned());
    let (font_serial, font_changed) = {
        let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
        let changed = s.font_request.as_ref() != Some(&wanted);
        if changed {
            s.font_serial += 1;
            s.font_request = Some(wanted);
        }
        (s.font_serial, changed)
    };
    if font_changed {
        let event = !startup || plan.key != "Segoe UI Variable";
        let (primary, extra) = {
            let s = state().lock().unwrap_or_else(|e| e.into_inner());
            (
                plan.bundled.and_then(|f| s.fonts.get(f.rel_path).cloned()),
                plan.extra_cjk
                    .and_then(|f| s.fonts.get(f.rel_path).cloned()),
            )
        };
        if plan.bundled.is_none()
            || primary.is_some() && (plan.extra_cjk.is_none() || extra.is_some())
        {
            let config = Arc::new(FontRuntimeConfig::new(plan, lang, primary, extra));
            let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
            if s.font_serial == font_serial {
                s.snapshot.font = Some(config);
                s.snapshot.font_generation += 1;
                s.snapshot.font_event = event;
                s.snapshot.font_started = Some(started);
            }
            drop(s);
            notify();
        } else {
            let lang = lang.to_owned();
            let result = font_worker(move || {
                let loaded = (|| -> Result<FontRuntimeConfig> {
                    let primary = plan.bundled.map(load_font).transpose()?;
                    let extra = plan.extra_cjk.map(load_font).transpose()?;
                    Ok(FontRuntimeConfig::new(plan, &lang, primary, extra))
                })();
                match loaded {
                    Ok(config) => {
                        let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
                        if s.font_serial != font_serial {
                            return;
                        }
                        s.snapshot.font = Some(Arc::new(config));
                        s.snapshot.font_generation += 1;
                        s.snapshot.font_event = event;
                        s.snapshot.font_started = Some(started);
                        drop(s);
                        notify();
                    }
                    Err(e) => {
                        state()
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .font_request = None;
                        hub::hub_event(
                            "appearance_asset_error",
                            &[("asset", "font"), ("error", &e.to_string())],
                        );
                    }
                }
            });
            if let Err(e) = result {
                state()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .font_request = None;
                hub::hub_event("appearance_asset_error", &[("error", &e.to_string())]);
            }
        }
    }
    let pack = IconPackId::parse(
        settings
            .get_string("IconPack")
            .as_deref()
            .unwrap_or("system"),
    );
    let (serial, changed, cached) = {
        let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
        let changed = s.icon_request != Some(pack);
        if changed {
            s.icon_serial += 1;
            s.icon_request = Some(pack);
        }
        (s.icon_serial, changed, s.icons.get(&pack).cloned())
    };
    if changed {
        if pack == IconPackId::System || cached.is_some() {
            let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
            if s.icon_serial == serial {
                s.snapshot.icon = cached;
                s.snapshot.icon_generation += 1;
                s.snapshot.icon_started = Some(started);
            }
            drop(s);
            notify();
        } else {
            let result = std::thread::Builder::new()
                .name("appearance-icons".into())
                .spawn(move || {
                    let loaded = (|| -> std::result::Result<_, String> {
                        let (dir, json) = pack
                            .asset_dir_and_json()
                            .ok_or("system pack has no assets")?;
                        let text = std::fs::read_to_string(appearance_asset_path(&format!(
                            "iconpacks/{dir}/{json}"
                        )))
                        .map_err(|e| e.to_string())?;
                        let map = IconPack::parse(pack, &text).map_err(|e| e.to_string())?;
                        let font = LoadedIconFont::load(&map).map_err(|e| e.to_string())?;
                        Ok(Arc::new(LoadedIconPack { map, font }))
                    })();
                    match loaded {
                        Ok(loaded) => {
                            let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
                            s.icons.insert(pack, loaded.clone());
                            if s.icon_serial != serial {
                                return;
                            }
                            s.snapshot.icon = Some(loaded);
                            s.snapshot.icon_generation += 1;
                            s.snapshot.icon_started = Some(started);
                            drop(s);
                            notify();
                        }
                        Err(e) => {
                            state()
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .icon_request = None;
                            hub::hub_event(
                                "appearance_asset_error",
                                &[("asset", pack.as_str()), ("error", &e)],
                            );
                        }
                    }
                });
            if let Err(e) = result {
                state()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .icon_request = None;
                hub::hub_event("appearance_asset_error", &[("error", &e.to_string())]);
            }
        }
    }
    let product = ProductIconId::parse(
        settings
            .get_string("ProductIcon")
            .as_deref()
            .unwrap_or("blue"),
    );
    let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
    if s.snapshot.product_generation == 0 || product != s.snapshot.product {
        s.snapshot.product = product;
        s.snapshot.product_generation += 1;
        drop(s);
        notify();
    }
}
#[derive(Default)]
pub(super) struct ProductIcons {
    big: HICON,
    small: HICON,
    pub(super) id: Option<ProductIconId>,
    dpi: u32,
}
impl ProductIcons {
    pub(super) fn detach(&mut self, hwnd: HWND) {
        // SAFETY: caller owns this hidden/destroying HWND on the UI thread;
        // detach the borrowed icons before dropping their owned handles.
        unsafe {
            SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(0));
            SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(0));
        }
        self.clear();
        self.id = None;
    }
    pub(super) fn apply(&mut self, hwnd: HWND, id: ProductIconId) {
        // SAFETY: live app-owned window, query only; LoadImage returns owned non-shared icons.
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        if self.id == Some(id) && self.dpi == dpi {
            return;
        }
        let path = HSTRING::from(appearance_asset_path(id.relative_path()).as_os_str());
        // SAFETY: NUL-terminated path, no shared flag. WM_SETICON borrows the owned handles
        // until the next replacement/window destruction; old handles are destroyed afterwards.
        unsafe {
            let load = |size| {
                LoadImageW(
                    HINSTANCE::default(),
                    &path,
                    IMAGE_ICON,
                    size,
                    size,
                    LR_LOADFROMFILE,
                )
                .map(|h| HICON(h.0))
            };
            let size = |index| GetSystemMetricsForDpi(index, dpi);
            let Ok(big) = load(size(SM_CXICON)) else {
                return;
            };
            let Ok(small) = load(size(SM_CXSMICON)) else {
                let _ = DestroyIcon(big);
                return;
            };
            SendMessageW(
                hwnd,
                WM_SETICON,
                WPARAM(ICON_BIG as usize),
                LPARAM(big.0 as isize),
            );
            SendMessageW(
                hwnd,
                WM_SETICON,
                WPARAM(ICON_SMALL as usize),
                LPARAM(small.0 as isize),
            );
            self.clear();
            self.big = big;
            self.small = small;
            self.id = Some(id);
            self.dpi = dpi;
        }
    }
    fn clear(&mut self) {
        // SAFETY: only owned LoadImage handles are stored; windows no longer reference old handles.
        unsafe {
            for icon in [self.big, self.small] {
                if !icon.is_invalid() {
                    let _ = DestroyIcon(icon);
                }
            }
        }
        self.big = HICON::default();
        self.small = HICON::default();
    }
}
impl Drop for ProductIcons {
    fn drop(&mut self) {
        self.clear();
    }
}
#[derive(Default)]
pub(super) struct WindowAssets {
    started: bool,
    font: u64,
    icon: u64,
    product: u64,
    pub icons: ProductIcons,
}
pub(super) fn receive(hwnd: HWND) {
    match with_app(|a| {
        if !a.first_frame
            || a.closing
            || (a.tool.is_none() && a.edit.is_none() && !a.assets.started)
        {
            return false;
        }
        if a.assets.started {
            a.apply_appearance_assets();
        } else {
            a.post_edit_startup();
        }
        true
    }) {
        Some(true) => edit::refresh_fonts(),
        Some(false) => {}
        None => {
            let _ = platform::post(hwnd, WM_APPEARANCE_ASSET_READY);
        }
    }
}
pub(super) fn prepare_tool(
    settings: &Settings,
    text: &mut TextEngine,
    applied: u64,
) -> Result<Snapshot> {
    METRICS.set(Metrics::from_settings(settings));
    request(settings, language::strings().lang().code(), false);
    let s = snapshot();
    ICON.with_borrow_mut(|icon| *icon = s.icon.clone());
    if s.font_generation != applied {
        if let Some(config) = &s.font {
            text.apply_font_config(config)?;
        }
    }
    Ok(s)
}
impl App {
    pub(super) fn start_appearance_assets(&mut self) {
        self.assets.started = true;
        METRICS.set(Metrics::from_settings(&self.settings));
        request(&self.settings, self.language.strings.lang().code(), true);
        self.apply_appearance_assets();
    }
    pub(super) fn refresh_appearance_assets(&mut self) {
        if self.first_frame {
            request(&self.settings, self.language.strings.lang().code(), false);
            self.apply_appearance_assets();
        }
    }
    pub(super) fn invalidate_appearance_text(&mut self) {
        self.sidebar.relocalize();
        self.tabs.text.clear();
        self.tabs.glyphs = None;
        self.tabs.tooltip = None;
        self.tool_caption = None;
        self.relocalize_command_bar();
        self.search.invalidate_appearance();
        self.split.invalidate_text();
        self.relocalize_palette();
        self.refresh_help();
        self.shelf.relocalize();
        self.each_pane(|p, _| {
            p.w.status.invalidate_text();
            p.s.model.invalidate_text();
            p.s.views.invalidate_text();
            p.s.address.invalidate_text();
            p.s.preview.relocalize(p.s.model.strings);
            p.s.home_page.relocalize();
            p.s.recycle.relocalize();
            p.s.log_page.relocalize();
            for i in 0..p.s.views.miller.column_count() {
                if let Some(m) = p.s.views.miller.model_at_mut(&mut p.s.model, i) {
                    m.invalidate_text();
                }
            }
        });
        changed(self, true);
    }
    pub(super) fn apply_appearance_assets(&mut self) {
        if !self.first_frame || self.closing {
            return;
        }
        let s = snapshot();
        let mut invalidate = false;
        if s.font_generation > self.assets.font {
            if let (Some(config), Some(text)) = (&s.font, &mut self.text) {
                match text.apply_font_config(config) {
                    Ok(()) => {
                        self.assets.font = s.font_generation;
                        invalidate = true;
                        if s.font_event {
                            record(
                                &self.diag,
                                "font_applied",
                                &[
                                    ("family", config.plan.key),
                                    ("generation", &s.font_generation.to_string()),
                                    (
                                        "ms",
                                        &format!(
                                            "{:.3}",
                                            s.font_started
                                                .map_or(0., |t| t.elapsed().as_secs_f64() * 1000.)
                                        ),
                                    ),
                                ],
                            );
                        }
                    }
                    Err(e) => error(&self.diag, &format!("font config: {e}")),
                }
            }
        }
        if s.icon_generation > self.assets.icon {
            ICON.with(|i| *i.borrow_mut() = s.icon.clone());
            self.assets.icon = s.icon_generation;
            invalidate = true;
            if let Some(icon) = &s.icon {
                record(
                    &self.diag,
                    "iconpack_loaded",
                    &[
                        ("pack", icon.map.id.as_str()),
                        ("generation", &s.icon_generation.to_string()),
                        (
                            "ms",
                            &format!(
                                "{:.3}",
                                s.icon_started
                                    .map_or(0., |t| t.elapsed().as_secs_f64() * 1000.)
                            ),
                        ),
                    ],
                );
            }
        }
        if s.product_generation > self.assets.product {
            self.assets.icons.apply(self.hwnd, s.product);
            self.assets.product = s.product_generation;
            invalidate = true;
        }
        if invalidate {
            self.invalidate_appearance_text();
            #[cfg(not(feature = "release"))]
            self.log_appearance_state();
        }
    }
    pub(super) fn apply_appearance_metrics(&mut self, scale_changed: bool) {
        let start = Instant::now();
        let metrics = Metrics::from_settings(&self.settings);
        METRICS.set(metrics);
        if scale_changed {
            self.settings.remove("CustomSidebarWidth");
        }
        self.sidebar.apply_metrics(metrics, &self.settings);
        let width =
            oriel_core::view_mode::list_column_width(self.settings.get_f64("listColumnWidth"));
        self.each_pane(|p, ctx| {
            p.s.views.list.set_column_width(width);
            p.apply_metrics(ctx, metrics);
        });
        self.invalidate_appearance_text();
        self.relayout_shell(self.client_dimensions());
        if scale_changed {
            record(
                &self.diag,
                "scale_applied",
                &[(
                    "ms",
                    &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.),
                )],
            );
        }
        #[cfg(not(feature = "release"))]
        self.log_appearance_state();
    }
    #[cfg(not(feature = "release"))]
    fn log_appearance_state(&self) {
        {
            let s = snapshot();
            let m = Metrics::from_settings(&self.settings);
            record(
                &self.diag,
                "appearance_state",
                &[
                    (
                        "font",
                        s.font.as_ref().map_or("Segoe UI Variable", |f| f.plan.key),
                    ),
                    ("font_generation", &self.assets.font.to_string()),
                    (
                        "font_fallback",
                        &s.font
                            .as_ref()
                            .map_or(String::new(), |f| f.plan.spec.clone()),
                    ),
                    ("scale", &m.zoom.to_string()),
                    ("density", &m.spacing.to_string()),
                    (
                        "list_width",
                        &oriel_core::view_mode::list_column_width(
                            self.settings.get_f64("listColumnWidth"),
                        )
                        .to_string(),
                    ),
                    ("sidebar_width", &self.sidebar.actual_width().to_string()),
                    (
                        "custom_sidebar",
                        &self
                            .settings
                            .json("CustomSidebarWidth")
                            .is_some()
                            .to_string(),
                    ),
                    (
                        "icon_pack",
                        s.icon.as_ref().map_or("system", |i| i.map.id.as_str()),
                    ),
                    ("icon_pack_generation", &self.assets.icon.to_string()),
                    ("product_icon", s.product.as_str()),
                    (
                        "product_icon_ready",
                        &(self.assets.icons.id == Some(s.product)).to_string(),
                    ),
                    ("lang", self.language.strings.lang().code()),
                ],
            );
        }
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn test_appearance_asset(&mut self, step: &str) -> bool {
        if step == "appearance:state" {
            self.log_appearance_state();
            return true;
        }
        for (prefix, key, numeric) in [
            ("font:set:", "FontFamily", false),
            ("scale:set:", "iconFontScale", true),
            ("density:set:", "density", true),
            ("listwidth:set:", "listColumnWidth", true),
            ("iconpack:set:", "IconPack", false),
            ("producticon:set:", "ProductIcon", false),
        ] {
            if let Some(raw) = step.strip_prefix(prefix) {
                let value = if numeric {
                    oriel_core::json::from_str(raw).unwrap_or_else(|_| raw.into())
                } else {
                    raw.into()
                };
                if let Err(e) = self.store.set(key, value) {
                    error(&self.diag, &e.to_string());
                }
                return true;
            }
        }
        false
    }
}

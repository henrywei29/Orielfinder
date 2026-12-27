//! M9.3: WM_APP+88 carries a palette generation; timer 45 coalesces Windows notifications.
use super::*;
use crate::theme::{self, Palette, PaletteSnapshot, SysColors};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Mutex, OnceLock},
    time::Instant,
};
use windows::Win32::{Graphics::Dwm::*, System::Registry::*};

pub(super) const WM_PALETTE_CHANGED: u32 = WM_APP + 88;
pub(super) const TIMER_THEME_DEBOUNCE: usize = 45;
// M9.8: one-shot frame wake; no timer exists while the accent is settled.
pub(super) const TIMER_ACCENT_FRAME: usize = 48;
type AccentRequest = (u64, String, bool, String);
thread_local! {
    static REBUILDS: Cell<u32> = const { Cell::new(0) };
    static PALETTE_FRAME: Cell<u64> = const { Cell::new(0) };
}
pub(super) fn note_rebuild() {
    REBUILDS.set(REBUILDS.get() + 1);
}
pub(super) fn rebuilds_pending() -> u32 {
    REBUILDS.get()
}
pub(super) fn palette_frame(diag: &SharedDiagnostics, target: &str) {
    PALETTE_FRAME.set(PALETTE_FRAME.get() + 1);
    let rebuilds = REBUILDS.replace(0);
    if rebuilds != 0 {
        record(
            diag,
            "accent_rebuilds",
            &[
                ("target", target),
                ("frame", &PALETTE_FRAME.get().to_string()),
                ("rebuilds", &rebuilds.to_string()),
                ("hex", &format!("#{:06X}", theme::palette().accent.rgb)),
            ],
        );
    }
}
#[derive(Clone, Copy, Default)]
struct SystemState {
    dark: bool,
    accent: Option<u32>,
    hc: Option<SysColors>,
}
#[derive(Default)]
struct Overrides {
    dark: Option<bool>,
    accent: Option<u32>,
    hc: Option<bool>,
    animations: Option<bool>,
    #[cfg(not(feature = "release"))]
    hc_set: Option<(&'static str, SysColors)>,
}
struct Pending {
    waiting: HashSet<registry::WindowNo>,
    windows: usize,
    name: &'static str,
    hc_set: &'static str,
    generation: u64,
    started: Instant,
}
#[derive(Default)]
struct State {
    snapshot: Option<Arc<PaletteSnapshot>>,
    system: SystemState,
    overrides: Overrides,
    accent_config: (bool, String),
    pending: BTreeMap<u64, Pending>,
    accent_frame: crate::controls::color::FrameCoalescer<AccentRequest>,
    accent_timer_owner: isize,
    config_generation: u64,
    system_animations: Option<bool>,
    #[cfg(not(feature = "release"))]
    hc_set_changed: bool,
}
impl State {
    fn stage_accent(&mut self, request: AccentRequest) -> Option<bool> {
        if request.0 < self.config_generation
            || self
                .accent_frame
                .pending()
                .is_some_and(|pending| pending.0 > request.0)
        {
            return None;
        }
        Some(self.accent_frame.push(request))
    }
}
fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Mutex::default)
}
fn dword(key: PCWSTR, value: PCWSTR) -> Option<u32> {
    let mut data = 0u32;
    let mut size = 4;
    // SAFETY: HKCU read only, bounded DWORD outputs, static NUL-terminated input strings.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            value,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut data as *mut u32).cast()),
            Some(&mut size),
        )
    }
    .is_ok()
    .then_some(data)
}
fn read_system() -> SystemState {
    let light = dword(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
        w!("AppsUseLightTheme"),
    )
    .or_else(|| {
        dword(
            w!("Software\\Microsoft\\Windows\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
        )
    })
    .unwrap_or(1);
    let accent = dword(w!("Software\\Microsoft\\Windows\\DWM"), w!("AccentColor"))
        .map(theme::abgr_to_rgb)
        .or_else(|| {
            dword(
                w!("Software\\Microsoft\\Windows\\DWM"),
                w!("ColorizationColor"),
            )
            .map(theme::argb_to_rgb)
        })
        .or_else(|| {
            let mut color = 0;
            let mut opaque = BOOL::default();
            // SAFETY: DWM read only, local output values; dwmapi was already used before M9.3.
            unsafe { DwmGetColorizationColor(&mut color, &mut opaque) }
                .ok()
                .map(|_| theme::argb_to_rgb(color))
        });
    #[repr(C)]
    struct HighContrast {
        size: u32,
        flags: u32,
        scheme: *mut u16,
    }
    let mut hc = HighContrast {
        size: std::mem::size_of::<HighContrast>() as u32,
        flags: 0,
        scheme: std::ptr::null_mut(),
    };
    // SAFETY: read-only SPI query with an initialized, correctly sized HIGHCONTRASTW.
    let enabled = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.size,
            Some((&mut hc as *mut HighContrast).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok()
        && hc.flags & 1 != 0;
    let hc = enabled.then(|| {
        let color = |index| {
            // SAFETY: system-owned colours, read only; COLORREF is BGR, unlike theme RGB.
            theme::colorref_to_rgb(unsafe { GetSysColor(index) })
        };
        SysColors {
            window: color(COLOR_WINDOW),
            window_text: color(COLOR_WINDOWTEXT),
            highlight: color(COLOR_HIGHLIGHT),
            highlight_text: color(COLOR_HIGHLIGHTTEXT),
            button_face: color(COLOR_BTNFACE),
            button_text: color(COLOR_BTNTEXT),
            gray_text: color(COLOR_GRAYTEXT),
            hot_light: color(COLOR_HOTLIGHT),
        }
    });
    SystemState {
        dark: light == 0,
        accent,
        hc,
    }
}
pub(super) fn animations_enabled(settings: &Settings) -> bool {
    if !settings.animations_enabled() {
        return false;
    }
    let mut state = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enabled) = state.overrides.animations {
        return enabled;
    }
    *state.system_animations.get_or_insert_with(|| {
        // Lazy: only the settings UI asks, never an additional startup query.
        let mut enabled = BOOL(1);
        // SAFETY: read-only SPI query into a live stack BOOL; never changes Windows settings.
        let _ = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some((&mut enabled as *mut BOOL).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        enabled.as_bool()
    })
}
fn effective(state: &State, name: &str) -> Palette {
    let sys = state.system;
    let hc = match state.overrides.hc {
        Some(false) => None,
        Some(true) => {
            let colors = sys.hc.unwrap_or(SysColors::DARK_HIGH_CONTRAST);
            #[cfg(not(feature = "release"))]
            let colors = state.overrides.hc_set.map_or(colors, |(_, colors)| colors);
            Some(colors)
        }
        None => sys.hc,
    };
    theme::resolve_with_custom_accent(
        name,
        state.overrides.dark.unwrap_or(sys.dark),
        state.overrides.accent.or(sys.accent),
        state
            .accent_config
            .0
            .then(|| theme::parse_accent_hex(&state.accent_config.1))
            .flatten(),
        hc,
    )
}
pub(super) fn initialize(settings: &Settings, diag: &SharedDiagnostics) -> Arc<PaletteSnapshot> {
    let initialized = Instant::now();
    let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
    let first = s.snapshot.is_none();
    if s.snapshot.is_none() {
        let started = Instant::now();
        s.system = read_system();
        s.accent_config = (
            settings.bool_value("UseCustomAccent").unwrap_or(false),
            settings.get_string("CustomAccentColor").unwrap_or_default(),
        );
        let name = theme::theme_name(settings.get_string("Theme").as_deref().unwrap_or("system"));
        let palette = effective(&s, name);
        s.snapshot = Some(Arc::new(PaletteSnapshot {
            palette,
            name,
            base: if palette.is_dark { "dark" } else { "light" },
            generation: 1,
        }));
        record(
            diag,
            "theme_system_read",
            &[(
                "ms",
                &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.),
            )],
        );
    }
    let snapshot = s.snapshot.as_ref().cloned().unwrap_or_else(|| {
        Arc::new(PaletteSnapshot {
            palette: Palette::light(None),
            name: "system",
            base: "light",
            generation: 0,
        })
    });
    theme::apply(snapshot.palette, snapshot.generation);
    if first {
        record(
            diag,
            "theme_applied",
            &[
                ("theme", snapshot.name),
                ("generation", &snapshot.generation.to_string()),
                ("windows", "1"),
                (
                    "ms",
                    &format!("{:.3}", initialized.elapsed().as_secs_f64() * 1000.),
                ),
            ],
        );
    }
    snapshot
}
pub(super) fn current() -> Option<Arc<PaletteSnapshot>> {
    state()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .snapshot
        .clone()
}
pub(super) fn preview(name: &str) -> theme::ThemePreview {
    let s = state().lock().unwrap_or_else(|e| e.into_inner());
    theme::theme_preview(name, s.overrides.accent.or(s.system.accent))
}
pub(super) fn unoverridden_accent() -> theme::PaintColor {
    let s = state().lock().unwrap_or_else(|e| e.into_inner());
    theme::resolve(
        s.snapshot.as_ref().map_or("system", |p| p.name),
        s.overrides.dark.unwrap_or(s.system.dark),
        s.overrides.accent.or(s.system.accent),
        None,
    )
    .accent
}
pub(super) fn settings_changed(hwnd: HWND, settings: &Settings, keys: &[String], generation: u64) {
    let name = settings
        .get_string("Theme")
        .unwrap_or_else(|| "system".into());
    let on = settings.get_bool("UseCustomAccent").unwrap_or(false);
    let color = settings.get_string("CustomAccentColor").unwrap_or_default();
    if keys
        .iter()
        .any(|k| matches!(k.as_str(), "Theme" | "UseCustomAccent"))
    {
        {
            let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
            if generation < s.config_generation
                || s.accent_frame
                    .pending()
                    .is_some_and(|pending| pending.0 > generation)
            {
                return;
            }
            s.accent_frame.take();
        }
        refresh_at(Some(&name), Some((on, color)), false, Some(generation));
    } else {
        let arm = {
            let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
            let Some(arm) = s.stage_accent((generation, name, on, color)) else {
                return;
            };
            if arm {
                s.accent_timer_owner = hwnd.0 as isize;
            }
            arm
        };
        if arm {
            platform::set_timer(hwnd, TIMER_ACCENT_FRAME, 16);
        }
    }
}
pub(super) fn flush_accent(hwnd: HWND) {
    platform::kill_timer(hwnd, TIMER_ACCENT_FRAME);
    let request = {
        let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
        if s.accent_timer_owner != hwnd.0 as isize {
            return;
        }
        s.accent_timer_owner = 0;
        s.accent_frame.take()
    };
    if let Some((generation, name, on, color)) = request {
        refresh_at(Some(&name), Some((on, color)), false, Some(generation));
    }
}
pub(super) fn refresh(
    name: Option<&str>,
    accent_config: Option<(bool, String)>,
    system_changed: bool,
) {
    refresh_at(name, accent_config, system_changed, None);
}
fn refresh_at(
    name: Option<&str>,
    accent_config: Option<(bool, String)>,
    system_changed: bool,
    generation: Option<u64>,
) {
    static REFRESH: Mutex<()> = Mutex::new(());
    let _serial = REFRESH.lock().unwrap_or_else(|e| e.into_inner());
    let snapshot = {
        let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
        let Some(old) = s.snapshot.clone() else {
            return;
        };
        if let Some(generation) = generation {
            if generation < s.config_generation {
                return;
            }
            s.config_generation = generation;
        }
        if system_changed {
            s.system = read_system();
            s.system_animations = None;
        }
        if let Some(config) = accent_config {
            s.accent_config = config;
        }
        let name = name.map(theme::theme_name).unwrap_or(old.name);
        let palette = effective(&s, name);
        #[cfg(not(feature = "release"))]
        let force = std::mem::take(&mut s.hc_set_changed);
        #[cfg(feature = "release")]
        let force = false;
        if name == old.name && palette == old.palette && !force {
            None
        } else {
            let next = Arc::new(PaletteSnapshot {
                palette,
                name,
                base: if palette.is_dark { "dark" } else { "light" },
                generation: old.generation + 1,
            });
            s.snapshot = Some(next.clone());
            Some(next)
        }
    };
    let Some(snapshot) = snapshot else {
        if system_changed {
            hub::settings_message(super::settings_window::Message::AnimationsChanged);
            super::onboarding::animations_changed();
        }
        return;
    };
    hub::notify_pickers(WM_PALETTE_CHANGED);
    hub::with_settings_targets(|targets| {
        let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
        let mut pending = Pending {
            waiting: HashSet::new(),
            windows: 0,
            name: snapshot.name,
            hc_set: {
                #[cfg(not(feature = "release"))]
                {
                    s.overrides.hc_set.map_or("default", |(name, _)| name)
                }
                #[cfg(feature = "release")]
                {
                    "default"
                }
            },
            generation: snapshot.generation,
            started: Instant::now(),
        };
        for (no, hwnd) in targets {
            // SAFETY: generation-only payload, no pointers or cross-thread synchronous calls.
            if unsafe {
                PostMessageW(
                    HWND(hwnd as _),
                    WM_PALETTE_CHANGED,
                    WPARAM(0),
                    LPARAM(snapshot.generation as isize),
                )
            }
            .is_ok()
            {
                pending.waiting.insert(no);
                pending.windows += 1;
            }
        }
        if pending.windows == 0 {
            emit(&pending);
        } else {
            s.pending.insert(snapshot.generation, pending);
        }
    });
}
fn emit(p: &Pending) {
    hub::hub_event(
        "theme_applied",
        &[
            ("theme", p.name),
            ("hc_set", p.hc_set),
            ("generation", &p.generation.to_string()),
            ("windows", &p.windows.to_string()),
            (
                "ms",
                &format!("{:.3}", p.started.elapsed().as_secs_f64() * 1000.),
            ),
        ],
    );
}
pub(super) fn acknowledge(no: registry::WindowNo, generation: u64) {
    let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
    let done: Vec<_> = s
        .pending
        .range_mut(..=generation)
        .filter_map(|(g, p)| {
            p.waiting.remove(&no);
            p.waiting.is_empty().then_some(*g)
        })
        .collect();
    for g in done {
        if let Some(p) = s.pending.remove(&g) {
            emit(&p);
        }
    }
}
pub(super) fn forget(no: registry::WindowNo) {
    acknowledge(no, u64::MAX);
}

pub(super) fn registered(hwnd: HWND) {
    let _ = platform::post(hwnd, appearance_assets::WM_APPEARANCE_ASSET_READY);
    if let Some(s) = current() {
        // SAFETY: registered process-owned HWND, numeric generation only.
        let _ = unsafe {
            PostMessageW(
                hwnd,
                WM_PALETTE_CHANGED,
                WPARAM(0),
                LPARAM(s.generation as isize),
            )
        };
    }
}
pub(super) fn debounce(hwnd: HWND) {
    platform::set_timer(hwnd, TIMER_THEME_DEBOUNCE, 25);
}
pub(super) fn tick(hwnd: HWND) {
    platform::kill_timer(hwnd, TIMER_THEME_DEBOUNCE);
    refresh(None, None, true);
}
pub(super) fn receive(hwnd: HWND) {
    let Some(s) = current() else {
        return;
    };
    if let Some(no) = with_app(|a| {
        a.apply_theme(s.clone());
        a.no
    }) {
        acknowledge(no, s.generation);
    } else {
        let _ = platform::post(hwnd, WM_PALETTE_CHANGED);
    }
}
pub(super) fn painted(diag: &SharedDiagnostics, target: &str, s: &PaletteSnapshot) {
    record(
        diag,
        "theme_painted",
        &[
            ("target", target),
            ("theme", s.name),
            ("base", s.base),
            ("hc", &s.palette.is_high_contrast.to_string()),
            ("generation", &s.generation.to_string()),
        ],
    );
}
/// Gives the current colors to a small window that has its own thread.
pub(super) fn follow_current(hwnd: HWND) {
    if let Some(snapshot) = current() {
        theme::apply(snapshot.palette, snapshot.generation);
        apply_window_dwm(hwnd, &snapshot.palette);
    }
}
pub(super) fn apply_window_dwm(hwnd: HWND, p: &Palette) {
    let dark = BOOL::from(p.is_dark && !p.is_high_contrast);
    let border = theme::rgb_to_colorref(p.dwm_border);
    let caption = theme::rgb_to_colorref(p.dwm_caption);
    // SAFETY: live UI-owned HWND; DWM copies typed DWORD attributes synchronously.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(20),
            (&dark as *const BOOL).cast(),
            4,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(34),
            (&border as *const u32).cast(),
            4,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(35),
            (&caption as *const u32).cast(),
            4,
        );
    }
}
pub(super) fn apply_native(hwnd: HWND, p: &Palette, diag: &SharedDiagnostics) {
    oriel_shell::dark_mode::set_app(p.is_dark, p.is_high_contrast);
    oriel_shell::dark_mode::apply_window(hwnd, p.is_dark && !p.is_high_contrast);
    refresh_edits(hwnd);
    if let Some(reason) = oriel_shell::dark_mode::take_failure() {
        record(diag, "native_dark_unavailable", &[("reason", reason)]);
    }
}

impl App {
    pub(super) fn apply_theme(&mut self, s: Arc<PaletteSnapshot>) {
        if s.generation <= self.appearance.generation {
            return;
        }
        #[cfg(not(feature = "release"))]
        let started = Instant::now();
        note_rebuild();
        theme::apply(s.palette, s.generation);
        self.appearance = s.clone();
        apply_window_dwm(self.hwnd, &s.palette);
        if self.first_frame {
            apply_native(self.hwnd, &s.palette, &self.diag);
        }
        #[cfg(not(feature = "release"))]
        let native_ms = started.elapsed().as_secs_f64() * 1000.;
        // Uploaded image pixels and shadow masks do not depend on the palette.
        // Preserve them; the render path reads fresh paint tokens each frame.
        self.sidebar.relocalize();
        self.tabs.text.clear();
        self.tabs.tooltip = None;
        self.tool_caption = None;
        self.relocalize_command_bar();
        self.refresh_help();
        self.relocalize_palette();
        self.shelf.relocalize();
        #[cfg(not(feature = "release"))]
        let text_ms = started.elapsed().as_secs_f64() * 1000. - native_ms;
        let strings = self.language.strings;
        self.each_pane(|p, _| {
            p.s.preview.retheme(s.palette.is_dark, strings);
            p.s.home_page.relocalize();
            p.s.recycle.relocalize();
            p.s.log_page.relocalize();
        });
        self.win.preview_theme = Some(s.palette.is_dark);
        self.quick_look_theme(s.palette.is_dark);
        dialogs::retheme();
        changed(self, true);
        #[cfg(not(feature = "release"))]
        record(
            &self.diag,
            "theme_apply_steps",
            &[
                ("native_ms", &format!("{native_ms:.3}")),
                ("text_ms", &format!("{text_ms:.3}")),
                (
                    "views_ms",
                    &format!(
                        "{:.3}",
                        started.elapsed().as_secs_f64() * 1000. - native_ms - text_ms
                    ),
                ),
            ],
        );
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn test_theme(&mut self, step: &str) {
        if step == "state" {
            let s = &self.appearance;
            let config = state()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .accent_config
                .clone();
            record(
                &self.diag,
                "theme_state",
                &[
                    ("name", s.name),
                    ("base", s.base),
                    ("accent", &format!("#{:06X}", s.palette.accent.rgb)),
                    (
                        "custom_theme",
                        if matches!(s.name, "system" | "light" | "dark") {
                            ""
                        } else {
                            s.name
                        },
                    ),
                    ("custom_accent", &config.1),
                    (
                        "accent_override",
                        &(!s.palette.is_high_contrast
                            && config.0
                            && theme::parse_accent_hex(&config.1).is_some())
                        .to_string(),
                    ),
                    ("dwm_border", &format!("#{:06X}", s.palette.dwm_border)),
                    ("path_alpha", &s.palette.path_highlight.alpha.to_string()),
                    ("hc", &s.palette.is_high_contrast.to_string()),
                    ("zebra", &s.palette.zebra_enabled.to_string()),
                    ("generation", &s.generation.to_string()),
                ],
            );
        } else if let Some(raw) = step.strip_prefix("accent:") {
            self.test_accent(raw);
        } else if let Some(name) = step
            .strip_prefix("set:")
            .or_else(|| matches!(step, "light" | "dark").then_some(step))
        {
            let _ = self.store.set("Theme", name.into());
        }
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn test_accent(&mut self, raw: &str) {
        let raw = raw.strip_prefix("set:").unwrap_or(raw);
        if raw == "off" {
            let _ = self.store.set("UseCustomAccent", false.into());
        } else if let Some(ac) = theme::parse_accent_hex(raw) {
            let normalized = if ac.alpha == 255 {
                format!("#{:06X}", ac.rgb)
            } else {
                format!("#{:02X}{:06X}", ac.alpha, ac.rgb)
            };
            let _ = self.store.set("CustomAccentColor", normalized.into());
            let _ = self.store.set("UseCustomAccent", true.into());
        }
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn test_system_theme(&mut self, step: &str) {
        {
            let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(v) = step
                .strip_prefix("dark:")
                .filter(|v| matches!(*v, "0" | "1"))
            {
                s.overrides.dark = Some(v == "1");
            } else if let Some(v) = step.strip_prefix("hcset:") {
                s.overrides.hc_set = match v {
                    "aquatic" => Some(("aquatic", SysColors::AQUATIC_HIGH_CONTRAST)),
                    "desert" => Some(("desert", SysColors::DESERT_HIGH_CONTRAST)),
                    "dusk" => Some(("dusk", SysColors::DUSK_HIGH_CONTRAST)),
                    "nightsky" => Some(("nightsky", SysColors::NIGHT_SKY_HIGH_CONTRAST)),
                    "default" => None,
                    _ => return,
                };
                s.hc_set_changed = true;
            } else if let Some(v) = step.strip_prefix("hc:").filter(|v| matches!(*v, "0" | "1")) {
                s.overrides.hc = Some(v == "1");
            } else if let Some(v) = step
                .strip_prefix("anim:")
                .filter(|v| matches!(*v, "0" | "1"))
            {
                s.overrides.animations = Some(v == "1");
            } else if let Some(v) = step
                .strip_prefix("accent:")
                .map(|v| v.strip_prefix('#').unwrap_or(v))
                .filter(|v| v.len() == 6)
            {
                if let Ok(rgb) = u32::from_str_radix(v, 16) {
                    s.overrides.accent = Some(rgb);
                }
            } else {
                return;
            }
        }
        refresh(None, None, false);
        if step.starts_with("anim:") {
            hub::settings_message(super::settings_window::Message::AnimationsChanged);
            super::onboarding::animations_changed();
        }
    }
}

struct EditBrush(HBRUSH);
impl Drop for EditBrush {
    fn drop(&mut self) {
        // SAFETY: this thread owns the brush; painting only borrows it synchronously.
        unsafe {
            let _ = DeleteObject(self.0);
        }
    }
}
thread_local! { static EDIT_BRUSH: RefCell<Option<(u64,u32,EditBrush)>> = const { RefCell::new(None) }; }
pub(super) fn edit_brush(wp: WPARAM) -> LRESULT {
    edit_brush_background(wp, theme::palette().content)
}
pub(super) fn edit_brush_background(wp: WPARAM, background: theme::PaintColor) -> LRESULT {
    let p = theme::palette();
    EDIT_BRUSH.with_borrow_mut(|slot| {
        if slot
            .as_ref()
            .is_none_or(|(g, rgb, _)| *g != theme::generation() || *rgb != background.rgb)
        {
            // SAFETY: only this UI thread uses this owned GDI brush; last paint has finished.
            unsafe {
                *slot = Some((
                    theme::generation(),
                    background.rgb,
                    EditBrush(CreateSolidBrush(COLORREF(theme::rgb_to_colorref(
                        background.rgb,
                    )))),
                ));
            }
        }
        // SAFETY: WM_CTLCOLOREDIT supplies a borrowed HDC for this synchronous paint.
        unsafe {
            SetTextColor(
                HDC(wp.0 as _),
                COLORREF(theme::rgb_to_colorref(p.text_primary.rgb)),
            );
            SetBkColor(
                HDC(wp.0 as _),
                COLORREF(theme::rgb_to_colorref(background.rgb)),
            );
        }
        LRESULT(slot.as_ref().map_or(0, |(_, _, b)| b.0 .0 as isize))
    })
}
pub(super) fn refresh_edits(hwnd: HWND) {
    // SAFETY: enumerating only our child HWNDs. Callback invalidates, never borrows App.
    unsafe {
        let _ = EnumChildWindows(hwnd, Some(invalidate_edit), LPARAM(0));
    }
}
unsafe extern "system" fn invalidate_edit(hwnd: HWND, _: LPARAM) -> BOOL {
    // SAFETY: EnumChildWindows supplies each live child; invalidation is asynchronous.
    unsafe {
        let mut class = [0u16; 16];
        let n = GetClassNameW(hwnd, &mut class) as usize;
        if class
            .get(..n)
            .is_some_and(|c| String::from_utf16_lossy(c).eq_ignore_ascii_case("edit"))
        {
            oriel_shell::dark_mode::apply_window(hwnd, oriel_shell::dark_mode::is_active());
        }
        let _ = InvalidateRect(hwnd, None, true);
    }
    BOOL(1)
}

#[cfg(test)]
mod accent_frame_tests {
    use super::*;
    fn request(generation: u64, color: &str) -> AccentRequest {
        (generation, "light".into(), true, color.into())
    }
    #[test]
    fn frame_retains_last_generation_and_new_values_queued_during_a_rebuild() {
        let mut s = State::default();
        assert_eq!(s.stage_accent(request(1, "#110000")), Some(true));
        for i in 2..=100 {
            assert_eq!(
                s.stage_accent(request(i, &format!("#{i:06X}"))),
                Some(false)
            );
        }
        assert_eq!(s.stage_accent(request(20, "#220000")), None);
        let in_flight = s.accent_frame.take().unwrap();
        assert_eq!(in_flight.0, 100);
        assert_eq!(s.stage_accent(request(101, "#330000")), Some(true));
        // Finishing the old frame never removes the newly queued frame.
        s.config_generation = in_flight.0;
        assert_eq!(s.accent_frame.take().unwrap().0, 101);
        s.config_generation = 102; // a newer theme/toggle applied immediately
        assert_eq!(s.stage_accent(request(101, "#440000")), None);
        assert!(!s.accent_frame.is_pending());
    }
}

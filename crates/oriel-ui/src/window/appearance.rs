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
}
struct Pending {
    waiting: HashSet<registry::WindowNo>,
    windows: usize,
    name: &'static str,
    started: Instant,
}
#[derive(Default)]
struct State {
    snapshot: Option<Arc<PaletteSnapshot>>,
    system: SystemState,
    overrides: Overrides,
    pending: BTreeMap<u64, Pending>,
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
fn effective(state: &State, name: &str) -> Palette {
    let sys = state.system;
    let hc = match state.overrides.hc {
        Some(false) => None,
        Some(true) => Some(sys.hc.unwrap_or(SysColors::DARK_HIGH_CONTRAST)),
        None => sys.hc,
    };
    theme::resolve(
        name,
        state.overrides.dark.unwrap_or(sys.dark),
        state.overrides.accent.or(sys.accent),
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
pub(super) fn refresh(name: Option<&str>, system_changed: bool) {
    static REFRESH: Mutex<()> = Mutex::new(());
    let _serial = REFRESH.lock().unwrap_or_else(|e| e.into_inner());
    let snapshot = {
        let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
        let Some(old) = s.snapshot.clone() else {
            return;
        };
        if system_changed {
            s.system = read_system();
        }
        let name = name.map(theme::theme_name).unwrap_or(old.name);
        let palette = effective(&s, name);
        if name == old.name && palette == old.palette {
            return;
        }
        let next = Arc::new(PaletteSnapshot {
            palette,
            name,
            base: if palette.is_dark { "dark" } else { "light" },
            generation: old.generation + 1,
        });
        s.snapshot = Some(next.clone());
        next
    };
    hub::with_settings_targets(|targets| {
        let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
        let mut pending = Pending {
            waiting: HashSet::new(),
            windows: 0,
            name: snapshot.name,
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
    refresh(None, true);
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
pub(super) fn apply_window_dwm(hwnd: HWND, p: &Palette) {
    let dark = BOOL::from(p.is_dark);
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

impl App {
    pub(super) fn apply_theme(&mut self, s: Arc<PaletteSnapshot>) {
        if s.generation <= self.appearance.generation {
            return;
        }
        theme::apply(s.palette, s.generation);
        self.appearance = s.clone();
        apply_window_dwm(self.hwnd, &s.palette);
        self.g.clear_bitmaps();
        self.sidebar.relocalize();
        self.tabs.text.clear();
        self.tabs.tooltip = None;
        self.tool_caption = None;
        self.relocalize_command_bar();
        self.refresh_help();
        self.relocalize_palette();
        self.shelf.relocalize();
        let strings = self.language.strings;
        self.each_pane(|p, _| {
            p.s.preview.retheme(s.palette.is_dark, strings);
            p.s.home_page.relocalize();
            p.s.recycle.relocalize();
            p.s.log_page.relocalize();
        });
        self.win.preview_theme = Some(s.palette.is_dark);
        self.quick_look_theme(s.palette.is_dark);
        self.split.multi_accent = Some(s.palette.accent.rgb);
        refresh_edits(self.hwnd);
        dialogs::retheme();
        changed(self, true);
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn test_theme(&mut self, step: &str) {
        if step == "state" {
            let s = &self.appearance;
            record(
                &self.diag,
                "theme_state",
                &[
                    ("name", s.name),
                    ("base", s.base),
                    ("accent", &format!("#{:06X}", s.palette.accent.rgb)),
                    ("hc", &s.palette.is_high_contrast.to_string()),
                    ("zebra", &s.palette.zebra_enabled.to_string()),
                    ("generation", &s.generation.to_string()),
                ],
            );
        } else if let Some(name) = step
            .strip_prefix("set:")
            .or_else(|| matches!(step, "light" | "dark").then_some(step))
        {
            let _ = self.store.set("Theme", name.into());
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
            } else if let Some(v) = step.strip_prefix("hc:").filter(|v| matches!(*v, "0" | "1")) {
                s.overrides.hc = Some(v == "1");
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
        refresh(None, false);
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
thread_local! { static EDIT_BRUSH: RefCell<Option<(u64,EditBrush)>> = const { RefCell::new(None) }; }
pub(super) fn edit_brush(wp: WPARAM) -> LRESULT {
    let p = theme::palette();
    EDIT_BRUSH.with_borrow_mut(|slot| {
        if slot.as_ref().is_none_or(|(g, _)| *g != theme::generation()) {
            // SAFETY: only this UI thread uses this owned GDI brush; last paint has finished.
            unsafe {
                *slot = Some((
                    theme::generation(),
                    EditBrush(CreateSolidBrush(COLORREF(theme::rgb_to_colorref(
                        p.content.rgb,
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
                COLORREF(theme::rgb_to_colorref(p.content.rgb)),
            );
        }
        LRESULT(slot.as_ref().map_or(0, |(_, b)| b.0 .0 as isize))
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
        let _ = InvalidateRect(hwnd, None, true);
    }
    BOOL(1)
}

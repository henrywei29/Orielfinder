//! View modes with the legacy persisted integers (spec 03 §1, 04 "视图模式枚举与归属"),
//! startup-preference rules (03 §1.2 / §17), Ctrl+wheel stepping (03 §15.3) and the
//! density / zoom row metrics (03 §15, 12 "排版与字号层级"). Pure; no UI or Win32.
use crate::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ViewMode {
    MillerColumns = 0,
    Details = 1,
    IconSmall = 2,
    IconMedium = 3,
    IconLarge = 4,
    IconExtraLarge = 5,
    Home = 6,
    Settings = 7,
    List = 8,
    ActionLog = 9,
    RecycleBin = 10,
}

/// Ctrl+wheel order: wheel up moves right (more visual), wheel down moves left.
pub const WHEEL_SEQUENCE: [ViewMode; 7] = [
    ViewMode::MillerColumns,
    ViewMode::Details,
    ViewMode::List,
    ViewMode::IconSmall,
    ViewMode::IconMedium,
    ViewMode::IconLarge,
    ViewMode::IconExtraLarge,
];

/// Startup view when no valid `viewMode` is stored.
pub const STARTUP_DEFAULT: ViewMode = ViewMode::MillerColumns;

pub const KEY_VIEW_MODE: &str = "viewMode";
pub const KEY_ICON_SIZE: &str = "iconSize";
pub const KEY_LAST_FOLDER_VIEW: &str = "lastUsedFolderViewMode";

impl ViewMode {
    pub const ALL: [ViewMode; 11] = [
        ViewMode::MillerColumns,
        ViewMode::Details,
        ViewMode::IconSmall,
        ViewMode::IconMedium,
        ViewMode::IconLarge,
        ViewMode::IconExtraLarge,
        ViewMode::Home,
        ViewMode::Settings,
        ViewMode::List,
        ViewMode::ActionLog,
        ViewMode::RecycleBin,
    ];
    pub fn value(self) -> i64 {
        self as i64
    }
    /// Unknown integers are rejected (legacy `Enum.IsDefined`).
    pub fn from_i64(value: i64) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.value() == value)
    }
    pub fn is_icon(self) -> bool {
        matches!(
            self,
            Self::IconSmall | Self::IconMedium | Self::IconLarge | Self::IconExtraLarge
        )
    }
    pub fn icon_pixel_size(self) -> u32 {
        match self {
            Self::IconSmall => 16,
            Self::IconLarge => 96,
            Self::IconExtraLarge => 256,
            _ => 48,
        }
    }
    /// Browsing views over a folder listing (0..5 and 8).
    pub fn is_folder_view(self) -> bool {
        matches!(self, Self::MillerColumns | Self::Details | Self::List) || self.is_icon()
    }
    /// Home / Settings / ActionLog / RecycleBin are never written as the startup view.
    pub fn is_startup_persistable(self) -> bool {
        self.is_folder_view()
    }
    /// Legacy shortcut text: Ctrl+1 Miller, Ctrl+2 Details, Ctrl+3 List, Ctrl+4 every icon size.
    pub fn shortcut_text(self) -> &'static str {
        match self {
            Self::MillerColumns => "Ctrl+1",
            Self::Details => "Ctrl+2",
            Self::List => "Ctrl+3",
            m if m.is_icon() => "Ctrl+4",
            _ => "",
        }
    }
    /// One Ctrl+wheel notch (delta sign only). A mode outside the sequence starts
    /// at Miller; both ends clamp.
    pub fn wheel_step(self, up: bool) -> Self {
        let index = WHEEL_SEQUENCE.iter().position(|&m| m == self).unwrap_or(0);
        let next = if up {
            (index + 1).min(WHEEL_SEQUENCE.len() - 1)
        } else {
            index.saturating_sub(1)
        };
        WHEEL_SEQUENCE[next]
    }
}

/// Persisted view preferences (keys camelCase like the other v2 settings).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewPrefs {
    /// Current view of the (single) pane.
    pub mode: ViewMode,
    /// Last icon size, target of Ctrl+4 (2..5).
    pub icon_size: ViewMode,
    /// Last view the user explicitly chose for folders ("follow last view", 03 §17).
    pub last_folder_view: Option<ViewMode>,
}
impl Default for ViewPrefs {
    fn default() -> Self {
        Self {
            mode: STARTUP_DEFAULT,
            icon_size: ViewMode::IconMedium,
            last_folder_view: None,
        }
    }
}
fn stored(settings: &Settings, key: &str) -> Option<ViewMode> {
    let value = settings.number_value(key)?;
    (value.fract() == 0.0)
        .then(|| ViewMode::from_i64(value as i64))
        .flatten()
}
impl ViewPrefs {
    /// Home has no folder memory. This fallback does not overwrite an existing
    /// pane's view; callers use it only when leaving Home for another folder.
    pub fn home_fallback(settings: &Settings) -> ViewMode {
        match settings.get_i64("DefaultViewMode").unwrap_or(0) {
            1 => ViewMode::Details,
            2 => ViewMode::List,
            3 => ViewMode::IconMedium,
            4 => settings
                .get_i64(KEY_LAST_FOLDER_VIEW)
                .and_then(ViewMode::from_i64)
                .filter(|m| m.is_folder_view())
                .unwrap_or(STARTUP_DEFAULT),
            _ => STARTUP_DEFAULT,
        }
    }
    /// Invalid, missing or non-persistable stored values are ignored.
    pub fn load(settings: &Settings) -> Self {
        let mut prefs = Self::default();
        if let Some(mode) = stored(settings, KEY_VIEW_MODE)
            .or_else(|| stored(settings, "LeftViewMode"))
            .filter(|m| m.is_startup_persistable())
        {
            prefs.mode = mode;
        }
        if let Some(size) = stored(settings, KEY_ICON_SIZE).filter(|m| m.is_icon()) {
            prefs.icon_size = size;
        }
        prefs.last_folder_view =
            stored(settings, KEY_LAST_FOLDER_VIEW).filter(|m| m.is_folder_view());
        if prefs.mode.is_icon() {
            prefs.icon_size = prefs.mode;
        }
        prefs
    }
    /// The mode Ctrl+1..4 selects (`digit` 1..=4).
    pub fn shortcut(&self, digit: u8) -> Option<ViewMode> {
        match digit {
            1 => Some(ViewMode::MillerColumns),
            2 => Some(ViewMode::Details),
            3 => Some(ViewMode::List),
            4 => Some(self.icon_size),
            _ => None,
        }
    }
    /// Applies a switch; `explicit` = the user chose it (key, wheel, menu), which is
    /// the only time `lastUsedFolderViewMode` changes. Returns false for a no-op.
    pub fn switch(&mut self, mode: ViewMode, explicit: bool) -> bool {
        if mode == self.mode {
            return false;
        }
        self.mode = mode;
        if mode.is_icon() {
            self.icon_size = mode;
        }
        if explicit && mode.is_folder_view() {
            self.last_folder_view = Some(mode);
        }
        true
    }
    /// Writes the keys; the startup view is written only for persistable modes.
    pub fn store(&self, settings: &mut Settings) {
        if self.mode.is_startup_persistable() {
            settings.set_number(KEY_VIEW_MODE, self.mode.value() as f64);
        }
        settings.set_number(KEY_ICON_SIZE, self.icon_size.value() as f64);
        if let Some(mode) = self.last_folder_view {
            settings.set_number(KEY_LAST_FOLDER_VIEW, mode.value() as f64);
        }
    }
}

pub const KEY_DENSITY: &str = "density";
pub const KEY_ZOOM: &str = "iconFontScale";
pub const KEY_LIST_COLUMN_WIDTH: &str = "listColumnWidth";
pub const MAX_ZOOM: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    Compact,
    Comfortable,
    Spacious,
}
impl Density {
    pub const ALL: [Density; 3] = [Density::Compact, Density::Comfortable, Density::Spacious];
    pub fn key(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Comfortable => "comfortable",
            Self::Spacious => "spacious",
        }
    }
    pub fn spacing(self) -> f32 {
        match self {
            Self::Compact => 0.0,
            Self::Comfortable => 2.0,
            Self::Spacious => 4.0,
        }
    }
}
/// `Density` setting → spacing (DIP): named levels, or a numeric string clamped to
/// 0..12; anything else is the default 2 (comfortable).
pub fn density_spacing(value: Option<&str>) -> f32 {
    let Some(value) = value.map(str::trim) else {
        return 2.0;
    };
    if let Some(d) = Density::ALL.into_iter().find(|d| d.key() == value) {
        return d.spacing();
    }
    match value.parse::<f32>() {
        Ok(v) if v.is_finite() => v.clamp(0.0, 12.0),
        _ => 2.0,
    }
}
/// Zoom level (`IconFontScale`): non-finite → 0, clamped to 0..5, fractions allowed.
pub fn zoom_level(value: Option<f64>) -> f32 {
    match value {
        Some(v) if v.is_finite() => (v as f32).clamp(0.0, MAX_ZOOM),
        _ => 0.0,
    }
}
/// List item width in DIP (`ListColumnWidth`, default 250).
pub fn list_column_width(value: Option<f64>) -> f32 {
    match value {
        Some(v) if v.is_finite() => (v as f32).clamp(150.0, 500.0),
        _ => 250.0,
    }
}

/// Item metrics in DIP for every list view; at zoom 0 / comfortable they equal M2's
/// Details numbers (row 28, name 13, secondary 12, icon font 20).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub spacing: f32,
    pub zoom: f32,
    pub row: f32,
    pub item_font: f32,
    pub secondary_font: f32,
    pub icon_font: f32,
}
impl Metrics {
    pub fn level(&self) -> i32 {
        self.zoom.round().clamp(0., 5.) as i32
    }
    pub fn item_font_xl(&self) -> f32 {
        14. + self.zoom
    }
    pub fn address_font(&self) -> f32 {
        11. + self.zoom
    }
    pub fn address_icon_font(&self) -> f32 {
        13. + self.zoom
    }
    pub fn miller_column_width(&self) -> f32 {
        220. + 6. * self.zoom
    }
    pub fn sidebar_default_width(&self) -> f32 {
        200. + 6. * self.level() as f32
    }
    pub fn chrome_font(&self, baseline: f32) -> f32 {
        (baseline + self.level() as f32).max(7.)
    }
    pub fn new(spacing: f32, zoom: f32) -> Self {
        let icon_font = 20.0 + zoom;
        Self {
            spacing,
            zoom,
            // Row = IconFontSize + 4 + 2 × spacing (03 §15.1): 24 / 28 / 32 at zoom 0.
            row: (icon_font + 4.0 + 2.0 * spacing).round(),
            item_font: 13.0 + zoom,
            secondary_font: 12.0 + zoom,
            icon_font,
        }
    }
    pub fn from_settings(settings: &Settings) -> Self {
        Self::new(
            density_spacing(settings.get_string(KEY_DENSITY).as_deref()),
            zoom_level(settings.get_f64(KEY_ZOOM)),
        )
    }
    /// The named density this spacing equals, if any (for menu check marks).
    pub fn density(&self) -> Option<Density> {
        Density::ALL
            .into_iter()
            .find(|d| d.spacing() == self.spacing)
    }
}
impl Default for Metrics {
    fn default() -> Self {
        Self::new(2.0, 0.0)
    }
}

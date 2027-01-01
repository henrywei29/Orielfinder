//! Reusable settings/dialog controls. Pure state, geometry and token-based painting;
//! native EDITs, clocks, capture, cursors and timers belong to `window`.
pub mod color;
mod layout;
mod paint;
use crate::theme::PaintColor;
use color::{format_hex, parse_hex, Hsv};
pub use layout::{Card, CardRow, PageLayout};
use oriel_core::{
    catalogue::Key as TextKey,
    json::Value,
    settings::{schema, Settings},
};
pub use paint::{
    button_paint, button_width, card_label_rect, control_box_rect, edit_box_rect,
    edit_content_rect, toggle_paint, ButtonPaint, ControlText, RowStyle, TogglePaint, Visual,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Tab(bool),
    Up,
    Down,
    Left,
    Right,
    Space,
    Enter,
    Esc,
    Home,
    End,
    PageUp,
    PageDown,
    AltDown,
    F4,
    Char(char),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Page {
    General,
    Recommended,
    Appearance,
    Browsing,
    Sidebar,
    Search,
    Downloads,
    Tools,
    Shortcuts,
    Advanced,
    About,
    OpenSource,
    #[cfg(not(feature = "release"))]
    Gallery,
}
impl Page {
    pub const COUNT: usize = Self::ALL.len() + cfg!(not(feature = "release")) as usize;
    pub const ALL: [Self; 12] = [
        Self::General,
        Self::Recommended,
        Self::Appearance,
        Self::Browsing,
        Self::Sidebar,
        Self::Search,
        Self::Downloads,
        Self::Tools,
        Self::Shortcuts,
        Self::Advanced,
        Self::About,
        Self::OpenSource,
    ];
    pub fn id(self) -> &'static str {
        #[cfg(not(feature = "release"))]
        if self == Self::Gallery {
            return "gallery";
        }
        [
            "general",
            "recommended",
            "appearance",
            "browsing",
            "sidebar",
            "search",
            "downloads",
            "tools",
            "shortcuts",
            "advanced",
            "about",
            "opensource",
        ][self as usize]
    }
    pub fn parse(id: &str) -> Option<Self> {
        #[cfg(not(feature = "release"))]
        if id == "gallery" {
            return Some(Self::Gallery);
        }
        Self::ALL.into_iter().find(|p| p.id() == id)
    }
    pub fn from_index(index: usize) -> Option<Self> {
        #[cfg(not(feature = "release"))]
        if index == Self::Gallery as usize {
            return Some(Self::Gallery);
        }
        Self::ALL.get(index).copied()
    }
    pub fn title(self) -> TextKey {
        #[cfg(not(feature = "release"))]
        if self == Self::Gallery {
            return TextKey::Settings_GalleryTitle;
        }
        [
            TextKey::Settings_NavGeneral,
            TextKey::Settings_NavRecommended,
            TextKey::Settings_NavAppearance,
            TextKey::Settings_NavBrowsing,
            TextKey::Settings_SidebarNav,
            TextKey::Shortcut_Search,
            TextKey::KnownFolder_Downloads,
            TextKey::Settings_NavTools,
            TextKey::Settings_NavShortcuts,
            TextKey::Settings_NavAdvanced,
            TextKey::Settings_NavAbout,
            TextKey::Settings_NavOpenSource,
        ][self as usize]
    }
    pub fn glyph(self) -> u16 {
        #[cfg(not(feature = "release"))]
        if self == Self::Gallery {
            return 0xe713;
        }
        [
            0xe713, 0xe734, 0xe790, 0xe8b7, 0xe700, 0xe721, 0xe896, 0xe90f, 0xe765, 0xe115, 0xe946,
            0xe943,
        ][self as usize]
    }
}
#[derive(Clone, Copy, Debug)]
pub enum NavRow {
    Header(TextKey),
    Page(Page),
    Separator,
}
impl NavRow {
    pub fn height(self, level: f32) -> f32 {
        match self {
            Self::Header(_) => 36. + level,
            Self::Page(_) => 36. + level,
            Self::Separator => 20.,
        }
    }
    pub fn focusable(self) -> bool {
        matches!(self, Self::Page(_))
    }
    pub fn data(self, name: &str, selected: Page) -> Accessibility {
        Accessibility {
            role: if self.focusable() {
                Role::TabItem
            } else {
                Role::Group
            },
            name: name.into(),
            value: if let Self::Page(page) = self {
                (page == selected).to_string()
            } else {
                String::new()
            },
            enabled: true,
        }
    }
}
pub const NAV_ROWS: [NavRow; Page::ALL.len() + 4] = [
    NavRow::Header(TextKey::Settings_NavGroupSettings),
    NavRow::Page(Page::General),
    NavRow::Page(Page::Recommended),
    NavRow::Page(Page::Appearance),
    NavRow::Header(TextKey::Settings_NavGroupBrowser),
    NavRow::Page(Page::Browsing),
    NavRow::Page(Page::Sidebar),
    NavRow::Header(TextKey::Settings_NavGroupAdvanced),
    NavRow::Page(Page::Search),
    NavRow::Page(Page::Downloads),
    NavRow::Page(Page::Tools),
    NavRow::Page(Page::Shortcuts),
    NavRow::Page(Page::Advanced),
    NavRow::Separator,
    NavRow::Page(Page::About),
    NavRow::Page(Page::OpenSource),
];
/// Navigation text bounds are measured once by DirectWrite; this origin keeps
/// fonts with different ascent/descent on the same row centre line.
pub fn nav_text_rect(row: [f32; 4], bounds: [f32; 4]) -> [f32; 4] {
    [
        row[0],
        (row[1] + row[3] - bounds[1] - bounds[3]) * 0.5,
        row[2],
        row[3],
    ]
}
pub fn nav_colors(
    p: crate::theme::Palette,
    selected: bool,
    hover: bool,
) -> (PaintColor, PaintColor) {
    if p.is_high_contrast && (selected || hover) {
        return (p.list_selected, p.selected_text);
    }
    (
        if selected {
            p.bg_selected
        } else if hover {
            p.bg_hover
        } else {
            PaintColor::TRANSPARENT
        },
        p.row_text(selected, hover),
    )
}
pub struct Navigation {
    pub page: Page,
    pub built: [bool; Page::COUNT],
}
impl Default for Navigation {
    fn default() -> Self {
        Self {
            page: Page::General,
            built: [false; Page::COUNT],
        }
    }
}
impl Navigation {
    pub fn visit(&mut self, page: Page) -> bool {
        self.page = page;
        !std::mem::replace(&mut self.built[page as usize], true)
    }
    pub fn move_by(&mut self, delta: isize) -> Page {
        self.page = if let Some(index) = Page::ALL.iter().position(|p| *p == self.page) {
            Page::ALL[index.saturating_add_signed(delta).min(Page::ALL.len() - 1)]
        } else if delta < 0 {
            Page::OpenSource
        } else {
            Page::General
        };
        self.page
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    TabItem,
    Toggle,
    ComboBox,
    Slider,
    RadioButton,
    Button,
    Edit,
    Hyperlink,
    Text,
    Group,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accessibility {
    pub role: Role,
    pub name: String,
    pub value: String,
    pub enabled: bool,
}
#[derive(Clone, Copy, Debug)]
pub enum ButtonStyle {
    Normal,
    Accent,
    Danger,
}
pub enum Kind {
    Toggle(bool),
    Combo(Combo),
    Slider(Slider),
    Radio(Radio),
    ColorBox(Hsv),
    Hue(Hsv),
    Button(ButtonStyle),
    TextBox(TextBox),
    Info {
        warning: bool,
        closable: bool,
        closed: bool,
    },
    Hyperlink,
    Swatch(PaintColor),
    Text,
    Group,
}
pub struct Control {
    pub id: String,
    pub name: String,
    /// Optional row label distinct from the button's caption / accessible name.
    pub row_label: Option<String>,
    pub spoken_name: Option<String>,
    /// Replaces the button caption with an icon. `glyph` sits beside the row label.
    pub button_icon: Option<u16>,
    pub glyph: Option<u16>,
    pub description: String,
    pub tooltip: String,
    pub enabled: bool,
    pub visible: bool,
    pub badge: String,
    pub binding: Option<&'static str>,
    pub kind: Kind,
}
impl Control {
    pub fn new(id: &str, name: &str, kind: Kind) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            row_label: None,
            spoken_name: None,
            button_icon: None,
            glyph: None,
            description: String::new(),
            tooltip: String::new(),
            enabled: true,
            visible: true,
            badge: String::new(),
            binding: None,
            kind,
        }
    }
    pub fn stacked_action(&self, width: f32) -> bool {
        self.glyph.is_some()
            && width
                < if matches!(self.kind, Kind::Toggle(_)) {
                    224.
                } else {
                    360.
                }
    }
    pub fn glyph_indent(&self) -> f32 {
        if self.glyph.is_some() {
            32.
        } else {
            0.
        }
    }
    pub fn height(&self, width: f32, level: f32, density: f32) -> f32 {
        match &self.kind {
            Kind::ColorBox(_) => 238.,
            Kind::Combo(c) if c.row_height > Combo::ROW_HEIGHT => 144. + level * 3.,
            Kind::Radio(radio) => {
                86. + radio.items.len().div_ceil(Radio::columns(width)) as f32 * 94.
            }
            _ => 82. + level * 3. + density,
        }
    }
    pub fn click(&mut self, point: [f32; 2], rect: [f32; 4], now: u64) -> bool {
        if !self.enabled {
            return false;
        }
        match &mut self.kind {
            Kind::Slider(slider) => slider.drag(point[0], rect[2] - 220., 155.),
            Kind::Radio(radio) => {
                let selected = (0..radio.items.len()).find(|i| {
                    let r = Radio::card_rect(*i, rect);
                    point[0] >= r[0] && point[0] < r[2] && point[1] >= r[1] && point[1] < r[3]
                });
                if let Some(index) = selected {
                    let changed = radio.selected != index;
                    radio.selected = index;
                    changed
                } else {
                    false
                }
            }
            _ => self.key(Key::Space, now),
        }
    }
    pub fn toggle(
        id: &'static str,
        name: &str,
        description: &str,
        key: &'static str,
        value: bool,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            row_label: None,
            spoken_name: None,
            button_icon: None,
            glyph: None,
            description: description.into(),
            tooltip: String::new(),
            enabled: true,
            visible: true,
            badge: String::new(),
            binding: Some(schema::find(key).expect("registered control setting").key),
            kind: Kind::Toggle(value),
        }
    }
    pub fn focusable(&self) -> bool {
        self.visible
            && self.enabled
            && !matches!(
                self.kind,
                Kind::Text
                    | Kind::Group
                    | Kind::Swatch(_)
                    | Kind::Info {
                        closable: false,
                        ..
                    }
                    | Kind::Info { closed: true, .. }
            )
    }
    pub fn tooltip_text(&self) -> &str {
        if self.tooltip.is_empty() {
            &self.description
        } else {
            &self.tooltip
        }
    }
    pub fn value(&self) -> Value {
        match &self.kind {
            Kind::Toggle(v) => Value::Bool(*v),
            Kind::Combo(c) => c.values.get(c.selected).cloned().unwrap_or_else(|| {
                Value::String(c.items.get(c.selected).cloned().unwrap_or_default())
            }),
            Kind::Slider(s) => Value::from(s.value),
            Kind::Radio(r) => {
                Value::String(r.values().get(r.selected).cloned().unwrap_or_default())
            }
            Kind::ColorBox(hsv) | Kind::Hue(hsv) => format_hex(hsv.rgb()).into(),
            Kind::TextBox(t) => Value::String(t.committed.clone()),
            _ => Value::String(String::new()),
        }
    }
    pub fn data(&self) -> Accessibility {
        let role = match self.kind {
            Kind::Toggle(_) => Role::Toggle,
            Kind::Combo(_) => Role::ComboBox,
            Kind::Slider(_) => Role::Slider,
            Kind::Radio(_) => Role::RadioButton,
            Kind::ColorBox(_) | Kind::Hue(_) => Role::Slider,
            Kind::Button(_) => Role::Button,
            Kind::TextBox(_) => Role::Edit,
            Kind::Hyperlink => Role::Hyperlink,
            Kind::Group => Role::Group,
            _ => Role::Text,
        };
        let value = match &self.kind {
            Kind::TextBox(t) => t.text.clone(),
            Kind::Combo(c) => c.items.get(c.selected).cloned().unwrap_or_default(),
            Kind::ColorBox(h) => format!("S {:.0}%, V {:.0}%", h.s * 100., h.v * 100.),
            Kind::Hue(h) => format!("{:.0}°", h.h),
            _ => match self.value() {
                Value::String(s) => s,
                v => v.to_string(),
            },
        };
        Accessibility {
            role,
            name: self.spoken_name.as_ref().unwrap_or(&self.name).clone(),
            value,
            enabled: self.enabled,
        }
    }
    pub fn key(&mut self, key: Key, now_ms: u64) -> bool {
        if !self.enabled {
            return false;
        }
        match &mut self.kind {
            Kind::Toggle(v) if matches!(key, Key::Enter | Key::Space) => {
                *v = !*v;
                true
            }
            Kind::Combo(c) => c.key(key, now_ms),
            Kind::Slider(s) => s.key(key),
            Kind::Radio(r) => r.key(key),
            Kind::TextBox(t) => match key {
                Key::Enter => t.commit(),
                Key::Esc => {
                    t.revert();
                    false
                }
                Key::Char(ch) => {
                    t.text.push(ch);
                    false
                }
                _ => false,
            },
            Kind::Button(_) | Kind::Hyperlink => matches!(key, Key::Enter | Key::Space),
            Kind::Info {
                closable: true,
                closed,
                ..
            } if matches!(key, Key::Enter | Key::Space) => {
                *closed = true;
                true
            }
            _ => false,
        }
    }
    pub fn set_value(&mut self, value: &Value) -> bool {
        let before = self.value();
        match (&mut self.kind, value) {
            (Kind::Toggle(v), Value::Bool(b)) => *v = *b,
            (Kind::Slider(s), v) => {
                if let Some(n) = v.as_f64() {
                    s.set(n);
                }
            }
            (Kind::Combo(c), value) => {
                let index = if c.values.is_empty() {
                    value
                        .as_str()
                        .and_then(|s| c.items.iter().position(|v| v == s))
                } else {
                    c.values.iter().position(|v| v == value)
                };
                if let Some(i) = index {
                    c.selected = i;
                    c.highlight = i;
                    if c.open {
                        c.reveal_highlight();
                    }
                }
            }
            (Kind::Radio(r), Value::String(s)) => {
                if let Some(i) = r.values().iter().position(|v| v == s) {
                    r.selected = i;
                }
            }
            (Kind::ColorBox(h) | Kind::Hue(h), Value::String(s)) => {
                if let Some(rgb) = parse_hex(s) {
                    h.sync_rgb(rgb);
                }
            }
            (Kind::TextBox(t), Value::String(s)) => {
                t.text.clone_from(s);
                t.committed.clone_from(s);
            }
            _ => {}
        }
        before != self.value()
    }
}
pub fn next_focus(controls: &[Control], current: Option<usize>, reverse: bool) -> Option<usize> {
    let count = controls.len();
    if count == 0 {
        return None;
    }
    let from = current.unwrap_or(if reverse { 0 } else { count - 1 });
    (1..=count)
        .map(|n| {
            if reverse {
                (from + count - n) % count
            } else {
                (from + n) % count
            }
        })
        .find(|i| controls[*i].focusable())
}
pub fn row_rect(
    controls: &[Control],
    index: usize,
    width: f32,
    level: f32,
    density: f32,
) -> [f32; 4] {
    let top = controls
        .iter()
        .take(index)
        .map(|c| c.height(width, level, density) + 12.)
        .sum::<f32>();
    let height = controls
        .get(index)
        .map_or(0., |c| c.height(width, level, density));
    [0., top, width, top + height]
}
pub fn content_height(controls: &[Control], width: f32, level: f32, density: f32) -> f32 {
    controls
        .iter()
        .map(|c| c.height(width, level, density) + 12.)
        .sum::<f32>()
        + 20.
}
#[derive(Default)]
pub struct Binding {
    pub loading: bool,
}
impl Binding {
    pub fn load(&mut self, controls: &mut [Control], settings: &Settings) {
        self.loading = true;
        for c in controls {
            if let Some(mut value) = c.binding.and_then(|k| settings.get(k)) {
                if matches!(
                    c.binding,
                    Some("Tab1StartupViewMode" | "Tab2StartupViewMode")
                ) && matches!(value.as_i64(), Some(2 | 4 | 5))
                {
                    value = 3.into();
                }
                if c.binding == Some("Language") && value.as_str() == Some("zh") {
                    value = "zh-Hans".into();
                }
                if c.binding == Some("density") {
                    value =
                        f64::from(oriel_core::view_mode::density_spacing(value.as_str())).into();
                } else if c.binding == Some("iconFontScale") && matches!(c.kind, Kind::Slider(_)) {
                    value = (value.as_f64().unwrap_or(0.) + 13.).into();
                }
                c.set_value(&value);
            }
        }
        self.loading = false;
    }
    pub fn change(&self, c: &Control) -> Option<(&'static str, Value)> {
        if self.loading || !c.enabled {
            return None;
        }
        let key = c.binding?;
        let value = match key {
            "density" => number_string(c.value().as_f64()?).into(),
            "iconFontScale" if matches!(c.kind, Kind::Slider(_)) => {
                Value::from(c.value().as_f64()? - 13.)
            }
            "listColumnWidth" => Value::from(c.value().as_f64()?.round() as i64),
            _ => c.value(),
        };
        Some((key, value))
    }
}
pub fn number_string(n: f64) -> String {
    format!("{n:.2}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}
pub fn density_label(n: f64) -> String {
    format!("{n:.1} px")
}
pub fn slider_label(slider: &Slider) -> String {
    if slider.step.fract() == 0. {
        format!("{:.0}", slider.value)
    } else {
        number_string(slider.value)
    }
}
#[derive(Clone)]
pub struct ControlImage {
    pub size: [u32; 2],
    pub stride: u32,
    pub pixels: std::sync::Arc<[u8]>,
}

pub struct Combo {
    pub items: Vec<String>,
    /// Localised display labels and persisted values have independent identities.
    pub values: Vec<Value>,
    pub selected: usize,
    pub highlight: usize,
    pub open: bool,
    pub scroll: Scroll,
    pub previews: Vec<Option<ControlImage>>,
    pub row_height: f32,
    prefix: String,
    last_type: Option<u64>,
}
impl Combo {
    pub const ROW_HEIGHT: f32 = 32.;
    pub fn new(items: Vec<String>, selected: usize) -> Self {
        let selected = selected.min(items.len().saturating_sub(1));
        let mut scroll = Scroll::default();
        scroll.layout(
            items.len() as f32 * Self::ROW_HEIGHT,
            items.len().min(8) as f32 * Self::ROW_HEIGHT,
        );
        Self {
            items,
            values: Vec::new(),
            selected,
            highlight: selected,
            open: false,
            scroll,
            previews: Vec::new(),
            row_height: Self::ROW_HEIGHT,
            prefix: String::new(),
            last_type: None,
        }
    }
    pub fn with_values(items: Vec<String>, values: Vec<Value>) -> Self {
        debug_assert_eq!(items.len(), values.len());
        Self {
            values,
            ..Self::new(items, 0)
        }
    }
    /// Returns a committed value change. Navigation in the popup is provisional.
    pub fn key(&mut self, key: Key, now: u64) -> bool {
        if !self.open {
            if matches!(key, Key::AltDown | Key::F4 | Key::Enter | Key::Space)
                && !self.items.is_empty()
            {
                self.open = true;
                self.highlight = self.selected;
                self.scroll.jump(self.selected as f32 * self.row_height);
                self.prefix.clear();
                self.last_type = None;
            }
            return false;
        }
        let last = self.items.len().saturating_sub(1);
        match key {
            Key::Enter | Key::Space => {
                self.open = false;
                let changed = self.selected != self.highlight;
                self.selected = self.highlight;
                return changed;
            }
            Key::Esc | Key::F4 | Key::AltDown => {
                self.open = false;
                return false;
            }
            Key::Up => self.highlight = self.highlight.saturating_sub(1),
            Key::Down => self.highlight = (self.highlight + 1).min(last),
            Key::Home => self.highlight = 0,
            Key::End => self.highlight = last,
            Key::PageUp => self.highlight = self.highlight.saturating_sub(self.visible_rows()),
            Key::PageDown => self.highlight = (self.highlight + self.visible_rows()).min(last),
            Key::Char(c) if !c.is_control() => {
                if self.last_type.is_none_or(|t| now.saturating_sub(t) >= 1000) {
                    self.prefix.clear();
                }
                self.last_type = Some(now);
                self.prefix.extend(c.to_lowercase());
                if let Some(i) = self
                    .items
                    .iter()
                    .position(|s| s.to_lowercase().starts_with(&self.prefix))
                {
                    self.highlight = i;
                } else {
                    return false;
                }
            }
            _ => return false,
        }
        self.reveal_highlight();
        false
    }
    /// Layout supplies the available client height; a popup shows at most 8 rows.
    pub fn layout(&mut self, client_height: f32) {
        let viewport = self.popup_height(client_height);
        let changed = self.scroll.viewport != viewport;
        self.scroll
            .layout(self.items.len() as f32 * self.row_height, viewport);
        if changed && self.open {
            self.reveal_highlight();
        }
    }
    fn popup_height(&self, client_height: f32) -> f32 {
        (self.items.len().min(8) as f32 * self.row_height).min(client_height.max(0.))
    }
    fn visible_rows(&self) -> usize {
        (self.scroll.viewport / self.row_height).floor().max(1.) as usize
    }
    fn reveal_highlight(&mut self) {
        let top = self.highlight as f32 * self.row_height;
        self.scroll.reveal(top, top + self.row_height);
    }
    /// `y` is relative to the popup top, before applying its pixel scroll offset.
    pub fn hit_row(&self, y: f32) -> Option<usize> {
        if !y.is_finite() || y < 0. || y >= self.scroll.viewport {
            return None;
        }
        let index = ((y + self.scroll.offset) / self.row_height) as usize;
        (index < self.items.len()).then_some(index)
    }
    pub fn hover(&mut self, y: f32) -> bool {
        let Some(index) = self.hit_row(y) else {
            return false;
        };
        let changed = self.highlight != index;
        self.highlight = index;
        changed
    }
    pub fn popup(&self, anchor: [f32; 4], client: [f32; 2]) -> [f32; 4] {
        let height = self.popup_height(client[1]);
        let top = if anchor[3] + height <= client[1] {
            anchor[3]
        } else {
            (anchor[1] - height).max(0.)
        };
        [
            anchor[0].max(0.),
            top,
            anchor[2].min(client[0]),
            top + height,
        ]
    }
    pub fn first_visible(&self) -> usize {
        (self.scroll.offset / self.row_height) as usize
    }
}
pub struct Slider {
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub large: f64,
    pub value: f64,
}
impl Slider {
    pub fn new(min: f64, max: f64, step: f64, large: f64, value: f64) -> Self {
        let mut s = Self {
            min,
            max: max.max(min),
            step: step.max(f64::EPSILON),
            large: large.max(step),
            value: min,
        };
        s.set(value);
        s
    }
    pub fn set(&mut self, value: f64) -> bool {
        if !value.is_finite() {
            return false;
        }
        let value = (self.min + ((value - self.min) / self.step).round() * self.step)
            .clamp(self.min, self.max);
        let changed = (self.value - value).abs() > self.step * 0.0001;
        self.value = value;
        changed
    }
    pub fn key(&mut self, key: Key) -> bool {
        let v = match key {
            Key::Right | Key::Up => self.value + self.step,
            Key::Left | Key::Down => self.value - self.step,
            Key::PageUp => self.value + self.large,
            Key::PageDown => self.value - self.large,
            Key::Home => self.min,
            Key::End => self.max,
            _ => return false,
        };
        self.set(v)
    }
    pub fn drag(&mut self, x: f32, left: f32, width: f32) -> bool {
        self.set(
            self.min
                + f64::from(((x - left) / width.max(1.)).clamp(0., 1.)) * (self.max - self.min),
        )
    }
}
pub struct Radio {
    pub items: Vec<String>,
    pub values: Vec<String>,
    pub selected: usize,
    pub previews: Vec<PaintColor>,
    pub theme_previews: std::sync::Arc<[crate::theme::ThemePreview]>,
    geometry: std::sync::Arc<[[f32; 4]]>,
    geometry_width: f32,
}
impl Radio {
    pub fn columns(width: f32) -> usize {
        (((width - 32. + 12.) / 168.).floor() as usize).max(1)
    }
    pub fn card_rect(index: usize, bounds: [f32; 4]) -> [f32; 4] {
        let columns = Self::columns(bounds[2] - bounds[0]);
        let x = bounds[0] + 16. + (index % columns) as f32 * 168.;
        let y = bounds[1] + 74. + (index / columns) as f32 * 94.;
        [x, y, x + 156., y + 82.]
    }
    pub fn new(items: Vec<String>, selected: usize) -> Self {
        let selected = selected.min(items.len().saturating_sub(1));
        Self {
            items,
            values: Vec::new(),
            selected,
            previews: Vec::new(),
            theme_previews: Default::default(),
            geometry: Default::default(),
            geometry_width: 0.,
        }
    }
    pub fn values(&self) -> &[String] {
        if self.values.is_empty() {
            &self.items
        } else {
            &self.values
        }
    }
    pub fn layout(&mut self, width: f32) {
        if self.geometry_width != width || self.geometry.len() != self.items.len() {
            self.geometry = (0..self.items.len())
                .map(|i| Self::card_rect(i, [0., 0., width, 0.]))
                .collect::<Vec<_>>()
                .into();
            self.geometry_width = width;
        }
    }
    pub fn inherit_geometry(&mut self, old: &Self) {
        if old.items.len() == self.items.len() {
            self.geometry = old.geometry.clone();
            self.geometry_width = old.geometry_width;
        }
    }
    pub fn rect(&self, index: usize, bounds: [f32; 4]) -> [f32; 4] {
        if let Some(r) = self
            .geometry
            .get(index)
            .filter(|_| self.geometry_width == bounds[2] - bounds[0])
        {
            [
                bounds[0] + r[0],
                bounds[1] + r[1],
                bounds[0] + r[2],
                bounds[1] + r[3],
            ]
        } else {
            Self::card_rect(index, bounds)
        }
    }
    pub fn key(&mut self, key: Key) -> bool {
        let next = match key {
            Key::Left | Key::Up => self.selected.saturating_sub(1),
            Key::Right | Key::Down => (self.selected + 1).min(self.items.len().saturating_sub(1)),
            Key::Home => 0,
            Key::End => self.items.len().saturating_sub(1),
            _ => return false,
        };
        let changed = self.selected != next;
        self.selected = next;
        changed
    }
}
pub struct TextBox {
    pub text: String,
    pub committed: String,
    pub placeholder: String,
    /// The box takes all the room of the control, whose name is not shown.
    pub fill_slot: bool,
    /// What the user has written makes no sense. The tooltip says what is wrong.
    pub invalid: bool,
}
impl TextBox {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.into(),
            committed: text.into(),
            placeholder: String::new(),
            fill_slot: false,
            invalid: false,
        }
    }
    pub fn commit(&mut self) -> bool {
        let changed = self.text != self.committed;
        self.committed.clone_from(&self.text);
        changed
    }
    pub fn revert(&mut self) {
        self.text.clone_from(&self.committed);
    }
}
#[derive(Default)]
pub struct Scroll {
    pub offset: f32,
    pub target: f32,
    pub max: f32,
    pub viewport: f32,
    pub content: f32,
    axis: crate::views::scroll::Axis,
    now_ms: f64,
}
impl Scroll {
    fn sync(&mut self) {
        self.offset = self.axis.position;
        self.target = self.axis.target;
    }
    pub fn layout(&mut self, content: f32, viewport: f32) {
        self.content = content.max(0.);
        self.viewport = viewport.max(0.);
        self.max = (self.content - self.viewport).max(0.);
        self.axis.clamp(self.max);
        self.sync();
    }
    pub fn animating(&self) -> bool {
        self.offset != self.target
    }
    pub fn jump(&mut self, value: f32) {
        self.axis.jump(value, self.max);
        self.sync();
    }
    /// Compatibility input in DIPs, driven by the relative tick clock.
    pub fn wheel(&mut self, delta: f32, animate: bool) {
        self.scroll_by(delta, 120, animate, self.now_ms);
    }
    /// Raw Win32 input. Returns a target change when animated, otherwise movement.
    pub fn wheel_at(&mut self, raw_delta: i16, animate: bool, now_ms: f64) -> bool {
        let step = f32::from(raw_delta) / 120. * 96.;
        self.scroll_by(step, raw_delta, animate, now_ms)
    }
    fn scroll_by(&mut self, step: f32, raw_delta: i16, animate: bool, now_ms: f64) -> bool {
        let target = (self.target - step).clamp(0., self.max);
        self.now_ms = now_ms;
        if !animate {
            let old = self.offset;
            self.jump(target);
            return self.offset != old;
        }
        if target == self.target {
            return false;
        }
        self.axis.wheel(target, raw_delta, now_ms, self.max);
        self.sync();
        true
    }
    pub fn tick(&mut self) -> bool {
        self.tick_dt(16.)
    }
    pub fn tick_dt(&mut self, dt_ms: f32) -> bool {
        self.tick_at(self.now_ms + f64::from(dt_ms.max(0.)))
    }
    /// Reports visible movement, including the final frame. Use animating() to rearm.
    pub fn tick_at(&mut self, now_ms: f64) -> bool {
        let old = self.offset;
        self.now_ms = now_ms;
        self.axis.tick(now_ms);
        self.sync();
        old != self.offset
    }
    pub fn key(&mut self, key: Key) -> bool {
        let v = match key {
            Key::PageDown => self.offset + self.viewport * 0.9,
            Key::PageUp => self.offset - self.viewport * 0.9,
            Key::Home => 0.,
            Key::End => self.max,
            _ => return false,
        };
        self.jump(v);
        true
    }
    pub fn reveal(&mut self, top: f32, bottom: f32) {
        let value = if top < self.offset {
            top
        } else if bottom > self.offset + self.viewport {
            bottom - self.viewport
        } else {
            self.offset
        };
        self.jump(value);
    }
}

#[cfg(test)]
mod tests;

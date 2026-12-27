//! Spec 12 paint tokens. Windows reads and broadcasts live in window::appearance.
use std::cell::Cell;
pub mod badges;
mod custom;
pub mod viewer;

/// Shared geometry in device-independent pixels.
pub mod metrics {
    pub const CONTROL_RADIUS: f32 = 6.;
    pub const ROW_RADIUS: f32 = 4.;
    pub const ROW_INSET: f32 = 4.;
    pub const POPUP_RADIUS: f32 = 8.;
    pub const CARD_RADIUS: f32 = 10.;
    pub const FIELD_PADDING: f32 = 8.;
    pub const SEARCH_ICON_SIZE: f32 = 12.;
    pub const ICON_GAP: f32 = 4.;
    pub const SLIDER_RADIUS: f32 = 1.5;
    pub const TAG_LEFT: f32 = 2.;
    pub const TAG_WIDTH: f32 = 3.;
    pub const TAG_HEIGHT: f32 = 14.;
    pub const TAG_RADIUS: f32 = TAG_WIDTH / 2.;
    pub const TAG_DOT_SIZE: f32 = 9.;
    pub const TAG_DOT_OFFSET: f32 = 3.;
}

/// Preview colours always come from the corresponding palette, without a user's override.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemePreview {
    pub left: [PaintColor; 4],
    pub right: Option<[PaintColor; 4]>,
}
pub fn theme_preview(name: &str, system_accent: Option<u32>) -> ThemePreview {
    let colors = |p: Palette| [p.bg_mica, p.bg_layer1, p.text_primary, p.accent];
    ThemePreview {
        left: colors(resolve(
            if name == "system" { "light" } else { name },
            false,
            system_accent,
            None,
        )),
        right: (name == "system").then(|| colors(resolve("dark", true, system_accent, None))),
    }
}
/// Spectrum endpoints are colour data, not UI chrome colours.
pub const PICKER_WHITE: PaintColor = PaintColor::opaque(0xFFFFFF);
pub const PICKER_BLACK: PaintColor = PaintColor::opaque(0);
pub const PICKER_HUES: [PaintColor; 7] = [
    PaintColor::opaque(0xFF0000),
    PaintColor::opaque(0xFFFF00),
    PaintColor::opaque(0x00FF00),
    PaintColor::opaque(0x00FFFF),
    PaintColor::opaque(0x0000FF),
    PaintColor::opaque(0xFF00FF),
    PaintColor::opaque(0xFF0000),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaintColor {
    pub rgb: u32,
    pub alpha: u8,
}
impl PaintColor {
    pub const TRANSPARENT: Self = Self::rgba(0, 0);
    pub const fn opaque(rgb: u32) -> Self {
        Self::rgba(rgb, 255)
    }
    pub const fn rgba(rgb: u32, alpha: u8) -> Self {
        Self {
            rgb: rgb & 0xFFFFFF,
            alpha,
        }
    }
    pub fn alpha_f32(self) -> f32 {
        self.alpha as f32 / 255.
    }
    /// Composite onto an opaque RGB surface, e.g. a GDI EDIT background.
    pub fn blend_over(self, base: u32) -> u32 {
        let a = u32::from(self.alpha);
        [16, 8, 0].into_iter().fold(0, |out, shift| {
            out | (((((base >> shift) & 255) * (255 - a) + ((self.rgb >> shift) & 255) * a) / 255)
                << shift)
        })
    }
}
impl From<PaintColor> for oriel_render::Paint {
    fn from(c: PaintColor) -> Self {
        Self {
            rgb: c.rgb,
            opacity: c.alpha_f32(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SysColors {
    pub window: u32,
    pub window_text: u32,
    pub highlight: u32,
    pub highlight_text: u32,
    pub button_face: u32,
    pub button_text: u32,
    pub gray_text: u32,
    pub hot_light: u32,
}
impl SysColors {
    pub const AQUATIC_HIGH_CONTRAST: Self = Self {
        window: 0x202020,
        window_text: 0xFFFFFF,
        highlight: 0x8EE3F0,
        highlight_text: 0x263B50,
        button_face: 0x202020,
        button_text: 0xFFFFFF,
        gray_text: 0xA6A6A6,
        hot_light: 0x75E9FC,
    };
    pub const DESERT_HIGH_CONTRAST: Self = Self {
        window: 0xFFFAEF,
        window_text: 0x3D3D3D,
        highlight: 0x903909,
        highlight_text: 0xFFF5E3,
        button_face: 0xFFFAEF,
        button_text: 0x202020,
        gray_text: 0x676767,
        hot_light: 0x1C5E75,
    };
    pub const DUSK_HIGH_CONTRAST: Self = Self {
        window: 0x2D3236,
        window_text: 0xFFFFFF,
        highlight: 0xA1BFDE,
        highlight_text: 0x212D3B,
        button_face: 0x2D3236,
        button_text: 0xB6F6F0,
        gray_text: 0xA6A6A6,
        hot_light: 0x70EBDE,
    };
    pub const NIGHT_SKY_HIGH_CONTRAST: Self = Self {
        window: 0x000000,
        window_text: 0xFFFFFF,
        highlight: 0xD6B4FD,
        highlight_text: 0x2B2B2B,
        button_face: 0x000000,
        button_text: 0xFFEE32,
        gray_text: 0xA6A6A6,
        hot_light: 0x8080FF,
    };
    /// Dev simulation on a normal desktop uses Windows' dark contrast colours.
    pub const DARK_HIGH_CONTRAST: Self = Self {
        window: 0,
        window_text: 0xFFFFFF,
        highlight: 0x1AEBFF,
        highlight_text: 0,
        button_face: 0,
        button_text: 0xFFFFFF,
        gray_text: 0x3FF23F,
        hot_light: 0xFFFF00,
    };
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptionPalette {
    pub fg: PaintColor,
    pub hover_fg: PaintColor,
    pub hover_bg: PaintColor,
    pub pressed_fg: PaintColor,
    pub pressed_bg: PaintColor,
    pub inactive_fg: PaintColor,
}
/// Spec 11 HSL derivations for the M9.6 controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlTokens {
    pub toggle_on: PaintColor,
    pub toggle_on_hover: PaintColor,
    pub toggle_on_pressed: PaintColor,
    pub toggle_off: PaintColor,
    pub toggle_knob: PaintColor,
    pub slider_track: PaintColor,
    pub slider_fill: PaintColor,
    pub slider_thumb: PaintColor,
    pub radio: PaintColor,
    pub radio_hover: PaintColor,
    pub radio_pressed: PaintColor,
    pub check_box: PaintColor,
    pub check_box_hover: PaintColor,
    pub check_box_pressed: PaintColor,
    pub accent_button: PaintColor,
    pub accent_button_hover: PaintColor,
    pub accent_button_pressed: PaintColor,
    pub accent_button_disabled: PaintColor,
    pub accent_button_text: PaintColor,
    pub danger_button: PaintColor,
    pub danger_button_hover: PaintColor,
    pub danger_button_pressed: PaintColor,
    pub danger_button_text: PaintColor,
    pub accent_text_primary: PaintColor,
    pub accent_text_secondary: PaintColor,
    pub accent_text_tertiary: PaintColor,
    pub accent_text_disabled: PaintColor,
    pub hyperlink: PaintColor,
    pub hyperlink_hover: PaintColor,
    pub hyperlink_pressed: PaintColor,
    pub progress: PaintColor,
    pub progress_hover: PaintColor,
    pub accent_light: [PaintColor; 3],
    pub accent_dark: [PaintColor; 3],
}
impl ControlTokens {
    fn new(accent: PaintColor, hover: PaintColor, track: PaintColor) -> Self {
        let dim = PaintColor::rgba(accent.rgb, 0xB3);
        let light = [0.15, 0.30, 0.45].map(|d| PaintColor::opaque(hsl_lightness(accent.rgb, d)));
        Self {
            toggle_on: accent,
            toggle_on_hover: hover,
            toggle_on_pressed: dim,
            toggle_off: track,
            toggle_knob: PaintColor::opaque(0xFFFFFF),
            slider_track: track,
            slider_fill: accent,
            slider_thumb: accent,
            radio: accent,
            radio_hover: hover,
            radio_pressed: dim,
            check_box: accent,
            check_box_hover: hover,
            check_box_pressed: dim,
            accent_button: accent,
            accent_button_hover: hover,
            accent_button_pressed: dim,
            accent_button_disabled: dim,
            accent_button_text: PaintColor::opaque(0xFFFFFF),
            danger_button: PaintColor::opaque(0xC42B1C),
            danger_button_hover: PaintColor::opaque(0xD1342A),
            danger_button_pressed: PaintColor::opaque(0xA4261B),
            danger_button_text: PaintColor::opaque(0xFFFFFF),
            accent_text_primary: light[2],
            accent_text_secondary: light[1],
            accent_text_tertiary: light[1],
            accent_text_disabled: dim,
            hyperlink: light[1],
            hyperlink_hover: light[2],
            hyperlink_pressed: accent,
            progress: accent,
            progress_hover: hover,
            accent_light: light,
            accent_dark: [-0.15, -0.30, -0.45]
                .map(|d| PaintColor::opaque(hsl_lightness(accent.rgb, d))),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub bg_mica: PaintColor,
    pub bg_layer1: PaintColor,
    pub bg_layer2: PaintColor,
    pub bg_layer3: PaintColor,
    pub bg_layer2_transparent: PaintColor,
    pub accent: PaintColor,
    pub accent_hover: PaintColor,
    pub accent_dim: PaintColor,
    pub on_accent: PaintColor,
    pub text_primary: PaintColor,
    pub text_secondary: PaintColor,
    pub text_tertiary: PaintColor,
    pub text_disabled: PaintColor,
    pub scrollbar_thumb: PaintColor,
    pub selected_text: PaintColor,
    pub hover_text: PaintColor,
    pub hyperlink: PaintColor,
    pub chrome: PaintColor,
    pub matte: PaintColor,
    pub content: PaintColor,
    pub card: PaintColor,
    pub menu_background: PaintColor,
    pub flyout_background: PaintColor,
    pub dialog_background: PaintColor,
    pub bg_hover: PaintColor,
    pub bg_active: PaintColor,
    pub bg_selected: PaintColor,
    pub bg_selected_hover: PaintColor,
    pub path_highlight: PaintColor,
    pub list_selected: PaintColor,
    pub list_selected_pointer_over: PaintColor,
    pub list_selected_pressed: PaintColor,
    pub focus_visual: PaintColor,
    pub focus_stroke_width: f32,
    pub textbox_focus_border: PaintColor,
    pub selection_rect_fill: PaintColor,
    pub selection_rect_stroke: PaintColor,
    pub border_subtle: PaintColor,
    pub border_card: PaintColor,
    pub border_control: PaintColor,
    pub column_shadow: PaintColor,
    pub sidebar_shadow: PaintColor,
    pub zebra: PaintColor,
    pub zebra_enabled: bool,
    pub home_card_shadow_opacity: f32,
    pub soft_shadow_opacity: f32,
    pub toolbar_hover: PaintColor,
    pub toolbar_pressed: PaintColor,
    pub tab_folder_icon: PaintColor,
    pub miller_grip_hover: PaintColor,
    pub drag_target_row: PaintColor,
    pub scrim_help: PaintColor,
    pub scrim_modal: PaintColor,
    pub danger_caption_close: PaintColor,
    pub danger_caption_close_pressed: PaintColor,
    pub danger_caption_close_fg: PaintColor,
    pub danger_toast: PaintColor,
    pub caption: CaptionPalette,
    pub dwm_border: u32,
    pub dwm_caption: u32,
    pub is_dark: bool,
    pub is_high_contrast: bool,
}
impl Palette {
    /// HC disabled ink is always the opaque system GrayText colour. Other
    /// themes retain the caller's colour and existing opacity calculation.
    pub fn disabled_ink(self, ink: PaintColor, enabled: bool) -> PaintColor {
        if self.is_high_contrast && !enabled {
            self.text_disabled
        } else {
            ink
        }
    }
    pub fn disabled_opacity(self, enabled: bool, faded: f32) -> f32 {
        if enabled || self.is_high_contrast {
            1.
        } else {
            faded
        }
    }
    pub fn settings_link_text(self, hover: bool, pressed: bool) -> PaintColor {
        let t = self.controls();
        let state = if pressed {
            t.hyperlink_pressed
        } else if hover {
            t.hyperlink_hover
        } else {
            t.hyperlink
        };
        self.readable_accent(state, self.card)
            .unwrap_or(self.text_primary)
    }
    /// `preferred`, or another accent shade of this palette, for text on `surface`.
    /// Lightened shades can lose text contrast on a light surface.
    pub fn readable_accent(self, preferred: PaintColor, surface: PaintColor) -> Option<PaintColor> {
        let [darker, dark, darkest] = self.controls().accent_dark;
        [
            preferred,
            self.hyperlink,
            self.accent,
            darker,
            dark,
            darkest,
        ]
        .into_iter()
        .find(|color| contrast_ratio(*color, surface) >= 4.5)
    }
    pub fn settings_header_text(self) -> PaintColor {
        // Some custom palettes deliberately use low-contrast muted secondary
        // colours. Preserve those palettes, selecting their readable text token
        // for the small settings group headings when necessary.
        if contrast_ratio(self.text_secondary, self.chrome) >= 4.5 {
            self.text_secondary
        } else {
            self.text_primary
        }
    }
    /// Disabled explanations remain readable on both an opaque card and its
    /// disabled blend over mica; muted custom palettes use their readable ink.
    pub fn settings_reason_text(self) -> PaintColor {
        [
            self.text_secondary,
            self.text_primary,
            PaintColor::opaque(0),
            PaintColor::opaque(0xffffff),
        ]
        .into_iter()
        .find(|ink| {
            contrast_ratio(*ink, self.card) >= 4.5 && contrast_ratio(*ink, self.bg_mica) >= 4.5
        })
        .unwrap_or(self.text_primary)
    }
    /// A hint in a row of a list, such as its key combination. It is paler than the second
    /// line of the row, but stays readable on every background that a row can have.
    pub fn row_hint_text(self) -> PaintColor {
        const PALER: u8 = 217;
        const LEAST_CONTRAST: f64 = 3.0;
        let on_content = |color: PaintColor| PaintColor::opaque(color.blend_over(self.content.rgb));
        let backgrounds = [
            self.content,
            on_content(self.bg_hover),
            on_content(self.list_selected),
        ];
        let is_readable = |ink: &PaintColor| {
            backgrounds
                .iter()
                .all(|&background| contrast_ratio(*ink, background) >= LEAST_CONTRAST)
        };
        [
            PaintColor::rgba(self.text_tertiary.rgb, PALER),
            self.text_tertiary,
        ]
        .into_iter()
        .find(is_readable)
        // Some custom palettes are pale on purpose. The hint never gets stronger than the
        // text beside it.
        .unwrap_or(self.text_secondary)
    }
    pub fn light(system_accent: Option<u32>) -> Self {
        Self::normal(false, system_accent)
    }
    pub fn dark(system_accent: Option<u32>) -> Self {
        Self::normal(true, system_accent)
    }
    fn normal(dark: bool, system_accent: Option<u32>) -> Self {
        let c = PaintColor::opaque;
        let ac = system_accent.unwrap_or(if dark { 0x68A9FF } else { 0x1769D2 });
        let a = |alpha| PaintColor::rgba(ac, alpha);
        let neutral = if dark { 0xFFFFFF } else { 0 };
        let mica = c(if dark { 0x202124 } else { 0xFFFFFF });
        let layer1 = c(if dark { 0x26272B } else { 0xFFFFFF });
        let layer2 = c(if dark { 0x303136 } else { 0xF4F6F9 });
        let text = c(if dark { 0xF5F5F7 } else { 0x242428 });
        let matte = if dark { layer2 } else { layer1 };
        let control = PaintColor::rgba(neutral, 0x1A);
        Self {
            bg_mica: mica,
            bg_layer1: layer1,
            bg_layer2: layer2,
            bg_layer3: c(if dark { 0x3A3B41 } else { 0xE7E6E3 }),
            bg_layer2_transparent: PaintColor::rgba(if dark { 0x303136 } else { 0xF5F4F2 }, 0),
            accent: c(ac),
            accent_hover: c(system_accent.map_or(if dark { 0x8DBFFF } else { 0x0F58B8 }, rgb_hover)),
            accent_dim: a(0xB3),
            on_accent: c(0xFFFFFF),
            text_primary: text,
            text_secondary: c(if dark { 0xBCBEC5 } else { 0x62626A }),
            text_tertiary: c(if dark { 0x989BA5 } else { 0x6C6C75 }),
            text_disabled: c(if dark { 0x636670 } else { 0xA4A4AA }),
            scrollbar_thumb: c(if dark { 0x636670 } else { 0xA4A4AA }),
            selected_text: text,
            hover_text: text,
            hyperlink: c(ac),
            chrome: mica,
            matte,
            content: layer1,
            card: layer1,
            menu_background: matte,
            flyout_background: matte,
            dialog_background: layer1,
            bg_hover: a(0x0F),
            bg_active: a(0x1A),
            bg_selected: a(0x25),
            bg_selected_hover: a(0x30),
            path_highlight: a(0x60),
            list_selected: a(0x25),
            list_selected_pointer_over: a(0x30),
            list_selected_pressed: a(0x1A),
            focus_visual: a(0xB3),
            focus_stroke_width: 1.,
            textbox_focus_border: c(ac),
            selection_rect_fill: a(38),
            selection_rect_stroke: a(153),
            border_subtle: PaintColor::rgba(neutral, 0x0F),
            border_card: PaintColor::rgba(neutral, 0x14),
            border_control: control,
            column_shadow: PaintColor::rgba(0, if dark { 0x1C } else { 0x0C }),
            sidebar_shadow: PaintColor::rgba(0, if dark { 0x1C } else { 0x0C }),
            zebra: layer2,
            zebra_enabled: true,
            home_card_shadow_opacity: if dark { 0.75 } else { 0.28 },
            soft_shadow_opacity: if dark { 0.24 } else { 0.14 },
            toolbar_hover: PaintColor::rgba(neutral, if dark { 15 } else { 9 }),
            toolbar_pressed: PaintColor::rgba(neutral, if dark { 10 } else { 6 }),
            tab_folder_icon: c(0xFFD54F),
            miller_grip_hover: PaintColor::rgba(0x808080, 77),
            drag_target_row: PaintColor::rgba(0xFFFFFF, 20),
            scrim_help: PaintColor::rgba(0, 0x80),
            scrim_modal: PaintColor::rgba(0, 0x40),
            danger_caption_close: c(0xC42B1C),
            danger_caption_close_pressed: PaintColor::rgba(0xC42B1C, 0xE6),
            danger_caption_close_fg: c(0xFFFFFF),
            danger_toast: c(0xEB5757),
            caption: CaptionPalette {
                fg: c(if dark { 0xFFFFFF } else { 0x1A1A1A }),
                hover_fg: c(if dark { 0xFFFFFF } else { 0 }),
                hover_bg: PaintColor::rgba(neutral, if dark { 0x0F } else { 0x14 }),
                pressed_fg: c(if dark { 0xFFFFFF } else { 0 }),
                pressed_bg: PaintColor::rgba(neutral, if dark { 0x14 } else { 0x28 }),
                inactive_fg: c(if dark { 0x787878 } else { 0x8C8C8C }),
            },
            dwm_border: if dark { 0x202124 } else { 0xF1F0EE },
            dwm_caption: if dark { 0x202124 } else { 0xF1F0EE },
            is_dark: dark,
            is_high_contrast: false,
        }
    }
    pub fn high_contrast(sys: SysColors) -> Self {
        let c = PaintColor::opaque;
        let window = c(sys.window);
        let text = c(sys.window_text);
        let selected = c(sys.highlight);
        let face = c(sys.button_face);
        let mut p = Self::normal(lightness(sys.window) < 0.5, None);
        p.is_high_contrast = true;
        p.bg_mica = window;
        p.bg_layer1 = window;
        p.bg_layer2 = window;
        p.bg_layer3 = face;
        p.bg_layer2_transparent = PaintColor::TRANSPARENT;
        p.chrome = window;
        p.matte = window;
        p.content = window;
        p.card = window;
        p.menu_background = window;
        p.flyout_background = window;
        p.dialog_background = window;
        p.text_primary = text;
        p.text_secondary = text;
        p.text_tertiary = text;
        p.text_disabled = c(sys.gray_text);
        p.scrollbar_thumb = text;
        p.accent = selected;
        p.accent_hover = selected;
        p.accent_dim = selected;
        p.bg_hover = face;
        p.bg_active = face;
        p.bg_selected = face;
        p.bg_selected_hover = face;
        p.path_highlight = selected;
        p.list_selected = selected;
        p.list_selected_pointer_over = selected;
        p.list_selected_pressed = selected;
        p.selected_text = c(sys.highlight_text);
        p.on_accent = p.selected_text;
        p.hover_text = c(sys.button_text);
        p.hyperlink = c(sys.hot_light);
        p.focus_visual = selected;
        p.focus_stroke_width = 2.;
        p.textbox_focus_border = selected;
        p.selection_rect_fill = PaintColor::TRANSPARENT;
        p.selection_rect_stroke = selected;
        p.border_subtle = text;
        p.border_card = text;
        p.border_control = text;
        p.column_shadow = PaintColor::TRANSPARENT;
        p.sidebar_shadow = PaintColor::TRANSPARENT;
        p.zebra = window;
        p.zebra_enabled = false;
        p.home_card_shadow_opacity = 0.;
        p.soft_shadow_opacity = 0.;
        p.toolbar_hover = face;
        p.toolbar_pressed = face;
        p.tab_folder_icon = text;
        p.miller_grip_hover = selected;
        p.drag_target_row = selected;
        p.scrim_help = PaintColor::TRANSPARENT;
        p.scrim_modal = PaintColor::TRANSPARENT;
        p.caption = CaptionPalette {
            fg: text,
            hover_fg: c(sys.highlight_text),
            hover_bg: selected,
            pressed_fg: c(sys.highlight_text),
            pressed_bg: selected,
            inactive_fg: c(sys.gray_text),
        };
        p.dwm_border = sys.window;
        p.dwm_caption = sys.window;
        p
    }
    pub fn controls(self) -> ControlTokens {
        if !self.is_high_contrast {
            return ControlTokens::new(self.accent, self.accent_hover, self.border_control);
        }
        let selected = self.accent;
        let face = self.bg_layer3;
        let text = self.text_primary;
        let highlight_text = self.selected_text;
        let hot_light = self.hyperlink;
        ControlTokens {
            toggle_on: selected,
            toggle_on_hover: selected,
            toggle_on_pressed: selected,
            toggle_off: face,
            toggle_knob: highlight_text,
            slider_track: text,
            slider_fill: selected,
            slider_thumb: selected,
            radio: selected,
            radio_hover: selected,
            radio_pressed: selected,
            check_box: selected,
            check_box_hover: selected,
            check_box_pressed: selected,
            accent_button: selected,
            accent_button_hover: selected,
            accent_button_pressed: selected,
            accent_button_disabled: self.text_disabled,
            accent_button_text: highlight_text,
            danger_button: face,
            danger_button_hover: face,
            danger_button_pressed: face,
            danger_button_text: self.hover_text,
            accent_text_primary: text,
            accent_text_secondary: text,
            accent_text_tertiary: text,
            accent_text_disabled: self.text_disabled,
            hyperlink: hot_light,
            hyperlink_hover: hot_light,
            hyperlink_pressed: hot_light,
            progress: selected,
            progress_hover: selected,
            accent_light: [selected; 3],
            accent_dark: [selected; 3],
        }
    }
    pub fn row_text(self, selected: bool, hover: bool) -> PaintColor {
        if selected {
            self.selected_text
        } else if hover {
            self.hover_text
        } else {
            self.text_primary
        }
    }
    pub fn with_custom_accent(mut self, ac: PaintColor) -> Self {
        if self.is_high_contrast {
            return self;
        }
        let a = |alpha| PaintColor::rgba(ac.rgb, alpha);
        self.accent = ac;
        self.accent_hover = PaintColor::opaque(derive_accent_hover(ac.rgb));
        self.accent_dim = a(0xB3);
        self.bg_hover = a(0x0F);
        self.bg_active = a(0x1A);
        self.bg_selected = a(0x25);
        self.bg_selected_hover = a(0x30);
        self.path_highlight = a(0x20);
        self.list_selected = a(0x25);
        self.list_selected_pointer_over = a(0x30);
        self.list_selected_pressed = a(0x1A);
        self.focus_visual = self.accent_dim;
        self.textbox_focus_border = ac;
        self.selection_rect_fill = a(38);
        self.selection_rect_stroke = a(153);
        self.hyperlink = PaintColor::opaque(hsl_lightness(ac.rgb, 0.30));
        self
    }
}

pub fn contrast_ratio(foreground: PaintColor, background: PaintColor) -> f64 {
    let luma = |rgb: u32| {
        [16, 8, 0]
            .into_iter()
            .zip([0.2126, 0.7152, 0.0722])
            .map(|(shift, weight)| {
                let channel = f64::from((rgb >> shift) & 255) / 255.;
                weight
                    * if channel <= 0.04045 {
                        channel / 12.92
                    } else {
                        ((channel + 0.055) / 1.055).powf(2.4)
                    }
            })
            .sum::<f64>()
    };
    let a = luma(foreground.blend_over(background.rgb));
    let b = luma(background.rgb);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
pub fn parse_accent_hex(raw: &str) -> Option<PaintColor> {
    let raw = raw.trim();
    let raw = raw.strip_prefix('#').unwrap_or(raw);
    if !matches!(raw.len(), 6 | 8) || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(raw, 16).ok()?;
    Some(PaintColor::rgba(
        value,
        if raw.len() == 8 {
            (value >> 24) as u8
        } else {
            255
        },
    ))
}
pub fn derive_accent_hover(rgb: u32) -> u32 {
    hsl_lightness(rgb, if lightness(rgb) < 0.5 { 0.10 } else { -0.10 })
}
pub fn rgb_hover(rgb: u32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |out, shift| {
        out | ((((rgb >> shift) & 255) + 30).min(255) << shift)
    })
}
pub const fn abgr_to_rgb(value: u32) -> u32 {
    ((value & 255) << 16) | (value & 0xFF00) | ((value >> 16) & 255)
}
pub const fn argb_to_rgb(value: u32) -> u32 {
    value & 0xFFFFFF
}
pub const fn colorref_to_rgb(value: u32) -> u32 {
    abgr_to_rgb(value)
}
pub const fn rgb_to_colorref(value: u32) -> u32 {
    abgr_to_rgb(value)
}
fn lightness(rgb: u32) -> f64 {
    let c = [((rgb >> 16) & 255), ((rgb >> 8) & 255), (rgb & 255)];
    (*c.iter().max().unwrap_or(&0) + *c.iter().min().unwrap_or(&0)) as f64 / 510.
}
pub fn hsl_lightness(rgb: u32, delta: f64) -> u32 {
    let c = [16, 8, 0].map(|s| ((rgb >> s) & 255) as f64 / 255.);
    let max = c.into_iter().fold(0f64, f64::max);
    let min = c.into_iter().fold(1f64, f64::min);
    let l = (max + min) * 0.5;
    let next = (l + delta).clamp(0., 1.);
    let scale = if l <= 0. || l >= 1. {
        0.
    } else {
        (1. - (2. * next - 1.).abs()) / (1. - (2. * l - 1.).abs())
    };
    c.into_iter().zip([16, 8, 0]).fold(0, |out, (v, shift)| {
        out | (((((v - l) * scale + next).clamp(0., 1.) * 255.).round() as u32) << shift)
    })
}
#[derive(Clone, Debug)]
pub struct PaletteSnapshot {
    pub palette: Palette,
    pub name: &'static str,
    pub base: &'static str,
    pub generation: u64,
}
/// Opaque shortcut surfaces keep the same contrast on ordinary and zebra rows.
#[derive(Clone, Copy)]
pub struct ShortcutTokens {
    pub badge: PaintColor,
    pub key_text: PaintColor,
    pub notice: PaintColor,
    pub notice_text: PaintColor,
    pub warning_text: PaintColor,
}
impl Palette {
    pub fn shortcut_tokens(self) -> ShortcutTokens {
        let readable = |background, preferred| {
            [
                preferred,
                self.text_primary,
                PaintColor::opaque(badges::BLACK),
                PaintColor::opaque(badges::WHITE),
            ]
            .into_iter()
            .find(|c| contrast_ratio(*c, background) >= 4.5)
            .unwrap_or(self.text_primary)
        };
        let notice = PaintColor::opaque(
            PaintColor::rgba(self.accent.rgb, 24).blend_over(self.bg_layer2.rgb),
        );
        ShortcutTokens {
            badge: self.bg_layer2,
            key_text: readable(self.bg_layer2, self.accent),
            notice,
            notice_text: readable(notice, self.accent),
            warning_text: readable(notice, PaintColor::opaque(badges::WARNING)),
        }
    }
}
pub fn theme_name(name: &str) -> &'static str {
    match name {
        "light" => "light",
        "dark" => "dark",
        "solarized-light" => "solarized-light",
        "nord" => "nord",
        "onedark" => "onedark",
        "dracula" => "dracula",
        "tokyonight" => "tokyonight",
        "catppuccin" => "catppuccin",
        "gruvbox" => "gruvbox",
        "monokai" => "monokai",
        _ => "system",
    }
}
pub fn resolve(
    name: &str,
    system_dark: bool,
    accent: Option<u32>,
    high_contrast: Option<SysColors>,
) -> Palette {
    resolve_with_custom_accent(name, system_dark, accent, None, high_contrast)
}
pub fn resolve_with_custom_accent(
    name: &str,
    system_dark: bool,
    system_accent: Option<u32>,
    custom_accent: Option<PaintColor>,
    high_contrast: Option<SysColors>,
) -> Palette {
    if let Some(sys) = high_contrast {
        return Palette::high_contrast(sys);
    }
    let name = theme_name(name);
    let dark = match name {
        "system" => system_dark,
        "light" | "solarized-light" => false,
        _ => true,
    };
    let base = custom::palette(name).unwrap_or_else(|| {
        if dark {
            Palette::dark(system_accent)
        } else {
            Palette::light(system_accent)
        }
    });
    custom_accent.map_or(base, |ac| base.with_custom_accent(ac))
}
thread_local! { static CURRENT: Cell<Palette> = Cell::new(Palette::light(None)); static GENERATION: Cell<u64> = const { Cell::new(0) }; }
pub fn palette() -> Palette {
    CURRENT.get()
}
pub fn generation() -> u64 {
    GENERATION.get()
}
pub(crate) fn apply(palette: Palette, generation: u64) {
    CURRENT.set(palette);
    GENERATION.set(generation);
}
pub(crate) fn marquee_highlight() -> Option<u32> {
    let p = palette();
    p.is_high_contrast.then_some(p.accent.rgb)
}
pub fn zebra_enabled() -> bool {
    palette().zebra_enabled
}

#[cfg(test)]
mod hc_fixture_tests {
    use super::*;
    #[test]
    fn m915_hc_constants_equal_the_windows_theme_rgb_fixtures() {
        let mut colors = std::collections::HashMap::new();
        let mut section = "";
        for line in include_str!("../tests/fixtures/hc-colors.txt").lines() {
            if let Some(name) = line.strip_prefix("## ") {
                section = name.trim();
                continue;
            }
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            if !matches!(
                name,
                "Window"
                    | "WindowText"
                    | "Hilight"
                    | "HilightText"
                    | "ButtonFace"
                    | "ButtonText"
                    | "GrayText"
                    | "HotTrackingColor"
            ) {
                continue;
            }
            let rgb: Vec<u32> = value
                .split_whitespace()
                .map(|v| v.parse().unwrap())
                .collect();
            assert_eq!(rgb.len(), 3);
            assert!(rgb.iter().all(|v| *v <= 255));
            colors.insert((section, name), (rgb[0] << 16) | (rgb[1] << 8) | rgb[2]);
        }
        for (name, expected) in [
            ("hcblack", SysColors::AQUATIC_HIGH_CONTRAST),
            ("hcwhite", SysColors::DESERT_HIGH_CONTRAST),
            ("hc1", SysColors::DUSK_HIGH_CONTRAST),
            ("hc2", SysColors::NIGHT_SKY_HIGH_CONTRAST),
        ] {
            let c = |key| colors[&(name, key)];
            assert_eq!(
                expected,
                SysColors {
                    window: c("Window"),
                    window_text: c("WindowText"),
                    highlight: c("Hilight"),
                    highlight_text: c("HilightText"),
                    button_face: c("ButtonFace"),
                    button_text: c("ButtonText"),
                    gray_text: c("GrayText"),
                    hot_light: c("HotTrackingColor")
                }
            );
        }
    }
}

#[cfg(test)]
mod row_hint_tests {
    use super::*;

    /// How well the ink can be read on a plain, a hovered and a selected row.
    fn contrasts(palette: Palette, ink: PaintColor) -> [f64; 3] {
        [
            PaintColor::TRANSPARENT,
            palette.bg_hover,
            palette.list_selected,
        ]
        .map(|row| PaintColor::opaque(row.blend_over(palette.content.rgb)))
        .map(|background| contrast_ratio(ink, background))
    }

    fn weakest(palette: Palette, ink: PaintColor) -> f64 {
        contrasts(palette, ink).into_iter().fold(f64::MAX, f64::min)
    }

    #[test]
    fn in_the_light_and_dark_theme_hints_are_readable_and_paler_than_the_second_line() {
        for accent in [None, Some(0xFF5722), Some(0x00CC6A), Some(0x8E8CD8)] {
            for palette in [Palette::light(accent), Palette::dark(accent)] {
                let hint = contrasts(palette, palette.row_hint_text());
                let second_line = contrasts(palette, palette.text_secondary);
                for (hint, second_line) in hint.into_iter().zip(second_line) {
                    assert!(hint >= 3.0, "{hint}");
                    assert!(hint < 0.75 * second_line, "{hint} {second_line}");
                }
            }
        }
    }

    #[test]
    fn a_very_dark_or_bright_accent_makes_hints_stronger_but_not_as_strong_as_the_second_line() {
        for palette in [
            Palette::light(Some(0x000000)),
            Palette::dark(Some(0xFFFFFF)),
        ] {
            let ink = palette.row_hint_text();
            assert_eq!(ink, palette.text_tertiary);
            assert!(weakest(palette, ink) >= 3.0);
            assert!(weakest(palette, ink) < weakest(palette, palette.text_secondary));
        }
    }

    #[test]
    fn hints_of_custom_themes_are_readable_and_never_stronger_than_the_second_line() {
        for name in [
            "dracula",
            "tokyonight",
            "catppuccin",
            "gruvbox",
            "nord",
            "onedark",
            "monokai",
            "solarized-light",
        ] {
            let palette = custom::palette(name).unwrap();
            let hint = weakest(palette, palette.row_hint_text());
            let second_line = weakest(palette, palette.text_secondary);
            assert!(hint >= 3.0_f64.min(second_line), "{name}: {hint}");
            assert!(hint <= second_line, "{name}: {hint} {second_line}");
        }
    }
}

//! M6 viewer content palettes. App chrome always uses the Spec 12 Palette.
use super::palette;
pub const WHITE: u32 = 0xFFFFFF;
pub const BLACK: u32 = 0;
pub const REDACT: u32 = 0x111111;
pub const PDF_SHADOW: u32 = 0x101010;
pub const MEDIA_BACKGROUND: u32 = 0x18181A;
pub const MEDIA_MUTED: u32 = 0xBABABC;
pub const MEDIA_TRACK: u32 = 0x77777A;
pub const MEDIA_FILL: u32 = 0xF5F5F5;
pub const MEDIA_OSD: u32 = 0x222226;
pub fn code(dark: bool) -> [u32; 6] {
    let p = palette();
    if p.is_high_contrast {
        return [p.text_primary.rgb; 6];
    }
    if dark {
        [0x9EC5FF, 0xE8BD9E, 0xA7C8AB, 0xDBBBEF, 0x97D9E8, 0xE3C88D]
    } else {
        [0x005FB8, 0x9B3925, 0x47654B, 0x774299, 0x246279, 0x725116]
    }
}
pub fn document(dark: bool, link: u32) -> [u32; 8] {
    let c = code(dark);
    [c[0], c[1], c[2], c[3], c[4], c[5], link, c[1]]
}
pub fn surface(dark: bool) -> (u32, u32, u32) {
    let p = palette();
    if p.is_high_contrast {
        (p.content.rgb, p.text_primary.rgb, p.text_secondary.rgb)
    } else if dark {
        (0x252A32, 0xE7ECF3, 0xAEB6C2)
    } else {
        (p.zebra.rgb, p.text_primary.rgb, p.text_tertiary.rgb)
    }
}
pub fn selection(dark: bool) -> u32 {
    if palette().is_high_contrast {
        palette().list_selected.rgb
    } else if dark {
        0x394D68
    } else {
        palette().list_selected.blend_over(palette().zebra.rgb)
    }
}
pub fn image_button(dark: bool) -> u32 {
    if palette().is_high_contrast {
        palette().bg_layer3.rgb
    } else if dark {
        0x343B46
    } else {
        palette().bg_layer3.rgb
    }
}

#[derive(Clone, Copy)]
pub struct QuickLookPalette {
    pub background: u32,
    pub ink: u32,
    pub subtle: u32,
    pub border: u32,
    pub layer: u32,
    pub zebra: u32,
    pub link: u32,
    pub dark: bool,
}

impl QuickLookPalette {
    pub fn new(dark: bool) -> Self {
        let p = palette();
        if p.is_high_contrast {
            return Self {
                background: p.content.rgb,
                ink: p.text_primary.rgb,
                subtle: p.text_secondary.rgb,
                border: p.border_control.rgb,
                layer: p.bg_layer3.rgb,
                zebra: p.content.rgb,
                link: p.hyperlink.rgb,
                dark: p.is_dark,
            };
        }
        if dark {
            Self {
                background: 0x1E1E1E,
                ink: 0xD4D4D4,
                subtle: 0xA8A8A8,
                border: 0x494949,
                layer: 0x2D2D2D,
                zebra: 0x252525,
                link: 0x4FC3F7,
                dark,
            }
        } else {
            Self {
                background: 0xFFFFFF,
                ink: 0x1E1E1E,
                subtle: 0x595959,
                border: 0xD3D3D3,
                layer: 0xF5F5F5,
                zebra: 0xFAFAFA,
                link: 0x0366D6,
                dark,
            }
        }
    }

    pub fn close_ink(self, active: bool) -> u32 {
        match (self.dark, active) {
            (true, true) => 0xFFFFFF,
            (false, true) => 0,
            (true, false) => 0x787878,
            (false, false) => 0x8C8C8C,
        }
    }

    pub fn close_alpha(self, pressed: bool) -> f32 {
        match (self.dark, pressed) {
            (true, true) => 0.20,
            (true, false) => 0.15,
            (false, true) => 0.40,
            (false, false) => 0.20,
        }
    }
}

#[derive(Clone, Copy)]
pub struct PdfPalette {
    pub surround: u32,
    pub chrome: u32,
    pub border: u32,
    pub ink: u32,
    pub accent: u32,
}

impl PdfPalette {
    pub fn panel(dark: bool) -> Self {
        let p = palette();
        if p.is_high_contrast {
            return Self {
                surround: p.content.rgb,
                chrome: p.chrome.rgb,
                border: p.border_control.rgb,
                ink: p.text_primary.rgb,
                accent: p.accent.rgb,
            };
        }
        if dark {
            Self {
                surround: 0x202020,
                chrome: 0x303030,
                border: 0x535353,
                ink: 0xE4E4E4,
                accent: 0x529FFF,
            }
        } else {
            Self {
                surround: 0xE9E9E9,
                chrome: 0xFAFAFA,
                border: 0xB6B6B6,
                ink: 0x222222,
                accent: 0x166CCE,
            }
        }
    }
}

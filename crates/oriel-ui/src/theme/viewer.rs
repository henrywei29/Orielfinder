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
pub fn surface(_dark: bool) -> (u32, u32, u32) {
    let p = palette();
    (p.content.rgb, p.text_primary.rgb, p.text_secondary.rgb)
}
pub fn selection(_dark: bool) -> u32 {
    let p = palette();
    p.list_selected.blend_over(p.content.rgb)
}
pub fn image_button(_dark: bool) -> u32 {
    palette().bg_layer3.rgb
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
    pub fn new(_dark: bool) -> Self {
        let p = palette();
        Self {
            background: p.content.rgb,
            ink: p.text_primary.rgb,
            subtle: p.text_secondary.rgb,
            border: p.border_control.blend_over(p.content.rgb),
            layer: p.bg_layer3.rgb,
            zebra: p.zebra.rgb,
            link: p.hyperlink.rgb,
            dark: p.is_dark,
        }
    }

    pub fn close_ink(self, active: bool) -> u32 {
        let p = palette();
        if active {
            p.caption.fg.rgb
        } else {
            p.caption.inactive_fg.rgb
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
    pub fn panel(_dark: bool) -> Self {
        let p = palette();
        Self {
            surround: p.bg_layer2.rgb,
            chrome: p.chrome.rgb,
            border: p.border_control.blend_over(p.bg_layer2.rgb),
            ink: p.text_primary.rgb,
            accent: p.accent.rgb,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_viewer_surfaces_follow_palette_even_when_dark_bit_stays_the_same() {
        let old = palette();
        let generation = crate::theme::generation();
        for name in [
            "system",
            "light",
            "dark",
            "dracula",
            "tokyonight",
            "catppuccin",
            "gruvbox",
            "nord",
            "onedark",
            "monokai",
            "solarized-light",
        ] {
            for accent in [None, Some(crate::theme::PaintColor::opaque(0xFF5722))] {
                for hc in [None, Some(crate::theme::SysColors::DARK_HIGH_CONTRAST)] {
                    let p = crate::theme::resolve_with_custom_accent(name, true, None, accent, hc);
                    crate::theme::apply(p, generation + 1);
                    let q = QuickLookPalette::new(!p.is_dark);
                    assert_eq!(
                        [q.background, q.ink, q.subtle, q.layer, q.zebra, q.link],
                        [
                            p.content.rgb,
                            p.text_primary.rgb,
                            p.text_secondary.rgb,
                            p.bg_layer3.rgb,
                            p.zebra.rgb,
                            p.hyperlink.rgb
                        ]
                    );
                    assert_eq!(q.close_ink(true), p.caption.fg.rgb);
                    assert_eq!(q.close_ink(false), p.caption.inactive_fg.rgb);
                    let pdf = PdfPalette::panel(!p.is_dark);
                    assert_eq!(
                        [pdf.surround, pdf.chrome, pdf.ink, pdf.accent],
                        [
                            p.bg_layer2.rgb,
                            p.chrome.rgb,
                            p.text_primary.rgb,
                            p.accent.rgb
                        ]
                    );
                    assert_eq!(
                        surface(!p.is_dark),
                        (p.content.rgb, p.text_primary.rgb, p.text_secondary.rgb)
                    );
                    assert_eq!(
                        selection(!p.is_dark),
                        p.list_selected.blend_over(p.content.rgb)
                    );
                    assert_eq!(image_button(!p.is_dark), p.bg_layer3.rgb);
                }
            }
        }
        crate::theme::apply(old, generation);
    }
}

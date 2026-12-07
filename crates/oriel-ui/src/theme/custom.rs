//! Spec 12 custom base colours and caption-button palettes. No system-accent inheritance.
use super::{CaptionPalette, PaintColor as C, Palette};

pub(super) fn palette(name: &str) -> Option<Palette> {
    let (colors, border, caption, alpha) = match name {
        "dracula" => (
            [
                0x282A36, 0x1E2029, 0x282A36, 0x44475A, 0xBD93F9, 0xCAA8FF, 0xF8F8F2, 0x6272A4,
                0x44475A,
            ],
            0xF8F8F2,
            [0xF8F8F2, 0xBD93F9, 0xBD93F9, 0xCAA8FF, 0xBD93F9, 0x6272A4],
            [0x33, 0x4D],
        ),
        "tokyonight" => (
            [
                0x16161E, 0x1A1B26, 0x292E42, 0x414868, 0x7AA2F7, 0x7DCFFF, 0xC0CAF5, 0xA9B1D6,
                0x565F89,
            ],
            0x3B4261,
            [0xA9B1D6, 0xC0CAF5, 0x394B70, 0xC0CAF5, 0x394B70, 0x737AA2],
            [0x26, 0x40],
        ),
        "catppuccin" => (
            [
                0x11111B, 0x1E1E2E, 0x181825, 0x313244, 0xCBA6F7, 0xB4BEFE, 0xCDD6F4, 0xBAC2DE,
                0x7F849C,
            ],
            0x585B70,
            [0xA6ADC8, 0xCDD6F4, 0x585B70, 0xBAC2DE, 0x45475A, 0x6C7086],
            [0x40, 0x59],
        ),
        "gruvbox" => (
            [
                0x1D2021, 0x282828, 0x3C3836, 0x504945, 0xFE8019, 0xFABD2F, 0xEBDBB2, 0xD5C4A1,
                0xA89984,
            ],
            0xEBDBB2,
            [0xA89984, 0xEBDBB2, 0xEBDBB2, 0xFE8019, 0xFE8019, 0x665C54],
            [0x1F, 0x33],
        ),
        "nord" => (
            [
                0x2E3440, 0x3B4252, 0x434C5E, 0x4C566A, 0x88C0D0, 0x81A1C1, 0xD8DEE9, 0xE5E9F0,
                0x4C566A,
            ],
            0x4C566A,
            [0xD8DEE9, 0x88C0D0, 0x88C0D0, 0x81A1C1, 0x88C0D0, 0x4C566A],
            [0x26, 0x40],
        ),
        "onedark" => (
            [
                0x21252B, 0x282C34, 0x2C313A, 0x3E4451, 0x61AFEF, 0xC678DD, 0xABB2BF, 0x5C6370,
                0x4B5263,
            ],
            0x3E4451,
            [0xABB2BF, 0x61AFEF, 0x61AFEF, 0xC678DD, 0x61AFEF, 0x5C6370],
            [0x26, 0x40],
        ),
        "monokai" => (
            [
                0x1E1F1C, 0x272822, 0x2D2E2A, 0x49483E, 0xF92672, 0xA6E22E, 0xF8F8F2, 0xA59F85,
                0x75715E,
            ],
            0xF8F8F2,
            [0xF8F8F2, 0xF92672, 0xF92672, 0xA6E22E, 0xF92672, 0x75715E],
            [0x26, 0x40],
        ),
        "solarized-light" => (
            [
                0xFDF6E3, 0xEEE8D5, 0xFDF6E3, 0xD3CBB7, 0x268BD2, 0x2AA198, 0x586E75, 0x657B83,
                0x93A1A1,
            ],
            0x586E75,
            [0x586E75, 0x268BD2, 0x268BD2, 0x2AA198, 0x268BD2, 0x93A1A1],
            [0x26, 0x40],
        ),
        _ => return None,
    };
    let [mica, l1, l2, l3, accent, hover, t1, t2, t3] = colors.map(C::opaque);
    let mut p = Palette::normal(name != "solarized-light", None).with_custom_accent(accent);
    p.bg_mica = mica;
    p.bg_layer1 = l1;
    p.bg_layer2 = l2;
    p.bg_layer3 = l3;
    p.bg_layer2_transparent = C::rgba(l2.rgb, 0);
    p.accent_hover = hover;
    p.text_primary = t1;
    p.text_secondary = t2;
    p.text_tertiary = t3;
    p.selected_text = t1;
    p.hover_text = t1;
    p.hyperlink = accent;
    p.chrome = mica;
    p.content = l1;
    p.card = l1;
    p.dialog_background = l1;
    p.matte = l2;
    p.menu_background = l2;
    p.flyout_background = l2;
    p.zebra = l2;
    p.border_subtle = C::rgba(border, 0x33);
    p.caption = CaptionPalette {
        fg: C::opaque(caption[0]),
        hover_fg: C::opaque(caption[1]),
        hover_bg: C::rgba(caption[2], alpha[0]),
        pressed_fg: C::opaque(caption[3]),
        pressed_bg: C::rgba(caption[4], alpha[1]),
        inactive_fg: C::opaque(caption[5]),
    };
    p.dwm_border = mica.rgb;
    p.dwm_caption = mica.rgb;
    Some(p)
}

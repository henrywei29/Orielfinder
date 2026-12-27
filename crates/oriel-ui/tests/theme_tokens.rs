//! M9.3: colour policy and the published Spec 12 palette contract.
use oriel_ui::theme::{self, PaintColor as C, Palette, SysColors};
use std::path::Path;

type CustomSpec = (&'static str, [u32; 9], u32, [u32; 6], [u8; 2]);

#[test]
fn hc_button_states_use_system_ink_without_disabled_alpha() {
    use oriel_ui::controls::{button_paint, toggle_paint, ButtonStyle, Visual};
    for sys in [
        SysColors::AQUATIC_HIGH_CONTRAST,
        SysColors::DESERT_HIGH_CONTRAST,
        SysColors::DUSK_HIGH_CONTRAST,
        SysColors::NIGHT_SKY_HIGH_CONTRAST,
    ] {
        let p = Palette::high_contrast(sys);
        for ink in [
            p.text_primary,
            p.border_control,
            p.controls().toggle_on,
            p.controls().toggle_knob,
            p.accent,
            p.text_secondary,
        ] {
            assert_eq!(p.disabled_ink(ink, false), C::opaque(sys.gray_text));
            assert_eq!(p.disabled_ink(ink, true), ink);
        }
        assert_eq!(p.disabled_opacity(false, 0.3), 1.);
        for state in [
            oriel_ui::views::checkbox::Header::None,
            oriel_ui::views::checkbox::Header::Some,
            oriel_ui::views::checkbox::Header::All,
        ] {
            let check = oriel_ui::views::checkbox::paint(p, state, Visual::default(), false);
            assert_eq!(check.foreground, C::opaque(sys.gray_text));
            assert_eq!(check.border, C::opaque(sys.gray_text));
            assert_eq!(check.opacity, 1.);
        }
        for on in [false, true] {
            let toggle = toggle_paint(p, on, false, Visual::default());
            assert!(toggle.fill.is_none());
            assert_eq!(toggle.border, C::opaque(sys.gray_text));
            assert_eq!(toggle.thumb, C::opaque(sys.gray_text));
        }
        for style in [
            ButtonStyle::Normal,
            ButtonStyle::Accent,
            ButtonStyle::Danger,
        ] {
            let disabled = button_paint(
                p,
                style,
                false,
                Visual {
                    hover: true,
                    pressed: true,
                    focused: false,
                },
            );
            assert_eq!(disabled.foreground, C::opaque(sys.gray_text));
            assert_eq!(disabled.border, C::opaque(sys.gray_text));
            assert_eq!(disabled.opacity, 1.);
            assert_eq!(disabled.fill, C::opaque(sys.button_face));
        }
        let button = button_paint(p, ButtonStyle::Normal, true, Visual::default());
        assert_eq!(button.foreground, C::opaque(sys.button_text));
        assert_eq!(button.border, C::opaque(sys.button_text));
        assert_eq!(button.fill, C::opaque(sys.button_face));
        for (hover, pressed) in [(false, false), (true, false), (true, true)] {
            let v = Visual {
                hover,
                pressed,
                focused: false,
            };
            let danger = button_paint(p, ButtonStyle::Danger, true, v);
            assert_eq!(danger.foreground, C::opaque(sys.button_text));
            assert_eq!(danger.fill, C::opaque(sys.button_face));
        }
        let accent = button_paint(p, ButtonStyle::Accent, true, Visual::default());
        assert_eq!(accent.foreground, C::opaque(sys.highlight_text));
        assert_eq!(accent.fill, C::opaque(sys.highlight));
    }
}

#[test]
fn non_hc_button_and_disabled_tokens_keep_their_previous_values() {
    use oriel_ui::controls::{button_paint, ButtonStyle, Visual};
    for (p, fill, border, text, accent) in [
        (
            Palette::light(None),
            C::opaque(0xF4F6F9),
            C::rgba(0, 26),
            C::opaque(0x242428),
            C::opaque(0x1769D2),
        ),
        (
            Palette::dark(None),
            C::opaque(0x303136),
            C::rgba(0xFFFFFF, 26),
            C::opaque(0xF5F5F7),
            C::opaque(0x68A9FF),
        ),
    ] {
        for enabled in [true, false] {
            let normal = button_paint(p, ButtonStyle::Normal, enabled, Visual::default());
            assert_eq!(
                [normal.fill, normal.border, normal.foreground],
                [fill, border, text]
            );
            assert_eq!(normal.opacity, if enabled { 1. } else { 0.3 });
            let primary = button_paint(p, ButtonStyle::Accent, enabled, Visual::default());
            assert_eq!(
                [primary.fill, primary.border, primary.foreground],
                [
                    if enabled {
                        accent
                    } else {
                        C::rgba(accent.rgb, 179)
                    },
                    C::TRANSPARENT,
                    C::opaque(0xFFFFFF)
                ]
            );
            assert_eq!(primary.opacity, normal.opacity);
            assert_eq!(p.disabled_ink(text, enabled), text);
            assert_eq!(p.disabled_opacity(enabled, 0.3), normal.opacity);
        }
    }
}

#[test]
fn danger_button_text_meets_aa_in_all_themes_and_states() {
    use oriel_ui::controls::{button_paint, ButtonStyle, Visual};
    for name in ["system", "light", "dark"]
        .into_iter()
        .chain(CUSTOM.iter().map(|spec| spec.0))
    {
        for dark in [false, true] {
            let p = theme::resolve(name, dark, None, None);
            for (hover, pressed) in [(false, false), (true, false), (true, true)] {
                let v = Visual {
                    hover,
                    pressed,
                    focused: false,
                };
                let button = button_paint(p, ButtonStyle::Danger, true, v);
                assert_eq!(button.fill.alpha, 255);
                assert_eq!(button.opacity, 1.);
                let ratio = contrast(button.foreground, button.fill);
                assert!(
                    ratio >= 4.5,
                    "{name} dark={dark} hover={hover} pressed={pressed}: {ratio}"
                );
            }
        }
    }
}

#[test]
fn disabled_row_reasons_have_readable_contrast_on_cards_in_all_themes_and_hc() {
    for name in [
        "system",
        "light",
        "dark",
        "solarized-light",
        "nord",
        "onedark",
        "dracula",
        "tokyonight",
        "catppuccin",
        "gruvbox",
        "monokai",
    ] {
        for dark in [false, true] {
            let p = theme::resolve(name, dark, None, None);
            let disabled_card = C::opaque(C::rgba(p.card.rgb, 76).blend_over(p.bg_mica.rgb));
            for bg in [p.card, p.bg_mica, disabled_card] {
                assert!(
                    contrast(p.settings_reason_text(), bg) >= 4.5,
                    "{name}: {}",
                    contrast(p.settings_reason_text(), bg)
                );
            }
        }
    }
    for sys in [
        SysColors::DARK_HIGH_CONTRAST,
        SysColors {
            window: 0xffffff,
            window_text: 0x000000,
            ..SysColors::DARK_HIGH_CONTRAST
        },
    ] {
        let p = Palette::high_contrast(sys);
        assert!(contrast(p.settings_reason_text(), p.card) >= 4.5);
    }
}

#[test]
fn shortcut_badges_and_recording_warnings_are_readable_in_all_themes_and_accents() {
    for name in [
        "system",
        "light",
        "dark",
        "solarized-light",
        "nord",
        "onedark",
        "dracula",
        "tokyonight",
        "catppuccin",
        "gruvbox",
        "monokai",
    ] {
        for accent in [
            None,
            Some(C::opaque(theme::badges::WHITE)),
            Some(C::opaque(theme::badges::BLACK)),
            Some(C::opaque(theme::badges::CLOUD_GREEN)),
        ] {
            let p = theme::resolve_with_custom_accent(name, false, None, accent, None);
            let t = p.shortcut_tokens();
            for (ink, paper) in [
                (t.key_text, t.badge),
                (t.notice_text, t.notice),
                (t.warning_text, t.notice),
            ] {
                assert!(
                    contrast(ink, paper) >= 4.5,
                    "{name}: {}",
                    contrast(ink, paper)
                );
                assert_eq!(
                    paper.alpha, 255,
                    "zebra rows must not change the background contrast"
                );
            }
        }
    }
    let t = Palette::high_contrast(SysColors::DARK_HIGH_CONTRAST).shortcut_tokens();
    assert!(contrast(t.notice_text, t.notice) >= 4.5);
    assert!(contrast(t.warning_text, t.notice) >= 4.5);
}

fn contrast(fg: C, bg: C) -> f64 {
    let luma = |rgb: u32| {
        [16, 8, 0]
            .into_iter()
            .zip([0.2126, 0.7152, 0.0722])
            .map(|(shift, weight)| {
                let v = f64::from((rgb >> shift) & 255) / 255.;
                weight
                    * if v <= 0.04045 {
                        v / 12.92
                    } else {
                        ((v + 0.055) / 1.055).powf(2.4)
                    }
            })
            .sum::<f64>()
    };
    let a = luma(fg.blend_over(bg.rgb));
    let b = luma(bg.rgb);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn settings_group_headers_have_readable_contrast_in_all_palettes_and_hc() {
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
        let p = theme::resolve(name, false, None, None);
        assert!(
            contrast(p.settings_header_text(), p.chrome) >= 4.5,
            "{name}: {}",
            contrast(p.settings_header_text(), p.chrome)
        );
    }
    let p = Palette::high_contrast(SysColors::DARK_HIGH_CONTRAST);
    assert!(contrast(p.settings_header_text(), p.chrome) >= 4.5);
}

#[test]
fn settings_links_keep_readable_contrast_on_cards_in_every_state() {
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
        for hc in [None, Some(SysColors::DARK_HIGH_CONTRAST)] {
            let p = theme::resolve(name, false, None, hc);
            for (hover, pressed) in [(false, false), (true, false), (true, true)] {
                let ink = p.settings_link_text(hover, pressed);
                assert!(
                    contrast(ink, p.card) >= 4.5,
                    "{name} hc={} hover={hover} pressed={pressed}: {}",
                    p.is_high_contrast,
                    contrast(ink, p.card)
                );
            }
        }
    }
}
const CUSTOM: &[CustomSpec] = &[
    (
        "dracula",
        [
            0x282A36, 0x1E2029, 0x282A36, 0x44475A, 0xBD93F9, 0xCAA8FF, 0xF8F8F2, 0x6272A4,
            0x44475A,
        ],
        0xF8F8F2,
        [0xF8F8F2, 0xBD93F9, 0xBD93F9, 0xCAA8FF, 0xBD93F9, 0x6272A4],
        [0x33, 0x4D],
    ),
    (
        "tokyonight",
        [
            0x16161E, 0x1A1B26, 0x292E42, 0x414868, 0x7AA2F7, 0x7DCFFF, 0xC0CAF5, 0xA9B1D6,
            0x565F89,
        ],
        0x3B4261,
        [0xA9B1D6, 0xC0CAF5, 0x394B70, 0xC0CAF5, 0x394B70, 0x737AA2],
        [0x26, 0x40],
    ),
    (
        "catppuccin",
        [
            0x11111B, 0x1E1E2E, 0x181825, 0x313244, 0xCBA6F7, 0xB4BEFE, 0xCDD6F4, 0xBAC2DE,
            0x7F849C,
        ],
        0x585B70,
        [0xA6ADC8, 0xCDD6F4, 0x585B70, 0xBAC2DE, 0x45475A, 0x6C7086],
        [0x40, 0x59],
    ),
    (
        "gruvbox",
        [
            0x1D2021, 0x282828, 0x3C3836, 0x504945, 0xFE8019, 0xFABD2F, 0xEBDBB2, 0xD5C4A1,
            0xA89984,
        ],
        0xEBDBB2,
        [0xA89984, 0xEBDBB2, 0xEBDBB2, 0xFE8019, 0xFE8019, 0x665C54],
        [0x1F, 0x33],
    ),
    (
        "nord",
        [
            0x2E3440, 0x3B4252, 0x434C5E, 0x4C566A, 0x88C0D0, 0x81A1C1, 0xD8DEE9, 0xE5E9F0,
            0x4C566A,
        ],
        0x4C566A,
        [0xD8DEE9, 0x88C0D0, 0x88C0D0, 0x81A1C1, 0x88C0D0, 0x4C566A],
        [0x26, 0x40],
    ),
    (
        "onedark",
        [
            0x21252B, 0x282C34, 0x2C313A, 0x3E4451, 0x61AFEF, 0xC678DD, 0xABB2BF, 0x5C6370,
            0x4B5263,
        ],
        0x3E4451,
        [0xABB2BF, 0x61AFEF, 0x61AFEF, 0xC678DD, 0x61AFEF, 0x5C6370],
        [0x26, 0x40],
    ),
    (
        "monokai",
        [
            0x1E1F1C, 0x272822, 0x2D2E2A, 0x49483E, 0xF92672, 0xA6E22E, 0xF8F8F2, 0xA59F85,
            0x75715E,
        ],
        0xF8F8F2,
        [0xF8F8F2, 0xF92672, 0xF92672, 0xA6E22E, 0xF92672, 0x75715E],
        [0x26, 0x40],
    ),
    (
        "solarized-light",
        [
            0xFDF6E3, 0xEEE8D5, 0xFDF6E3, 0xD3CBB7, 0x268BD2, 0x2AA198, 0x586E75, 0x657B83,
            0x93A1A1,
        ],
        0x586E75,
        [0x586E75, 0x268BD2, 0x268BD2, 0x2AA198, 0x268BD2, 0x93A1A1],
        [0x26, 0x40],
    ),
];

#[test]
fn all_custom_palettes_and_captions_match_spec_12() {
    for &(name, colors, border, caption, alpha) in CUSTOM {
        let p = theme::resolve(name, false, Some(0x123456), None);
        assert_eq!(
            [
                p.bg_mica,
                p.bg_layer1,
                p.bg_layer2,
                p.bg_layer3,
                p.accent,
                p.accent_hover,
                p.text_primary,
                p.text_secondary,
                p.text_tertiary
            ],
            colors.map(C::opaque),
            "{name}"
        );
        assert_eq!(p.is_dark, name != "solarized-light");
        assert_eq!(p.bg_layer2_transparent, C::rgba(p.bg_layer2.rgb, 0));
        assert_eq!(p.border_subtle, C::rgba(border, 0x33));
        assert_eq!(
            [
                p.chrome,
                p.content,
                p.card,
                p.dialog_background,
                p.matte,
                p.menu_background,
                p.flyout_background,
                p.zebra
            ],
            [
                p.bg_mica,
                p.bg_layer1,
                p.bg_layer1,
                p.bg_layer1,
                p.bg_layer2,
                p.bg_layer2,
                p.bg_layer2,
                p.bg_layer2
            ]
        );
        assert_eq!(p.selected_text, p.text_primary);
        assert_eq!(p.hover_text, p.text_primary);
        assert_eq!(p.hyperlink, p.accent);
        assert_accent_overlays(p, 0x20);
        assert_eq!(p.dwm_border, p.bg_mica.rgb);
        assert_eq!(p.dwm_caption, p.bg_mica.rgb);
        let c = p.caption;
        assert_eq!(
            [
                c.fg,
                c.hover_fg,
                c.hover_bg,
                c.pressed_fg,
                c.pressed_bg,
                c.inactive_fg
            ],
            [
                C::opaque(caption[0]),
                C::opaque(caption[1]),
                C::rgba(caption[2], alpha[0]),
                C::opaque(caption[3]),
                C::rgba(caption[4], alpha[1]),
                C::opaque(caption[5])
            ],
            "{name}"
        );
        assert_eq!(p.controls().toggle_on_hover, p.accent_hover);
    }
}

fn assert_accent_overlays(p: Palette, path: u8) {
    let rgb = p.accent.rgb;
    assert_eq!(
        [
            p.accent_dim,
            p.bg_hover,
            p.bg_active,
            p.bg_selected,
            p.bg_selected_hover,
            p.path_highlight,
            p.list_selected,
            p.list_selected_pointer_over,
            p.list_selected_pressed,
            p.focus_visual,
            p.selection_rect_fill,
            p.selection_rect_stroke
        ],
        [0xB3, 0x0F, 0x1A, 0x25, 0x30, path, 0x25, 0x30, 0x1A, 0xB3, 38, 153]
            .map(|a| C::rgba(rgb, a))
    );
    assert_eq!(p.textbox_focus_border, p.accent);
}

#[test]
fn custom_accent_parse_hsl_controls_reset_and_hc() {
    for raw in ["#123aBC", "123aBC", "  #123aBC\t"] {
        assert_eq!(theme::parse_accent_hex(raw), Some(C::opaque(0x123ABC)));
    }
    for raw in ["#80123aBC", "80123aBC"] {
        assert_eq!(theme::parse_accent_hex(raw), Some(C::rgba(0x123ABC, 0x80)));
    }
    for raw in [
        "",
        "#",
        "#12345",
        "1234567",
        "GG1234",
        "##123456",
        "１２３４５６",
    ] {
        assert_eq!(theme::parse_accent_hex(raw), None, "{raw}");
    }
    assert_eq!(theme::derive_accent_hover(0x800000), 0xB30000);
    assert_eq!(theme::derive_accent_hover(0xFF0000), 0xCC0000);
    assert_eq!(theme::derive_accent_hover(0xFF5722), 0xEE3900);
    let black = Palette::light(None)
        .with_custom_accent(C::opaque(0))
        .controls();
    assert_eq!(
        black.accent_light,
        [0x262626, 0x4D4D4D, 0x737373].map(C::opaque)
    );
    assert_eq!(black.accent_dark, [C::opaque(0); 3]);
    let white = Palette::dark(None)
        .with_custom_accent(C::opaque(0xFFFFFF))
        .controls();
    assert_eq!(white.accent_light, [C::opaque(0xFFFFFF); 3]);
    assert_eq!(
        white.accent_dark,
        [0xD9D9D9, 0xB3B3B3, 0x8C8C8C].map(C::opaque)
    );
    for name in ["system", "light", "dark"]
        .into_iter()
        .chain(CUSTOM.iter().map(|c| c.0))
    {
        for system_dark in [false, true] {
            let base = theme::resolve(name, system_dark, Some(0x2468AC), None);
            for ac in [
                C::opaque(0x800000),
                C::opaque(0xFF0000),
                C::rgba(0xFF5722, 0x80),
            ] {
                let p = theme::resolve_with_custom_accent(
                    name,
                    system_dark,
                    Some(0x2468AC),
                    Some(ac),
                    None,
                );
                assert_eq!(p.accent, ac);
                assert_eq!(
                    p.accent_hover,
                    C::opaque(theme::derive_accent_hover(ac.rgb))
                );
                assert_accent_overlays(p, 0x20);
                assert_eq!(p.hyperlink, C::opaque(theme::hsl_lightness(ac.rgb, 0.30)));
                let c = p.controls();
                assert_eq!(
                    [
                        c.toggle_on,
                        c.radio,
                        c.check_box,
                        c.accent_button,
                        c.slider_fill,
                        c.slider_thumb,
                        c.progress
                    ],
                    [ac; 7]
                );
                assert_eq!(
                    [
                        c.toggle_on_hover,
                        c.radio_hover,
                        c.check_box_hover,
                        c.accent_button_hover,
                        c.progress_hover
                    ],
                    [p.accent_hover; 5]
                );
                assert_eq!(
                    [
                        c.toggle_on_pressed,
                        c.radio_pressed,
                        c.check_box_pressed,
                        c.accent_button_pressed,
                        c.accent_button_disabled,
                        c.accent_text_disabled
                    ],
                    [p.accent_dim; 6]
                );
                assert_eq!(
                    [
                        c.accent_text_primary,
                        c.accent_text_secondary,
                        c.accent_text_tertiary
                    ],
                    [c.accent_light[2], c.accent_light[1], c.accent_light[1]]
                );
                assert_eq!(c.hyperlink, c.accent_light[1]);
                assert_eq!(c.hyperlink_hover, c.accent_light[2]);
                assert_eq!(c.hyperlink_pressed, ac);
                assert_eq!(
                    c.accent_light,
                    [0.15, 0.30, 0.45].map(|d| C::opaque(theme::hsl_lightness(ac.rgb, d)))
                );
                assert_eq!(
                    c.accent_dark,
                    [-0.15, -0.30, -0.45].map(|d| C::opaque(theme::hsl_lightness(ac.rgb, d)))
                );
                assert_eq!(
                    theme::resolve_with_custom_accent(
                        name,
                        system_dark,
                        Some(0x2468AC),
                        None,
                        None
                    ),
                    base,
                    "reset {name}"
                );
                let sys = SysColors::DARK_HIGH_CONTRAST;
                assert_eq!(
                    theme::resolve_with_custom_accent(
                        name,
                        system_dark,
                        Some(0x2468AC),
                        Some(ac),
                        Some(sys)
                    ),
                    Palette::high_contrast(sys)
                );
            }
            assert_eq!(base.controls().toggle_on_hover, base.accent_hover);
            assert_eq!(base.drag_target_row, C::rgba(0xFFFFFF, 20));
        }
    }
}

#[test]
fn file_row_state_matrix_preserves_selected_hover_and_pressed_states() {
    use oriel_ui::pane::selection::row_background_pressed_with as row;
    for p in [
        Palette::light(None),
        Palette::dark(None),
        theme::resolve("dracula", false, None, None),
        Palette::high_contrast(SysColors::DARK_HIGH_CONTRAST),
    ] {
        let base = p.content.rgb;
        assert_eq!(row(&p, base, false, false, false), base);
        assert_eq!(
            row(&p, base, true, false, false),
            p.bg_hover.blend_over(base)
        );
        assert_eq!(
            row(&p, base, false, false, true),
            p.bg_active.blend_over(base)
        );
        assert_eq!(
            row(&p, base, false, true, false),
            p.list_selected.blend_over(base)
        );
        assert_eq!(
            row(&p, base, true, true, false),
            p.list_selected.blend_over(base)
        );
        assert_eq!(
            row(&p, base, true, true, true),
            if p.is_high_contrast {
                p.list_selected.blend_over(base)
            } else {
                p.bg_selected_hover.blend_over(base)
            }
        );
    }
}

#[test]
fn spec_12_base_and_surface_tokens() {
    for (p, expected) in [
        (
            Palette::light(None),
            [
                0xFFFFFF, 0xFFFFFF, 0xF4F6F9, 0xE7E6E3, 0x1769D2, 0x0F58B8, 0x242428, 0x62626A,
                0x6C6C75, 0xA4A4AA,
            ],
        ),
        (
            Palette::dark(None),
            [
                0x202124, 0x26272B, 0x303136, 0x3A3B41, 0x68A9FF, 0x8DBFFF, 0xF5F5F7, 0xBCBEC5,
                0x989BA5, 0x636670,
            ],
        ),
    ] {
        assert_eq!(
            [
                p.bg_mica,
                p.bg_layer1,
                p.bg_layer2,
                p.bg_layer3,
                p.accent,
                p.accent_hover,
                p.text_primary,
                p.text_secondary,
                p.text_tertiary,
                p.text_disabled
            ],
            expected.map(C::opaque)
        );
        assert_eq!(p.content, p.bg_layer1);
        assert_eq!(p.scrollbar_thumb, p.text_disabled);
        assert_eq!(p.card, p.bg_layer1);
        assert_eq!(p.dialog_background, p.card);
        assert_eq!(p.menu_background, p.matte);
        assert_eq!(p.flyout_background, p.matte);
        assert_eq!(p.chrome, p.bg_mica);
        assert_eq!(p.matte, if p.is_dark { p.bg_layer2 } else { p.bg_layer1 });
        assert_eq!(p.zebra, p.bg_layer2);
        assert!(p.zebra_enabled);
        assert_eq!(p.focus_stroke_width, 1.);
        assert_eq!(
            p.bg_layer2_transparent,
            C::rgba(if p.is_dark { 0x303136 } else { 0xF5F4F2 }, 0)
        );
        let neutral = if p.is_dark { 0xFFFFFF } else { 0 };
        assert_eq!(
            [p.border_subtle, p.border_card, p.border_control],
            [0x0F, 0x14, 0x1A].map(|a| C::rgba(neutral, a))
        );
        assert_eq!(
            p.column_shadow,
            C::rgba(0, if p.is_dark { 0x1C } else { 0x0C })
        );
        assert_eq!(p.sidebar_shadow, p.column_shadow);
        assert_eq!(
            p.home_card_shadow_opacity,
            if p.is_dark { 0.75 } else { 0.28 }
        );
        assert_eq!(p.dwm_border, if p.is_dark { 0x202124 } else { 0xF1F0EE });
        assert_eq!(p.dwm_caption, p.dwm_border);
        assert_eq!(p.danger_caption_close, C::opaque(0xC42B1C));
        assert_eq!(p.danger_caption_close_pressed, C::rgba(0xC42B1C, 0xE6));
        assert_eq!(p.danger_caption_close_fg, C::opaque(0xFFFFFF));
        assert_eq!(p.danger_toast, C::opaque(0xEB5757));
        assert_eq!(p.tab_folder_icon, C::opaque(0xFFD54F));
        assert_eq!(p.miller_grip_hover, C::rgba(0x808080, 77));
        assert_eq!(p.scrim_help, C::rgba(0, 0x80));
        assert_eq!(p.scrim_modal, C::rgba(0, 0x40));
    }
}

#[test]
fn system_accent_derivation_is_exact() {
    for p in [
        Palette::light(Some(0xF0A001)),
        Palette::dark(Some(0xF0A001)),
    ] {
        assert_eq!(p.accent_hover, C::opaque(0xFFBE1F));
        assert_eq!(p.accent_dim, C::rgba(p.accent.rgb, 0xB3));
        assert_eq!(
            [
                p.bg_hover,
                p.bg_active,
                p.bg_selected,
                p.bg_selected_hover,
                p.path_highlight
            ],
            [0x0F, 0x1A, 0x25, 0x30, 0x60].map(|a| C::rgba(p.accent.rgb, a))
        );
        assert_eq!(
            [
                p.list_selected,
                p.list_selected_pointer_over,
                p.list_selected_pressed
            ],
            [p.bg_selected, p.bg_selected_hover, p.bg_active]
        );
        assert_eq!(p.focus_visual, p.accent_dim);
        assert_eq!(p.textbox_focus_border, p.accent);
        assert!((p.selection_rect_fill.alpha_f32() - 0.15).abs() < 0.002);
        assert_eq!(p.selection_rect_stroke.alpha_f32(), 0.6);
        assert_eq!(p.controls().progress, p.accent);
        assert_eq!(p.controls().slider_fill, p.accent);
        assert_eq!(p.controls().toggle_on, p.accent);
    }
}

#[test]
fn caption_and_high_contrast_contract() {
    let light = Palette::light(None).caption;
    assert_eq!(
        [
            light.fg,
            light.hover_fg,
            light.hover_bg,
            light.pressed_fg,
            light.pressed_bg,
            light.inactive_fg
        ],
        [
            C::opaque(0x1A1A1A),
            C::opaque(0),
            C::rgba(0, 0x14),
            C::opaque(0),
            C::rgba(0, 0x28),
            C::opaque(0x8C8C8C)
        ]
    );
    let dark = Palette::dark(None).caption;
    assert_eq!(
        [
            dark.fg,
            dark.hover_fg,
            dark.hover_bg,
            dark.pressed_fg,
            dark.pressed_bg,
            dark.inactive_fg
        ],
        [
            C::opaque(0xFFFFFF),
            C::opaque(0xFFFFFF),
            C::rgba(0xFFFFFF, 0x0F),
            C::opaque(0xFFFFFF),
            C::rgba(0xFFFFFF, 0x14),
            C::opaque(0x787878)
        ]
    );
    let sys = SysColors::DARK_HIGH_CONTRAST;
    let p = Palette::high_contrast(sys);
    assert_eq!(p.scrollbar_thumb, C::opaque(sys.window_text));
    assert_eq!(p.controls().toggle_on, C::opaque(sys.highlight));
    assert!(p.is_high_contrast);
    assert!(!p.zebra_enabled);
    assert_eq!(p.focus_stroke_width, 2.);
    assert_eq!(p.focus_visual, C::opaque(sys.highlight));
    assert_eq!(p.selected_text, C::opaque(sys.highlight_text));
    assert_eq!(p.hover_text, C::opaque(sys.button_text));
    assert_eq!(p.hyperlink, C::opaque(sys.hot_light));
    for color in [
        p.bg_mica,
        p.bg_layer1,
        p.bg_layer2,
        p.chrome,
        p.matte,
        p.content,
        p.card,
        p.menu_background,
        p.flyout_background,
        p.dialog_background,
    ] {
        assert_eq!(color, C::opaque(sys.window));
    }
    for color in [
        p.text_primary,
        p.text_secondary,
        p.text_tertiary,
        p.border_subtle,
        p.border_card,
        p.border_control,
    ] {
        assert_eq!(color, C::opaque(sys.window_text));
    }
    for color in [
        p.accent,
        p.accent_hover,
        p.accent_dim,
        p.list_selected,
        p.list_selected_pointer_over,
        p.list_selected_pressed,
        p.path_highlight,
        p.textbox_focus_border,
        p.selection_rect_stroke,
    ] {
        assert_eq!(color, C::opaque(sys.highlight));
    }
    assert_eq!(p.bg_layer3, C::opaque(sys.button_face));
    for color in [
        p.bg_hover,
        p.bg_active,
        p.bg_selected,
        p.bg_selected_hover,
        p.toolbar_hover,
        p.toolbar_pressed,
    ] {
        assert_eq!(color, C::opaque(sys.button_face));
    }
    assert_eq!(p.text_disabled, C::opaque(sys.gray_text));
    assert_eq!(p.selection_rect_fill.alpha, 0);
    assert_eq!(p.column_shadow.alpha, 0);
    assert_eq!(p.sidebar_shadow.alpha, 0);
    assert_eq!(p.home_card_shadow_opacity, 0.);
    assert_eq!(p.dwm_border, sys.window);
    assert_eq!(p.dwm_caption, sys.window);
}

#[test]
fn windows_color_encodings_and_alpha_composition() {
    assert_eq!(theme::abgr_to_rgb(0xFF332211), 0x112233);
    assert_eq!(theme::argb_to_rgb(0xFF112233), 0x112233);
    assert_eq!(theme::colorref_to_rgb(0x00332211), 0x112233);
    assert_eq!(theme::rgb_to_colorref(0x112233), 0x00332211);
    assert_eq!(C::TRANSPARENT.blend_over(0x123456), 0x123456);
    assert_eq!(C::opaque(0xABCDEF).blend_over(0x123456), 0xABCDEF);
    assert_eq!(C::rgba(0xFFFFFF, 0x80).blend_over(0), 0x808080);
}

#[test]
fn theme_resolution_and_commands_share_the_typed_setting_action() {
    use oriel_ui::command::{entry, Command, SettingAction};
    for name in ["system", "light", "dark"] {
        let id = format!("span.settings.theme.{name}");
        let action = entry(&id).unwrap().command.clone();
        assert!(matches!(action, Command::Setting(SettingAction::Theme(value)) if value==name));
    }
    let settings = oriel_core::settings::Settings::default();
    let bindings = oriel_ui::command::Bindings::default();
    let catalog =
        oriel_ui::command::build_catalog(&oriel_ui::strings::EN, &bindings, &settings, &[]);
    for name in ["system", "light", "dark"] {
        assert!(catalog
            .iter()
            .any(|i| i.command_id == format!("span.settings.theme.{name}") && i.is_enabled));
    }
    for (name, dark) in [
        ("solarized-light", false),
        ("nord", true),
        ("onedark", true),
        ("dracula", true),
        ("tokyonight", true),
        ("catppuccin", true),
        ("gruvbox", true),
        ("monokai", true),
    ] {
        assert_eq!(theme::resolve(name, !dark, None, None).is_dark, dark);
    }
    assert!(theme::resolve("unknown", true, None, None).is_dark);
    for name in ["system", "light", "dark", "nord"] {
        assert_eq!(
            theme::resolve(
                name,
                false,
                Some(0x123456),
                Some(SysColors::DARK_HIGH_CONTRAST)
            ),
            Palette::high_contrast(SysColors::DARK_HIGH_CONTRAST)
        );
    }
    assert_eq!(theme::hsl_lightness(0xFF0000, 0.15), 0xFF4D4D);
    assert_eq!(theme::hsl_lightness(0xFF0000, -0.15), 0xB30000);
    assert_eq!(theme::hsl_lightness(0xFFFFFF, 0.45), 0xFFFFFF);
    assert_eq!(theme::hsl_lightness(0, -0.45), 0);
}

// Explicit non-colour exceptions: Win32 bitmasks, HRESULT / exception codes.
// Each occurrence must also say `non-colour:` on its source line or an adjacent
// line (rustfmt moves trailing comments on `if` / `match` headers inside the block).
const NON_COLOURS: &[&str] = &[
    "0x00ff_ffff",
    "0xFF_FFFF",
    "0x01FF0000",
    "0x00100000",
    "0xc0000005",
    "0x800704c7",
    "0xffff_0000",
    "0x8007_0000",
    "0x2545_F491_",
];

#[test]
fn colour_scan_skips_only_test_file_suffixes() {
    for name in ["tests.rs", "activation_test.rs", "picture_tests.rs"] {
        assert!(is_test_file(name), "{name}");
    }
    for name in [
        "paint.rs",
        "test_hook.rs",
        "contest.rs",
        "search_tests_helper.rs",
    ] {
        assert!(!is_test_file(name), "{name}");
    }
}

fn is_test_file(name: &str) -> bool {
    name == "tests.rs" || has_test_suffix(name)
}

fn has_test_suffix(name: &str) -> bool {
    name.ends_with("_test.rs") || name.ends_with("_tests.rs")
}

#[test]
fn test_file_declarations_require_test_cfg() {
    // A file with no declaration in either source tree cannot enter the product
    // through a module here. Integration tests can still load it via #[path].
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();
    check_module_declarations(&root.join("src"), &mut failures);
    check_module_declarations(&root.join("../oriel-render/src"), &mut failures);
    assert!(
        failures.is_empty(),
        "missing test cfg:\n{}",
        failures.join("\n")
    );
}

fn check_module_declarations(dir: &Path, failures: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).expect("source tree") {
        let path = entry.expect("source entry").path();
        if path.is_dir() {
            check_module_declarations(&path, failures);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let source = std::fs::read_to_string(&path).expect("Rust source");
            check_modules_in_source(&path, &source, failures);
        }
    }
}

fn requires_test(attribute: &str) -> bool {
    if attribute == "#[cfg(test)]" {
        return true;
    }
    // Only a direct condition of all(...) is mandatory. An inner any(...) can
    // also match production builds even when one of its alternatives is test.
    let Some(conditions) = attribute
        .strip_prefix("#[cfg(all(")
        .and_then(|s| s.strip_suffix("))]"))
    else {
        return false;
    };
    let mut depth = 0;
    let mut terms = conditions.split(|ch| {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        ch == ',' && depth == 0
    });
    terms.any(|term| term.trim() == "test")
}

fn check_modules_in_source(path: &Path, source: &str, failures: &mut Vec<String>) {
    let mut test_only = false;
    let mut module_path = None;
    for (index, line) in source.lines().enumerate() {
        let line = line.split("//").next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("#[") {
            test_only |= requires_test(line);
            if line.starts_with("#[path") {
                module_path = line.split('"').nth(1);
            }
            continue;
        }
        // Read from the end so pub(crate) and pub(super) work like private modules.
        let mut words = line.split_whitespace().rev();
        let name = words.next().and_then(|word| word.strip_suffix(';'));
        if let (Some(name), Some("mod")) = (name, words.next()) {
            let default_file = format!("{name}.rs");
            let file = module_path.unwrap_or(&default_file);
            if has_test_suffix(file) && !test_only {
                failures.push(format!("{}:{}: {file}", path.display(), index + 1));
            }
        }
        test_only = false;
        module_path = None;
    }
}

#[test]
fn each_module_declaration_must_require_test_even_under_an_alias() {
    let source = r#"
        #[cfg(all(windows, test))]
        pub(crate) mod sample_tests;
        #[cfg(not(test))]
        #[path = "sample_tests.rs"]
        mod alias;
        #[cfg(all(any(windows, test, unix), debug_assertions))]
        mod extra_test;
    "#;
    let mut failures = Vec::new();
    check_modules_in_source(Path::new("mod.rs"), source, &mut failures);
    assert_eq!(
        failures,
        ["mod.rs:6: sample_tests.rs", "mod.rs:8: extra_test.rs"]
    );
}

fn scan(path: &Path, failures: &mut Vec<String>) {
    for entry in std::fs::read_dir(path).expect("source tree").flatten() {
        let path = entry.path();
        if path.is_dir() {
            if !matches!(
                path.file_name().and_then(|v| v.to_str()),
                Some("theme" | "tests")
            ) {
                scan(&path, failures);
            }
        } else if path.extension().is_some_and(|e| e == "rs")
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_none_or(|name| name != "theme.rs" && !is_test_file(name))
        {
            let source = std::fs::read_to_string(&path)
                .expect("Rust source")
                .replace("\r\n", "\n");
            // In-file test modules (including cfg(all(test, ...))) are final items.
            // External `mod tests;` declarations must never hide production below them.
            let mut previous = "";
            let lines: Vec<_> = source.lines().collect();
            for (line_no, line) in lines.iter().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with("mod ")
                    && trimmed.ends_with('{')
                    && previous.starts_with("#[cfg(")
                    && previous.contains("test")
                {
                    break;
                }
                if !trimmed.is_empty() {
                    previous = trimmed;
                }
                let code = line.split("//").next().unwrap_or_default();
                for (start, _) in code.match_indices("0x") {
                    let digits: String = code[start + 2..]
                        .chars()
                        .take_while(|c| c.is_ascii_hexdigit() || *c == '_')
                        .collect();
                    let count = digits.chars().filter(|c| *c != '_').count();
                    if !(6..=8).contains(&count) {
                        continue;
                    }
                    let literal = format!("0x{digits}");
                    let annotated = line.contains("non-colour:")
                        || lines
                            .get(line_no.wrapping_sub(1))
                            .is_some_and(|line| line.contains("non-colour:"))
                        || lines
                            .get(line_no + 1)
                            .is_some_and(|line| line.contains("non-colour:"));
                    if annotated && NON_COLOURS.contains(&literal.as_str()) {
                        continue;
                    }
                    failures.push(format!("{}:{}: {}", path.display(), line_no + 1, literal));
                }
            }
        }
    }
}

#[test]
fn production_painters_use_theme_tokens() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();
    scan(&root.join("src"), &mut failures);
    scan(&root.join("../oriel-render/src"), &mut failures);
    assert!(
        failures.is_empty(),
        "colour literals outside theme:\n{}",
        failures.join("\n")
    );
}

//! M9.3: colour policy and the published Spec 12 palette contract.
use oriel_ui::theme::{self, PaintColor as C, Palette, SysColors};
use std::path::Path;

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
                .is_none_or(|n| n != "theme.rs" && n != "tests.rs")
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

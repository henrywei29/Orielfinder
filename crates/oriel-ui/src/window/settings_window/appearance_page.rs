//! Appearance definitions in Spec 11 order; all preferences use the M9.6 binding.
use super::*;
use crate::controls::{ButtonStyle, Card, CardRow, Combo, Radio, Slider};

pub(super) const THEMES: [(&str, TextKey); 11] = [
    ("system", TextKey::Settings_ThemeSystem),
    ("light", TextKey::Settings_ThemeLight),
    ("dark", TextKey::Settings_ThemeDark),
    ("solarized-light", TextKey::Settings_ThemeSolarized),
    ("nord", TextKey::Settings_ThemeNord),
    ("onedark", TextKey::Settings_ThemeOneDark),
    ("dracula", TextKey::Settings_ThemeDracula),
    ("tokyonight", TextKey::Settings_ThemeTokyoNight),
    ("catppuccin", TextKey::Settings_ThemeCatppuccin),
    ("gruvbox", TextKey::Settings_ThemeGruvbox),
    ("monokai", TextKey::Settings_ThemeMonokai),
];
const FONTS: [TextKey; 14] = [
    TextKey::Settings_FontSegoe,
    TextKey::Settings_FontInter,
    TextKey::Settings_FontGeist,
    TextKey::Settings_FontNoto,
    TextKey::Settings_FontPretendard,
    TextKey::Settings_FontArial,
    TextKey::Settings_FontVerdana,
    TextKey::Settings_FontCalibri,
    TextKey::Settings_FontCascadia,
    TextKey::Settings_FontConsolas,
    TextKey::Settings_FontCourier,
    TextKey::Settings_FontMalgun,
    TextKey::Settings_FontYaHei,
    TextKey::Settings_FontYuGothic,
];
fn control(id: &str, key: Option<&'static str>, name: TextKey, kind: Kind) -> Control {
    let mut c = Control::new(id, language::strings().t(name), kind);
    c.binding = key;
    c
}
fn combo(id: &str, key: &'static str, name: TextKey, options: &[(TextKey, &str)]) -> Control {
    control(
        id,
        Some(key),
        name,
        Kind::Combo(Combo::with_values(
            options
                .iter()
                .map(|(text, _)| language::strings().t(*text).into())
                .collect(),
            options.iter().map(|(_, value)| (*value).into()).collect(),
        )),
    )
}
pub(super) fn previews() -> Arc<[crate::theme::ThemePreview]> {
    THEMES
        .iter()
        .map(|(name, _)| appearance::preview(name))
        .collect::<Vec<_>>()
        .into()
}
pub(super) fn build(
    settings: &Settings,
    previews: Arc<[crate::theme::ThemePreview]>,
) -> Vec<Control> {
    let mut radio = Radio::new(
        THEMES
            .iter()
            .map(|(_, text)| language::strings().t(*text).into())
            .collect(),
        0,
    );
    radio.values = THEMES.iter().map(|(key, _)| (*key).into()).collect();
    radio.theme_previews = previews;
    let hsv = accent_picker::initial_hsv(settings);
    let mut product = combo(
        "appearance.productIcon",
        "ProductIcon",
        TextKey::Settings_ProductIcon,
        &[
            (TextKey::Settings_ProductBlue, "blue"),
            (TextKey::Settings_ProductClassic, "classic"),
        ],
    );
    product.description = language::strings()
        .t(TextKey::Settings_ProductIconNote)
        .into();
    if let Kind::Combo(combo) = &mut product.kind {
        combo.row_height = 56.;
    }
    let mut c = vec![
        product,
        control(
            "appearance.theme",
            Some("Theme"),
            TextKey::Settings_Theme,
            Kind::Radio(radio),
        ),
        control(
            "appearance.customAccent",
            Some("UseCustomAccent"),
            TextKey::Settings_CustomAccent,
            Kind::Toggle(false),
        ),
        control(
            "appearance.accent.box",
            Some("CustomAccentColor"),
            TextKey::Settings_AccentSV,
            Kind::ColorBox(hsv),
        ),
        control(
            "appearance.accent.hue",
            Some("CustomAccentColor"),
            TextKey::Settings_AccentHue,
            Kind::Hue(hsv),
        ),
        Control::new("appearance.accent.swatches", "", Kind::Group),
        control(
            "appearance.accent.reset",
            None,
            TextKey::Settings_AccentReset,
            Kind::Button(ButtonStyle::Normal),
        ),
        control(
            "appearance.density",
            Some("density"),
            TextKey::Settings_Density,
            Kind::Slider(Slider::new(0., 12., 0.05, 1., 2.)),
        ),
        control(
            "appearance.scale",
            Some("iconFontScale"),
            TextKey::Settings_IconFontScale,
            Kind::Slider(Slider::new(13., 18., 0.05, 1., 13.)),
        ),
        control(
            "appearance.listWidth",
            Some("listColumnWidth"),
            TextKey::Settings_ListColumnWidth,
            Kind::Slider(Slider::new(150., 500., 1., 25., 250.)),
        ),
        combo(
            "appearance.iconPack",
            "IconPack",
            TextKey::Settings_IconPack,
            &[
                (TextKey::Settings_IconPackSystem, "system"),
                (TextKey::Settings_IconPackRemix, "remix"),
                (TextKey::Settings_IconPackPhosphor, "phosphor"),
                (TextKey::Settings_IconPackTabler, "tabler"),
            ],
        ),
        control(
            "appearance.folderIcons",
            Some("FolderCustomIconsEnabled"),
            TextKey::Settings_FolderCustomIcons,
            Kind::Toggle(false),
        ),
        control(
            "appearance.tags",
            Some("FolderTagsEnabled"),
            TextKey::Settings_FolderTags,
            Kind::Toggle(false),
        ),
    ];
    if let Some(reset) = c.iter_mut().find(|c| c.id == "appearance.accent.reset") {
        reset.row_label = Some(
            language::strings()
                .t(TextKey::Settings_AccentRestoreTitle)
                .into(),
        );
        reset.description = language::strings()
            .t(TextKey::Settings_AccentRestoreNote)
            .into();
    }
    c.extend(tag_names::build());
    c.extend([
        {
            // M9.13: the description names exactly what the switch controls.
            let mut c = control(
                "appearance.animations",
                Some("AnimationsEnabled"),
                TextKey::Settings_Animations,
                Kind::Toggle(true),
            );
            c.description = language::strings()
                .t(TextKey::Settings_AnimationsDesc)
                .into();
            c
        },
        combo(
            "appearance.font",
            "FontFamily",
            TextKey::Settings_Font,
            &FONTS
                .iter()
                .zip(oriel_core::fonts::FONT_CATALOG)
                .map(|(label, font)| (*label, font.key))
                .collect::<Vec<_>>(),
        ),
    ]);
    decorate(&mut c, settings);
    c
}
pub(super) fn decorate(controls: &mut [Control], settings: &Settings) {
    let accent = settings.get_bool("UseCustomAccent").unwrap_or(false);
    let tags = settings.folder_tags_enabled();
    for c in controls {
        if c.id.starts_with("appearance.accent.") {
            c.visible = accent;
        }
        if c.id.starts_with("appearance.tags.") && c.id != "appearance.tags.status" {
            c.visible = tags;
        }
        if c.id == "appearance.theme" {
            c.badge = if accent {
                language::strings()
                    .t(TextKey::Settings_AccentOverrideBadge)
                    .into()
            } else {
                String::new()
            };
        }
    }
}
pub(super) fn cards(controls: &[Control]) -> Vec<Card> {
    let group = |header, prefix: &str| {
        controls.iter().position(|c| c.id == header).map(|i| {
            let mut card = Card::new(i);
            for (index, c) in controls
                .iter()
                .enumerate()
                .filter(|(_, c)| c.id.starts_with(prefix))
            {
                if index != i && c.visible {
                    card = card.row(CardRow::new(vec![index]));
                }
            }
            card
        })
    };
    [
        group("appearance.customAccent", "appearance.accent."),
        group("appearance.tags", "appearance.tags."),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[derive(Default)]
pub(super) struct Assets {
    requested: bool,
    pub images: Vec<Option<controls::ControlImage>>,
    pub preview_generation: u64,
    pub previews: Arc<[crate::theme::ThemePreview]>,
}
impl Assets {
    pub(super) fn cache_previews(&mut self, generation: u64) {
        if self.preview_generation != generation || self.previews.is_empty() {
            self.previews = previews();
            self.preview_generation = generation;
        }
    }
}
impl State {
    pub(super) fn request_product_previews(&mut self) {
        if self.appearance_assets.requested {
            return;
        }
        self.appearance_assets.requested = true;
        let no = self.no;
        let result = std::thread::Builder::new()
            .name("oriel-product-previews".into())
            .spawn(move || {
                let images = [
                    oriel_core::product_icon::ProductIconId::Blue,
                    oriel_core::product_icon::ProductIconId::Classic,
                ]
                .map(product_preview)
                .to_vec();
                hub::settings_message(Message::ProductPreviews { no, images });
            });
        if let Err(e) = result {
            error(&self.diag, &format!("product previews: {e}"));
        }
    }
    pub(super) fn decorate_appearance(&mut self) {
        if self.pages[Page::Appearance as usize].is_none() {
            return;
        }
        self.appearance_assets
            .cache_previews(self.palette.generation);
        let Some(page) = self.pages[Page::Appearance as usize].as_mut() else {
            return;
        };
        appearance_page::decorate(&mut page.controls, &self.settings);
        for c in &mut page.controls {
            if c.id == "appearance.productIcon" {
                if let Kind::Combo(combo) = &mut c.kind {
                    combo.previews.clone_from(&self.appearance_assets.images);
                }
            }
            if let Kind::Radio(radio) = &mut c.kind {
                radio.theme_previews = self.appearance_assets.previews.clone();
            }
        }
    }
}

/// Worker-only shared decode cache, also used by About's always-blue 64 DIP icon.
pub(in crate::window) fn product_preview(
    id: oriel_core::product_icon::ProductIconId,
) -> Option<controls::ControlImage> {
    use std::sync::{Mutex, OnceLock};
    static IMAGES: OnceLock<Mutex<[Option<controls::ControlImage>; 2]>> = OnceLock::new();
    let mut images = IMAGES
        .get_or_init(|| Mutex::new([None, None]))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let index = usize::from(id == oriel_core::product_icon::ProductIconId::Classic);
    if images[index].is_none() {
        images[index] = oriel_shell::marked::decode_icon_largest(
            &oriel_render::appearance_asset_path(id.relative_path()),
            1_048_576,
        )
        .ok()
        .map(|image| controls::ControlImage {
            size: [image.width, image.height],
            stride: image.stride,
            pixels: image.pixels,
        });
    }
    images[index].clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn appearance_action_rows_describe_the_action_instead_of_repeating_the_button() {
        let mut settings = Settings::default();
        settings.set_bool("UseCustomAccent", true);
        settings.set_bool("FolderTagsEnabled", true);
        let c = build(&settings, previews());
        for id in ["appearance.accent.reset", "appearance.tags.view"] {
            let row = c.iter().find(|c| c.id == id).unwrap();
            assert_ne!(row.row_label.as_deref(), Some(row.name.as_str()));
            assert!(!row.description.is_empty());
        }
    }
    #[test]
    fn theme_previews_survive_revisits_and_release_each_replaced_generation() {
        let mut assets = Assets::default();
        assets.cache_previews(1);
        let mut old = assets.previews.clone();
        for generation in 2..=12 {
            assets.cache_previews(generation - 1);
            assert!(Arc::ptr_eq(&old, &assets.previews));
            assets.cache_previews(generation);
            assert_eq!(Arc::strong_count(&old), 1);
            old = assets.previews.clone();
        }
    }
    #[test]
    fn themes_are_in_spec_order_and_previews_come_from_each_palettes_tokens() {
        assert_eq!(
            THEMES.map(|(key, _)| key),
            [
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
                "monokai"
            ]
        );
        for (key, _) in THEMES {
            let preview = crate::theme::theme_preview(key, None);
            let p = crate::theme::resolve(
                if key == "system" { "light" } else { key },
                false,
                None,
                None,
            );
            assert_eq!(
                preview.left,
                [p.bg_mica, p.bg_layer1, p.text_primary, p.accent]
            );
            assert_eq!(preview.right.is_some(), key == "system");
            if let Some(right) = preview.right {
                let dark = crate::theme::Palette::dark(None);
                assert_eq!(
                    right,
                    [dark.bg_mica, dark.bg_layer1, dark.text_primary, dark.accent]
                );
            }
        }
    }
    #[test]
    fn sliders_convert_legacy_density_and_display_scale_to_canonical_values() {
        let mut settings = Settings::default();
        for (legacy, spacing) in [("compact", 0.), ("comfortable", 2.), ("spacious", 4.)] {
            settings.set_json("density", legacy.into());
            let mut c = build(&settings, previews());
            let mut binding = Binding::default();
            binding.load(&mut c, &settings);
            assert_eq!(
                c.iter()
                    .find(|c| c.id == "appearance.density")
                    .unwrap()
                    .value()
                    .as_f64(),
                Some(spacing)
            );
            assert_eq!(
                controls::density_label(spacing),
                ["0.0 px", "2.0 px", "4.0 px"][(spacing / 2.) as usize]
            );
            for (display, stored) in [(13., 0.), (15.5, 2.5), (18., 5.)] {
                let scale = c.iter_mut().find(|c| c.id == "appearance.scale").unwrap();
                scale.set_value(&display.into());
                assert_eq!(
                    binding.change(scale).unwrap(),
                    ("iconFontScale", stored.into())
                );
                assert!(binding.change(scale).is_some());
                binding.loading = true;
                assert!(binding.change(scale).is_none());
                binding.loading = false;
            }
        }
    }
    #[test]
    fn appearance_ids_fonts_groups_and_collapsed_controls_are_stable() {
        let mut settings = Settings::default();
        let mut controls = build(&settings, previews());
        let mut ids = std::collections::HashSet::new();
        for c in &controls {
            assert!(ids.insert(&c.id));
            if let Some(key) = c.binding {
                assert_eq!(oriel_core::settings::schema::find(key).unwrap().key, key);
            }
        }
        let font = controls.iter().find(|c| c.id == "appearance.font").unwrap();
        let Kind::Combo(font) = &font.kind else {
            panic!()
        };
        assert_eq!(font.items.len(), 14);
        assert_eq!(
            font.values,
            oriel_core::fonts::FONT_CATALOG.map(|f| Value::from(f.key))
        );
        assert!(controls
            .iter()
            .filter(
                |c| c.id.starts_with("appearance.tags.") || c.id.starts_with("appearance.accent.")
            )
            .all(|c| !c.visible && !c.focusable()));
        settings.set_json("FolderTagsEnabled", true.into());
        settings.set_json("UseCustomAccent", true.into());
        decorate(&mut controls, &settings);
        let layout = controls::PageLayout::new(&controls, &cards(&controls), &[], 700., 0., 2.);
        for (i, c) in controls
            .iter()
            .enumerate()
            .filter(|(_, c)| c.id.starts_with("appearance.tags.name."))
        {
            assert_eq!(
                native_edit::control_id(Page::Appearance, i, &c.id),
                312 + tag_names::color(&c.id)
                    .and_then(|c| oriel_core::tags::COLORS.iter().position(|v| *v == c))
                    .unwrap()
            );
            assert!(!layout.slots[i].style.card);
        }
        let box_index = controls
            .iter()
            .position(|c| c.id == "appearance.accent.box")
            .unwrap();
        assert!(layout.slots[box_index].rect[3] - layout.slots[box_index].rect[1] >= 238.);
    }
}

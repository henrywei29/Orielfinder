//! Dev-only, unbound control examples. No schema keys or persistent write path.
use super::*;
use crate::controls::{ButtonStyle, Combo, Radio, Slider, TextBox};

pub(super) fn build() -> Vec<Control> {
    let strings = language::strings();
    let control = |id, key, kind| Control::new(id, strings.t(key), kind);
    let mut radio = Radio::new(
        [
            TextKey::Settings_GalleryLight,
            TextKey::Settings_GalleryDark,
            TextKey::Settings_GalleryDracula,
            TextKey::Settings_GalleryNord,
        ]
        .map(|key| strings.t(key).into())
        .to_vec(),
        0,
    );
    radio.previews = ["light", "dark", "dracula", "nord"]
        .map(|name| crate::theme::resolve(name, false, None, None).chrome)
        .to_vec();
    let combo = Combo::new(
        [
            TextKey::Settings_GalleryApple,
            TextKey::Settings_GalleryApricot,
            TextKey::Settings_GalleryBanana,
            TextKey::Settings_GalleryBlueberry,
            TextKey::Settings_GalleryCherry,
            TextKey::Settings_GalleryCoconut,
            TextKey::Settings_GalleryGrape,
            TextKey::Settings_GalleryLemon,
            TextKey::Settings_GalleryMango,
            TextKey::Settings_GalleryOrange,
            TextKey::Settings_GalleryPeach,
            TextKey::Settings_GalleryPear,
        ]
        .map(|key| strings.t(key).into())
        .to_vec(),
        0,
    );
    let mut controls = vec![
        control(
            "gallery.toggle",
            TextKey::Settings_GalleryToggle,
            Kind::Toggle(true),
        ),
        control(
            "gallery.disabledToggle",
            TextKey::Settings_GalleryDisabledToggle,
            Kind::Toggle(false),
        ),
        control(
            "gallery.combo",
            TextKey::Settings_GalleryCombo,
            Kind::Combo(combo),
        ),
        control(
            "gallery.slider",
            TextKey::Settings_GallerySlider,
            Kind::Slider(Slider::new(0., 100., 1., 10., 50.)),
        ),
        control(
            "gallery.radio",
            TextKey::Settings_GalleryRadio,
            Kind::Radio(radio),
        ),
        control(
            "gallery.button",
            TextKey::Settings_GalleryButton,
            Kind::Button(ButtonStyle::Normal),
        ),
        control(
            "gallery.accentButton",
            TextKey::Settings_GalleryAccentButton,
            Kind::Button(ButtonStyle::Accent),
        ),
        control(
            "gallery.dangerButton",
            TextKey::Settings_GalleryDangerButton,
            Kind::Button(ButtonStyle::Danger),
        ),
        control(
            "gallery.disabledButton",
            TextKey::Settings_GalleryDisabledButton,
            Kind::Button(ButtonStyle::Normal),
        ),
        control(
            "gallery.textBox",
            TextKey::Settings_GalleryTextBox,
            Kind::TextBox(TextBox::new(strings.t(TextKey::Settings_GalleryText))),
        ),
        control(
            "gallery.info",
            TextKey::Settings_GalleryInfo,
            Kind::Info {
                warning: false,
                closable: true,
                closed: false,
            },
        ),
        control(
            "gallery.warning",
            TextKey::Settings_GalleryWarning,
            Kind::Info {
                warning: true,
                closable: true,
                closed: false,
            },
        ),
        control(
            "gallery.hyperlink",
            TextKey::Settings_GalleryHyperlink,
            Kind::Hyperlink,
        ),
        control(
            "gallery.swatch",
            TextKey::Settings_GallerySwatch,
            Kind::Swatch(crate::theme::palette().accent),
        ),
        control(
            "gallery.tooltip",
            TextKey::Settings_GalleryTooltip,
            Kind::Button(ButtonStyle::Normal),
        ),
    ];
    controls[1].enabled = false;
    controls[8].enabled = false;
    controls[10].description = strings.t(TextKey::Settings_GalleryInfoDescription).into();
    controls[11].description = strings
        .t(TextKey::Settings_GalleryWarningDescription)
        .into();
    controls[14].tooltip = strings
        .t(TextKey::Settings_GalleryTooltipDescription)
        .into();
    controls
}

pub(super) fn relocalize(controls: &mut [Control]) {
    for (control, fresh) in controls.iter_mut().zip(build()) {
        control.name = fresh.name;
        control.description = fresh.description;
        control.tooltip = fresh.tooltip;
        match (&mut control.kind, fresh.kind) {
            (Kind::Combo(old), Kind::Combo(new)) => old.items = new.items,
            (Kind::Radio(old), Kind::Radio(new)) => old.items = new.items,
            (Kind::Swatch(old), Kind::Swatch(new)) => *old = new,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gallery_is_unbound_and_not_part_of_navigation() {
        let controls = build();
        assert_eq!(controls.len(), 15);
        assert!(controls.iter().all(|c| c.binding.is_none()));
        assert!(!controls[1].focusable());
        assert!(!controls[8].focusable());
        assert!(!Page::ALL.contains(&Page::Gallery));
        assert!(matches!(&controls[2].kind,Kind::Combo(combo) if combo.items.len()>=12));
        assert!(matches!(&controls[4].kind,Kind::Radio(radio) if radio.previews.len()==4));
        assert!(controls[14].description.is_empty());
        assert!(!controls[14].tooltip_text().is_empty());
    }
}

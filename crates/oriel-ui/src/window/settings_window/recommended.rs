//! Alternate bindings for the same settings and system actions. No I/O here.
use super::*;
use crate::controls::{ButtonStyle, PageLayout};
use oriel_core::identity::Identity;

pub(super) fn build(model: &advanced_page::Model, identity: &Identity) -> Vec<Control> {
    let s = language::strings();
    let toggle = |id: &str, name, note, key| {
        let mut c = Control::new(id, s.t(name), Kind::Toggle(false));
        c.binding = key;
        c.description = s.t(note).into();
        c
    };
    let mut rows = vec![
        Control::new(
            "recommended.intro",
            s.t(TextKey::Settings_RecommendedIntro),
            Kind::Text,
        ),
        toggle(
            "recommended.preview",
            TextKey::Settings_DefaultPreview,
            TextKey::Settings_RecommendedPreview,
            Some("DefaultPreviewEnabled"),
        ),
        pages::layout_combo("recommended.layout", TextKey::Settings_RecommendedLayout),
        toggle(
            "recommended.shelf",
            TextKey::Settings_RecommendedShelfName,
            TextKey::Settings_RecommendedShelf,
            Some("ShelfEnabled"),
        ),
        toggle(
            "recommended.defaultFM",
            TextKey::Settings_DefaultFM,
            TextKey::Settings_RecommendedDefaultFM,
            None,
        ),
        toggle(
            "recommended.explorerTakeover",
            TextKey::Settings_ExplorerTakeover,
            TextKey::Settings_RecommendedTakeover,
            Some("ExplorerTakeover"),
        ),
        toggle(
            "recommended.tray",
            TextKey::Settings_RecommendedTrayName,
            TextKey::Settings_RecommendedTray,
            Some("MinimizeToTray"),
        ),
        toggle(
            "recommended.autostart",
            TextKey::Settings_Autostart,
            TextKey::Settings_RecommendedAutostart,
            None,
        ),
        toggle(
            "recommended.fileDialog",
            TextKey::Settings_FileDialogTakeover,
            TextKey::Settings_RecommendedDialog,
            None,
        ),
        toggle(
            "recommended.quickLook",
            TextKey::Settings_QuickLook,
            TextKey::Settings_RecommendedQuickLook,
            Some("EnableQuickLook"),
        ),
        toggle(
            "recommended.indexEnabled",
            TextKey::Settings_Index,
            TextKey::Settings_RecommendedIndex,
            Some("PersistentIndexEnabled"),
        ),
        toggle(
            "recommended.tags",
            TextKey::Settings_FolderTags,
            TextKey::Settings_RecommendedTags,
            Some("FolderTagsEnabled"),
        ),
    ];
    for (row, glyph) in rows.iter_mut().skip(1).zip([
        0xe8a1, 0xe8a9, 0xe8b7, 0xe8da, 0xe8ab, 0xe7f4, 0xe768, 0xe8e5, 0xe890, 0xe721, 0xe8ec,
    ]) {
        row.glyph = Some(glyph);
    }
    decorate(&mut rows, model, identity);
    rows
}

pub(super) fn decorate(rows: &mut [Control], model: &advanced_page::Model, identity: &Identity) {
    let s = language::strings();
    for c in rows {
        match c.id.as_str() {
            "recommended.defaultFM" => {
                c.kind = Kind::Toggle(model.fm.as_ref().is_some_and(|fm| fm.is_default));
                c.enabled = advanced_page::default_fm_enabled(identity, model.fm_busy);
                c.description = s.t(TextKey::Settings_RecommendedDefaultFM).into();
                if !c.enabled || !model.fm_loaded {
                    c.description.push('\n');
                    c.description.push_str(model.fm_text_for(identity));
                }
                if identity.allows_default_associations
                    && model.message == Some(TextKey::Settings_AdvancedActionFailed)
                {
                    c.description.push('\n');
                    c.description
                        .push_str(s.t(TextKey::Settings_AdvancedActionFailed));
                }
            }
            "recommended.fileDialog" => {
                c.name = s.t(TextKey::Settings_FileDialogTakeover).into();
                c.row_label = None;
                c.kind = Kind::Toggle(model.filedlg_on());
                c.enabled = model.filedlg_enabled();
                c.description = s.t(TextKey::Settings_RecommendedDialog).into();
                if !c.enabled || !model.filedlg_loaded {
                    c.description.push('\n');
                    c.description.push_str(&model.filedlg_text());
                }
                if model.message == Some(TextKey::Settings_FileDialogTakeoverFailed) {
                    c.description.push('\n');
                    c.description
                        .push_str(s.t(TextKey::Settings_FileDialogTakeoverFailed));
                }
                if model.filedlg_owner().is_some() && !model.filedlg_busy {
                    c.row_label = Some(std::mem::replace(
                        &mut c.name,
                        s.t(TextKey::Settings_RecommendedAdvanced).into(),
                    ));
                    c.kind = Kind::Button(ButtonStyle::Normal);
                    c.enabled = true;
                }
            }
            _ => {}
        }
    }
}

pub(super) fn layout(
    rows: &[Control],
    text: &[ControlText],
    width: f32,
    level: f32,
    density: f32,
) -> PageLayout {
    let mut layout = PageLayout::with_text(rows, &[], &[], text, width, level, density);
    // At 360 DIP the layout combo still fits beside the text.
    if width >= 2. * (360. + level * 20.) + 12. {
        layout.split_columns(width);
    }
    layout
}

#[cfg(test)]
mod tests;

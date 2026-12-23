//! Alternate bindings for the same settings and system actions. No I/O here.
use super::*;
use crate::controls::PageLayout;

pub(super) fn build() -> Vec<Control> {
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
        0xe8a1, 0xe8a9, 0xe8b7, 0xe8ab, 0xe7f4, 0xe768, 0xe890, 0xe721, 0xe8ec,
    ]) {
        row.glyph = Some(glyph);
    }
    rows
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

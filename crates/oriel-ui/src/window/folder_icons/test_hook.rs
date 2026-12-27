//! `icon:<what>|<place>` gives a folder or drive an icon as if the user had
//! chosen it. The event `folder_icons_write` tells when it is saved.
use super::{change, Change, HWND};
use oriel_core::{
    folder_icons::{emoji::Emoji, presets, FolderIcon},
    tags::parse_color,
};

pub fn run(hwnd: HWND, step: &str) {
    let Some((what, place)) = step.split_once('|') else {
        return;
    };
    if let Some(what) = parse(what) {
        change(hwnd, vec![place.into()], what);
    }
}

/// `usual`, `emoji:🎮`, `preset:gamepad,Red` or `image:D:\icons\game.ico`
fn parse(what: &str) -> Option<Change> {
    let (kind, value) = what.split_once(':').unwrap_or((what, ""));
    match kind {
        "usual" => Some(Change::Usual),
        "emoji" => Emoji::parse(value).map(|emoji| Change::Icon(FolderIcon::Emoji(emoji))),
        "preset" => {
            let (id, color) = value.split_once(',')?;
            let icon = FolderIcon::Preset(presets::find(id)?, parse_color(color)?);
            Some(Change::Icon(icon))
        }
        "image" => Some(Change::FileIcon {
            file: value.into(),
            index: 0,
        }),
        _ => None,
    }
}

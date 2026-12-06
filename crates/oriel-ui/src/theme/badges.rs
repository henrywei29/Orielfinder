//! Non-surface colours for tags, providers, Git and known-folder glyphs.
use super::palette;
use oriel_core::tags::FolderTagColor;
use oriel_fs::git::State;
use oriel_shell::quick_access::KnownFolder;
pub const WHITE: u32 = 0xFFFFFF;
pub const BLACK: u32 = 0;
pub const CLOUD_GREEN: u32 = 0x107C10;
pub const CLOUD_BLUE: u32 = 0x0078D4;
pub const SUCCESS: u32 = 0x6CCB5F;
pub const WARNING: u32 = 0x9D5D00;
pub fn favorite(kind: Option<KnownFolder>) -> u32 {
    if palette().is_high_contrast {
        return palette().text_primary.rgb;
    }
    match kind {
        Some(KnownFolder::Desktop | KnownFolder::Documents) => 0x6FA8DC,
        Some(KnownFolder::Downloads) => 0xFFA066,
        Some(KnownFolder::Pictures) => 0x93C47D,
        Some(KnownFolder::Music) => 0xB07CD8,
        Some(KnownFolder::Videos) => 0xE06666,
        None => 0xFFC857,
    }
}
pub fn tag(c: FolderTagColor) -> u32 {
    if palette().is_high_contrast {
        return palette().text_primary.rgb;
    }
    match c {
        FolderTagColor::Red => 0xE84855,
        FolderTagColor::Orange => 0xF5922A,
        FolderTagColor::Yellow => 0xE2B714,
        FolderTagColor::Green => 0x3DAA5A,
        FolderTagColor::Blue => 0x2F8CE0,
        FolderTagColor::Purple => 0x9B6CD8,
        _ => 0x8D949E,
    }
}
pub fn git(s: State) -> u32 {
    if palette().is_high_contrast {
        return palette().accent.rgb;
    }
    match s {
        State::Modified => 0xE2A52E,
        State::Added => 0x73C991,
        State::Deleted => 0xF44747,
        State::Renamed => 0xC586C0,
        State::Untracked => 0x6A99DC,
        State::Conflicted => 0xFF0000,
        _ => palette().text_secondary.rgb,
    }
}

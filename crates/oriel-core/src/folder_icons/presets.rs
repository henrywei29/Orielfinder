//! The icons OrielFolder offers itself. All of them are filled glyphs from the
//! Remix font that ships with the program, so they look like one set.

/// The font file, below the program's `iconpacks` assets.
pub const FONT: crate::iconpack::IconPackId = crate::iconpack::IconPackId::Remix;

#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Preset {
    /// Saved in the user's file: never rename or remove one.
    pub id: &'static str,
    pub glyph: u16,
}

pub fn find(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|preset| preset.id == id)
}

const fn preset(id: &'static str, glyph: u16) -> Preset {
    Preset { id, glyph }
}

/// In the order the picker shows them, eight in a row.
#[rustfmt::skip]
pub const PRESETS: [Preset; 72] = [
    // Folders and buildings
    preset("folder", 0xED61), preset("folder-open", 0xED6F), preset("archive", 0xEA47), preset("inbox", 0xEE4E),
    preset("home", 0xEE1C), preset("building", 0xEB0E), preset("store", 0xF1A4), preset("bank", 0xEA93),
    // Work
    preset("briefcase", 0xEAF0), preset("document", 0xED0E), preset("chart", 0xEA99), preset("calendar", 0xEB26),
    preset("mail", 0xEEF3), preset("money", 0xEF64), preset("shopping-cart", 0xF11D), preset("printer", 0xF028),
    // Study
    preset("book", 0xEADA), preset("graduation-cap", 0xF332), preset("pencil", 0xEFDF), preset("flask", 0xED3E),
    preset("microscope", 0xEF55), preset("lightbulb", 0xEEA6), preset("calculator", 0xEB1E), preset("draft", 0xEC5B),
    // Computing
    preset("code", 0xEBA6), preset("terminal", 0xF1F5), preset("bug", 0xEB06), preset("database", 0xEC15),
    preset("server", 0xF0DF), preset("git-branch", 0xEDBC), preset("robot", 0xF3D8), preset("cpu", 0xEBEF),
    // Media
    preset("music", 0xEF82), preset("image", 0xEE4A), preset("camera", 0xEB2E), preset("film", 0xED20),
    preset("movie", 0xEF7E), preset("microphone", 0xEF4F), preset("headphones", 0xEE04), preset("palette", 0xEFC4),
    // Leisure
    preset("gamepad", 0xEDAA), preset("football", 0xED8E), preset("trophy", 0xF22E), preset("gift", 0xEDBA),
    preset("cake", 0xEB1A), preset("cup", 0xEC05), preset("plane", 0xF004), preset("map", 0xEF05),
    // Life
    preset("heart", 0xEE0E), preset("star", 0xF186), preset("user", 0xF25F), preset("group", 0xEDE2),
    preset("car", 0xEB38), preset("restaurant", 0xF083), preset("t-shirt", 0xF1D8), preset("plant", 0xF006),
    // System
    preset("download", 0xEC53), preset("upload", 0xF249), preset("cloud", 0xEB9C), preset("lock", 0xEECD),
    preset("key", 0xEE70), preset("shield", 0xF103), preset("settings", 0xF0E5), preset("tools", 0xF21A),
    // Signs
    preset("flag", 0xED3A), preset("bookmark", 0xEAE4), preset("pushpin", 0xF038), preset("time", 0xF20E),
    preset("sun", 0xF1BC), preset("moon", 0xEF72), preset("fire", 0xED32), preset("earth", 0xEC79),
];

//! Legacy icon names and extension styles. Parsing allocates only at asset load;
//! painting uses a sorted, ASCII-case-insensitive lookup and precomputed colours.
mod glyphs;
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum IconPackId {
    #[default]
    System,
    Remix,
    Phosphor,
    Tabler,
}
impl IconPackId {
    pub fn parse(value: &str) -> Self {
        if value.eq_ignore_ascii_case("remix") {
            Self::Remix
        } else if value.eq_ignore_ascii_case("phosphor") {
            Self::Phosphor
        } else if value.eq_ignore_ascii_case("tabler") {
            Self::Tabler
        } else {
            Self::System
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Remix => "remix",
            Self::Phosphor => "phosphor",
            Self::Tabler => "tabler",
        }
    }
    pub fn asset_dir_and_json(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::System => None,
            Self::Remix => Some(("remix", "icons.json")),
            Self::Phosphor => Some(("phosphor", "icons-phosphor.json")),
            Self::Tabler => Some(("tabler", "icons-tabler.json")),
        }
    }
    pub fn font_file(self) -> &'static str {
        match self {
            Self::System => "",
            Self::Remix => "remixicon.ttf",
            Self::Phosphor => "Phosphor.ttf",
            Self::Tabler => "tabler-icons.ttf",
        }
    }
    pub fn glyph_names(self) -> &'static [(&'static str, u16)] {
        match self {
            Self::System => &[],
            Self::Remix => glyphs::REMIX,
            Self::Phosphor => glyphs::PHOSPHOR,
            Self::Tabler => glyphs::TABLER,
        }
    }
    pub fn glyph(self, name: &str) -> u16 {
        let name = if self == Self::Remix
            && name.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("ri-"))
        {
            &name[3..]
        } else {
            name
        };
        if let Some(hex) = name
            .strip_prefix("\\u")
            .or_else(|| name.strip_prefix("&#x"))
        {
            if let Ok(code) = u16::from_str_radix(hex.trim_end_matches(';'), 16) {
                return code;
            }
        }
        self.glyph_names()
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, glyph)| *glyph)
            .unwrap_or(match self {
                Self::Phosphor => 0xE230,
                Self::Tabler => 0xEAA4,
                _ => 0xECE0,
            })
    }
    pub fn structural(self) -> StructuralGlyphs {
        let g = match self {
            Self::Phosphor => [
                0xE24A, 0xE256, 0xE23A, 0xE29E, 0xE28E, 0xE2A0, 0xE13A, 0xE258, 0xE462, 0xE29E,
                0xE564, 0xE1AA, 0xE4A8, 0xE4A6,
            ],
            Self::Tabler => [
                0xF749, 0xFAF7, 0xEAA2, 0xEB1F, 0xEB54, 0xEB1F, 0xEA61, 0xEAAB, 0xEAD4, 0xFC59,
                0xEA90, 0xF673, 0xEB41, 0xF783,
            ],
            _ => [
                0xED53, 0xED6F, 0xECE0, 0xEDFA, 0xEDCF, 0xF0DF, 0xEA6E, 0xED59, 0xEE8C, 0xF251,
                0xEC35, 0xEB9C, 0xEC2A, 0xEC29,
            ],
        };
        StructuralGlyphs {
            folder: g[0],
            folder_open: g[1],
            file_default: g[2],
            drive: g[3],
            network: g[4],
            server: g[5],
            chevron_right: g[6],
            new_folder: g[7],
            split_view: g[8],
            removable: g[9],
            cd_rom: g[10],
            cloud: g[11],
            recycle_bin_empty: g[12],
            recycle_bin_full: g[13],
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct StructuralGlyphs {
    pub folder: u16,
    pub folder_open: u16,
    pub file_default: u16,
    pub drive: u16,
    pub network: u16,
    pub server: u16,
    pub chevron_right: u16,
    pub new_folder: u16,
    pub split_view: u16,
    pub removable: u16,
    pub cd_rom: u16,
    pub cloud: u16,
    pub recycle_bin_empty: u16,
    pub recycle_bin_full: u16,
}
impl StructuralGlyphs {
    pub fn all(self) -> [u16; 14] {
        [
            self.folder,
            self.folder_open,
            self.file_default,
            self.drive,
            self.network,
            self.server,
            self.chevron_right,
            self.new_folder,
            self.split_view,
            self.removable,
            self.cd_rom,
            self.cloud,
            self.recycle_bin_empty,
            self.recycle_bin_full,
        ]
    }
}
#[derive(Clone, Copy, Debug)]
struct Style {
    glyph: u16,
    dark: u32,
    light: u32,
}
impl Style {
    fn new(glyph: u16, color: u32) -> Self {
        Self {
            glyph,
            dark: color,
            light: darken_for_light_theme(color),
        }
    }
    fn get(self, light: bool) -> (u16, u32) {
        (self.glyph, if light { self.light } else { self.dark })
    }
}
#[derive(Debug)]
pub struct IconPack {
    pub id: IconPackId,
    mappings: Vec<(String, Style)>,
    default: Style,
    folder: Style,
}
impl IconPack {
    pub fn parse(id: IconPackId, source: &str) -> Result<Self, serde_json::Error> {
        let value: Value = serde_json::from_str(&relaxed_json(source))?;
        let style = |v: &Value, icon: &str, color: &str, fallback: u32| {
            Style::new(
                id.glyph(v[icon].as_str().unwrap_or("")),
                parse_color(v[color].as_str()).unwrap_or(fallback),
            )
        };
        let default = style(&value, "defaultIcon", "defaultColor", 0x4285C9);
        let folder = style(&value, "folderIcon", "folderColor", 0xFFD54F);
        let mut mappings = std::collections::BTreeMap::new();
        if let Some(rows) = value["mappings"].as_array() {
            for row in rows {
                let s = style(row, "icon", "color", default.dark);
                if let Some(extensions) = row["extensions"].as_array() {
                    for ext in extensions.iter().filter_map(Value::as_str) {
                        mappings.insert(ext.trim_start_matches('.').to_ascii_lowercase(), s);
                    }
                }
            }
        }
        Ok(Self {
            id,
            mappings: mappings.into_iter().collect(),
            default,
            folder,
        })
    }
    pub fn default_style(&self, is_light: bool) -> (u16, u32) {
        self.default.get(is_light)
    }
    pub fn lookup_extension(&self, ext: &str, is_light: bool) -> (u16, u32) {
        let ext = ext.trim_start_matches('.');
        self.mappings
            .binary_search_by(|(key, _)| {
                key.bytes().cmp(ext.bytes().map(|b| b.to_ascii_lowercase()))
            })
            .map_or(self.default, |i| self.mappings[i].1)
            .get(is_light)
    }
    pub fn folder_style(&self, open: bool, is_light: bool) -> (u16, u32) {
        let (glyph, color) = self.folder.get(is_light);
        (
            if open {
                self.id.structural().folder_open
            } else {
                glyph
            },
            color,
        )
    }
    pub fn lookup_extension_utf16(&self, ext: &[u16], is_light: bool) -> (u16, u32) {
        let ext = ext.strip_prefix(&[u16::from(b'.')]).unwrap_or(ext);
        self.mappings
            .binary_search_by(|(key, _)| {
                key.bytes().map(u16::from).cmp(ext.iter().map(|&c| {
                    if (65..=90).contains(&c) {
                        c + 32
                    } else {
                        c
                    }
                }))
            })
            .map_or(self.default, |i| self.mappings[i].1)
            .get(is_light)
    }
    pub fn codepoints(&self) -> Vec<u16> {
        let mut points: Vec<_> = self
            .mappings
            .iter()
            .map(|(_, s)| s.glyph)
            .chain(self.id.glyph_names().iter().map(|(_, g)| *g))
            .chain(self.id.structural().all())
            .chain([self.default.glyph, self.folder.glyph])
            .collect();
        points.sort_unstable();
        points.dedup();
        points
    }
}
fn parse_color(text: Option<&str>) -> Option<u32> {
    let hex = text?.trim_start_matches('#');
    (hex.len() == 6)
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}
/// Keep quoted URLs, escaped quotes and UTF-8 unchanged while removing JSONC syntax.
fn relaxed_json(source: &str) -> String {
    let mut bytes = source.as_bytes().to_vec();
    let mut i = 0;
    let mut quoted = false;
    while i < bytes.len() {
        if quoted {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                quoted = false;
            }
        } else if bytes[i] == b'"' {
            quoted = true;
        } else if bytes.get(i..i + 2) == Some(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                bytes[i] = b' ';
                i += 1;
            }
            continue;
        } else if bytes.get(i..i + 2) == Some(b"/*") {
            bytes[i] = b' ';
            bytes[i + 1] = b' ';
            i += 2;
            while i < bytes.len() {
                if bytes.get(i..i + 2) == Some(b"*/") {
                    bytes[i] = b' ';
                    bytes[i + 1] = b' ';
                    i += 2;
                    break;
                }
                bytes[i] = b' ';
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    quoted = false;
    i = 0;
    while i < bytes.len() {
        if quoted {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                quoted = false;
            }
        } else if bytes[i] == b'"' {
            quoted = true;
        } else if bytes[i] == b',' {
            let next = bytes[i + 1..].iter().find(|b| !b.is_ascii_whitespace());
            if matches!(next, Some(b']' | b'}')) {
                bytes[i] = b' ';
            }
        }
        i += 1;
    }
    String::from_utf8(bytes).unwrap_or_default()
}
/// Exact legacy HSL conversion, including truncation of positive channel values.
pub fn darken_for_light_theme(rgb: u32) -> u32 {
    let r = ((rgb >> 16) & 255) as f64 / 255.;
    let g = ((rgb >> 8) & 255) as f64 / 255.;
    let b = (rgb & 255) as f64 / 255.;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let mut l = (max + min) / 2.;
    let (h, mut s) = if max == min {
        (0., 0.)
    } else {
        let d = max - min;
        let s = if l > 0.5 {
            d / (2. - max - min)
        } else {
            d / (max + min)
        };
        let h = if max == r {
            ((g - b) / d + if g < b { 6. } else { 0. }) / 6.
        } else if max == g {
            ((b - r) / d + 2.) / 6.
        } else {
            ((r - g) / d + 4.) / 6.
        };
        (h, s)
    };
    l = (l * 0.75).max(0.15);
    s = (s * 1.15).min(1.);
    let (r, g, b) = if s == 0. {
        (l, l, l)
    } else {
        let q = if l < 0.5 { l * (1. + s) } else { l + s - l * s };
        let p = 2. * l - q;
        let hue = |mut t: f64| {
            if t < 0. {
                t += 1.;
            }
            if t > 1. {
                t -= 1.;
            }
            if t < 1. / 6. {
                p + (q - p) * 6. * t
            } else if t < 0.5 {
                q
            } else if t < 2. / 3. {
                p + (q - p) * (2. / 3. - t) * 6.
            } else {
                p
            }
        };
        (hue(h + 1. / 3.), hue(h), hue(h - 1. / 3.))
    };
    ((r * 255.) as u32) << 16 | ((g * 255.) as u32) << 8 | (b * 255.) as u32
}

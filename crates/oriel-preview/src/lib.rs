//! Pure selection, classification and metadata rules for Preview.
use std::path::Path;

pub mod annotate;
pub mod archive;
pub mod csv;
pub mod encoding;
pub mod exif;
pub mod font;
pub mod hex;
pub mod highlight;
pub mod markdown;
pub mod media;
pub mod ocr;
pub mod office;
pub mod panel;
pub mod pdf;
pub mod quicklook;
pub mod zoom;

#[cfg(test)]
mod exif_tests;
#[cfg(test)]
mod native_tests;
#[cfg(test)]
mod quicklook_tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewType {
    None,
    Image,
    Text,
    Pdf,
    Media,
    Folder,
    HexBinary,
    Font,
    Archive,
    Markdown,
    Csv,
    Generic,
    Office,
}

pub const SNIFF_BYTES: usize = 4096;

/// Metadata-only decision shared by thumbnails, browsing and preview workers.
pub const RECALL_ATTRIBUTES: u32 = 0x0040_0000 | 0x0004_0000 | 0x0000_1000;
pub fn cloud_only(attributes: u32) -> bool {
    attributes & RECALL_ATTRIBUTES != 0
}

#[cfg(test)]
#[test]
fn recall_files_skip_content_preview_and_sniffing_but_unpinned_local_files_do_not() {
    for attributes in [0x0040_0000, 0x0004_0000, 0x1000, 0x0048_0000] {
        let facts = Facts {
            cloud: cloud_only(attributes),
            ..Facts::default()
        };
        assert!(!facts.may_sniff());
        for kind in [
            PreviewType::Text,
            PreviewType::Pdf,
            PreviewType::Office,
            PreviewType::Archive,
            PreviewType::Font,
            PreviewType::HexBinary,
            PreviewType::Media,
        ] {
            assert_eq!(facts.effective(kind), PreviewType::Generic);
        }
    }
    assert!(!cloud_only(0x0010_0000));
    assert!(!cloud_only(0x0008_0000));
}

pub fn detect(path: &Path, folder: bool, sniff: impl FnOnce() -> bool) -> PreviewType {
    use PreviewType::*;
    const KNOWN: &[(PreviewType, &str)] = &[
        (Image, ".jpg .jpeg .png .bmp .gif .tiff .tif .webp .ico .jfif .heic .heif .clip"),
        (Markdown, ".md .markdown"),
        (Csv, ".csv .tsv"),
        (Text, ".txt .cs .json .xml .log .ini .cfg .yaml .yml .toml .html .htm .css .js .ts .py .java .cpp .c .h .go .rs .sh .bat .ps1 .sql .gitignore .editorconfig .env .dockerfile .xaml .csproj .sln .php .jsx .tsx .hpp .psm1 .vb .fs .fsx .svg .cc .cxx .hh .hxx .m .mm .ino .asm .pas .d .rb .lua .pl .pm .r .kt .kts .swift .dart .scala .groovy .ex .exs .erl .clj .hs .ml .nim .zig .jl .vbs .zsh .bash .fish .cmd .vue .svelte .scss .sass .less .styl .astro .mjs .cjs .cts .conf .properties .gradle .tf .tfvars .hcl .proto .graphql .gql .prisma .cmake .mk .nix .bzl .rc .sum .npmrc .nvmrc .prettierrc .eslintrc .babelrc .gitattributes .gitmodules .rst .adoc .tex .bib .srt .vtt .po .diff .patch .reg .inf"),
        (Pdf, ".pdf"),
        (Office, ".doc .docx .xls .xlsx .ppt .pptx"),
        (Media, ".mp4 .mp3 .wav .wma .avi .mkv .flac .ogg .aac .m4a .m4v .mov .wmv .webm"),
        (Font, ".ttf .otf .woff .woff2 .ttc"),
        (Archive, ".zip .7z .rar .tar .gz .bz2 .xz .tgz .tbz2 .txz .cab"),
    ];
    if folder {
        return Folder;
    }
    if path.as_os_str().is_empty() {
        return None;
    }
    // Windows treats names like .gitignore as having an extension.
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .or_else(|| path.file_name()?.to_str()?.strip_prefix('.'))
        .unwrap_or_default();
    let has = |list: &str| {
        list.split_whitespace()
            .any(|ext| extension.eq_ignore_ascii_case(&ext[1..]))
    };
    if let Some((kind, _)) = KNOWN.iter().find(|(_, list)| has(list)) {
        return *kind;
    }
    if has(".dat .data .out .sav .bak .tmp .temp .cache .db") {
        return if sniff() { Text } else { HexBinary };
    }
    if has(".dll .exe .sys .bin .so .dylib .o .obj .class .pyc .pdb .lib .a .wasm") {
        HexBinary
    } else if sniff() {
        Text
    } else {
        Generic
    }
}

pub fn looks_like_text(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0xef, 0xbb, 0xbf])
        || bytes.starts_with(&[0xff, 0xfe])
        || bytes.starts_with(&[0xfe, 0xff])
    {
        return true;
    }
    let mut controls = 0;
    for &byte in bytes {
        match byte {
            0 => return false,
            1..=8 | 14..=31 | 127 => controls += 1,
            _ => (),
        }
    }
    controls <= bytes.len() / 20
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
    pub cloud: bool,
    pub network: bool,
    pub optical: bool,
    pub unc: bool,
    pub symlink: bool,
    pub hex: bool,
}

impl Facts {
    pub fn may_sniff(self) -> bool {
        !(self.cloud || self.network || self.optical || self.unc || self.symlink)
    }

    pub fn effective(self, kind: PreviewType) -> PreviewType {
        use PreviewType::*;
        if (kind == HexBinary && !self.hex)
            || (self.cloud && !matches!(kind, Image | Generic | Folder | None))
        {
            Generic
        } else {
            kind
        }
    }
}

pub fn format_size(bytes: u64) -> String {
    use oriel_core::catalogue::{current, Key};
    let units = [
        Key::Unit_B,
        Key::Unit_KB,
        Key::Unit_MB,
        Key::Unit_GB,
        Key::Unit_TB,
    ];
    let mut unit = 0;
    let mut size = bytes as f64;
    while size >= 1024.0 && unit < units.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    let value = format!("{size:.2}");
    format!(
        "{} {}",
        value.trim_end_matches('0').trim_end_matches('.'),
        current(units[unit])
    )
}

pub fn format_date(year: u16, month: u16, day: u16, hour: u16, minute: u16) -> String {
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

#[derive(Clone, Copy, Debug)]
pub enum Surface {
    Miller,
    Details,
    List,
    Icon,
    Bin,
    Disk,
    Home,
    Log,
    Settings,
    Multi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Empty,
    File,
    Folder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Inert,
    Collapsed,
    Empty,
    Item,
    CurrentFolder,
}

pub fn visibility(
    surface: Surface,
    selected: Selection,
    enabled: bool,
    folder_info: bool,
) -> Visibility {
    use Visibility::*;
    match surface {
        Surface::Disk
        | Surface::Bin
        | Surface::Home
        | Surface::Log
        | Surface::Settings
        | Surface::Multi => Inert,
        _ if !enabled => Collapsed,
        Surface::Miller if selected != Selection::File => Collapsed,
        _ => match selected {
            Selection::File => Item,
            Selection::Folder if folder_info => Item,
            Selection::Empty if folder_info => CurrentFolder,
            _ => Empty,
        },
    }
}

pub fn split_enabled(enter: bool, default: bool) -> [bool; 2] {
    [!enter && default, false]
}

pub fn width(saved: Option<f32>) -> f32 {
    saved
        .filter(|width| width.is_finite() && *width != 0.0)
        .unwrap_or(panel::REFERENCE_WIDTH)
        .max(panel::MIN_WIDTH)
}

pub fn remember_width(saved: f32, shown: f32) -> f32 {
    width(Some(if shown.is_finite() && shown > 0.0 {
        shown
    } else {
        saved
    }))
}

pub const DEBOUNCE_MS: u64 = 200;

#[derive(Default)]
pub struct Debounce {
    generation: u64,
    deadline: Option<u64>,
    fired: bool,
}

impl Debounce {
    pub fn change(&mut self, now_ms: u64, has_target: bool) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.deadline = has_target.then(|| now_ms.saturating_add(DEBOUNCE_MS));
        self.fired = false;
        self.generation
    }

    pub fn deadline(&self) -> Option<u64> {
        self.deadline
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn fire(&mut self, now_ms: u64) -> Option<u64> {
        if now_ms < self.deadline? {
            return None;
        }
        self.deadline = None;
        self.fired = true;
        Some(self.generation)
    }

    pub fn accepts(&self, generation: u64) -> bool {
        self.fired && generation == self.generation
    }
}

#[cfg(test)]
mod tests;

use super::{
    worker::{open_file, CancelReader, PreviewResult},
    PaneId,
};
use crate::strings::Strings;
#[cfg(not(feature = "release"))]
use oriel_preview::archive::Archive;
use oriel_preview::{
    archive::{read_zip, ZipError, ENTRY_LIMIT},
    encoding::{detect_encoding, truncate_text, ENCODING_PROBE_BYTES, TEXT_LIMIT},
    font::{parse_font, FontInfo},
    hex::{hex_lines, HEX_LIMIT},
    highlight::{tokenize, Kind, Language, HIGHLIGHT_LIMIT},
    Facts, PreviewType,
};
use oriel_shell::{PreviewImage, PreviewShell};
use std::{
    io::Read,
    ops::Range,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
};

/// Pixel cap of the lazily decoded high-resolution image (brief: 16 MP).
pub(super) const HIRES_PIXELS: u64 = 16_000_000;
/// Longest side of the high-resolution decode (the pixel cap bounds memory).
pub(super) const HIRES_SIDE: u32 = 16_384;

pub(super) struct WorkerMessage {
    pub pane: PaneId,
    pub generation: u64,
    pub cancel: Arc<AtomicBool>,
    pub update: Update,
}

pub(super) enum Update {
    Loaded(Box<PreviewResult>),
    Highlight(Vec<ColorSpan>),
    Hash(HashState),
    /// Zoom past fit: the larger decode (None = failed).
    HiRes(Option<ImageBitmap>),
    Finished,
}

pub(crate) enum Payload {
    Neutral,
    Blank,
    Text(TextPayload),
    Hex(HexPayload),
    Archive(ArchivePayload),
    Image(ImagePayload),
    Font(FontPayload),
}

impl Payload {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Blank => "blank",
            Self::Text(_) => "text",
            Self::Hex(_) => "hex",
            Self::Archive(_) => "archive",
            Self::Image(_) => "image",
            Self::Font(_) => "font",
        }
    }

    pub fn document(&self) -> Option<&Document> {
        match self {
            Self::Text(text) => Some(&text.document),
            Self::Hex(hex) => Some(&hex.document),
            Self::Archive(archive) => Some(&archive.document),
            _ => None,
        }
    }
}

pub(crate) struct TextPayload {
    pub document: Arc<Document>,
    #[cfg(not(feature = "release"))]
    pub encoding: oriel_preview::encoding::Encoding,
    pub chars: usize,
    #[cfg(not(feature = "release"))]
    pub truncated: bool,
    pub language: Option<Language>,
    pub spans: Vec<ColorSpan>,
}

pub(crate) struct HexPayload {
    pub document: Document,
    #[cfg(not(feature = "release"))]
    pub lines: Vec<String>,
}

pub(crate) struct ArchivePayload {
    pub document: Document,
    #[cfg(not(feature = "release"))]
    pub listing: Option<Archive>,
    #[cfg(not(feature = "release"))]
    pub file_size: u64,
}

/// Owned premultiplied BGRA pixels; the UI thread only creates the D2D bitmap.
pub(crate) struct ImageBitmap {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub pixels: Arc<[u8]>,
}

impl ImageBitmap {
    fn from_preview(image: &PreviewImage) -> Self {
        Self {
            width: image.width,
            height: image.height,
            stride: image.stride,
            pixels: image.pixels.clone(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImageSource {
    /// WIC decode of the file; a larger decode can follow when zooming.
    Decoded,
    /// Shell thumbnail only (cloud placeholder cache, `.clip`, codec fallback).
    Thumbnail,
}

pub(crate) struct ImagePayload {
    pub bitmap: ImageBitmap,
    /// Displayed (EXIF-oriented) size of the original in pixels.
    pub original: [u32; 2],
    #[cfg(not(feature = "release"))]
    pub orientation: u16,
    pub source: ImageSource,
    pub path: PathBuf,
}

pub(crate) struct FontPayload {
    pub info: Option<FontInfo>,
    /// File bytes for the private DirectWrite load; taken by the UI after loading.
    pub bytes: Option<Arc<[u8]>>,
    /// Upper-case extension, the legacy format badge.
    pub badge: String,
}

pub(crate) struct Document {
    pub units: Vec<u16>,
    pub lines: Vec<Range<usize>>,
}

impl Document {
    fn from_text(text: &str, wrap: bool) -> Self {
        let units: Vec<_> = text.encode_utf16().collect();
        let mut lines = Vec::new();
        let mut start = 0;
        let mut i = 0usize;
        while i < units.len() {
            let c = units[i];
            if c == 0x0d || c == 0x0a {
                lines.push(start..i);
                if c == 0x0d && units.get(i + 1) == Some(&0x0a) {
                    i += 1;
                }
                start = i + 1;
            } else if wrap && i - start >= 512 && !(0xdc00..=0xdfff).contains(&c) {
                // Keep layout and drawing bounded for minified text with a
                // single very long line. The original UTF-16 stays intact.
                lines.push(start..i);
                start = i;
            }
            i += 1;
        }
        lines.push(start..units.len());
        Self { units, lines }
    }
}

pub(crate) struct ColorSpan {
    pub range: Range<usize>,
    pub kind: Kind,
}

#[derive(PartialEq, Eq)]
pub(crate) enum HashState {
    Off,
    Running,
    Done(String),
    TooLarge,
    Hidden,
}

impl HashState {
    pub fn visible(&self) -> bool {
        !matches!(self, Self::Off | Self::Hidden)
    }
}

pub(super) fn highlights(document: &Document, language: Option<Language>) -> Vec<ColorSpan> {
    let Some(language) = language else {
        return Vec::new();
    };
    let text: String = char::decode_utf16(document.units.iter().copied())
        .take(HIGHLIGHT_LIMIT)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    let mut start = 0;
    tokenize(language, &text, HIGHLIGHT_LIMIT)
        .into_iter()
        .filter_map(|span| {
            let end = start
                + text[span.start..span.start + span.len]
                    .encode_utf16()
                    .count();
            let range = start..end;
            start = end;
            (!matches!(span.kind, Kind::Plain | Kind::Punctuation)).then_some(ColorSpan {
                range,
                kind: span.kind,
            })
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn load(
    path: &Path,
    facts: Facts,
    detected: PreviewType,
    stat_size: Option<u64>,
    strings: &Strings,
    cancelled: &impl Fn() -> bool,
    shell: Option<&mut PreviewShell>,
    image_box: [u32; 2],
) -> Payload {
    let kind = facts.effective(detected);
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    if kind == PreviewType::Image {
        return load_image(path, ext, facts, image_box, shell, cancelled);
    }
    if !matches!(
        kind,
        PreviewType::Text
            | PreviewType::Markdown
            | PreviewType::Csv
            | PreviewType::HexBinary
            | PreviewType::Archive
            | PreviewType::Font
    ) {
        return Payload::Neutral;
    }
    if kind == PreviewType::Archive && !ext.eq_ignore_ascii_case("zip") {
        return archive_error(
            strings,
            stat_size.unwrap_or(0),
            strings.preview_archive_cannot_read(),
        );
    }
    let mut reader = match open_file(path, 1 | 2 | 4) {
        Ok(file) => CancelReader { file, cancelled },
        Err(_) if kind == PreviewType::Archive => {
            return archive_error(
                strings,
                stat_size.unwrap_or(0),
                strings.preview_archive_io_error(),
            )
        }
        Err(_) if kind == PreviewType::Font => return Payload::Neutral,
        Err(_) => return Payload::Blank,
    };
    let size = reader.file.metadata().map_or(0, |meta| meta.len());
    match kind {
        PreviewType::Text | PreviewType::Markdown | PreviewType::Csv => {
            load_text(reader, size, ext, strings).map_or(Payload::Blank, Payload::Text)
        }
        PreviewType::HexBinary => {
            let mut bytes = Vec::with_capacity(HEX_LIMIT);
            if reader
                .take(HEX_LIMIT as u64)
                .read_to_end(&mut bytes)
                .is_err()
            {
                return Payload::Blank;
            }
            let lines = hex_lines(&bytes);
            let mut text = lines.join("\n");
            if lines.is_empty() {
                text.push_str(strings.preview_hex_empty());
            } else if size > HEX_LIMIT as u64 {
                text.push_str("\n\n");
                text.push_str(&strings.preview_hex_showing(HEX_LIMIT, size));
            }
            Payload::Hex(HexPayload {
                document: Document::from_text(&text, false),
                #[cfg(not(feature = "release"))]
                lines,
            })
        }
        PreviewType::Archive => match read_zip(
            &mut reader,
            super::ansi::page(),
            ENTRY_LIMIT,
            super::ansi::decode,
            cancelled,
        ) {
            Ok(listing) => {
                let text = strings.preview_archive(&listing, size);
                Payload::Archive(ArchivePayload {
                    document: Document::from_text(&text, false),
                    #[cfg(not(feature = "release"))]
                    listing: Some(listing),
                    #[cfg(not(feature = "release"))]
                    file_size: size,
                })
            }
            Err(ZipError::Io) => archive_error(strings, size, strings.preview_archive_io_error()),
            Err(ZipError::Encrypted) => {
                archive_error(strings, size, strings.preview_archive_encrypted())
            }
            Err(_) => archive_error(strings, size, strings.preview_archive_error()),
        },
        PreviewType::Font if size <= super::hash::LIMIT => {
            let mut bytes = Vec::with_capacity(size as usize);
            if reader.read_to_end(&mut bytes).is_err() {
                return Payload::Neutral;
            }
            let info = parse_font(&mut std::io::Cursor::new(&bytes));
            Payload::Font(FontPayload {
                info,
                bytes: Some(bytes.into()),
                badge: ext.to_uppercase(),
            })
        }
        _ => Payload::Neutral,
    }
}

/// Image on the worker: WIC decode at the panel fit size; cloud placeholders use only a
/// cached Shell thumbnail (never a download); `.clip` and undecodable files fall back to
/// the Shell thumbnail; nothing usable → neutral card.
fn load_image(
    path: &Path,
    ext: &str,
    facts: Facts,
    image_box: [u32; 2],
    shell: Option<&mut PreviewShell>,
    cancelled: &impl Fn() -> bool,
) -> Payload {
    let Some(shell) = shell.filter(|_| !cancelled()) else {
        return Payload::Neutral;
    };
    let thumbnail = |shell: &mut PreviewShell, cached_only| {
        shell
            .thumbnail_image(path, image_box[0].max(image_box[1]), cached_only)
            .ok()
            .map(|image| (image, ImageSource::Thumbnail))
    };
    let image = if facts.cloud {
        thumbnail(shell, true)
    } else if ext.eq_ignore_ascii_case("clip") {
        thumbnail(shell, false)
    } else {
        match shell.decode_image(path, image_box, HIRES_PIXELS) {
            Ok(image) => Some((image, ImageSource::Decoded)),
            Err(_) if cancelled() => None,
            Err(_) => thumbnail(shell, false),
        }
    };
    match image {
        Some((image, source)) => Payload::Image(ImagePayload {
            bitmap: ImageBitmap::from_preview(&image),
            original: image.original,
            #[cfg(not(feature = "release"))]
            orientation: image.orientation,
            source,
            path: path.to_path_buf(),
        }),
        None => Payload::Neutral,
    }
}

/// High-resolution decode for zooming past fit (capped at `HIRES_PIXELS`).
pub(super) fn load_hires(shell: Option<&mut PreviewShell>, path: &Path) -> Option<ImageBitmap> {
    shell?
        .decode_image(path, [HIRES_SIDE; 2], HIRES_PIXELS)
        .ok()
        .map(|image| ImageBitmap::from_preview(&image))
}

fn archive_error(strings: &Strings, file_size: u64, message: &str) -> Payload {
    let text = format!(
        "{message}\n{}",
        strings.preview_archive_sizes(file_size, None)
    );
    Payload::Archive(ArchivePayload {
        document: Document::from_text(&text, false),
        #[cfg(not(feature = "release"))]
        listing: None,
        #[cfg(not(feature = "release"))]
        file_size,
    })
}

fn load_text(reader: impl Read, size: u64, ext: &str, strings: &Strings) -> Option<TextPayload> {
    // Each Unicode scalar occupies at most four input bytes in supported encodings.
    let max_bytes = (TEXT_LIMIT + 1) * 4 + 4;
    let mut bytes = Vec::with_capacity(ENCODING_PROBE_BYTES);
    let mut reader = reader.take(max_bytes as u64);
    reader
        .by_ref()
        .take(ENCODING_PROBE_BYTES as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    let whole = bytes.len() < ENCODING_PROBE_BYTES || size == bytes.len() as u64;
    let (encoding, bom) = detect_encoding(&bytes, whole, super::ansi::page(), super::ansi::decode);
    // For single-byte text the probe already exceeds the character limit. The
    // extra bounded read is only needed for a multibyte document.
    let mut text = encoding.decode(&bytes[bom..], whole, super::ansi::decode)?;
    let (mut chars, mut truncated) = truncate_text(&mut text);
    if !truncated && bytes.len() == ENCODING_PROBE_BYTES {
        let read = reader.read_to_end(&mut bytes).ok()?;
        if read != 0 {
            text = encoding.decode(&bytes[bom..], bytes.len() < max_bytes, super::ansi::decode)?;
            (chars, truncated) = truncate_text(&mut text);
        } else {
            // Exact probe-sized file: flush an incomplete ANSI character.
            text = encoding.decode(&bytes[bom..], true, super::ansi::decode)?;
            (chars, truncated) = truncate_text(&mut text);
        }
    }
    if truncated {
        text.push_str("\n\n");
        text.push_str(strings.preview_truncated());
    }
    let document = Arc::new(Document::from_text(&text, true));
    Some(TextPayload {
        document,
        #[cfg(not(feature = "release"))]
        encoding,
        chars,
        #[cfg(not(feature = "release"))]
        truncated,
        language: Language::from_extension(ext),
        spans: Vec::new(),
    })
}

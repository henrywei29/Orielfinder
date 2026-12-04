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
use oriel_shell::{MediaProperties, PreviewImage, PreviewShell};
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
    MediaDetails(Box<MediaDetails>),
    /// Quick Look folder card: recursive size (after `Loaded`).
    FolderSize(oriel_preview::quicklook::FolderSize),
    Hash(HashState),
    /// Zoom past fit: the larger decode (None = failed).
    HiRes(Option<ImageBitmap>),
    Finished,
    PdfDrawing,
    Office(super::office::Notice),
}

pub(crate) enum Payload {
    Neutral,
    Blank,
    Text(TextPayload),
    Hex(HexPayload),
    Archive(ArchivePayload),
    Image(ImagePayload),
    Font(FontPayload),
    Media(MediaPayload),
    Markdown(MarkdownPayload),
    /// Table, truncated, raw text (PR-12: Quick Look "copy text").
    Csv(oriel_preview::csv::Table, bool, String),
    Pdf(Option<Box<Result<super::pdf::Loaded, oriel_shell::pdf::PdfError>>>),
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
            Self::Media(_) => "media",
            Self::Markdown(_) => "markdown",
            Self::Csv(..) => "csv",
            Self::Pdf(_) => "pdf",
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

pub(crate) struct MarkdownPayload {
    pub blocks: Vec<oriel_preview::markdown::Block>,
    pub code_spans: Vec<Vec<ColorSpan>>,
    pub truncated: bool,
    /// Source text for Quick Look "copy text" (PR-12).
    pub raw: String,
}

impl MarkdownPayload {
    fn new(text: &str, truncated: bool) -> Self {
        use oriel_preview::markdown::Block;
        fn collect(blocks: &[Block], out: &mut Vec<Vec<ColorSpan>>) {
            for block in blocks {
                match block {
                    Block::Code { language, text } => {
                        let language = language.as_deref().and_then(|language| {
                            Language::from_extension(match language.to_ascii_lowercase().as_str() {
                                "csharp" | "c#" => "cs",
                                "rust" => "rs",
                                "python" => "py",
                                "bash" | "shell" | "zsh" => "sh",
                                "golang" => "go",
                                "kotlin" => "kt",
                                "ruby" => "rb",
                                "c++" => "cpp",
                                "javascript" => "js",
                                "typescript" => "ts",
                                "powershell" => "ps1",
                                alias => alias,
                            })
                        });
                        out.push(color_spans(text, language));
                    }
                    Block::Quote(blocks) => collect(blocks, out),
                    Block::List { items, .. } => {
                        for item in items {
                            collect(item, out);
                        }
                    }
                    _ => {}
                }
            }
        }
        let blocks = oriel_preview::markdown::parse(text);
        let mut code_spans = Vec::new();
        collect(&blocks, &mut code_spans);
        Self {
            blocks,
            code_spans,
            truncated,
            raw: text.to_owned(),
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

pub(crate) struct MediaPayload {
    pub path: PathBuf,
    pub kind: oriel_preview::media::Kind,
    pub resolution: [u32; 2],
    pub poster: Option<ImageBitmap>,
    #[cfg(not(feature = "release"))]
    pub fast_properties_time: std::time::Duration,
    #[cfg(not(feature = "release"))]
    pub fast_open_time: std::time::Duration,
    #[cfg(not(feature = "release"))]
    pub poster_time: std::time::Duration,
}

pub(crate) fn load_media(
    path: &Path,
    facts: Facts,
    shell: Option<&mut PreviewShell>,
    image_box: [u32; 2],
    cancelled: &impl Fn() -> bool,
    values: &mut [String; 10],
) -> (MediaPayload, Option<MediaProperties>) {
    use oriel_preview::media::{self, Kind};
    let mut shell = shell;
    #[cfg(not(feature = "release"))]
    let started = std::time::Instant::now();
    #[cfg(not(feature = "release"))]
    let mut fast_open_time = Default::default();
    let props = shell
        .as_ref()
        .filter(|_| !facts.cloud && !cancelled())
        .and_then(|shell| {
            shell
                .fast_media_properties(
                    path,
                    |mime| media::kind(path, mime) == Kind::Video,
                    #[cfg(not(feature = "release"))]
                    Some(&mut fast_open_time),
                    #[cfg(feature = "release")]
                    None,
                )
                .ok()
        })
        .unwrap_or_default();
    #[cfg(not(feature = "release"))]
    let fast_properties_time = started.elapsed();
    let kind = media::kind(path, &props.content_type);
    values[4..].clone_from_slice(&media_values(kind, &props));
    #[cfg(not(feature = "release"))]
    let started = std::time::Instant::now();
    let poster = shell.as_mut().filter(|_| !cancelled()).and_then(|shell| {
        let pixels = image_box[0].max(image_box[1]);
        let extension = path.extension().unwrap_or_default();
        if kind == Kind::Audio && extension.eq_ignore_ascii_case("mp3") && facts.may_sniff() {
            if let Ok(cover) = shell.mp3_cover(path, pixels) {
                return cover.as_ref().map(ImageBitmap::from_preview);
            }
        }
        let cached =
            kind == Kind::Video || !facts.may_sniff() || extension.eq_ignore_ascii_case("wav");
        shell
            .thumbnail_image(path, pixels, cached)
            .ok()
            .as_ref()
            .map(ImageBitmap::from_preview)
    });
    let payload = MediaPayload {
        path: path.into(),
        kind,
        resolution: props.resolution,
        poster,
        #[cfg(not(feature = "release"))]
        fast_properties_time,
        #[cfg(not(feature = "release"))]
        fast_open_time,
        #[cfg(not(feature = "release"))]
        poster_time: started.elapsed(),
    };
    let pending = facts.may_sniff() && props.needs_handler(kind == Kind::Video) && shell.is_some();
    (payload, pending.then_some(props))
}

pub(super) struct MediaDetails {
    pub values: [String; 5],
    pub resolution: [u32; 2],
    #[cfg(not(feature = "release"))]
    pub handler_time: std::time::Duration,
    #[cfg(not(feature = "release"))]
    pub handler_open_time: std::time::Duration,
}

pub(super) fn finish_media_details(
    shell: &PreviewShell,
    path: &Path,
    kind: oriel_preview::media::Kind,
    mut props: MediaProperties,
) -> MediaDetails {
    #[cfg(not(feature = "release"))]
    let started = std::time::Instant::now();
    #[cfg(not(feature = "release"))]
    let mut handler_open_time = Default::default();
    shell.fill_media_properties(
        path,
        kind == oriel_preview::media::Kind::Video,
        &mut props,
        #[cfg(not(feature = "release"))]
        Some(&mut handler_open_time),
        #[cfg(feature = "release")]
        None,
    );
    MediaDetails {
        values: media_values(kind, &props),
        resolution: props.resolution,
        #[cfg(not(feature = "release"))]
        handler_time: started.elapsed(),
        #[cfg(not(feature = "release"))]
        handler_open_time,
    }
}

fn media_values(kind: oriel_preview::media::Kind, props: &MediaProperties) -> [String; 5] {
    use oriel_preview::media::{self, Kind};
    let mut values: [String; 5] = Default::default();
    let bitrate = match kind {
        Kind::Video => {
            let [w, h] = props.resolution;
            if w > 0 && h > 0 {
                values[0] = format!("{w} x {h}");
            }
            props.video_bitrate
        }
        Kind::Audio => {
            values[2].clone_from(&props.artist);
            values[3].clone_from(&props.album);
            props.audio_bitrate
        }
    };
    if props.duration_100ns > 0 {
        values[1] = media::duration_label(props.duration_100ns / 10_000_000);
    }
    if bitrate > 0 {
        values[4] = format!("{} kbps", (u64::from(bitrate) + 500) / 1000);
    }
    values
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
    /// False for animated GIF / multi-page TIFF (or an unreadable frame count): Quick Look
    /// hides "save rotation", which re-encodes a single frame only (PR-10).
    pub single_frame: bool,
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
    /// App-generated listing whose 📁 / 📄 are icons: drawn monochrome (PR-44).
    pub icons: bool,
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
        Self {
            units,
            lines,
            icons: false,
        }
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
    let text: String = char::decode_utf16(document.units.iter().copied())
        .take(HIGHLIGHT_LIMIT)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    color_spans(&text, language)
}

fn color_spans(text: &str, language: Option<Language>) -> Vec<ColorSpan> {
    let Some(language) = language else {
        return Vec::new();
    };
    let mut start = 0;
    tokenize(language, text, HIGHLIGHT_LIMIT)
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
    quick_look: bool,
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
            load_text(reader, size, ext, strings, quick_look, kind).unwrap_or(Payload::Blank)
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
            oriel_fs::archive::code_page(),
            ENTRY_LIMIT,
            |cp, bytes, _| oriel_fs::archive::decode_zip_code_page(cp, bytes),
            cancelled,
        ) {
            Ok(listing) => {
                let mut text = strings.preview_archive(&listing, size);
                let remaining =
                    (listing.files + listing.folders).saturating_sub(listing.rows.len());
                if quick_look && remaining > 0 {
                    text.push('\n');
                    text.push_str(&strings.quick_look_more_items(remaining));
                }
                Payload::Archive(ArchivePayload {
                    document: Document {
                        icons: true,
                        ..Document::from_text(&text, false)
                    },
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
    // Header / directory only, and only for the containers that can hold several frames.
    let multi_frame_container = ["gif", "tif", "tiff"]
        .iter()
        .any(|e| ext.eq_ignore_ascii_case(e));
    match image {
        Some((image, source)) => Payload::Image(ImagePayload {
            bitmap: ImageBitmap::from_preview(&image),
            original: image.original,
            #[cfg(not(feature = "release"))]
            orientation: image.orientation,
            single_frame: !multi_frame_container
                || source != ImageSource::Decoded
                || oriel_shell::rotate::frame_count(path).is_ok_and(|count| count == 1),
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

pub(super) fn archive_error(strings: &Strings, file_size: u64, message: &str) -> Payload {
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

fn load_text(
    reader: impl Read,
    size: u64,
    ext: &str,
    strings: &Strings,
    quick_look: bool,
    kind: PreviewType,
) -> Option<Payload> {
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
    if quick_look {
        match kind {
            PreviewType::Markdown => {
                return Some(Payload::Markdown(MarkdownPayload::new(&text, truncated)));
            }
            PreviewType::Csv => {
                return Some(Payload::Csv(
                    oriel_preview::csv::parse(&text, ext),
                    truncated,
                    text,
                ));
            }
            _ => {}
        }
    }
    if truncated {
        text.push_str("\n\n");
        text.push_str(strings.preview_truncated());
    }
    let document = Arc::new(Document::from_text(&text, true));
    Some(Payload::Text(TextPayload {
        document,
        #[cfg(not(feature = "release"))]
        encoding,
        chars,
        #[cfg(not(feature = "release"))]
        truncated,
        language: Language::from_extension(ext),
        spans: Vec::new(),
    }))
}

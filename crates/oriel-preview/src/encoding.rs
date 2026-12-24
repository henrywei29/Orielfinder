//! Encoding detection is pure. The caller supplies its platform's ANSI decoder.

pub const ENCODING_PROBE_BYTES: usize = 65_536;
pub const TEXT_LIMIT: usize = 30_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Utf32Le,
    Utf32Be,
    Ansi(u32),
}

impl Encoding {
    pub fn code_page(self) -> u32 {
        match self {
            Self::Utf8 => 65001,
            Self::Utf16Le => 1200,
            Self::Utf16Be => 1201,
            Self::Utf32Le => 12000,
            Self::Utf32Be => 12001,
            Self::Ansi(page) => page,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf16Le => "UTF-16LE",
            Self::Utf16Be => "UTF-16BE",
            Self::Utf32Le => "UTF-32LE",
            Self::Utf32Be => "UTF-32BE",
            Self::Ansi(936) => "GBK",
            Self::Ansi(932) => "Shift-JIS",
            Self::Ansi(949) => "CP949",
            Self::Ansi(950) => "Big5",
            Self::Ansi(_) => "ANSI",
        }
    }

    pub fn decode(
        self,
        bytes: &[u8],
        flush: bool,
        ansi: impl FnOnce(u32, &[u8], bool) -> Option<String>,
    ) -> Option<String> {
        Some(match self {
            Self::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
            Self::Utf16Le | Self::Utf16Be => {
                let units = bytes.as_chunks::<2>().0.iter().map(|&pair| {
                    if self == Self::Utf16Le {
                        u16::from_le_bytes(pair)
                    } else {
                        u16::from_be_bytes(pair)
                    }
                });
                char::decode_utf16(units)
                    .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
                    .chain(
                        (flush && !bytes.len().is_multiple_of(2))
                            .then_some(char::REPLACEMENT_CHARACTER),
                    )
                    .collect()
            }
            Self::Utf32Le | Self::Utf32Be => bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&word| {
                    let value = if self == Self::Utf32Le {
                        u32::from_le_bytes(word)
                    } else {
                        u32::from_be_bytes(word)
                    };
                    char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER)
                })
                .chain(
                    (flush && !bytes.len().is_multiple_of(4))
                        .then_some(char::REPLACEMENT_CHARACTER),
                )
                .collect(),
            Self::Ansi(page) => return ansi(page, bytes, flush),
        })
    }
}

pub fn detect_encoding(
    mut bytes: &[u8],
    whole: bool,
    page: u32,
    ansi: impl FnOnce(u32, &[u8], bool) -> Option<String>,
) -> (Encoding, usize) {
    use Encoding::*;
    for (bom, encoding) in [
        (&b"\xff\xfe\0\0"[..], Utf32Le),
        (&b"\0\0\xfe\xff"[..], Utf32Be),
        (&b"\xef\xbb\xbf"[..], Utf8),
        (&b"\xff\xfe"[..], Utf16Le),
        (&b"\xfe\xff"[..], Utf16Be),
    ] {
        if bytes.starts_with(bom) {
            return (encoding, bom.len());
        }
    }
    if page == 0 || page == 65001 || bytes.is_ascii() {
        return (Utf8, 0);
    }
    let original = bytes;
    let (mut invalid, mut multibyte) = (0, 0);
    loop {
        let error = match std::str::from_utf8(bytes) {
            Ok(valid) => {
                multibyte += valid.chars().filter(|c| !c.is_ascii()).count();
                break;
            }
            Err(error) => error,
        };
        multibyte += bytes[..error.valid_up_to()]
            .iter()
            .filter(|b| **b >= 0xc0)
            .count();
        if error.error_len().is_none() {
            break; // Incomplete trailing character is normal for a live log or probe.
        }
        invalid += 1;
        bytes = &bytes[error.valid_up_to() + 1..];
    }
    if invalid > 0 && multibyte < invalid * 2 {
        let non_ascii = original.iter().filter(|b| !b.is_ascii()).count();
        if ansi(page, original, whole).is_some_and(|text| {
            text.chars()
                .filter(|&c| c == char::REPLACEMENT_CHARACTER)
                .count()
                * 20
                < non_ascii
        }) {
            return (Ansi(page), 0);
        }
    }
    (Utf8, 0)
}

pub fn truncate_text(text: &mut String) -> (usize, bool) {
    let mut chars = text.char_indices();
    if let Some((end, _)) = chars.nth(TEXT_LIMIT) {
        text.truncate(end);
        (TEXT_LIMIT, true)
    } else {
        (text.chars().count(), false)
    }
}

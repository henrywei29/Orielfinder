use windows::Win32::Globalization::{GetCPInfo, MultiByteToWideChar, CPINFO, MB_ERR_INVALID_CHARS};

pub(super) use oriel_fs::archive::system_ansi_code_page as page;

pub(super) fn decode(page: u32, bytes: &[u8], flush: bool) -> Option<String> {
    if bytes.is_ascii() || page == 65001 {
        return Some(String::from_utf8_lossy(bytes).into_owned());
    }
    let mut info = CPINFO::default();
    // SAFETY: one initialized CPINFO receives the code page's byte ranges.
    unsafe {
        GetCPInfo(page, &mut info).ok()?;
    }
    let leads = info.LeadByte.as_chunks::<2>().0;
    let mut characters = AnsiCharacters { bytes, leads };
    let mut questions = 0;
    let mut dangling = false;
    for character in &mut characters {
        questions += usize::from(character == b"?");
    }
    // A dangling lead at the probe edge is held back for the next chunk.
    if !characters.bytes.is_empty() {
        dangling = flush;
    }
    let complete = &bytes[..bytes.len() - characters.bytes.len()];
    let mut utf16 = vec![0; complete.len()];
    let size = convert(page, complete, &mut utf16);
    let mut text = if (size > 0 || complete.is_empty())
        && utf16[..size]
            .iter()
            .filter(|&&unit| unit == u16::from(b'?'))
            .count()
            == questions
    {
        String::from_utf16_lossy(&utf16[..size])
    } else {
        // Some Windows ANSI tables emit their default '?' even in strict
        // mode. Decode each character to distinguish it from source '?'s.
        let mut result = String::with_capacity(complete.len());
        for character in (AnsiCharacters {
            bytes: complete,
            leads,
        }) {
            if let [byte] = character {
                if byte.is_ascii() {
                    result.push(char::from(*byte));
                    continue;
                }
            }
            let mut units = [0; 2];
            let size = convert(page, character, &mut units);
            if size == 0 || units[..size] == [u16::from(b'?')] {
                result.push(char::REPLACEMENT_CHARACTER);
            } else {
                result.extend(
                    char::decode_utf16(units[..size].iter().copied())
                        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)),
                );
            }
        }
        result
    };
    if dangling {
        text.push(char::REPLACEMENT_CHARACTER);
    }
    Some(text)
}

fn convert(page: u32, bytes: &[u8], utf16: &mut [u16]) -> usize {
    if bytes.is_empty() {
        return 0;
    }
    // SAFETY: the byte and wide buffers are live, disjoint and sized by the slices.
    unsafe { MultiByteToWideChar(page, MB_ERR_INVALID_CHARS, bytes, Some(utf16)) as usize }
}

/// Windows ANSI pages are single-byte or DBCS (or UTF-8, handled above).
/// An incomplete final DBCS character is left in the remainder.
struct AnsiCharacters<'a> {
    bytes: &'a [u8],
    leads: &'a [[u8; 2]],
}

impl<'a> Iterator for AnsiCharacters<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<Self::Item> {
        let &byte = self.bytes.first()?;
        let lead = byte >= 0x80 && self.leads.iter().any(|&[lo, hi]| (lo..=hi).contains(&byte));
        let (character, rest) = self.bytes.split_at_checked(1 + usize::from(lead))?;
        self.bytes = rest;
        Some(character)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_gbk_decoder_preserves_probe_boundary() {
        assert_eq!(
            decode(936, b"\xd6\xd0\xce\xc4", true).as_deref(),
            Some("中文")
        );
        assert_eq!(decode(936, b"\xd6\xd0\xce", false).as_deref(), Some("中"));
        assert_eq!(decode(936, b"\xd6\xd0\xce", true).as_deref(), Some("中�"));
        assert_eq!(
            decode(936, b"\xd6\xd0?\xce?", true).as_deref(),
            Some("中?�")
        );
    }
}

//! Versioned COPYDATA wire format and the legacy Listary path rules (no filesystem I/O).
pub const COPYDATA_MAGIC: usize = 0x4f524c31;
pub const MAX_PAYLOAD: usize = 65536;

/// Little-endian u16 version 1, followed by a single NUL-terminated UTF-16 path.
pub fn encode(path: &[u16]) -> Result<Vec<u8>, String> {
    if path.contains(&0) || path.len() > MAX_PAYLOAD / 2 - 2 {
        return Err("invalid forwarding path length or NUL".into());
    }
    Ok(std::iter::once(1u16)
        .chain(path.iter().copied())
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect())
}

pub fn decode(bytes: &[u8]) -> Result<Vec<u16>, String> {
    if bytes.len() < 4 || bytes.len() > MAX_PAYLOAD || !bytes.len().is_multiple_of(2) {
        return Err("invalid COPYDATA length".into());
    }
    let units: Vec<_> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect();
    if units.first() != Some(&1)
        || units.last() != Some(&0)
        || units[1..units.len() - 1].contains(&0)
    {
        return Err("invalid COPYDATA version or NUL".into());
    }
    Ok(units[1..units.len() - 1].to_vec())
}

/// Return the input unchanged when it satisfies ListaryFolderPath.Normalize.
pub fn normalize(path: &str) -> &str {
    if path.is_empty()
        || path.contains(['\0', '\r', '\n', '"', '<', '>', '|'])
        || path.contains("::")
    {
        return "";
    }
    let mut chars = path.chars();
    if chars.next().is_some_and(char::is_alphabetic)
        && chars.next() == Some(':')
        && matches!(chars.next(), Some('\\' | '/'))
        && !chars.any(|c| c == ':')
    {
        return path;
    }
    if let Some(unc) = path.strip_prefix("\\\\") {
        let mut parts = unc.split('\\');
        if parts
            .next()
            .is_some_and(|p| !p.is_empty() && p != "." && p != "?")
            && parts.next().is_some_and(|p| !p.is_empty())
            && !path.contains(':')
        {
            return path;
        }
    }
    ""
}

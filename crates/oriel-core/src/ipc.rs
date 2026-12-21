//! Versioned COPYDATA wire format and the current-folder query path rules (no filesystem I/O).
pub const COPYDATA_MAGIC: usize = 0x4f524c31;
pub const MAX_PAYLOAD: usize = 65536;

/// What a second process asks the running instance to do (M5.3, 01 §单实例).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestKind {
    /// A folder / file / bin / `shell:` target, classified by the receiver
    /// (reachability is checked off the UI thread).
    Open,
    /// `--select <path>`: parent in a new tab, the item selected.
    Select,
    /// `--new-window`: a new window; the old one is not activated.
    NewWindow,
    /// No target / This PC: bring the most recent window to the front.
    Activate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub kind: RequestKind,
    /// UTF-16 path (absolute, resolved by the sender); empty for NewWindow / Activate.
    pub path: Vec<u16>,
}

impl Request {
    pub fn activate() -> Self {
        Self {
            kind: RequestKind::Activate,
            path: Vec::new(),
        }
    }
    pub fn path_string(&self) -> String {
        String::from_utf16_lossy(&self.path)
    }
}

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

/// Version 2: u16 2, u16 kind (0 open, 1 select, 2 new window, 3 activate), then
/// the NUL-terminated UTF-16 path (empty for 2 / 3).
pub fn encode_request(request: &Request) -> Result<Vec<u8>, String> {
    if request.path.contains(&0) || request.path.len() > MAX_PAYLOAD / 2 - 3 {
        return Err("invalid forwarding path length or NUL".into());
    }
    let kind: u16 = match request.kind {
        RequestKind::Open => 0,
        RequestKind::Select => 1,
        RequestKind::NewWindow => 2,
        RequestKind::Activate => 3,
    };
    Ok([2u16, kind]
        .into_iter()
        .chain(request.path.iter().copied())
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect())
}

fn units(bytes: &[u8]) -> Result<Vec<u16>, String> {
    if bytes.len() < 4 || bytes.len() > MAX_PAYLOAD || !bytes.len().is_multiple_of(2) {
        return Err("invalid COPYDATA length".into());
    }
    Ok(bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect())
}

pub fn decode(bytes: &[u8]) -> Result<Vec<u16>, String> {
    let units = units(bytes)?;
    if units.first() != Some(&1)
        || units.last() != Some(&0)
        || units[1..units.len() - 1].contains(&0)
    {
        return Err("invalid COPYDATA version or NUL".into());
    }
    Ok(units[1..units.len() - 1].to_vec())
}

/// Accepts version 2 and the old single-path version 1 (empty → Activate).
pub fn decode_request(bytes: &[u8]) -> Result<Request, String> {
    let all = units(bytes)?;
    match all.first() {
        Some(1) => {
            let path = decode(bytes)?;
            Ok(Request {
                kind: if path.is_empty() {
                    RequestKind::Activate
                } else {
                    RequestKind::Open
                },
                path,
            })
        }
        Some(2) => {
            if all.len() < 3 || all.last() != Some(&0) || all[2..all.len() - 1].contains(&0) {
                return Err("invalid COPYDATA request".into());
            }
            let kind = match all[1] {
                0 => RequestKind::Open,
                1 => RequestKind::Select,
                2 => RequestKind::NewWindow,
                3 => RequestKind::Activate,
                _ => return Err("unknown COPYDATA request kind".into()),
            };
            let path = all[2..all.len() - 1].to_vec();
            if matches!(kind, RequestKind::Open | RequestKind::Select) && path.is_empty() {
                return Err("COPYDATA request without a path".into());
            }
            Ok(Request { kind, path })
        }
        _ => Err("invalid COPYDATA version".into()),
    }
}

/// Return drive-letter paths and UNC paths rooted at `\\server\share` unchanged.
/// Return an empty string for virtual locations, Shell namespace paths, invalid
/// characters, or alternate data streams.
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

#[cfg(test)]
mod request_tests {
    use super::*;
    #[test]
    fn virtual_folders_are_empty() {
        for path in [
            r"archive://D:\a.zip/sub",
            "ftp://host:21/",
            "ftps://host:21/",
            "sftp://user@host:22/x",
            r"\\server",
            r"\\server\",
            r"\\wsl$",
            r"\\wsl$\",
            r"\\wsl.localhost",
            r"\\wsl.localhost\",
            "labels://Red",
            "::home::",
            "::recycle_bin::",
            "devfake://slow",
        ] {
            assert_eq!(normalize(path), "");
        }
    }
    #[test]
    fn local_and_shared_folders_are_unchanged() {
        for path in [
            r"D:\folder",
            "D:/folder",
            r"D:\??\???",
            r"\\server\share\sub",
        ] {
            assert_eq!(normalize(path), path);
        }
        for path in [
            r"D:\bad:stream",
            r"\\.\share",
            r"\\?\D:\folder",
            "D:\\bad\nname",
        ] {
            assert_eq!(normalize(path), "");
        }
    }
    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }
    #[test]
    fn request_round_trip_every_kind() {
        for (kind, path) in [
            (RequestKind::Open, w(r"D:\中文 转发")),
            (RequestKind::Select, w(r"D:\a\x.txt")),
            (RequestKind::NewWindow, Vec::new()),
            (RequestKind::Activate, Vec::new()),
        ] {
            let request = Request { kind, path };
            let bytes = encode_request(&request).unwrap();
            assert_eq!(decode_request(&bytes).unwrap(), request);
        }
    }
    #[test]
    fn old_single_path_payload_is_still_accepted() {
        let bytes = encode(&w(r"D:\old")).unwrap();
        assert_eq!(
            decode_request(&bytes).unwrap(),
            Request {
                kind: RequestKind::Open,
                path: w(r"D:\old")
            }
        );
        let bytes = encode(&[]).unwrap();
        assert_eq!(decode_request(&bytes).unwrap(), Request::activate());
    }
    #[test]
    fn malformed_requests_are_rejected() {
        assert!(decode_request(&[]).is_err());
        assert!(decode_request(&[3, 0, 0, 0]).is_err()); // unknown version
        let bad_kind: Vec<u8> = [2u16, 9, 0].iter().flat_map(|u| u.to_le_bytes()).collect();
        assert!(decode_request(&bad_kind).is_err());
        let no_path: Vec<u8> = [2u16, 0, 0].iter().flat_map(|u| u.to_le_bytes()).collect();
        assert!(decode_request(&no_path).is_err());
        let embedded: Vec<u8> = [2u16, 0, 65, 0, 66, 0]
            .iter()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert!(decode_request(&embedded).is_err());
        let unterminated: Vec<u8> = [2u16, 1, 65].iter().flat_map(|u| u.to_le_bytes()).collect();
        assert!(decode_request(&unterminated).is_err());
        assert!(encode_request(&Request {
            kind: RequestKind::Open,
            path: vec![65, 0, 66]
        })
        .is_err());
    }
}

use crate::normalize_host;
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
};

const MAX_ZONE_BYTES: u64 = 64 * 1024;

/// Discard URL paths, credentials and query strings before returning to callers.
#[derive(Default, Eq, PartialEq)]
pub struct Source {
    pub marked: bool,
    pub zone_id: Option<u32>,
    pub has_referrer: bool,
    pub referrer_host: Option<String>,
    pub host_url_host: Option<String>,
    origin_only: bool,
    pub(crate) built_in: bool,
    has_host: bool,
    malformed: bool,
}

impl Source {
    pub(crate) fn diagnostic(&self, path: &Path) -> String {
        let mark = if !self.marked {
            "没有标记"
        } else if self.malformed {
            "标记读不懂"
        } else {
            "有标记"
        };
        let extension = path
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| s.len() <= 16 && s.bytes().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or("-");
        let zone = self.zone_id.map_or_else(|| "-".into(), |id| id.to_string());
        format!(
            "{mark} ZoneId={zone} ReferrerUrl={} HostUrl={} ext={extension}",
            self.has_referrer, self.has_host
        )
    }

    pub fn site(&self) -> Option<&str> {
        if self.built_in || !matches!(self.zone_id, Some(0..=4)) {
            return None;
        }
        if self.origin_only {
            self.host_url_host.as_deref()
        } else {
            self.referrer_host.as_deref()
        }
    }
}

fn decode(bytes: &[u8]) -> Option<String> {
    if bytes.starts_with(&[255, 254]) || bytes.starts_with(&[254, 255]) {
        let word = if bytes[0] == 255 {
            u16::from_le_bytes
        } else {
            u16::from_be_bytes
        };
        let (chunks, remainder) = bytes[2..].as_chunks::<2>();
        if !remainder.is_empty() {
            return None;
        }
        let words: Vec<_> = chunks.iter().copied().map(word).collect();
        String::from_utf16(&words).ok()
    } else {
        std::str::from_utf8(bytes)
            .ok()
            .map(|s| s.trim_start_matches('\u{feff}').to_owned())
    }
}

fn web_host(value: &str) -> Option<String> {
    let (scheme, _) = value.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    normalize_host(value).ok()
}

pub(crate) fn unreadable() -> Source {
    Source {
        marked: true,
        malformed: true,
        ..Source::default()
    }
}

fn parse(bytes: &[u8]) -> Source {
    let mut source = unreadable();
    if bytes.len() as u64 > MAX_ZONE_BYTES {
        return source;
    }
    let Some(text) = decode(bytes) else {
        return source;
    };
    // Attachment Services can include the terminating character in the stream.
    let text = text.trim_end_matches('\0');
    if text.contains('\0') {
        return source;
    }
    let mut in_zone = false;
    let mut seen_zone = false;
    let mut seen_id = false;
    let mut seen_referrer = false;
    let mut seen_host = false;
    let mut ambiguous = false;
    for line in text.split(['\r', '\n']).map(str::trim) {
        if line.starts_with('[') {
            in_zone = line.eq_ignore_ascii_case("[ZoneTransfer]");
            ambiguous |= in_zone && seen_zone;
            seen_zone |= in_zone;
            continue;
        }
        if !in_zone {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            ambiguous |= line.eq_ignore_ascii_case("ReferrerUrl");
            continue;
        };
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "orieldownload" => source.built_in |= value == "1",
            "zoneid" => {
                ambiguous |= seen_id;
                seen_id = true;
                source.zone_id = value.parse().ok();
            }
            "hosturl" => {
                source.has_host |= !value.is_empty();
                source.host_url_host = web_host(value);
                source.origin_only = !seen_host
                    && value.split_once("://").is_some_and(|(_, rest)| {
                        let authority = rest.strip_suffix('/').unwrap_or(rest);
                        !authority.contains(['/', '?', '#', '@', '\\'])
                    });
                seen_host = true;
            }
            "referrerurl" => {
                ambiguous |= seen_referrer;
                seen_referrer = true;
                source.has_referrer |= !value.is_empty();
                source.referrer_host = web_host(value);
            }
            _ => {}
        }
    }
    source.malformed = ambiguous || !matches!(source.zone_id, Some(0..=4));
    source.origin_only &= !seen_referrer && !ambiguous;
    if ambiguous {
        source.referrer_host = None;
    }
    source
}

// The caller keeps the checked base file open without delete sharing.
pub(crate) fn read_stream(path: &Path) -> io::Result<Source> {
    Ok(zone_bytes(path)?.map_or_else(Source::default, |bytes| parse(&bytes)))
}

pub(crate) fn zone_bytes(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let file = OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0)
        .custom_flags((FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(stream);
    let file = match file {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let mut bytes = Vec::new();
    file.take(MAX_ZONE_BYTES + 1).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

pub(crate) fn same_zone(a: &Path, b: &Path) -> bool {
    matches!((zone_bytes(a), zone_bytes(b)), (Ok(Some(x)), Ok(Some(y)))
        if x.len() as u64 <= MAX_ZONE_BYTES && x == y && matches!(parse(&x).zone_id, Some(0..=4)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_exclude_names_and_distinguish_bad_streams() {
        let path = Path::new("private/folder/secret.txt");
        let body = [
            "[ZoneTransfer]\nZoneId=3\nHostUrl=https:",
            "//secret.test/query\nReferrerUrl=bad",
        ]
        .concat();
        assert_eq!(
            parse(body.as_bytes()).diagnostic(path),
            "有标记 ZoneId=3 ReferrerUrl=true HostUrl=true ext=txt"
        );
        assert!(parse(b"bad\0mark")
            .diagnostic(path)
            .starts_with("标记读不懂"));
        assert!(Source::default().diagnostic(path).starts_with("没有标记"));
        assert!(!parse(b"")
            .diagnostic(Path::new("x.a\nsecret"))
            .contains("secret"));
    }

    #[test]
    fn attachment_terminator_is_only_allowed_at_the_end() {
        let mark = [
            "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https:",
            "//portal.test/",
        ]
        .concat();
        for (body, expected) in [
            (format!("{mark}\0"), Some("portal.test")),
            (format!("{mark}\0\nOther=1\0"), None),
        ] {
            let mut le = vec![255, 254];
            le.extend(body.encode_utf16().flat_map(u16::to_le_bytes));
            let mut be = vec![254, 255];
            be.extend(body.encode_utf16().flat_map(u16::to_be_bytes));
            for bytes in [body.into_bytes(), le, be] {
                assert_eq!(parse(&bytes).site(), expected);
            }
        }
    }

    #[test]
    fn built_in_download_is_not_a_browser_delivery() {
        let mark = [
            "[ZoneTransfer]\nZoneId=3\nHostUrl=https:",
            "//portal.test/\nOrielDownload=1\n",
        ]
        .concat();
        let source = parse(mark.as_bytes());
        assert_eq!(source.zone_id, Some(3));
        assert!(source.site().is_none());
    }

    #[test]
    fn origin_only_without_a_referrer_identifies_exports() {
        for tail in ["", "/", ":8470/"] {
            let body = [
                "[ZoneTransfer]\nZoneId=3\nHostUrl=https:",
                "//portal.test",
                tail,
            ]
            .concat();
            assert_eq!(parse(body.as_bytes()).site(), Some("portal.test"));
        }
        for tail in [
            "/file",
            "/?",
            "#",
            "//",
            "/\nReferrerUrl=",
            "\nReferrerUrl=invalid",
            "\nReferrerUrl=\nReferrerUrl=",
            "\nHostUrl=",
        ] {
            let body = [
                "[ZoneTransfer]\nZoneId=3\nHostUrl=http:",
                "//portal.test",
                tail,
            ]
            .concat();
            assert!(parse(body.as_bytes()).site().is_none());
        }
    }

    #[test]
    fn referrer_takes_precedence_over_host() {
        let body = [
            "[zonetransfer]\rZoNeId = 3\r\nhOsTuRL=https:",
            "//cdn.test\n",
        ]
        .concat();
        let source = parse(body.as_bytes());
        assert!(source.marked && !source.has_referrer);
        assert_eq!(source.referrer_host, None);
        assert_eq!(source.host_url_host.as_deref(), Some("cdn.test"));
        let body = [body.as_str(), "referrerurl=https:", "//例子.测试/"].concat();
        let mut le = vec![255, 254];
        le.extend(body.encode_utf16().flat_map(u16::to_le_bytes));
        let mut be = vec![254, 255];
        be.extend(body.encode_utf16().flat_map(u16::to_be_bytes));
        for bytes in [le, be, format!("\u{feff}{body}").into_bytes()] {
            let source = parse(&bytes);
            assert!(source.marked && source.has_referrer);
            assert_eq!(source.zone_id, Some(3));
            assert_eq!(
                source.referrer_host.as_deref(),
                Some("xn--fsqu00a.xn--0zwm56d")
            );
        }
    }

    #[test]
    fn conflicting_zone_fields_never_route() {
        for extra in ["ZoneId=0", "ReferrerUrl=", "[ZoneTransfer]"] {
            let data = [
                "[ZoneTransfer]\nZoneId=3\n",
                extra,
                "\nReferrerUrl=https:",
                "//portal.test",
            ]
            .concat();
            assert!(parse(data.as_bytes()).referrer_host.is_none());
        }
    }

    #[test]
    fn malformed_or_ambiguous_marks_never_route() {
        for text in [
            "[other]\nReferrerUrl=",
            "[ZoneTransfer]\nReferrerUrl=about:internet\nOther=",
            "[ZoneTransfer]\nReferrerUrl=bad\nReferrerUrl=",
            "[ZoneTransfer]\nReferrerUrl=",
        ] {
            let mut data = [text, "https:", "//portal.test"].concat().into_bytes();
            if text == "[ZoneTransfer]\nReferrerUrl=" {
                data.resize(MAX_ZONE_BYTES as usize + 1, b'/');
            }
            assert!(parse(&data).referrer_host.is_none());
        }
        for bytes in [&[255, 254, 0][..], &[0xff, 0], &[]] {
            let source = parse(bytes);
            assert!(source.marked && source.referrer_host.is_none());
        }
    }
}

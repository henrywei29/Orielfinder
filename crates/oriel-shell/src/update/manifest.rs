//! Pure update manifest parsing, strict validation, version comparison, and naming helpers.

use super::policy::{ParsedUrl, UrlPolicy};
use serde_json::Value;
use std::{collections::BTreeMap, fmt};

pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
pub const MIN_INSTALLER_SIZE: u64 = 1;
pub const MAX_INSTALLER_SIZE: u64 = 200 * 1024 * 1024;
pub const MAX_NOTES_CHARS: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

impl Version {
    pub fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.split('.');
        let major = parse_segment(parts.next()?)?;
        let minor = parse_segment(parts.next()?)?;
        let patch = parse_segment(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }

    pub fn is_strictly_newer_than(self, current: Self) -> bool {
        self > current
    }
}

fn parse_segment(raw: &str) -> Option<u16> {
    if raw.is_empty() || raw.len() > 5 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u16>().ok()
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallerInfo {
    pub url: ParsedUrl,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub version: Version,
    pub released: String,
    pub notes: BTreeMap<String, String>,
    pub installer: InstallerInfo,
}

impl Manifest {
    /// Look up release notes for the current UI language code (matching `locales/*.txt`),
    /// falling back to English (`en`).
    pub fn notes_for(&self, lang_code: &str) -> &str {
        self.notes
            .get(lang_code)
            .filter(|s| !s.is_empty())
            .or_else(|| self.notes.get("en"))
            .map(String::as_str)
            .unwrap_or("")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManifestError {
    TooLarge,
    InvalidUtf8,
    InvalidJson,
    UnsupportedSchema,
    InvalidVersion,
    InvalidReleased,
    MissingNotesEn,
    InvalidInstaller,
    InvalidUrl,
    InvalidSize,
    InvalidSha256,
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::TooLarge => "manifest exceeds 64 KB limit",
            Self::InvalidUtf8 => "manifest is not valid UTF-8",
            Self::InvalidJson => "manifest is not valid JSON",
            Self::UnsupportedSchema => "unsupported manifest schema version",
            Self::InvalidVersion => "invalid version string",
            Self::InvalidReleased => "missing or invalid released date",
            Self::MissingNotesEn => "missing English release notes",
            Self::InvalidInstaller => "missing or invalid installer object",
            Self::InvalidUrl => "installer URL rejected by policy",
            Self::InvalidSize => "installer size out of range",
            Self::InvalidSha256 => "invalid installer SHA-256",
        };
        f.write_str(msg)
    }
}

pub fn sanitize_notes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_NOTES_CHARS));
    let mut chars = raw.chars().peekable();
    let mut count = 0usize;
    while let Some(c) = chars.next() {
        let mapped = match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                Some('\n')
            }
            '\n' | '\t' => Some(c),
            c if c.is_control() => None,
            // Strip Unicode bidirectional override / isolate formatting characters.
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' => None,
            c => Some(c),
        };
        if let Some(ch) = mapped {
            if count >= MAX_NOTES_CHARS {
                break;
            }
            out.push(ch);
            count += 1;
        }
    }
    out
}

pub fn parse_manifest(bytes: &[u8], policy: UrlPolicy) -> Result<Manifest, ManifestError> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(ManifestError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ManifestError::InvalidUtf8)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc: Value = serde_json::from_str(text).map_err(|_| ManifestError::InvalidJson)?;
    let obj = doc.as_object().ok_or(ManifestError::InvalidJson)?;

    if obj.get("schema").and_then(Value::as_u64) != Some(1) {
        return Err(ManifestError::UnsupportedSchema);
    }

    let version = obj
        .get("version")
        .and_then(Value::as_str)
        .and_then(Version::parse)
        .ok_or(ManifestError::InvalidVersion)?;

    let released = obj
        .get("released")
        .and_then(Value::as_str)
        .map(sanitize_notes)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty() && s.len() <= 64)
        .ok_or(ManifestError::InvalidReleased)?;

    let notes_obj = obj
        .get("notes")
        .and_then(Value::as_object)
        .ok_or(ManifestError::MissingNotesEn)?;
    let mut notes = BTreeMap::new();
    for (lang, value) in notes_obj {
        let Some(text) = value.as_str() else {
            return Err(ManifestError::MissingNotesEn);
        };
        notes.insert(lang.clone(), sanitize_notes(text));
    }
    if !notes.get("en").is_some_and(|s| !s.trim().is_empty()) {
        return Err(ManifestError::MissingNotesEn);
    }

    let installer_obj = obj
        .get("installer")
        .and_then(Value::as_object)
        .ok_or(ManifestError::InvalidInstaller)?;

    let url_raw = installer_obj
        .get("url")
        .and_then(Value::as_str)
        .ok_or(ManifestError::InvalidInstaller)?;
    let url = policy
        .validate_url(url_raw)
        .map_err(|_| ManifestError::InvalidUrl)?;

    let size = installer_obj
        .get("size")
        .and_then(Value::as_u64)
        .filter(|&n| (MIN_INSTALLER_SIZE..=MAX_INSTALLER_SIZE).contains(&n))
        .ok_or(ManifestError::InvalidSize)?;

    let sha_raw = installer_obj
        .get("sha256")
        .and_then(Value::as_str)
        .ok_or(ManifestError::InvalidSha256)?;
    if !is_valid_sha256(sha_raw) {
        return Err(ManifestError::InvalidSha256);
    }
    let sha256 = sha_raw.to_ascii_lowercase();

    Ok(Manifest {
        version,
        released,
        notes,
        installer: InstallerInfo { url, size, sha256 },
    })
}

pub fn is_valid_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Program-generated installer filename; URL filenames are never used on disk.
pub fn installer_filename(is_dev: bool, version: Version) -> String {
    let prefix = if is_dev {
        "OrielFolderDev"
    } else {
        "OrielFolder"
    };
    format!("{prefix}-{version}-x64-Setup.exe")
}

/// Program-generated `.part` staging filename.
pub fn part_filename(is_dev: bool, version: Version) -> String {
    format!("{}.part", installer_filename(is_dev, version))
}

/// Returns `(version, is_part)` if `name` matches this build's exact installer naming pattern.
pub fn parse_owned_artifact(name: &str, is_dev: bool) -> Option<(Version, bool)> {
    let prefix = if is_dev {
        "OrielFolderDev-"
    } else {
        "OrielFolder-"
    };
    let rest = name.strip_prefix(prefix)?;
    let (ver_str, is_part) = if let Some(v) = rest.strip_suffix("-x64-Setup.exe.part") {
        (v, true)
    } else {
        (rest.strip_suffix("-x64-Setup.exe")?, false)
    };
    let version = Version::parse(ver_str)?;
    // Ensure canonical formatting (no leading-zero spoofing like 02.0.1).
    let expected = if is_part {
        part_filename(is_dev, version)
    } else {
        installer_filename(is_dev, version)
    };
    (name == expected).then_some((version, is_part))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_json(overrides: &str) -> Vec<u8> {
        format!(
            r#"{{
                "schema": 1,
                "version": "2.0.1",
                "released": "2027-01-10",
                "notes": {{ "en": "Bug fixes", "zh-Hans": "修复问题" }},
                "installer": {{
                    "url": "https://github.com/henrywei29/Orielfinder/releases/download/v2.0.1/OrielFolder-2.0.1-x64-Setup.exe",
                    "size": 23546077,
                    "sha256": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
                }}
                {overrides}
            }}"#
        )
        .into_bytes()
    }

    #[test]
    fn parses_valid_manifest_ignores_unknown_top_level_keys_and_normalizes_sha() {
        let m = parse_manifest(
            &sample_json(r#","extra_future_key": [1, 2, 3]"#),
            UrlPolicy::Release,
        )
        .unwrap();
        assert_eq!(
            m.version,
            Version {
                major: 2,
                minor: 0,
                patch: 1
            }
        );
        assert_eq!(m.released, "2027-01-10");
        assert_eq!(m.notes_for("zh-Hans"), "修复问题");
        assert_eq!(m.notes_for("ja"), "Bug fixes");
        assert_eq!(m.notes_for("en"), "Bug fixes");
        assert_eq!(m.installer.size, 23_546_077);
        assert_eq!(
            m.installer.sha256,
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        );
    }

    #[test]
    fn rejects_invalid_manifests() {
        assert_eq!(
            parse_manifest(&vec![b' '; MAX_MANIFEST_BYTES + 1], UrlPolicy::Release),
            Err(ManifestError::TooLarge)
        );
        assert_eq!(
            parse_manifest(b"{not json", UrlPolicy::Release),
            Err(ManifestError::InvalidJson)
        );
        assert_eq!(
            parse_manifest(b"[]", UrlPolicy::Release),
            Err(ManifestError::InvalidJson)
        );
        let bad_schema = r#"{"schema":2,"version":"2.0.1","released":"2027-01-10","notes":{"en":"hi"},"installer":{"url":"http://127.0.0.1:8080/a.exe","size":10,"sha256":"0000000000000000000000000000000000000000000000000000000000000000"}}"#;
        assert_eq!(
            parse_manifest(bad_schema.as_bytes(), UrlPolicy::DevLoopback),
            Err(ManifestError::UnsupportedSchema)
        );
        let missing_notes = r#"{"schema":1,"version":"2.0.1","released":"2027-01-10","notes":{"zh-Hans":"中文"},"installer":{"url":"http://127.0.0.1:8080/a.exe","size":10,"sha256":"0000000000000000000000000000000000000000000000000000000000000000"}}"#;
        assert_eq!(
            parse_manifest(missing_notes.as_bytes(), UrlPolicy::DevLoopback),
            Err(ManifestError::MissingNotesEn)
        );
        let bad_sha = r#"{"schema":1,"version":"2.0.1","released":"2027-01-10","notes":{"en":"hi"},"installer":{"url":"http://127.0.0.1:8080/a.exe","size":10,"sha256":"xyz"}}"#;
        assert_eq!(
            parse_manifest(bad_sha.as_bytes(), UrlPolicy::DevLoopback),
            Err(ManifestError::InvalidSha256)
        );
        let zero_size = r#"{"schema":1,"version":"2.0.1","released":"2027-01-10","notes":{"en":"hi"},"installer":{"url":"http://127.0.0.1:8080/a.exe","size":0,"sha256":"0000000000000000000000000000000000000000000000000000000000000000"}}"#;
        assert_eq!(
            parse_manifest(zero_size.as_bytes(), UrlPolicy::DevLoopback),
            Err(ManifestError::InvalidSize)
        );
        let huge_size = format!(
            r#"{{"schema":1,"version":"2.0.1","released":"2027-01-10","notes":{{"en":"hi"}},"installer":{{"url":"http://127.0.0.1:8080/a.exe","size":{},"sha256":"0000000000000000000000000000000000000000000000000000000000000000"}}}}"#,
            MAX_INSTALLER_SIZE + 1
        );
        assert_eq!(
            parse_manifest(huge_size.as_bytes(), UrlPolicy::DevLoopback),
            Err(ManifestError::InvalidSize)
        );
        let bad_ver = r#"{"schema":1,"version":"2.0.65536","released":"2027-01-10","notes":{"en":"hi"},"installer":{"url":"http://127.0.0.1:8080/a.exe","size":10,"sha256":"0000000000000000000000000000000000000000000000000000000000000000"}}"#;
        assert_eq!(
            parse_manifest(bad_ver.as_bytes(), UrlPolicy::DevLoopback),
            Err(ManifestError::InvalidVersion)
        );
        let missing_installer =
            r#"{"schema":1,"version":"2.0.1","released":"2027-01-10","notes":{"en":"hi"}}"#;
        assert_eq!(
            parse_manifest(missing_installer.as_bytes(), UrlPolicy::DevLoopback),
            Err(ManifestError::InvalidInstaller)
        );
    }

    #[test]
    fn version_comparison_requires_strictly_newer() {
        let cur = Version::parse("2.0.0").unwrap();
        assert!(!Version::parse("2.0.0").unwrap().is_strictly_newer_than(cur));
        assert!(!Version::parse("1.9.9").unwrap().is_strictly_newer_than(cur));
        assert!(Version::parse("2.0.1").unwrap().is_strictly_newer_than(cur));
        assert!(Version::parse("2.1.0").unwrap().is_strictly_newer_than(cur));
        assert!(Version::parse("3.0.0").unwrap().is_strictly_newer_than(cur));
        assert!(Version::parse("2.0").is_none());
        assert!(Version::parse("2.0.0.1").is_none());
        assert!(Version::parse("2.0.0-beta").is_none());
    }

    #[test]
    fn notes_sanitization_strips_controls_and_caps_length() {
        let raw = format!(
            "Line1\r\nLine2\x00\x07\x1b\tEnd\u{202E}{}",
            "a".repeat(5000)
        );
        let clean = sanitize_notes(&raw);
        assert!(clean.starts_with("Line1\nLine2\tEnd"));
        assert!(!clean.contains('\x00'));
        assert!(!clean.contains('\x07'));
        assert!(!clean.contains('\u{202E}'));
        assert_eq!(clean.chars().count(), MAX_NOTES_CHARS);
    }

    #[test]
    fn owned_artifact_matcher_accepts_only_own_format() {
        let v = Version::parse("2.0.1").unwrap();
        assert_eq!(
            parse_owned_artifact("OrielFolderDev-2.0.1-x64-Setup.exe", true),
            Some((v, false))
        );
        assert_eq!(
            parse_owned_artifact("OrielFolderDev-2.0.1-x64-Setup.exe.part", true),
            Some((v, true))
        );
        assert_eq!(
            parse_owned_artifact("OrielFolder-2.0.1-x64-Setup.exe", true),
            None
        );
        assert_eq!(
            parse_owned_artifact("OrielFolder-2.0.1-x64-Setup.exe", false),
            Some((v, false))
        );
        assert_eq!(parse_owned_artifact("notes.txt", true), None);
        assert_eq!(parse_owned_artifact("pending.json", true), None);
        assert_eq!(parse_owned_artifact("install-2.0.1.log", true), None);
    }
}

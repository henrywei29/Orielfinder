//! ZIP directory parsing, virtual folders and archive name policy. No platform I/O.
//! 7z and RAR directories come from the native engine and share the same tree.
#![forbid(unsafe_code)]
pub mod directory;
mod encryption;
mod extract;
pub use encryption::{Aes, Crypto, ZipPassword};
mod index;
mod native;
mod write;
pub use directory::DIRECTORY_LIMIT;
pub use extract::{
    extract_buffered, extract_entry, extract_with_password, verify_password, Member,
};
pub use index::*;
pub use native::{
    rar5_password_check, rar_is_solid, NativeEntry, NativeIndexBuilder, NativeMember, Rar5Check,
};
pub use write::ZipWriter;
#[cfg(test)]
mod tests;

pub const ARCHIVE_EXTENSIONS: [&str; 14] = [
    ".tar.gz", ".tar.bz2", ".tar.xz", ".zip", ".7z", ".rar", ".tar", ".gz", ".bz2", ".xz", ".tgz",
    ".tbz2", ".txz", ".cab",
];
fn suffix(name: &str, ext: &str) -> bool {
    name.get(name.len().saturating_sub(ext.len())..)
        .is_some_and(|s| s.eq_ignore_ascii_case(ext))
}
pub fn is_archive_file_name(name: &str, is_dir: bool) -> bool {
    !is_dir && ARCHIVE_EXTENSIONS.iter().any(|ext| suffix(name, ext))
}
/// Archives that open as folders. The native engine behind 7z and RAR is x64 only.
pub const BROWSABLE_EXTENSIONS: &[&str] = if cfg!(target_arch = "x86_64") {
    &[".zip", ".7z", ".rar"]
} else {
    &[".zip"]
};
pub fn is_browsable_archive_name(name: &str, is_dir: bool) -> bool {
    !is_dir && BROWSABLE_EXTENSIONS.iter().any(|ext| suffix(name, ext))
}
/// Offsets just past every component of `path` that is named like a browsable archive.
pub fn archive_boundaries(path: &str) -> impl Iterator<Item = usize> + '_ {
    path.match_indices('.').filter_map(|(dot, _)| {
        BROWSABLE_EXTENSIONS.iter().find_map(|ext| {
            let end = dot + ext.len();
            (path.get(dot..end)?.eq_ignore_ascii_case(ext)
                && (end == path.len() || path[end..].starts_with(['/', '\\'])))
            .then_some(end)
        })
    })
}
/// Cheap pre-check for typed addresses; a hit still needs a worker to probe the file.
pub fn mentions_browsable_archive(text: &str) -> bool {
    BROWSABLE_EXTENSIONS.iter().any(|ext| {
        text.as_bytes()
            .windows(ext.len())
            .any(|s| s.eq_ignore_ascii_case(ext.as_bytes()))
    })
}
pub fn normalize_zip_code_page(raw: i64) -> u32 {
    match raw {
        949 | 936 | 950 | 932 | 1252 => raw as u32,
        _ => 0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveError {
    Corrupt,
    MultiDisk,
    Encrypted,
    Unsupported,
    EntryLimit,
    DirectoryTooLarge,
    Cancelled,
    Io(std::io::ErrorKind, Option<i32>),
}
impl From<std::io::Error> for ArchiveError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            Self::Corrupt
        } else {
            Self::Io(e.kind(), e.raw_os_error())
        }
    }
}

pub trait CodePageDecoder {
    fn decode_code_page(&self, code_page: u32, bytes: &[u8]) -> Option<String>;
    fn system_ansi_code_page(&self) -> u32;
}
fn decode_name(bytes: &[u8], flags: u16, page: u32, decoder: &impl CodePageDecoder) -> String {
    if flags & 0x800 != 0 || page == 65001 || bytes.is_ascii() {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let page = if page == 0 {
        if let Ok(s) = std::str::from_utf8(bytes) {
            return s.to_owned();
        }
        decoder.system_ansi_code_page()
    } else {
        page
    };
    if page != 65001 {
        if let Some(s) = decoder.decode_code_page(page, bytes) {
            return s;
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn has_ads(name: &str) -> bool {
    name.contains(':')
}
/// Validates the lexical name before joining a ZIP member to a Windows extraction root.
pub fn safe_relative_path(name: &str) -> bool {
    !has_ads(name)
        && !name.starts_with(['/', '\\'])
        && name
            .strip_suffix(['/', '\\'])
            .unwrap_or(name)
            .split(['/', '\\'])
            .all(|p| {
                let stem = p
                    .split('.')
                    .next()
                    .unwrap_or("")
                    .trim_end()
                    .to_ascii_uppercase();
                !p.is_empty()
                    && !p.ends_with(['.', ' '])
                    && !p.chars().any(|c| c.is_control() || "<>\"|?*".contains(c))
                    && !matches!(
                        stem.as_str(),
                        "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$"
                    )
                    && !stem
                        .strip_prefix("COM")
                        .or_else(|| stem.strip_prefix("LPT"))
                        .is_some_and(|n| {
                            matches!(
                                n,
                                "1" | "2"
                                    | "3"
                                    | "4"
                                    | "5"
                                    | "6"
                                    | "7"
                                    | "8"
                                    | "9"
                                    | "¹"
                                    | "²"
                                    | "³"
                            )
                        })
            })
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut v = i as u32;
        let mut bit = 0;
        while bit < 8 {
            v = if v & 1 != 0 {
                0xedb88320 ^ (v >> 1)
            } else {
                v >> 1
            };
            bit += 1;
        }
        table[i] = v;
        i += 1;
    }
    table
};
pub struct Crc32(u32);
impl Default for Crc32 {
    fn default() -> Self {
        Self(u32::MAX)
    }
}
impl Crc32 {
    pub fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = CRC_TABLE[((self.0 as u8) ^ byte) as usize] ^ (self.0 >> 8);
        }
    }
    pub fn finish(self) -> u32 {
        !self.0
    }
}
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = Crc32::default();
    crc.update(bytes);
    crc.finish()
}

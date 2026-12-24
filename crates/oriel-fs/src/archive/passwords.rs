//! Worker-only, process-local credentials. Never attach these to jobs or indexes.
use super::{
    cng::Cng,
    format, native,
    staging::{locked_layer, Error},
    system_ansi_code_page, system_page, Format, Key,
};
use crate::remote::Secret;
use oriel_archive::{ArchiveError, ZipPassword};
use std::{
    collections::HashMap,
    fs::File,
    io,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};
use windows::Win32::Globalization::{GetOEMCP, WideCharToMultiByte, WC_NO_BEST_FIT_CHARS};

// One version per outer file. Replacing it drops all its nested secrets at once.
struct Passwords {
    version: (u64, u64),
    layers: HashMap<String, Arc<Cached>>,
}
pub(super) struct Cached {
    key: Key,
    pub(super) secret: Secret,
    verified: bool,
}
impl Cached {
    // A late failure must never discard a replacement supplied by another worker.
    pub(super) fn retry(&self) -> bool {
        if self.verified {
            return false;
        }
        let (outer, inner) = identity(&self.key);
        if let Some(passwords) = table().get_mut(outer.as_ref()) {
            if passwords
                .layers
                .get(inner)
                .is_some_and(|p| std::ptr::eq(self, p.as_ref()))
            {
                passwords.layers.remove(inner);
            }
        }
        true
    }
    pub(super) fn read_error(&self, error: ArchiveError) -> ArchiveError {
        if matches!(error, ArchiveError::Corrupt | ArchiveError::Encrypted) && self.retry() {
            ArchiveError::Encrypted
        } else {
            error
        }
    }
}
fn table() -> MutexGuard<'static, HashMap<String, Passwords>> {
    static TABLE: OnceLock<Mutex<HashMap<String, Passwords>>> = OnceLock::new();
    TABLE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}
fn normalized(path: &str) -> std::borrow::Cow<'_, str> {
    let path = path.trim_start_matches(r"\\?\");
    if path.contains('/') {
        path.replace('/', "\\").into()
    } else {
        path.into()
    }
}
fn identity(key: &Key) -> (std::borrow::Cow<'_, str>, &str) {
    // '|' is forbidden in both local paths and staged member names.
    let (outer, inner) = key.path.split_once('|').unwrap_or((&key.path, ""));
    (normalized(outer), inner)
}
pub(super) fn get(key: &Key) -> Option<Arc<Cached>> {
    let mut table = table();
    if table.is_empty() {
        return None;
    }
    let (outer, inner) = identity(key);
    let passwords = table.get(outer.as_ref())?;
    if passwords.version != (key.size, key.modified) {
        table.remove(outer.as_ref());
        return None;
    }
    passwords.layers.get(inner).cloned()
}
fn remember(key: &Key, secret: Secret, verified: bool) {
    let (outer, inner) = identity(key);
    let mut table = table();
    let version = (key.size, key.modified);
    let passwords = table
        .entry(outer.into_owned())
        .or_insert_with(|| Passwords {
            version,
            layers: HashMap::new(),
        });
    if passwords.version != version {
        passwords.layers.clear();
        passwords.version = version;
    }
    passwords.layers.insert(
        inner.to_owned(),
        Arc::new(Cached {
            key: key.clone(),
            secret,
            verified,
        }),
    );
}
pub(super) fn for_path(path: &Path) -> Option<Arc<Cached>> {
    {
        let table = table();
        if table.is_empty()
            || !table.contains_key(normalized(&path.to_string_lossy().to_lowercase()).as_ref())
        {
            return None;
        }
    }
    get(&Key::new(path, &path.metadata().ok()?, 0))
}
pub fn is_unlocked(path: &Path) -> bool {
    for_path(path).is_some()
}

pub(super) fn borrow(secret: &Secret) -> ZipPassword<'_> {
    ZipPassword::new(secret.expose(), &Cng)
}
pub struct ZipKey(Arc<Cached>);
impl ZipKey {
    pub fn as_password(&self) -> ZipPassword<'_> {
        borrow(&self.0.secret)
    }
    pub fn read_error(&self, error: ArchiveError) -> ArchiveError {
        self.0.read_error(error)
    }
}
/// Called only for an encrypted directory, with the executor's already-open file.
pub fn zip_password(path: &Path, file: &File) -> io::Result<Option<ZipKey>> {
    Ok(get(&Key::new(path, &file.metadata()?, 0)).map(ZipKey))
}

pub fn needs_password(path: &Path, cancel: impl Fn() -> bool) -> Result<Option<String>, Error> {
    Ok(locked_layer(path, &cancel)?.map(|(path, _, _)| {
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }))
}
/// Verify just the first locked layer. Call needs_password again for deeper layers.
pub fn unlock(path: &Path, password: &Secret, cancel: impl Fn() -> bool) -> Result<(), Error> {
    let Some((path, key, headers)) = locked_layer(path, &cancel)? else {
        return Ok(());
    };
    let mut file = File::open(&path)?;
    if !key.path.contains('|') && Key::new(&path, &file.metadata()?, key.page) != key {
        return Err(Error::ArchiveCorrupt);
    }
    let (secret, verified) = match format(&path, &mut file)? {
        Format::Zip => verify_zip(&mut file, password, &cancel)?,
        format => {
            let checked =
                matches!(format, Format::Rar { .. }) && verify_rar5(&mut file, password, &cancel)?;
            let verified = checked || native::verify(&path, format, headers, password, &cancel)?;
            (password.duplicate(), verified)
        }
    };
    if cancel() {
        return Err(Error::Cancelled);
    }
    remember(&key, secret, verified);
    Ok(())
}

fn verify_rar5(
    reader: &mut (impl io::Read + io::Seek),
    password: &Secret,
    cancel: &impl Fn() -> bool,
) -> Result<bool, Error> {
    let record = match oriel_archive::rar5_password_check(reader, cancel) {
        Ok(Some(record)) => record,
        Ok(None) | Err(ArchiveError::Corrupt) => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    match Cng::check_rar5(&record, password.expose()) {
        Err(ArchiveError::Encrypted) => Err(Error::WrongPassword),
        result => result.map_err(Error::from),
    }
}

fn verify_zip(
    file: &mut File,
    password: &Secret,
    cancel: &impl Fn() -> bool,
) -> Result<(Secret, bool), Error> {
    let entries = super::extraction_entries(file, super::code_page(), cancel)?;
    let mut candidates = vec![password.duplicate()];
    if !password.expose().is_ascii() {
        let text = password.text().map_err(|_| Error::WrongPassword)?;
        // SAFETY: the fallback only queries the process code page.
        let oem = system_page(windows::core::w!("OEMCP")).unwrap_or_else(|| unsafe { GetOEMCP() });
        for page in [system_ansi_code_page(), oem] {
            if page != 65001 {
                if let Some(encoded) = encode(text, page) {
                    if !candidates.iter().any(|p| p.expose() == encoded.expose()) {
                        candidates.push(encoded);
                    }
                }
            }
        }
    }
    for candidate in candidates {
        match oriel_archive::verify_password(file, &entries, borrow(&candidate), cancel) {
            Ok(verified) => return Ok((candidate, verified)),
            Err(ArchiveError::Encrypted) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::WrongPassword)
}

fn encode(text: &str, page: u32) -> Option<Secret> {
    let mut wide = Vec::with_capacity(text.len());
    wide.extend(text.encode_utf16());
    let mut substituted = Default::default();
    let mut convert = |out| {
        // SAFETY: synchronous conversion of a live UTF-16 slice to the provided
        // bounded buffer. No default-character substitutions are accepted.
        unsafe {
            WideCharToMultiByte(
                page,
                WC_NO_BEST_FIT_CHARS,
                &wide,
                out,
                None,
                Some(&mut substituted),
            )
        }
    };
    let len = convert(None);
    let mut result = Secret::from_bytes(vec![0; len as usize]);
    let written = convert(Some(result.expose_mut()));
    for unit in &mut wide {
        // SAFETY: exclusively owned temporary UTF-16 storage.
        unsafe { std::ptr::write_volatile(unit, 0) };
    }
    (written > 0 && written == len && !substituted.as_bool()).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    // Through the first encryption record's enclosing header only (m8-rar fixtures).
    const FILES: &[u8] = b"Rar!\x1a\x07\x01\x00\xc5\x1a\x33\x32\x03\x01\x00\x00\
        \x9b\x52\x54\x56\x11\x03\x06\x1c\x04\x1c\x00\x61\xb7\xa1\x0c\x00\x00\x04RARS\
        rars/0.12.3\nmarker-schema=1\n\
        \x85\x6f\x08\x08\x69\x02\x03\x54\x00\x05\x00\x10\x55\x14\x77\xf2\x00\x00\x07klas\xc3\xb6r\
        \x30\x01\x00\x03\x0f\xef\x29\x5e\xf1\xef\x2b\x36\x7a\xc3\xa4\x6a\x23\xd1\x2c\x82\x62\
        \x14\x89\xee\x60\x27\x37\x8a\x0b\x9e\x90\x16\x39\xf8\xbd\xbd\xe6\
        \xee\x0a\xa3\x27\x72\xfc\xc5\xe9\x4d\x63\x5d\x38\
        \x22\x02\x00\x7f\x99\xa6\x0f\xb5\xe9\x41\x4a\x9c\x5e\xc0\xf7\xbd\xe9\x00\x26\
        \x16\x09\x3f\x19\x36\xb6\x9c\x3d\x83\x43\x4e\x1d\xaa\x2c\x2d\xf4";
    const HEADERS: &[u8] = b"Rar!\x1a\x07\x01\x00\x5b\x1a\x31\x58\x21\x04\x00\x00\x01\x0f\
        \x56\x09\xe1\x67\xe4\x7b\xb6\xde\xe4\x83\x68\xdf\x36\xe0\x01\xda\
        \xc9\x5d\x96\x8e\x86\x11\xa4\x8d\x11\x56\xa4\xca";
    #[test]
    fn rar5_files_and_solid_headers_verify_utf8() {
        let pass = Secret::new("şifre 123".into());
        for bytes in [FILES, HEADERS] {
            let test =
                |data: &[u8], p: &Secret| verify_rar5(&mut io::Cursor::new(data), p, &|| false);
            assert_eq!(test(bytes, &pass), Ok(true));
            assert_eq!(test(bytes, &Secret::default()), Err(Error::WrongPassword));
            for n in 0..bytes.len() {
                assert_eq!(test(&bytes[..n], &pass), Ok(false));
            }
        }
        let mut header = HEADERS.to_vec();
        header[17] = 25;
        assert_eq!(
            verify_rar5(&mut io::Cursor::new(&header), &pass, &|| false),
            Err(Error::Folder(crate::ErrorKind::ArchiveUnsupported))
        );
        header[17] = 15;
        header[45] ^= 1;
        assert_eq!(
            verify_rar5(&mut io::Cursor::new(header), &pass, &|| false),
            Ok(false)
        );
    }
    #[test]
    fn password_retry_only_evicts_the_failed_unverified_entry() {
        let key = Key {
            path: "retry.rar|inner.7z".into(),
            size: 5,
            modified: 42,
            page: 0,
        };
        for error in [ArchiveError::Corrupt, ArchiveError::Encrypted] {
            remember(&key, Secret::default(), false);
            let cached = get(&key).unwrap();
            assert_eq!(
                cached.read_error(ArchiveError::Cancelled),
                ArchiveError::Cancelled
            );
            assert!(get(&key).is_some());
            assert_eq!(cached.read_error(error), ArchiveError::Encrypted);
            assert!(get(&key).is_none());
            remember(&key, Secret::default(), true);
            cached.read_error(error);
            assert_eq!(get(&key).unwrap().read_error(error), error);
            assert!(get(&key).is_some());
        }
    }
    #[test]
    fn large_zipcrypto_checks_other_headers() {
        let data = include_bytes!("../../tests/fixtures/encrypted/stored.zip");
        let mut reader = io::Cursor::new(data.to_vec());
        let mut entries = crate::archive::extraction_entries(&mut reader, 65001, || false).unwrap();
        for entry in &mut entries {
            entry.size += 65 << 20;
        }
        let pass = Secret::new("oriel-123".into());
        let check = |r: &mut io::Cursor<Vec<u8>>| {
            oriel_archive::verify_password(r, &entries, borrow(&pass), || false)
        };
        assert_eq!(check(&mut reader), Ok(false));
        reader.get_mut()[entries[1].member.local as usize + 30 + 5 + 11] ^= 1;
        assert_eq!(check(&mut reader), Err(ArchiveError::Encrypted));
        // Repeat the good record so that the bad header is just beyond the cap.
        for _ in 0..31 {
            let mut first = crate::archive::extraction_entries(&mut reader, 65001, || false)
                .unwrap()
                .remove(0);
            first.size += 65 << 20;
            entries.insert(0, first);
        }
        assert_eq!(
            oriel_archive::verify_password(&mut reader, &entries, borrow(&pass), || false),
            Ok(false)
        );
    }
    #[test]
    fn large_zipcrypto_rejects_invalid_deflate_after_valid_header() {
        let data = include_bytes!("../../tests/fixtures/encrypted/zipcrypto-check.zip");
        let mut reader = io::Cursor::new(data.to_vec());
        let mut entries = crate::archive::extraction_entries(&mut reader, 65001, || false).unwrap();
        entries.truncate(1);
        entries[0].size = 65 << 20;
        assert_eq!(entries[0].member.method, 8);
        // Keep the check byte intact but invalidate the raw deflate block type.
        reader.get_mut()[30 + 5 + 12] ^= 6;
        let secret = Secret::new("oriel-123".into());
        assert_eq!(
            oriel_archive::verify_password(&mut reader, &entries, borrow(&secret), || false),
            Err(ArchiveError::Encrypted)
        );
    }
    #[test]
    fn password_identity_ignores_page_and_expires_all_layers() {
        let mut key = Key {
            path: "version-test.zip".into(),
            size: 45,
            modified: 12,
            page: 0,
        };
        remember(&key, Secret::default(), true);
        let mut nested = key.clone();
        nested.path.push_str("|sub/a.zip|b.zip");
        remember(&nested, Secret::default(), true);
        nested.page = 936;
        assert!(get(&nested).is_some());
        key.modified += 1;
        assert!(get(&key).is_none());
        assert!(get(&nested).is_none());
        remember(&key, Secret::default(), true);
        key.size += 1;
        assert!(get(&key).is_none());
    }
}

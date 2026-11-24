use super::{
    payload::HashState,
    worker::{open_file, CHUNK},
};
use std::{fmt::Write, io::Read, path::Path};
use windows::Win32::Security::Cryptography::*;

pub(super) const LIMIT: u64 = 100 * 1024 * 1024;

struct Hash(BCRYPT_HASH_HANDLE);
impl Drop for Hash {
    fn drop(&mut self) {
        // SAFETY: this guard owns the successfully opened CNG hash handle.
        let _ = unsafe { BCryptDestroyHash(self.0) };
    }
}

pub(super) fn compute(path: &Path, cancelled: &impl Fn() -> bool) -> HashState {
    stream(path, cancelled).unwrap_or(HashState::Hidden)
}

fn stream(path: &Path, cancelled: &impl Fn() -> bool) -> Option<HashState> {
    let mut file = open_file(path, 1).ok()?;
    if file.metadata().ok()?.len() > LIMIT {
        return Some(HashState::TooLarge);
    }
    digest(&mut file, cancelled)
}

fn digest(reader: &mut impl Read, cancelled: &impl Fn() -> bool) -> Option<HashState> {
    let mut raw = BCRYPT_HASH_HANDLE::default();
    // SAFETY: the Windows 10+ SHA-256 pseudo-handle needs no cleanup. Passing
    // no object buffer makes CNG own it for the lifetime of the hash.
    unsafe {
        BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut raw, None, None, 0)
            .ok()
            .ok()?;
    }
    let hash = Hash(raw);
    let mut bytes = vec![0; CHUNK];
    let mut length = 0;
    loop {
        if cancelled() {
            return None;
        }
        let read = reader.read(&mut bytes).ok()?;
        if read == 0 {
            break;
        }
        length += read as u64;
        if length > LIMIT {
            return Some(HashState::TooLarge);
        }
        // SAFETY: the hash and the initialized slice live through the call.
        unsafe {
            BCryptHashData(hash.0, &bytes[..read], 0).ok().ok()?;
        }
    }
    if cancelled() {
        return None;
    }
    let mut digest = [0; 32];
    // SAFETY: 32-byte output for a SHA-256 hash; the handle is still owned.
    unsafe {
        BCryptFinishHash(hash.0, &mut digest, 0).ok().ok()?;
    }
    let mut value = String::with_capacity(64);
    for byte in digest {
        write!(value, "{byte:02x}").ok()?;
    }
    Some(HashState::Done(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cng_sha256_and_cancel() {
        let Some(HashState::Done(value)) = digest(&mut &b"abc"[..], &|| false) else {
            panic!("CNG did not return a digest");
        };
        assert_eq!(
            value,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(digest(&mut &b"abc"[..], &|| true).is_none());
    }
}

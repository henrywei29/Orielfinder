//! CNG owns the per-entry key and HMAC objects. No platform handles cross the ZIP API.
use oriel_archive::{Aes, ArchiveError, Crypto};
use windows::Win32::Security::Cryptography::*;

pub(super) struct Cng;
#[derive(Default)]
struct Context {
    key: BCRYPT_KEY_HANDLE,
    hash: BCRYPT_HASH_HANDLE,
}
impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: these handles are owned by this context, including on partial initialization.
        unsafe {
            if !self.key.0.is_null() {
                let _ = BCryptDestroyKey(self.key);
            }
            if !self.hash.0.is_null() {
                let _ = BCryptDestroyHash(self.hash);
            }
        }
    }
}
const FAILED: ArchiveError = ArchiveError::Unsupported;
impl Cng {
    pub(super) fn check_rar5(
        record: &oriel_archive::Rar5Check,
        password: &[u8],
    ) -> Result<bool, ArchiveError> {
        let mut digest = [0; 32];
        // SAFETY: the borrowed SHA-256 provider writes 32 bytes into a separate buffer.
        unsafe {
            BCryptHash(
                BCRYPT_SHA256_ALG_HANDLE,
                None,
                &record.check[..8],
                &mut digest,
            )
        }
        .ok()
        .map_err(|_| FAILED)?;
        if digest[..4] != record.check[8..] {
            return Ok(false);
        }
        if password.len() > u32::MAX as usize {
            return Err(FAILED);
        }
        let mut derived = crate::remote::Secret::from_bytes(vec![0; 32]);
        // SAFETY: the password, salt and exclusive output remain live throughout this call.
        unsafe {
            BCryptDeriveKeyPBKDF2(
                BCRYPT_HMAC_SHA256_ALG_HANDLE,
                Some(password),
                Some(&record.salt),
                record.iterations,
                derived.expose_mut(),
                0,
            )
        }
        .ok()
        .map_err(|_| FAILED)?;
        let bytes = derived.expose();
        let diff = (0..8).fold(0, |d, i| {
            d | (bytes[i] ^ bytes[i + 8] ^ bytes[i + 16] ^ bytes[i + 24] ^ record.check[i])
        });
        if diff != 0 {
            return Err(ArchiveError::Encrypted);
        }
        Ok(true)
    }
}
impl Crypto for Cng {
    fn derive(
        &self,
        password: &[u8],
        salt: &[u8],
        iterations: u64,
        key_bytes: usize,
        verifier: [u8; 2],
    ) -> Result<Box<dyn Aes>, ArchiveError> {
        if !matches!(key_bytes, 16 | 24 | 32) || password.len() > u32::MAX as usize {
            return Err(FAILED);
        }
        let mut ctx = Context::default();
        let mut derived = crate::remote::Secret::from_bytes(vec![0; key_bytes * 2 + 2]);
        let bytes = derived.expose_mut();
        // SAFETY: borrowed pseudo-handles, disjoint live slices. CNG copies the derived
        // key bytes into its own allocated objects before the secret is wiped.
        unsafe {
            BCryptDeriveKeyPBKDF2(
                BCRYPT_HMAC_SHA1_ALG_HANDLE,
                Some(password),
                Some(salt),
                iterations,
                bytes,
                0,
            )
            .ok()
            .map_err(|_| FAILED)?;
            if bytes[key_bytes * 2..] != verifier {
                return Err(ArchiveError::Encrypted);
            }
            BCryptGenerateSymmetricKey(
                BCRYPT_AES_ECB_ALG_HANDLE,
                &mut ctx.key,
                None,
                &bytes[..key_bytes],
                0,
            )
            .ok()
            .map_err(|_| FAILED)?;
            BCryptCreateHash(
                BCRYPT_HMAC_SHA1_ALG_HANDLE,
                &mut ctx.hash,
                None,
                Some(&bytes[key_bytes..key_bytes * 2]),
                0,
            )
            .ok()
            .map_err(|_| FAILED)?;
        }
        Ok(Box::new(ctx))
    }
}
impl Aes for Context {
    fn authenticate(&mut self, data: &[u8]) -> Result<(), ArchiveError> {
        // SAFETY: the hash handle is live and the input is borrowed for this call only.
        unsafe { BCryptHashData(self.hash, data, 0) }
            .ok()
            .map_err(|_| FAILED)
    }
    fn encrypt_blocks(&self, counters: &[u8], output: &mut [u8]) -> Result<(), ArchiveError> {
        let mut written = 0;
        // SAFETY: ECB needs no IV or padding. CNG receives the length of each disjoint slice.
        unsafe {
            BCryptEncrypt(
                self.key,
                Some(counters),
                None,
                None,
                Some(output),
                &mut written,
                BCRYPT_FLAGS(0),
            )
        }
        .ok()
        .map_err(|_| FAILED)?;
        if written as usize != counters.len() {
            return Err(FAILED);
        }
        Ok(())
    }
    fn finish(&mut self) -> Result<[u8; 20], ArchiveError> {
        let mut tag = [0; 20];
        // SAFETY: the hash handle is live and SHA-1 writes exactly 20 bytes.
        unsafe { BCryptFinishHash(self.hash, &mut tag, 0) }
            .ok()
            .map_err(|_| FAILED)?;
        Ok(tag)
    }
}

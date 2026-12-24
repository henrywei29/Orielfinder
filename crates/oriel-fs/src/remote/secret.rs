use super::RemoteError;
use std::sync::atomic::{compiler_fence, Ordering};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::*,
    },
};

/// Owned secret with no Debug or Display implementation.
/// ```compile_fail
/// let secret = oriel_fs::remote::Secret::default();
/// println!("{secret:?}");
/// ```
/// ```compile_fail
/// let secret = oriel_fs::remote::Secret::default();
/// println!("{secret}");
/// ```
#[derive(Default)]
pub struct Secret(Vec<u8>);
impl Secret {
    pub fn new(value: String) -> Self {
        Self(value.into_bytes())
    }
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
    pub(crate) fn expose_mut(&mut self) -> &mut [u8] {
        &mut self.0
    }
    pub fn text(&self) -> Result<&str, RemoteError> {
        std::str::from_utf8(&self.0).map_err(|_| RemoteError::InvalidInput)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn duplicate(&self) -> Self {
        Self(self.0.clone())
    }
}
impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}
pub(crate) fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: each byte is uniquely borrowed; volatile stores prevent dead-store elimination.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}
struct Blob(CRYPT_INTEGER_BLOB);
impl Drop for Blob {
    fn drop(&mut self) {
        if !self.0.pbData.is_null() {
            // SAFETY: DPAPI allocated cbData initialized bytes with LocalAlloc. This guard owns them.
            unsafe {
                wipe(std::slice::from_raw_parts_mut(
                    self.0.pbData,
                    self.0.cbData as usize,
                ));
                let _ = LocalFree(HLOCAL(self.0.pbData.cast()));
            }
        }
    }
}
fn dpapi(bytes: &[u8], protect: bool) -> Result<Secret, RemoteError> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).map_err(|_| RemoteError::Store)?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = Blob(CRYPT_INTEGER_BLOB::default());
    // SAFETY: both blobs live through this call; no optional entropy, no UI, CurrentUser (no LOCAL_MACHINE flag).
    let result = unsafe {
        if protect {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output.0,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output.0,
            )
        }
    };
    result.map_err(|_| RemoteError::Store)?;
    if output.0.cbData == 0 {
        return Ok(Secret::default());
    }
    if output.0.pbData.is_null() {
        return Err(RemoteError::Store);
    }
    // SAFETY: successful DPAPI result owns cbData initialized bytes until the guard drops.
    Ok(Secret::from_bytes(
        unsafe { std::slice::from_raw_parts(output.0.pbData, output.0.cbData as usize) }.to_vec(),
    ))
}
pub(crate) fn protect(secret: &Secret) -> Result<Secret, RemoteError> {
    dpapi(secret.expose(), true)
}
pub(crate) fn unprotect(bytes: &[u8]) -> Option<Secret> {
    dpapi(bytes, false).ok()
}
pub(crate) fn sha256(bytes: &[u8]) -> Result<String, RemoteError> {
    let mut digest = [0; 32];
    if bytes.len() > u32::MAX as usize {
        return Err(RemoteError::Tls);
    }
    // SAFETY: the SHA-256 pseudo-handle is borrowed; both slices are valid for the synchronous call.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut digest) }
        .ok()
        .map_err(|_| RemoteError::Tls)?;
    use std::fmt::Write;
    let mut text = String::with_capacity(64);
    for b in digest {
        let _ = write!(text, "{b:02X}");
    }
    Ok(text)
}
/// OpenSSL legacy PEM EVP_BytesToKey(MD5, count=1), AES-256-CBC only.
/// russh 0.65.4 handles AES-128 PEM but does not decode the required AES-256 PKCS#1 fixture.
/// This is key-file compatibility, never used for new encryption or trust fingerprints.
pub(super) fn decrypt_pem_aes256(
    passphrase: &Secret,
    mut iv: [u8; 16],
    ciphertext: &[u8],
) -> Result<Secret, RemoteError> {
    if passphrase.is_empty() {
        return Err(RemoteError::KeyPassphrase);
    }
    if ciphertext.is_empty()
        || ciphertext.len() > u32::MAX as usize
        || !ciphertext.len().is_multiple_of(16)
    {
        return Err(RemoteError::KeyInvalid);
    }
    let mut derived = Secret(vec![0; 32]);
    let capacity = passphrase
        .expose()
        .len()
        .checked_add(24)
        .ok_or(RemoteError::InvalidInput)?;
    let mut input = Secret(Vec::with_capacity(capacity));
    for block in 0..2 {
        wipe(&mut input.0);
        input.0.clear();
        if block != 0 {
            input.0.extend_from_slice(&derived.0[..16]);
        }
        input.0.extend_from_slice(passphrase.expose());
        input.0.extend_from_slice(&iv[..8]);
        // SAFETY: borrowed MD5 pseudo-handle; owned input and 16-byte output live through the call.
        unsafe {
            BCryptHash(
                BCRYPT_MD5_ALG_HANDLE,
                None,
                &input.0,
                &mut derived.0[block * 16..(block + 1) * 16],
            )
        }
        .ok()
        .map_err(|_| RemoteError::ConnectionFailed)?;
    }
    struct Key(BCRYPT_KEY_HANDLE);
    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: this guard owns the BCrypt key, or a null handle after a failed creation.
            // Destruction cannot be retried; no secret or error detail leaves this wrapper.
            if !self.0 .0.is_null() {
                let _ = unsafe { BCryptDestroyKey(self.0) };
            }
        }
    }
    let mut key = Key(BCRYPT_KEY_HANDLE::default());
    // SAFETY: CBC pseudo-handle is borrowed. BCrypt allocates the key object and copies 32 secret bytes.
    unsafe {
        BCryptGenerateSymmetricKey(
            BCRYPT_AES_CBC_ALG_HANDLE,
            &mut key.0,
            None,
            derived.expose(),
            0,
        )
    }
    .ok()
    .map_err(|_| RemoteError::ConnectionFailed)?;
    let mut plaintext = Secret(vec![0; ciphertext.len()]);
    let mut length = 0;
    // SAFETY: key is owned by the guard, IV is writable, output is at least ciphertext length.
    unsafe {
        BCryptDecrypt(
            key.0,
            Some(ciphertext),
            None,
            Some(&mut iv),
            Some(&mut plaintext.0),
            &mut length,
            BCRYPT_BLOCK_PADDING,
        )
    }
    .ok()
    .map_err(|_| RemoteError::KeyPassphrase)?;
    let length = length as usize;
    if length > plaintext.0.len() {
        return Err(RemoteError::KeyInvalid);
    }
    wipe(&mut plaintext.0[length..]);
    plaintext.0.truncate(length);
    Ok(plaintext)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dpapi_current_user_and_decrypt_failure() {
        let secret = Secret::new("isolated synthetic test input".into());
        let blob = protect(&secret).unwrap_or_else(|_| panic!("DPAPI protect failed"));
        let restored = unprotect(blob.expose()).unwrap_or_else(|| panic!("DPAPI unprotect failed"));
        assert!(
            secret.expose() == restored.expose(),
            "DPAPI round trip failed"
        );
        assert!(unprotect(b"invalid DPAPI input").is_none());
    }
    #[test]
    fn wiping_and_certificate_digest() {
        let mut bytes = [1, 2, 3];
        wipe(&mut bytes);
        assert_eq!(bytes, [0, 0, 0]);
        assert_eq!(
            sha256(b"abc").unwrap(),
            "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
        );
    }
}

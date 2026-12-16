//! Streaming CNG SHA-256 and Authenticode signature + leaf-certificate fingerprint verification.
//!
//! `bcrypt.dll` and `wintrust.dll` are `/DELAYLOAD`-ed by the main executable.

use super::manifest::is_valid_sha256;
use std::{fmt::Write as _, io, os::windows::ffi::OsStrExt, path::Path};
use windows::{
    core::{GUID, PCWSTR},
    Win32::{
        Foundation::{
            GetLastError, CERT_E_UNTRUSTEDROOT, HANDLE, TRUST_E_NOSIGNATURE,
            TRUST_E_PROVIDER_UNKNOWN, TRUST_E_SUBJECT_FORM_UNKNOWN,
        },
        Security::{
            Cryptography::{
                BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHashData,
                BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE,
            },
            WinTrust::{
                WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain,
                WTHelperProvDataFromStateData, WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2,
                WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL,
                WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
                WTD_UI_NONE,
            },
        },
    },
};

/// Streaming SHA-256 hasher backed by Windows CNG (`bcrypt.dll`).
pub struct Sha256 {
    handle: BCRYPT_HASH_HANDLE,
}

impl Sha256 {
    pub fn new() -> io::Result<Self> {
        let mut handle = BCRYPT_HASH_HANDLE::default();
        // SAFETY: BCRYPT_SHA256_ALG_HANDLE is a Windows 10+ pseudo-handle requiring no cleanup.
        // Omitting an object buffer lets CNG allocate and own it until BCryptDestroyHash.
        unsafe {
            BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut handle, None, None, 0)
                .ok()
                .map_err(io::Error::other)?;
        }
        Ok(Self { handle })
    }

    pub fn update(&mut self, data: &[u8]) -> io::Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        // SAFETY: `self.handle` is an open CNG hash handle and `data` lives through the call.
        unsafe {
            BCryptHashData(self.handle, data, 0)
                .ok()
                .map_err(io::Error::other)?;
        }
        Ok(())
    }

    pub fn finish(self) -> io::Result<[u8; 32]> {
        let mut digest = [0u8; 32];
        // SAFETY: `digest` is a 32-byte output buffer matching SHA-256; handle is still open.
        unsafe {
            BCryptFinishHash(self.handle, &mut digest, 0)
                .ok()
                .map_err(io::Error::other)?;
        }
        Ok(digest)
    }

    pub fn finish_hex(self) -> io::Result<String> {
        Ok(encode_hex(&self.finish()?))
    }

    pub fn hash_bytes(bytes: &[u8]) -> io::Result<[u8; 32]> {
        let mut h = Self::new()?;
        h.update(bytes)?;
        h.finish()
    }

    pub fn hash_bytes_hex(bytes: &[u8]) -> io::Result<String> {
        Ok(encode_hex(&Self::hash_bytes(bytes)?))
    }
}

impl Drop for Sha256 {
    fn drop(&mut self) {
        // SAFETY: `self.handle` was created by `BCryptCreateHash` and is destroyed once here.
        let _ = unsafe { BCryptDestroyHash(self.handle) };
    }
}

pub fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignerPolicy {
    /// No signature check. Size and SHA-256 are still mandatory at download and launch.
    Skip,
    /// Require a valid Authenticode signature whose leaf-certificate SHA-256 is in this list.
    Require(Vec<String>),
}

/// Build the signer policy from compile-time release fingerprints and optional Dev test override.
pub fn signer_policy_for(
    is_release: bool,
    release_signers: &[&str],
    dev_env_signers: Option<&str>,
) -> SignerPolicy {
    if is_release {
        if release_signers.is_empty() {
            return SignerPolicy::Skip;
        }
        SignerPolicy::Require(
            release_signers
                .iter()
                .map(|s| normalize_fingerprint(s))
                .collect(),
        )
    } else if let Some(raw) = dev_env_signers.map(str::trim).filter(|s| !s.is_empty()) {
        let list = raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(normalize_fingerprint)
            .collect::<Vec<_>>();
        SignerPolicy::Require(list)
    } else {
        SignerPolicy::Skip
    }
}

fn normalize_fingerprint(raw: &str) -> String {
    let trimmed = raw.trim();
    if is_valid_sha256(trimmed) {
        trimmed.to_ascii_lowercase()
    } else {
        // Fail closed: an invalid configured fingerprint never matches any certificate.
        "<invalid-fingerprint>".to_owned()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignatureStatus {
    Verified { fingerprint: String },
    Unsigned,
    Invalid(i32),
    UntrustedSigner { actual: String },
}

impl SignatureStatus {
    pub fn is_verified(&self) -> bool {
        matches!(self, Self::Verified { .. })
    }
}

struct StateDataGuard {
    action: GUID,
    wtd: WINTRUST_DATA,
}

impl Drop for StateDataGuard {
    fn drop(&mut self) {
        if !self.wtd.hWVTStateData.is_invalid() && !self.wtd.hWVTStateData.0.is_null() {
            self.wtd.dwStateAction = WTD_STATEACTION_CLOSE;
            // SAFETY: closes the WVT state handle returned by WTD_STATEACTION_VERIFY.
            unsafe {
                let _ = WinVerifyTrust(
                    windows::Win32::Foundation::HWND::default(),
                    &mut self.action,
                    (&mut self.wtd as *mut WINTRUST_DATA).cast(),
                );
            }
        }
    }
}

/// Verify Authenticode signature offline (cache-only, no UI, no network revocation)
/// and compare the leaf signer certificate's SHA-256 fingerprint against `expected_fingerprints`.
pub fn verify_signature(
    path: &Path,
    open_handle: Option<HANDLE>,
    expected_fingerprints: &[String],
) -> SignatureStatus {
    let normalized_expected: Vec<String> = expected_fingerprints
        .iter()
        .map(|s| normalize_fingerprint(s))
        .collect();
    verify_inner(path, open_handle, Some(&normalized_expected))
}

/// Inspect the leaf certificate SHA-256 fingerprint of a valid (or self-signed) Authenticode file.
pub fn inspect_leaf_fingerprint(path: &Path) -> Result<String, SignatureStatus> {
    match verify_inner(path, None, None) {
        SignatureStatus::Verified { fingerprint } => Ok(fingerprint),
        other => Err(other),
    }
}

fn verify_inner(
    path: &Path,
    open_handle: Option<HANDLE>,
    expected_fingerprints: Option<&[String]>,
) -> SignatureStatus {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide.as_ptr()),
        hFile: open_handle.unwrap_or_default(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut guard = StateDataGuard {
        action: WINTRUST_ACTION_GENERIC_VERIFY_V2,
        wtd: WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 {
                pFile: &mut file_info,
            },
            dwStateAction: WTD_STATEACTION_VERIFY,
            dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
            ..Default::default()
        },
    };
    // SAFETY: `wide`, `file_info`, and `guard.wtd` stay live across `WinVerifyTrust`
    // and through `StateDataGuard::drop`. `WTD_UI_NONE` suppresses all UI;
    // `WTD_REVOKE_NONE` + `WTD_CACHE_ONLY_URL_RETRIEVAL` prevents extra network access.
    let status = unsafe {
        WinVerifyTrust(
            windows::Win32::Foundation::HWND::default(),
            &mut guard.action,
            (&mut guard.wtd as *mut WINTRUST_DATA).cast(),
        )
    };

    if status == 0 || status == CERT_E_UNTRUSTEDROOT.0 {
        let Some(actual) = extract_leaf_sha256(guard.wtd.hWVTStateData) else {
            return SignatureStatus::Invalid(status);
        };
        if let Some(expected) = expected_fingerprints {
            if expected.iter().any(|fp| fp == &actual) {
                SignatureStatus::Verified {
                    fingerprint: actual,
                }
            } else {
                SignatureStatus::UntrustedSigner { actual }
            }
        } else {
            SignatureStatus::Verified {
                fingerprint: actual,
            }
        }
    } else if status == TRUST_E_NOSIGNATURE.0 {
        // SAFETY: `GetLastError` reads the thread-local error code set by `WinVerifyTrust`.
        let last = unsafe { GetLastError() }.0 as i32;
        if last == TRUST_E_NOSIGNATURE.0
            || last == TRUST_E_SUBJECT_FORM_UNKNOWN.0
            || last == TRUST_E_PROVIDER_UNKNOWN.0
            || last == 0
        {
            SignatureStatus::Unsigned
        } else {
            SignatureStatus::Invalid(last)
        }
    } else if status == TRUST_E_SUBJECT_FORM_UNKNOWN.0 || status == TRUST_E_PROVIDER_UNKNOWN.0 {
        SignatureStatus::Unsigned
    } else {
        SignatureStatus::Invalid(status)
    }
}

fn extract_leaf_sha256(state_data: HANDLE) -> Option<String> {
    if state_data.is_invalid() || state_data.0.is_null() {
        return None;
    }
    // SAFETY: `state_data` is an active WVT state handle owned by `StateDataGuard`.
    // The returned pointers are borrowed from `state_data` and remain valid until CLOSE.
    unsafe {
        let prov_data = WTHelperProvDataFromStateData(state_data);
        if prov_data.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(prov_data, 0, false, 0);
        if signer.is_null() {
            return None;
        }
        let prov_cert = WTHelperGetProvCertFromChain(signer, 0);
        if prov_cert.is_null() {
            return None;
        }
        let cert_ctx = (*prov_cert).pCert;
        if cert_ctx.is_null() {
            return None;
        }
        let encoded_ptr = (*cert_ctx).pbCertEncoded;
        let encoded_len = (*cert_ctx).cbCertEncoded as usize;
        if encoded_ptr.is_null() || encoded_len == 0 {
            return None;
        }
        let der = std::slice::from_raw_parts(encoded_ptr, encoded_len);
        Sha256::hash_bytes_hex(der).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn signed_sample_path() -> PathBuf {
        std::env::var_os("ORIEL_TEST_SIGNED_SAMPLE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"D:\project\Orielfolder\.tools\InnoSetup\ISCC.exe"))
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = PathBuf::from(r"D:\codex\m10-4\test-tmp").join(format!(
            "{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sha256_matches_standard_vector() {
        let mut h = Sha256::new().unwrap();
        h.update(b"ab").unwrap();
        h.update(b"c").unwrap();
        assert_eq!(
            h.finish_hex().unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn signer_policy_release_vs_dev() {
        let fp = "A".repeat(64);
        assert_eq!(signer_policy_for(true, &[], None), SignerPolicy::Skip);
        assert_eq!(signer_policy_for(true, &[], Some(&fp)), SignerPolicy::Skip);
        assert_eq!(
            signer_policy_for(true, &[&fp], None),
            SignerPolicy::Require(vec!["a".repeat(64)])
        );
        assert_eq!(
            signer_policy_for(true, &["invalid"], Some(&fp)),
            SignerPolicy::Require(vec!["<invalid-fingerprint>".into()])
        );
        assert_eq!(signer_policy_for(false, &[], None), SignerPolicy::Skip);
        assert_eq!(
            signer_policy_for(false, &[], Some(&fp)),
            SignerPolicy::Require(vec!["a".repeat(64)])
        );
    }

    #[test]
    fn authenticode_unsigned_tampered_matching_and_mismatched_signer() {
        let sample = signed_sample_path();
        assert!(
            sample.is_file(),
            "Signed Authenticode sample not found at {} (set ORIEL_TEST_SIGNED_SAMPLE to override)",
            sample.display()
        );

        let dir = temp_dir("verify-sig");

        // 1. Unsigned file -> Unsigned
        let unsigned = dir.join("unsigned.bin");
        fs::write(&unsigned, b"not a signed PE file").unwrap();
        assert_eq!(
            verify_signature(&unsigned, None, &[]),
            SignatureStatus::Unsigned
        );

        // 2. Valid signed sample -> extract leaf cert fingerprint, verify match & mismatch
        let actual_fp = inspect_leaf_fingerprint(&sample)
            .expect("signed sample must carry a valid embedded Authenticode signature");
        assert!(is_valid_sha256(&actual_fp));
        assert_eq!(
            verify_signature(&sample, None, std::slice::from_ref(&actual_fp)),
            SignatureStatus::Verified {
                fingerprint: actual_fp.clone()
            }
        );

        let other_fp = if actual_fp.starts_with('0') {
            "f".repeat(64)
        } else {
            "0".repeat(64)
        };
        assert_eq!(
            verify_signature(&sample, None, &[other_fp]),
            SignatureStatus::UntrustedSigner {
                actual: actual_fp.clone()
            }
        );

        // 3. Copy signed sample and flip one byte -> Invalid
        let tampered = dir.join("tampered.exe");
        let mut bytes = fs::read(&sample).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0xFF;
        fs::write(&tampered, &bytes).unwrap();
        assert!(
            matches!(
                verify_signature(&tampered, None, &[actual_fp]),
                SignatureStatus::Invalid(_)
            ),
            "tampered PE must fail Authenticode verification as Invalid"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}

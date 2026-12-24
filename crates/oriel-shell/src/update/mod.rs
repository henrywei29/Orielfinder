//! In-app update check, download, verification, and installer handoff.
//!
//! All WinHTTP and WinTrust calls live here behind `/DELAYLOAD` and are never
//! invoked during application startup before the first frame.

pub mod install;
pub mod manifest;
pub mod net;
pub mod policy;
pub mod verify;

use oriel_core::{build_info, identity::Identity};

/// User-Agent string carrying only product name and version; no device or user IDs.
pub fn user_agent(identity: &Identity, version: &str) -> String {
    format!("{}/{} (Windows)", identity.data_dir_name, version)
}

/// Active update configuration resolved for either Release or Dev builds.
pub fn active_policy(is_release: bool) -> policy::UrlPolicy {
    if is_release {
        policy::UrlPolicy::Release
    } else {
        policy::UrlPolicy::DevLoopback
    }
}

/// Resolve the active manifest URL.
/// Release always returns the compiled-in GitHub Releases constant and ignores environment variables.
/// Dev returns `Ok(None)` when `dev_env_url` is unset or empty.
pub fn active_manifest_url(
    dev_env_url: Option<&str>,
) -> Result<Option<policy::ParsedUrl>, policy::UrlError> {
    let is_release = !build_info::is_dev(oriel_core::identity::CURRENT);
    policy::resolve_manifest_url(
        is_release,
        build_info::RELEASE_UPDATE_URL,
        if is_release { None } else { dev_env_url },
    )
}

/// Resolve the active Authenticode signer policy.
/// With no compiled fingerprints, Release trusts GitHub HTTPS and the manifest
/// size and SHA-256 without checking Authenticode. Otherwise a pinned signer is required.
/// Dev skips signature verification unless `dev_env_signers` is set.
pub fn active_signer_policy(dev_env_signers: Option<&str>) -> verify::SignerPolicy {
    let is_release = !build_info::is_dev(oriel_core::identity::CURRENT);
    verify::signer_policy_for(
        is_release,
        build_info::RELEASE_SIGNER_FINGERPRINTS,
        if is_release { None } else { dev_env_signers },
    )
}

/// Only installed copies can update in place. Signer policy applies during verification.
pub fn can_one_click_install(
    _is_release: bool,
    _release_signers: &[&str],
    is_installed_copy: bool,
) -> bool {
    is_installed_copy
}

/// Local pending.json cannot replace the HTTPS manifest for an unpinned release.
pub fn can_reuse_pending_installer(is_release: bool, release_signers: &[&str]) -> bool {
    !is_release || !release_signers.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsigned_release_retry_needs_a_fresh_manifest() {
        assert!(!can_reuse_pending_installer(true, &[]));
        assert!(can_reuse_pending_installer(true, &[&"a".repeat(64)]));
        assert!(can_reuse_pending_installer(false, &[]));
    }

    #[test]
    fn one_click_requires_an_installed_copy_with_or_without_signers() {
        let fp = "a".repeat(64);
        for release in [true, false] {
            for signers in [&[][..], &[fp.as_str()][..]] {
                assert!(can_one_click_install(release, signers, true));
                assert!(!can_one_click_install(release, signers, false));
            }
        }
    }
}

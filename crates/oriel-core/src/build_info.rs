//! Build-time constants only; no git, environment or disk work at runtime.
use crate::identity::{Identity, DEV};
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const HASH: &str = env!("ORIEL_GIT_HASH");
/// Fixed release update manifest endpoint; release builds ignore environment overrides.
pub const RELEASE_UPDATE_URL: &str =
    "https://github.com/henrywei29/Orielfinder/releases/latest/download/update.json";
/// Expected Authenticode leaf-certificate SHA-256 fingerprints (64 hex chars, lowercase).
/// While empty, release builds only report availability and do not offer one-click install.
pub const RELEASE_SIGNER_FINGERPRINTS: &[&str] = &[];
pub fn is_dev(identity: &Identity) -> bool {
    identity.exe_name == DEV.exe_name
}
pub fn version(version: &str, hash: &str, identity: &Identity) -> String {
    format!(
        "{version} ({hash}){}",
        if is_dev(identity) { " · Dev" } else { "" }
    )
}

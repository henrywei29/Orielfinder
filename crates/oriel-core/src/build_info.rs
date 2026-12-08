//! Build-time constants only; no git, environment or disk work at runtime.
use crate::identity::{Identity, DEV};
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const HASH: &str = env!("ORIEL_GIT_HASH");
pub fn is_dev(identity: &Identity) -> bool {
    identity.exe_name == DEV.exe_name
}
pub fn version(version: &str, hash: &str, identity: &Identity) -> String {
    format!(
        "{version} ({hash}){}",
        if is_dev(identity) { " · Dev" } else { "" }
    )
}

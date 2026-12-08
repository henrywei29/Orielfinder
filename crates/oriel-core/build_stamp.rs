//! Build host only. Worktree HEAD is private; branch refs live in the common dir.
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}
fn absolute(root: &Path, value: String) -> PathBuf {
    let path = PathBuf::from(value);
    if path.is_absolute() {
        path
    } else {
        root.join(path)
    }
}
pub fn emit() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    println!("cargo:rerun-if-changed=build_stamp.rs");
    let hash = git(&root, &["rev-parse", "--short=9", "HEAD"])
        .filter(|s| s.len() >= 9 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=ORIEL_GIT_HASH={hash}");
    if let Some(dir) = git(&root, &["rev-parse", "--git-dir"]).map(|p| absolute(&root, p)) {
        let head = dir.join("HEAD");
        println!("cargo:rerun-if-changed={}", head.display());
        if let Some(reference) = fs::read_to_string(&head)
            .ok()
            .and_then(|s| s.trim().strip_prefix("ref: ").map(str::to_owned))
        {
            if let Some(common) =
                git(&root, &["rev-parse", "--git-common-dir"]).map(|p| absolute(&root, p))
            {
                let reference = common.join(reference);
                // A packed ref has no loose file. Watching a missing file makes
                // Cargo rerun on every invocation; watch its existing parent so
                // a later loose update is detected as well as packed-refs edits.
                let watch = if reference.is_file() {
                    Some(reference.as_path())
                } else {
                    reference.ancestors().skip(1).find(|p| p.is_dir())
                };
                if let Some(watch) = watch {
                    println!("cargo:rerun-if-changed={}", watch.display());
                }
                let packed = common.join("packed-refs");
                if packed.is_file() {
                    println!("cargo:rerun-if-changed={}", packed.display());
                }
            }
        }
    }
}

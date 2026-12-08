//! Dev-only; canonicalize before any backup read/write. Never mutate process env.
use super::*;
use std::{io, path::Path};

pub(super) fn run(a: &mut App, op: &str) -> bool {
    let Some(action) = op.strip_prefix("backup:") else {
        return false;
    };
    if action == "state" {
        let value = state();
        record(
            &a.diag,
            "backup_state",
            &[
                ("busy", &value["busy"].to_string()),
                ("last", &value["last"].to_string()),
            ],
        );
        return true;
    }
    let Some((op, path)) = action.split_once(':') else {
        return true;
    };
    let op = match op {
        "export" => Op::Export,
        "import" => Op::Import,
        "import-preview" => Op::Preview,
        _ => return true,
    };
    let Some(mut job) = Job::begin(a.no, a.store.clone(), op, true) else {
        record(&a.diag, "backup_busy", &[("op", op.name())]);
        return true;
    };
    job.info.summary.path = path.into();
    hub::settings_message(settings_window::Message::BackupRefresh);
    jobs::prepare(job);
    true
}

pub(super) fn guard(path: &Path) -> io::Result<PathBuf> {
    let reject = || io::Error::new(io::ErrorKind::PermissionDenied, "backup hook path");
    if !path.is_absolute() {
        return Err(reject());
    }
    let canonical = if path.exists() {
        path.canonicalize()?
    } else {
        let name = path.file_name().ok_or_else(reject)?;
        path.parent().ok_or_else(reject)?.canonicalize()?.join(name)
    };
    let build = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../build")
        .canonicalize()?;
    if allowed(&canonical, &build, Path::new(r"D:\codex")) {
        // Same spelling as a file-dialog result: the status row, toast and
        // safety-copy path never show the extended-length prefix.
        Ok(plain(&canonical))
    } else {
        Err(reject())
    }
}
fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str()
        .to_string_lossy()
        .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
}
fn below(path: &Path, root: &Path) -> bool {
    path.ancestors().skip(1).any(|p| same(p, root))
}
fn plain(path: &Path) -> PathBuf {
    // canonicalize returns extended DOS paths. Strip only that well-defined prefix;
    // component comparison below still enforces complete directory boundaries.
    let raw = path.as_os_str().to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    PathBuf::from(raw.strip_prefix(r"\\?\").unwrap_or(&raw))
}
pub(super) fn allowed(path: &Path, build: &Path, codex: &Path) -> bool {
    let path = plain(path);
    let build = plain(build);
    if below(&path, &build) {
        return true;
    }
    let mut current = path.as_path();
    while let Some(parent) = current.parent() {
        if same(parent, codex) {
            return current.file_name().is_some_and(|name| {
                name.to_string_lossy()
                    .to_ascii_lowercase()
                    .starts_with("m9-")
            }) && current != path;
        }
        current = parent;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_hook_paths_obey_directory_boundaries_and_resolve_parent_traversal() {
        let build = Path::new(r"D:\repo\build");
        let codex = Path::new(r"D:\codex");
        for path in [
            r"D:\repo\build\a.json",
            r"\\?\D:\repo\build\x\a.json",
            r"d:\CODEX\M9-example\a.json",
        ] {
            assert!(allowed(Path::new(path), build, codex));
        }
        for path in [
            r"D:\repo\build-other\a.json",
            r"D:\codex\other\a.json",
            r"D:\codex\m9-a.json",
            r"D:\codex\m9x\a.json",
        ] {
            assert!(!allowed(Path::new(path), build, codex));
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../build");
        let guarded = guard(&root.join("nonexistent-m910-export.json")).unwrap();
        assert!(!guarded.as_os_str().to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(
            plain(Path::new(r"\\?\UNC\server\share\a.json")),
            Path::new(r"\\server\share\a.json")
        );
        assert!(guard(&root.join("../Cargo.toml")).is_err());
        assert!(guard(Path::new("build/a.json")).is_err());
    }
}

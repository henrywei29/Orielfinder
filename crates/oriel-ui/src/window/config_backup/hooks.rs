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
    if !oriel_core::test_root::is_run_path(path) {
        return Err(reject());
    }
    let canonical = if path.exists() {
        path.canonicalize()?
    } else {
        let name = path.file_name().ok_or_else(reject)?;
        path.parent().ok_or_else(reject)?.canonicalize()?.join(name)
    };
    if oriel_core::test_root::is_run_path(&canonical) {
        // Same spelling as a file-dialog result: the status row, toast and
        // safety-copy path never show the extended-length prefix.
        Ok(plain(&canonical))
    } else {
        Err(reject())
    }
}
fn plain(path: &Path) -> PathBuf {
    // canonicalize returns extended DOS paths. Strip only that well-defined prefix;
    // the canonical path has already passed the run-directory check.
    let raw = path.as_os_str().to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    PathBuf::from(raw.strip_prefix(r"\\?\").unwrap_or(&raw))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_hook_paths_obey_directory_boundaries_and_resolve_parent_traversal() {
        for path in [
            r"D:\project\Orielfolder\oriel-tests\runs\a.json",
            r"\\?\D:\project\Orielfolder\oriel-tests\runs\x\a.json",
            r"d:\PROJECT\Orielfolder\oriel-tests\RUNS\M9-example\a.json",
        ] {
            assert!(oriel_core::test_root::is_run_path(Path::new(path)));
        }
        for path in [
            r"D:\repo\build\a.json",
            r"D:\repo\build-other\a.json",
            r"D:\project\Orielfolder\oriel-tests-other\a.json",
            r"D:\project\Orielfolder\oriel-tests\fixtures\a.json",
            r"D:\project\Orielfolder\oriel-tests\runs-other\a.json",
            r"D:\codex\m9-example\a.json",
            r"D:\codex\other\a.json",
            r"D:\codex\m9-a.json",
            r"D:\codex\m9x\a.json",
        ] {
            assert_eq!(
                guard(Path::new(path)).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }
        let root = oriel_core::test_root::runs("m99-tests");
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

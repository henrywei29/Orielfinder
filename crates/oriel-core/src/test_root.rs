//! Shared Dev test paths. Hooks can check a path without touching the filesystem.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub const ROOT: &str = r"D:\project\Orielfolder\oriel-tests";

fn below(path: &Path, root: &Path) -> bool {
    let text = path.to_string_lossy().replace('/', r"\");
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let root = root.to_string_lossy();
    text.get(..root.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(&root))
        && text[root.len()..].strip_prefix('\\').is_some_and(|s| {
            !s.is_empty()
                && !s.contains([':', '\0'])
                && !s.contains("..")
                && s.split('\\')
                    .all(|part| !part.trim_end_matches(['.', ' ']).is_empty())
        })
}

pub fn is_test_path(path: &Path) -> bool {
    below(path, Path::new(ROOT))
}

pub fn is_run_path(path: &Path) -> bool {
    below(path, &Path::new(ROOT).join("runs"))
}

pub fn runs(name: &str) -> PathBuf {
    let root = Path::new(ROOT).join(r"runs\cargo");
    let path = root.join(name.replace('/', r"\"));
    assert!(below(&path, &root));
    fs::create_dir_all(&path).unwrap();
    path
}

/// For fixtures which already have their own Drop implementation.
pub fn create(parent: &Path, prefix: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    assert!(is_run_path(parent) && !prefix.contains(['\\', '/', ':']));
    fs::create_dir_all(parent).unwrap();
    assert!(is_run_path(&parent.canonicalize().unwrap()));
    let path = parent.join(format!(
        "{prefix}-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&path).unwrap();
    path
}

pub struct TestDir(PathBuf);

impl TestDir {
    pub fn new(group: &str, prefix: &str) -> Self {
        Self::under(&runs(group), prefix)
    }

    pub fn under(parent: &Path, prefix: &str) -> Self {
        Self(create(parent, prefix))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        if let Err(err) = fs::remove_dir_all(&self.0) {
            if err.kind() != std::io::ErrorKind::NotFound {
                eprintln!("Failed to clean {}: {err}", self.0.display());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_require_a_child_and_reject_escapes() {
        for path in [
            r"D:\project\Orielfolder\oriel-tests\ok",
            r"\\?\d:\PROJECT\Orielfolder\oriel-tests\runs\x",
            "D:/project/Orielfolder/oriel-tests/fixtures/x",
        ] {
            assert!(is_test_path(Path::new(path)));
        }
        for path in [
            ROOT,
            r"D:\codex\x",
            r"D:\codex\",
            r"D:\codex-other\file",
            r"D:\codex\..\file",
            r"D:\codex\file:stream",
            r"D:\project\Orielfolder\oriel-tests-other\file",
            r"D:\project\Orielfolder\oriel-tests\runs\..\file",
        ] {
            assert!(!is_test_path(Path::new(path)));
        }
        assert!(is_run_path(&Path::new(ROOT).join("runs/cargo/m86-tmp")));
        for path in ["runs", "runs-other/x", "fixtures/x", "runs/../x"] {
            assert!(!is_run_path(&Path::new(ROOT).join(path)));
        }
    }

    #[test]
    fn fixtures_are_unique_and_removed_on_drop() {
        let a = TestDir::new("tmp", "probe");
        let b = TestDir::new("tmp", "probe");
        let path = a.path().to_owned();
        assert_ne!(path, b.path());
        assert_eq!(
            path.parent(),
            Some(Path::new(ROOT).join("runs/cargo/tmp").as_path())
        );
        std::fs::write(path.join("file"), b"").unwrap();
        drop(a);
        assert!(!path.exists());
        assert!(b.path().exists());
    }
}

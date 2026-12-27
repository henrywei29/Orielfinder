//! The modification time of a saved volume records when we last saw it connected.

use super::plan::Volumes;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const RETENTION: Duration = Duration::from_secs(90 * 86400);

pub(super) fn name(serial: u32) -> String {
    format!("{serial:08x}.bin")
}

fn serial(path: &Path) -> Option<u32> {
    let stem = path.file_stem()?.to_str()?;
    let number = u32::from_str_radix(stem, 16).ok()?;
    let expected = PathBuf::from(name(number));
    if number == 0 || stem != expected.file_stem()? {
        return None;
    }
    matches!(path.extension()?.to_str()?, "bin" | "tmp").then_some(number)
}

/// Only ordinary files directly inside our own directory, never links or subdirectories.
pub(super) fn maintain(dir: &Path, connected: &Volumes, purge: bool, now: SystemTime) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(id) = serial(&path) else { continue };
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        if connected.contains_key(&id) {
            if path.extension().is_some_and(|ext| ext == "bin") {
                let _ = fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .and_then(|file| file.set_modified(now));
            }
            continue;
        }
        let age = metadata
            .modified()
            .ok()
            .and_then(|t| now.duration_since(t).ok());
        if purge || age.is_some_and(|age| age >= RETENTION) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::test_root::TestDir;

    #[test]
    fn a_connected_volume_renews_its_last_seen_time() {
        use oriel_fs::index::drives::Volume;
        let dir = TestDir::new("imp019-indexes", "connected");
        let path = dir.path().join(name(7));
        let now = SystemTime::now();
        let old = now - RETENTION;
        fs::File::create(&path).unwrap().set_modified(old).unwrap();
        let drive = Volume {
            serial: 7,
            root: dir.path().into(),
            folders: vec![dir.path().into()],
        };
        maintain(dir.path(), &Volumes::from([(7, drive)]), false, now);
        maintain(dir.path(), &Volumes::new(), false, now);
        assert!(path.exists());
    }

    #[test]
    fn a_busy_file_is_retried_on_the_next_disabled_start() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = TestDir::new("imp019-indexes", "retry");
        let path = dir.path().join(name(1));
        fs::write(&path, []).unwrap();
        let busy = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let purge = || maintain(dir.path(), &Volumes::new(), true, SystemTime::now());
        purge();
        assert!(path.exists());
        drop(busy);
        purge();
        assert!(!path.exists());
    }

    #[test]
    fn expire_only_owned_files_after_ninety_days() {
        let dir = TestDir::new("imp019-indexes", "expiry");
        let path = |name: &str| dir.path().join(name);
        let now = SystemTime::now();
        let old = now - RETENTION;
        for name in [
            "000000af.bin",
            "000000af.tmp",
            "notes.bin",
            "1.bin",
            "000000AF.bin.txt",
            "000000ab.dat",
        ] {
            fs::File::create(path(name))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        assert_eq!(name(175), "000000af.bin");
        fs::write(path("00000001.bin"), []).unwrap();
        maintain(dir.path(), &Volumes::new(), false, now);
        assert!(!path("000000af.bin").exists());
        assert!(!path("000000af.tmp").exists());
        assert!(path("00000001.bin").exists());
        maintain(dir.path(), &Volumes::new(), true, now);
        assert!(!path("00000001.bin").exists());
        for name in ["notes.bin", "1.bin", "000000AF.bin.txt", "000000ab.dat"] {
            assert!(path(name).exists());
        }
    }
}

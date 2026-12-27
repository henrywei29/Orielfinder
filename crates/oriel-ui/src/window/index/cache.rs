//! The modification time of a saved volume records when we last saw it connected.

use super::plan::Volumes;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const RETENTION: Duration = Duration::from_secs(90 * 86400);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    External,
    Late,
}

impl Kind {
    pub fn name(self, serial: u32) -> String {
        match self {
            Self::External => format!("{serial:08x}.bin"),
            Self::Late => format!("late-{serial:08x}.bin"),
        }
    }
}

pub(super) fn id(path: &Path) -> Option<(Kind, u32)> {
    let stem = path.file_stem()?.to_str()?;
    let (kind, digits) = match stem.strip_prefix("late-") {
        Some(digits) => (Kind::Late, digits),
        None => (Kind::External, stem),
    };
    let number = u32::from_str_radix(digits, 16).ok()?;
    let expected = PathBuf::from(kind.name(number));
    if (kind == Kind::External && number == 0) || stem != expected.file_stem()? {
        return None;
    }
    matches!(path.extension()?.to_str()?, "bin" | "tmp").then_some((kind, number))
}

pub(super) fn remove_late(dir: &Path, serial: u32) {
    let _ = fs::remove_file(dir.join(Kind::Late.name(serial)));
}

/// Only ordinary files directly inside our own directory, never links or subdirectories.
pub(super) fn maintain(dir: &Path, connected: &Volumes, purge: bool, now: SystemTime) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(id) = id(&path) else { continue };
        if purge && id.0 != Kind::External {
            continue;
        }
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
    fn late_cache_cleanup_is_selective_and_expires_after_ninety_days() {
        let dir = TestDir::new("imp019-indexes", "late-cache");
        let now = SystemTime::now();
        let external = dir.path().join("00000007.bin");
        let late = dir.path().join("late-00000007.bin");
        let absent = dir.path().join("late-00000000.bin");
        let network = dir.path().join("net-1234567890abcdef.bin");
        for path in [&external, &late, &absent, &network] {
            fs::write(path, []).unwrap();
        }
        assert_eq!(id(&external), Some((Kind::External, 7)));
        assert_eq!(id(&late), Some((Kind::Late, 7)));
        assert_eq!(id(&absent), Some((Kind::Late, 0)));
        assert_eq!(id(&network), None);
        assert!(!super::super::network::is_network_file(&late));
        maintain(dir.path(), &Volumes::new(), true, now);
        assert!(!external.exists());
        assert!(late.exists() && absent.exists() && network.exists());
        remove_late(dir.path(), 7);
        assert!(!late.exists());
        assert!(absent.exists() && network.exists());
        let old = fs::metadata(&absent).unwrap().modified().unwrap();
        maintain(dir.path(), &Volumes::new(), false, old + RETENTION);
        assert!(!absent.exists());
        assert!(network.exists());
    }

    #[test]
    fn a_connected_volume_renews_its_last_seen_time() {
        use oriel_fs::index::drives::Volume;
        let dir = TestDir::new("imp019-indexes", "connected");
        let path = dir.path().join(Kind::External.name(7));
        let now = SystemTime::now();
        let old = now - RETENTION;
        fs::File::create(&path).unwrap().set_modified(old).unwrap();
        let drive = Volume {
            serial: 7,
            root: dir.path().into(),
            folders: vec![dir.path().into()],
        };
        maintain(
            dir.path(),
            &Volumes::from([((Kind::External, 7), drive)]),
            false,
            now,
        );
        maintain(dir.path(), &Volumes::new(), false, now);
        assert!(path.exists());
    }

    #[test]
    fn a_busy_file_is_retried_on_the_next_disabled_start() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = TestDir::new("imp019-indexes", "retry");
        let path = dir.path().join(Kind::External.name(1));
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
        assert_eq!(Kind::External.name(175), "000000af.bin");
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

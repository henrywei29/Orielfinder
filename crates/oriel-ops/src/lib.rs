//! File operations, undo records and the persistent action log.

pub mod action_log;
pub mod batch_rename;
pub mod executor;
pub mod history;
pub mod jobs;
pub mod manager;
pub mod name;
pub mod naming;
mod native;
pub mod planner;
pub mod progress;
pub mod remote;
pub mod rename;

#[cfg(test)]
mod test_support {
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };
    pub struct Temp(pub PathBuf);
    impl Temp {
        pub fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::var_os("ORIEL_TEST_TMP")
                .map(PathBuf::from)
                .inspect(|p| {
                    assert!(
                        p.starts_with(r"D:\codex\m4-tests") || p.starts_with(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap().join("build/m86-tmp")),
                        "ORIEL_TEST_TMP must stay under D:/codex/m4-tests or workspace build/m86-tmp"
                    )
                })
                .unwrap_or_else(|| PathBuf::from(r"D:\codex\m4-tests"))
                .join(format!(
                    "oriel-m36-{}-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            // Only the unique directory created by this test is removed.
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

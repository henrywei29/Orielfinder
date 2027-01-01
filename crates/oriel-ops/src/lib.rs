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
pub use native::copy_tracked;
pub mod planner;
pub mod progress;
pub mod remote;
pub mod rename;

#[cfg(test)]
mod test_support {
    use std::path::PathBuf;
    pub struct Temp(pub PathBuf);
    impl Temp {
        pub fn new() -> Self {
            let parent = std::env::var_os("ORIEL_TEST_TMP")
                .map(PathBuf::from)
                .inspect(|p| {
                    assert!(
                        oriel_core::test_root::is_run_path(p),
                        "ORIEL_TEST_TMP must stay under oriel-tests/runs"
                    )
                })
                .unwrap_or_else(|| oriel_core::test_root::runs("m4-tests"));
            Self(oriel_core::test_root::create(&parent, "oriel-m36"))
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            // Only the unique directory created by this test is removed.
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

use oriel_ops::{
    jobs::{DeleteResult, OpError, RestoreResult, ShellOps},
    progress::Progress,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(crate) struct Bin {
    pub(crate) refuse: AtomicBool,
}

impl ShellOps for Bin {
    fn delete(
        &self,
        _: &[PathBuf],
        _: bool,
        _: &mut dyn FnMut(Progress),
        _: &dyn Fn() -> bool,
    ) -> Vec<DeleteResult> {
        panic!("unexpected delete")
    }

    fn recycle_only(
        &self,
        paths: &[PathBuf],
        _: &mut dyn FnMut(Progress),
        _: &dyn Fn() -> bool,
    ) -> Vec<DeleteResult> {
        paths
            .iter()
            .map(|path| {
                if self.refuse.load(Ordering::Relaxed) {
                    return DeleteResult::NotRecyclable;
                }
                assert!(oriel_core::test_root::is_run_path(path));
                let target = path.with_extension("recycled");
                assert!(oriel_core::test_root::is_run_path(&target));
                fs::rename(path, target).unwrap();
                DeleteResult::Deleted { bin_id: None }
            })
            .collect()
    }

    fn restore(&self, _: &[Vec<u8>]) -> Vec<RestoreResult> {
        unreachable!()
    }
    fn can_recycle(&self, _: &Path) -> bool {
        true
    }
    fn create_shortcut(&self, _: &Path, _: &Path, _: &Path) -> Result<(), OpError> {
        unreachable!()
    }
}

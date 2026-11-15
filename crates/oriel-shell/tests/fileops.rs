//! Real Shell calls that never touch the Recycle Bin: shortcut creation and
//! permanent delete of this test's own files under `CARGO_TARGET_TMPDIR`.
use oriel_shell::fileops::{self, DeleteResult};
use std::path::PathBuf;

fn temp_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("fileops-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn shortcut_is_created_once_and_never_overwritten() {
    let dir = temp_dir("lnk");
    let target = dir.join("target.txt");
    std::fs::write(&target, b"t").unwrap();
    let lnk = dir.join("target - shortcut.lnk");
    fileops::create_shortcut(&target, &lnk, &dir).unwrap();
    let first = std::fs::read(&lnk).unwrap();
    assert!(first.len() > 76, "a shell link header is 76 bytes");
    assert!(fileops::create_shortcut(&target, &lnk, &dir).is_err());
    assert_eq!(std::fs::read(&lnk).unwrap(), first);
    // No staging file is left behind.
    let names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn permanent_delete_reports_each_item_in_input_order() {
    let dir = temp_dir("delete");
    let file = dir.join("a.txt");
    let folder = dir.join("tree");
    std::fs::write(&file, b"a").unwrap();
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    std::fs::write(folder.join("sub").join("b.txt"), b"b").unwrap();
    let missing = dir.join("missing.txt");
    let mut events = 0;
    let results = fileops::delete(
        &[file.clone(), missing, folder.clone()],
        false,
        &mut |_| events += 1,
        &|| false,
    );
    assert_eq!(
        results,
        [
            DeleteResult::Deleted { bin_id: None },
            DeleteResult::Missing,
            DeleteResult::Deleted { bin_id: None },
        ]
    );
    assert!(events >= 1, "a final progress event is always sent");
    assert!(!file.exists() && !folder.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn cancelled_delete_removes_nothing() {
    let dir = temp_dir("cancel");
    let file = dir.join("keep.txt");
    std::fs::write(&file, b"k").unwrap();
    let results = fileops::delete(std::slice::from_ref(&file), false, &mut |_| {}, &|| true);
    assert!(matches!(results[0], DeleteResult::Failed { .. }));
    assert!(file.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

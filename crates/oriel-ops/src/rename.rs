//! Synchronous single-item rename; callers run this on a worker.
use crate::name::{self, NameError};
use std::{
    ffi::{OsStr, OsString},
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::GetLastError,
        Globalization::{CompareStringOrdinal, CSTR_EQUAL},
        Storage::FileSystem::{
            FindClose, FindFirstFileW, GetFileAttributesW, MoveFileExW, FILE_ATTRIBUTE_DIRECTORY,
            INVALID_FILE_ATTRIBUTES, MOVE_FILE_FLAGS, WIN32_FIND_DATAW,
        },
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameError {
    Invalid(NameError),
    SourceMissing,
    NameTaken,
    AccessDenied,
    InUse(u32),
    PathTooLong,
    Other(u32),
    UndoItemMissing,
    UndoNameTaken,
    /// Both the final move and no-overwrite rollback failed. The item is kept
    /// at this path so the caller can report/recover it without losing data.
    RollbackFailed {
        temporary_path: PathBuf,
        original_error: Box<RenameError>,
        rollback_error: Box<RenameError>,
    },
}
impl RenameError {
    /// Representative Win32 code for typed categories; InUse/Other preserve
    /// the actual code. Missing-path 3 maps to 2; existing-file 80 maps to 183.
    pub fn code(&self) -> Option<u32> {
        match self {
            Self::Invalid(_) => None,
            Self::SourceMissing | Self::UndoItemMissing => Some(2),
            Self::NameTaken | Self::UndoNameTaken => Some(183),
            Self::AccessDenied => Some(5),
            Self::InUse(code) | Self::Other(code) => Some(*code),
            Self::PathTooLong => Some(206),
            Self::RollbackFailed { rollback_error, .. } => rollback_error.code(),
        }
    }
}
fn from_code(code: u32) -> RenameError {
    match code {
        2 | 3 => RenameError::SourceMissing,
        80 | 183 => RenameError::NameTaken,
        5 => RenameError::AccessDenied,
        32 | 33 => RenameError::InUse(code),
        206 => RenameError::PathTooLong,
        _ => RenameError::Other(code),
    }
}
fn from_io(error: io::Error) -> RenameError {
    from_code(error.raw_os_error().unwrap_or(87) as u32)
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameRecord {
    pub old_path: PathBuf,
    pub new_path: PathBuf,
    pub is_dir: bool,
}
impl RenameRecord {
    pub fn old_name(&self) -> &OsStr {
        self.old_path.file_name().unwrap_or_default()
    }
    pub fn new_name(&self) -> &OsStr {
        self.new_path.file_name().unwrap_or_default()
    }
    pub fn undo(&self) -> Result<RenameRecord, RenameError> {
        let result = (|| {
            let name = self.old_name().to_str().ok_or(RenameError::Other(1113))?;
            let planned = plan(&self.new_path, name)?.ok_or(RenameError::Other(87))?;
            commit(planned)
        })();
        result.map_err(|e| match e {
            RenameError::SourceMissing => RenameError::UndoItemMissing,
            RenameError::NameTaken => RenameError::UndoNameTaken,
            other => other,
        })
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum RenameOutcome {
    Unchanged,
    Renamed(RenameRecord),
}
struct Plan {
    source: PathBuf,
    target: PathBuf,
    is_dir: bool,
}
fn disk_name(path: &Path) -> Result<OsString, RenameError> {
    let wide = wide_path(path).map_err(from_io)?;
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: the path is NUL terminated and the output buffer is writable for this call.
    let handle = unsafe { FindFirstFileW(PCWSTR(wide.as_ptr()), &mut data) }
        .map_err(|e| from_code(e.code().0 as u32 & 0xffff))?;
    // SAFETY: this valid search handle is owned here and is closed exactly once.
    unsafe { FindClose(handle) }.map_err(|e| from_code(e.code().0 as u32 & 0xffff))?;
    let len = data
        .cFileName
        .iter()
        .position(|c| *c == 0)
        .unwrap_or(data.cFileName.len());
    Ok(OsString::from_wide(&data.cFileName[..len]))
}
pub(crate) fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let full = std::path::absolute(path)?;
    let mut wide: Vec<u16> = full
        .as_os_str()
        .encode_wide()
        .map(|c| if c == 47 { 92 } else { c })
        .collect();
    if wide.contains(&0) {
        return Err(io::Error::from_raw_os_error(123));
    }
    if wide.len() >= 260 && !wide.starts_with(&[92, 92, 63, 92]) {
        let unc = wide.starts_with(&[92, 92]);
        let mut prefixed: Vec<u16> = if unc { r"\\?\UNC\" } else { r"\\?\" }
            .encode_utf16()
            .collect();
        prefixed.extend_from_slice(if unc { &wide[2..] } else { &wide });
        wide = prefixed;
    }
    wide.push(0);
    Ok(wide)
}
fn plan(source: &Path, new_name: &str) -> Result<Option<Plan>, RenameError> {
    let name = name::validate(new_name).map_err(RenameError::Invalid)?;
    if source.file_name() == Some(OsStr::new(&name)) {
        return Ok(None);
    }
    let parent = source.parent().ok_or(RenameError::Other(87))?;
    let wide = wide_path(source).map_err(from_io)?;
    // SAFETY: the path buffer is NUL terminated and remains live for the synchronous call.
    let attributes = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
    if attributes == INVALID_FILE_ATTRIBUTES {
        // SAFETY: immediately retrieves this thread's error from GetFileAttributesW.
        return Err(from_code(unsafe { GetLastError() }.0));
    }
    Ok(Some(Plan {
        source: source.to_owned(),
        target: parent.join(name),
        is_dir: attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
    }))
}
pub(crate) fn move_item(source: &Path, target: &Path) -> Result<(), RenameError> {
    let source = wide_path(source).map_err(from_io)?;
    let target = wide_path(target).map_err(from_io)?;
    // SAFETY: both buffers are NUL terminated and live; zero flags forbid replacing an existing item.
    unsafe {
        MoveFileExW(
            PCWSTR(source.as_ptr()),
            PCWSTR(target.as_ptr()),
            MOVE_FILE_FLAGS(0),
        )
    }
    .map_err(|e| from_code(e.code().0 as u32 & 0xffff))
}
fn commit(plan: Plan) -> Result<RenameRecord, RenameError> {
    let old: Vec<u16> = plan.source.as_os_str().encode_wide().collect();
    let new: Vec<u16> = plan.target.as_os_str().encode_wide().collect();
    // SAFETY: explicit slice lengths, both buffers stay live, no retained pointers.
    let case_only = unsafe { CompareStringOrdinal(&old, &new, true) } == CSTR_EQUAL;
    match move_item(&plan.source, &plan.target) {
        Ok(())
            if !case_only
                || disk_name(&plan.target)? == plan.target.file_name().unwrap_or_default() => {}
        Ok(()) | Err(RenameError::NameTaken) if case_only => case_fallback(&plan, move_item)?,
        Err(error) => return Err(error),
        Ok(()) => {}
    }
    Ok(RenameRecord {
        old_path: plan.source,
        new_path: plan.target,
        is_dir: plan.is_dir,
    })
}
fn case_fallback(
    plan: &Plan,
    mut move_path: impl FnMut(&Path, &Path) -> Result<(), RenameError>,
) -> Result<(), RenameError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = plan.source.parent().ok_or(RenameError::Other(87))?;
    let temp = loop {
        let temp = parent.join(format!(
            "~oriel-rename-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match move_path(&plan.source, &temp) {
            Err(RenameError::NameTaken) => continue,
            Err(error) => return Err(error),
            Ok(()) => break temp,
        }
    };
    if let Err(error) = move_path(&temp, &plan.target) {
        // A rollback also refuses replacement if another actor has taken the old name.
        if let Err(rollback_error) = move_path(&temp, &plan.source) {
            return Err(RenameError::RollbackFailed {
                temporary_path: temp,
                original_error: Box::new(error),
                rollback_error: Box::new(rollback_error),
            });
        }
        return Err(error);
    }
    Ok(())
}
pub fn rename(source: &Path, new_name: &str) -> Result<RenameOutcome, RenameError> {
    match plan(source, new_name)? {
        None => Ok(RenameOutcome::Unchanged),
        Some(plan) => commit(plan).map(RenameOutcome::Renamed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Temp;
    use std::{fs, os::windows::fs::OpenOptionsExt};

    fn record(source: &Path, name: &str) -> RenameRecord {
        match rename(source, name).unwrap() {
            RenameOutcome::Renamed(r) => r,
            _ => panic!("expected rename"),
        }
    }
    #[test]
    fn unchanged_is_trimmed_case_sensitive_and_does_no_io() {
        let temp = Temp::new();
        assert_eq!(
            rename(&temp.0.join("missing.txt"), " missing.txt "),
            Ok(RenameOutcome::Unchanged)
        );
        assert_eq!(
            rename(&temp.0.join("missing.txt"), "different.txt"),
            Err(RenameError::SourceMissing)
        );
        assert_eq!(
            rename(&temp.0.join("missing.txt"), "CON"),
            Err(RenameError::Invalid(NameError::Reserved))
        );
    }
    #[test]
    fn file_and_folder_rename_and_reverse_record() {
        let temp = Temp::new();
        for is_dir in [false, true] {
            let source = temp.0.join("old");
            if is_dir {
                fs::create_dir(&source).unwrap();
                fs::write(source.join("child"), b"data").unwrap();
            } else {
                fs::write(&source, b"data").unwrap();
            }
            let r = record(&source, " new ");
            assert_eq!(r.old_name(), "old");
            assert_eq!(r.new_name(), "new");
            assert_eq!(r.is_dir, is_dir);
            assert!(!source.exists());
            let reverse = r.undo().unwrap();
            assert_eq!(reverse.old_path, r.new_path);
            assert_eq!(reverse.new_path, source);
            assert_eq!(
                fs::read(if is_dir {
                    source.join("child")
                } else {
                    source.clone()
                })
                .unwrap(),
                b"data"
            );
            if is_dir {
                fs::remove_dir_all(source).unwrap();
            } else {
                fs::remove_file(source).unwrap();
            }
        }
    }
    #[test]
    fn target_created_between_plan_and_commit_is_never_overwritten() {
        let temp = Temp::new();
        let source = temp.0.join("old");
        fs::write(&source, b"source").unwrap();
        let planned = plan(&source, "new").unwrap().unwrap();
        fs::write(temp.0.join("new"), b"target").unwrap();
        assert_eq!(commit(planned), Err(RenameError::NameTaken));
        assert_eq!(fs::read(&source).unwrap(), b"source");
        assert_eq!(fs::read(temp.0.join("new")).unwrap(), b"target");
    }
    #[test]
    fn case_only_rename_and_undo_preserve_actual_spelling() {
        let temp = Temp::new();
        let source = temp.0.join("a.txt");
        fs::write(&source, b"case").unwrap();
        let r = record(&source, "A.TXT");
        assert_eq!(disk_name(&r.new_path).unwrap(), OsStr::new("A.TXT"));
        r.undo().unwrap();
        assert_eq!(disk_name(&source).unwrap(), OsStr::new("a.txt"));
    }
    #[test]
    fn undo_refuses_taken_name_and_missing_item() {
        let temp = Temp::new();
        let source = temp.0.join("old");
        fs::write(&source, b"original").unwrap();
        let r = record(&source, "new");
        fs::write(&source, b"different").unwrap();
        assert_eq!(r.undo(), Err(RenameError::UndoNameTaken));
        assert_eq!(fs::read(&source).unwrap(), b"different");
        fs::remove_file(&r.new_path).unwrap();
        assert_eq!(r.undo(), Err(RenameError::UndoItemMissing));
    }
    #[test]
    fn sharing_violation_is_typed_and_retains_code() {
        let temp = Temp::new();
        let source = temp.0.join("held");
        fs::write(&source, b"held").unwrap();
        let _held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&source)
            .unwrap();
        let error = rename(&source, "new").unwrap_err();
        assert_eq!(error, RenameError::InUse(32));
        assert_eq!(error.code(), Some(32));
    }
    #[test]
    fn long_local_paths_are_supported_and_unc_prefix_is_correct() {
        let temp = Temp::new();
        let mut parent = temp.0.clone();
        for _ in 0..5 {
            parent.push("long-component-012345678901234567890123456789");
        }
        fs::create_dir_all(&parent).unwrap();
        let source = parent.join("old.txt");
        fs::write(&source, b"long").unwrap();
        let r = record(&source, "new.txt");
        assert_eq!(fs::read(&r.new_path).unwrap(), b"long");
        let unc = PathBuf::from(format!(r"\\server\share\{}", "x".repeat(250)));
        assert!(String::from_utf16_lossy(&wide_path(&unc).unwrap())
            .starts_with(r"\\?\UNC\server\share\"));
    }
    #[test]
    fn fallback_checks_temp_collisions_and_rolls_back_second_step_failure() {
        let temp = Temp::new();
        let source = temp.0.join("a.txt");
        fs::write(&source, b"source").unwrap();
        let planned = plan(&source, "A.TXT").unwrap().unwrap();
        let mut calls = 0;
        let mut collision = PathBuf::new();
        let result = case_fallback(&planned, |src, dst| {
            calls += 1;
            if calls == 1 {
                collision = dst.to_owned();
                fs::write(dst, b"taken").unwrap();
            }
            if calls == 3 {
                return Err(RenameError::AccessDenied);
            }
            move_item(src, dst)
        });
        assert_eq!(result, Err(RenameError::AccessDenied));
        assert_eq!(calls, 4);
        assert_eq!(fs::read(source).unwrap(), b"source");
        assert_eq!(fs::read(collision).unwrap(), b"taken");
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 2);
    }
    #[test]
    fn fallback_success_preserves_the_requested_spelling() {
        let temp = Temp::new();
        let source = temp.0.join("a.txt");
        fs::write(&source, b"source").unwrap();
        let planned = plan(&source, "A.TXT").unwrap().unwrap();
        case_fallback(&planned, move_item).unwrap();
        assert_eq!(disk_name(&planned.target).unwrap(), "A.TXT");
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 1);
    }

    #[test]
    fn failed_rollback_reports_the_recoverable_temporary_path() {
        let temp = Temp::new();
        let source = temp.0.join("a.txt");
        fs::write(&source, b"original").unwrap();
        let planned = plan(&source, "A.TXT").unwrap().unwrap();
        let mut calls = 0;
        let error = case_fallback(&planned, |src, dst| {
            calls += 1;
            if calls == 2 {
                fs::write(&source, b"new occupant").unwrap();
                return Err(RenameError::AccessDenied);
            }
            move_item(src, dst)
        })
        .unwrap_err();
        let RenameError::RollbackFailed {
            temporary_path,
            original_error,
            rollback_error,
        } = error
        else {
            panic!("recovery information missing")
        };
        assert_eq!(*original_error, RenameError::AccessDenied);
        assert_eq!(*rollback_error, RenameError::NameTaken);
        assert_eq!(fs::read(temporary_path).unwrap(), b"original");
        assert_eq!(fs::read(source).unwrap(), b"new occupant");
    }
}

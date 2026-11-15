//! Thin Win32 copy/move/volume boundary; all policy lives in safe modules.
use crate::{jobs::*, rename::wide_path};
use std::{ffi::c_void, path::Path};
use windows::{
    core::PCWSTR,
    Win32::{Foundation::HANDLE, Storage::FileSystem::*},
};
fn win(e: windows::core::Error, p: &Path) -> OpError {
    OpError::new(e.code().0 as u32 & 0xffff, p, e.to_string())
}
struct CopyContext<'a> {
    control: &'a Control,
    progress: &'a mut dyn FnMut(u64),
    started: bool,
}
unsafe extern "system" fn callback(
    _: i64,
    done: i64,
    _: i64,
    _: i64,
    _: u32,
    _: LPPROGRESS_ROUTINE_CALLBACK_REASON,
    _: HANDLE,
    _: HANDLE,
    data: *const c_void,
) -> u32 {
    // SAFETY: CopyFileEx invokes synchronously; data is the unique live CopyContext
    // for this call and is never retained by Win32.
    let ctx = unsafe { &mut *data.cast_mut().cast::<CopyContext<'_>>() };
    ctx.started = true;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if !ctx.control.checkpoint() {
            return 1;
        } // PROGRESS_CANCEL
        (ctx.progress)(done.max(0) as u64);
        u32::from(ctx.control.cancelled())
    }));
    result.unwrap_or(1)
}
pub(crate) fn copy(
    source: &Path,
    target: &Path,
    control: &Control,
    progress: &mut dyn FnMut(u64),
) -> Result<(), OpError> {
    let src = wide_path(source).map_err(|e| OpError::io(e, source))?;
    let dst = wide_path(target).map_err(|e| OpError::io(e, target))?;
    let mut ctx = CopyContext {
        control,
        progress,
        started: false,
    };
    // SAFETY: terminated path buffers and the callback context live until the
    // synchronous copy returns. FAIL_IF_EXISTS forbids overwrite at commit time.
    let result = unsafe {
        CopyFileExW(
            PCWSTR(src.as_ptr()),
            PCWSTR(dst.as_ptr()),
            Some(callback),
            Some((&mut ctx as *mut CopyContext<'_>).cast()),
            None,
            1, /* COPY_FILE_FAIL_IF_EXISTS */
        )
    }
    .map_err(|e| win(e, target));
    if result.is_err() && ctx.started && target.exists() {
        remove_owned(target)?;
    }
    result
}
pub(crate) fn move_item(source: &Path, target: &Path) -> Result<(), OpError> {
    let src = wide_path(source).map_err(|e| OpError::io(e, source))?;
    let dst = wide_path(target).map_err(|e| OpError::io(e, target))?;
    // SAFETY: both buffers live, no REPLACE_EXISTING or COPY_ALLOWED flags.
    unsafe {
        MoveFileExW(
            PCWSTR(src.as_ptr()),
            PCWSTR(dst.as_ptr()),
            MOVE_FILE_FLAGS(0),
        )
    }
    .map_err(|e| win(e, target))
}
fn volume(path: &Path) -> Result<u32, OpError> {
    let p = wide_path(path).map_err(|e| OpError::io(e, path))?;
    let mut root = vec![0; 32768];
    let mut serial = 0;
    // SAFETY: live terminated input and adequately sized writable output buffers;
    // the volume serial is queried from the resolved mount point, not a drive letter.
    unsafe {
        GetVolumePathNameW(PCWSTR(p.as_ptr()), &mut root).map_err(|e| win(e, path))?;
        GetVolumeInformationW(
            PCWSTR(root.as_ptr()),
            None,
            Some(&mut serial),
            None,
            None,
            None,
        )
        .map_err(|e| win(e, path))?;
    }
    Ok(serial)
}
pub(crate) fn same_volume(source: &Path, target_parent: &Path) -> Result<bool, OpError> {
    Ok(volume(source)? == volume(target_parent)?)
}
/// Creates `target` with the attributes of the `template` folder (hidden, read-only,
/// system, compression…) like Explorer's copy. Fails when `target` exists.
pub(crate) fn create_dir_like(template: &Path, target: &Path) -> Result<(), OpError> {
    let src = wide_path(template).map_err(|e| OpError::io(e, template))?;
    let dst = wide_path(target).map_err(|e| OpError::io(e, target))?;
    // SAFETY: both buffers are live NUL-terminated paths; no security attributes.
    unsafe { CreateDirectoryExW(PCWSTR(src.as_ptr()), PCWSTR(dst.as_ptr()), None) }
        .map_err(|e| win(e, target))
}
/// Drops a read-only attribute so the item can be deleted (only the read-only bit
/// is cleared; the item is about to be removed by a move or a rollback).
fn clear_readonly(path: &Path) -> Result<(), OpError> {
    let p = wide_path(path).map_err(|e| OpError::io(e, path))?;
    // SAFETY: live NUL-terminated path; attribute query / update only.
    unsafe {
        let attributes = GetFileAttributesW(PCWSTR(p.as_ptr()));
        if attributes != INVALID_FILE_ATTRIBUTES && attributes & FILE_ATTRIBUTE_READONLY.0 != 0 {
            SetFileAttributesW(
                PCWSTR(p.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(attributes & !FILE_ATTRIBUTE_READONLY.0),
            )
            .map_err(|e| win(e, path))?;
        }
    }
    Ok(())
}
/// Removes a moved source file / emptied source folder, read-only or not (Explorer
/// moves read-only items). Never call it for an item the move did not copy first.
pub(crate) fn remove_source(path: &Path, is_dir: bool) -> std::io::Result<()> {
    let removed = if is_dir {
        std::fs::remove_dir(path)
    } else {
        std::fs::remove_file(path)
    };
    match removed {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            clear_readonly(path).map_err(|_| e)?;
            if is_dir {
                std::fs::remove_dir(path)
            } else {
                std::fs::remove_file(path)
            }
        }
        other => other,
    }
}
/// Only call for a path this operation created and still owns, never an existing target.
pub(crate) fn remove_owned(path: &Path) -> Result<(), OpError> {
    if !path.exists() {
        return Ok(());
    }
    let m = std::fs::symlink_metadata(path).map_err(|e| OpError::io(e, path))?;
    // The copy preserved the source's attributes; a read-only copy (file or folder
    // created from a read-only template) must not strand a rollback.
    clear_readonly(path)?;
    if m.is_dir() {
        std::fs::remove_dir(path).map_err(|e| OpError::io(e, path))
    } else {
        std::fs::remove_file(path).map_err(|e| OpError::io(e, path))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Temp;
    #[test]
    fn cancel_inside_the_copy_callback_removes_the_partial_target() {
        let t = Temp::new();
        let source = t.0.join("big");
        std::fs::write(&source, vec![7u8; 8 * 1024 * 1024]).unwrap();
        let target = t.0.join("copy");
        let control = Control::default();
        let mut calls = 0;
        // Every CopyFileEx callback reaches this closure unthrottled; cancel at
        // the first one, so the result never depends on disk speed.
        let result = copy(&source, &target, &control, &mut |_| {
            calls += 1;
            control.cancel();
        });
        assert!(result.is_err());
        assert!(calls >= 1);
        assert!(!target.exists());
        assert_eq!(std::fs::metadata(&source).unwrap().len(), 8 * 1024 * 1024);
    }
    #[test]
    fn copy_never_overwrites_an_existing_target() {
        let t = Temp::new();
        let source = t.0.join("a");
        let target = t.0.join("b");
        std::fs::write(&source, b"new").unwrap();
        std::fs::write(&target, b"old").unwrap();
        let control = Control::default();
        assert!(copy(&source, &target, &control, &mut |_| {}).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
    }
}

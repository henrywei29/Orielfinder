use super::deployment::{self, scheduler::Scheduler, Location};
use crate::window::hub;
use std::{
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};
use windows::{
    core::{w, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::{ERROR_CANCELLED, WAIT_OBJECT_0},
        System::{
            Com::*,
            Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE},
        },
        UI::Shell::{
            ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
            SHELLEXECUTEINFOW,
        },
    },
};

const EXPECTED: Option<&str> = option_env!("ORIEL_KEYHELPER_SHA256");
static ENABLED: AtomicBool = AtomicBool::new(false);
static WORKER: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::window) enum Failure {
    Cancelled,
    Verification,
    Maintenance,
}

pub(in crate::window) fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

fn publish(active: bool) {
    if ENABLED.swap(active, Ordering::AcqRel) != active {
        hub::post(super::WM_REFRESH);
    }
}

fn state(uninstall: bool) -> Result<(bool, bool)> {
    let loc = Location::current()?;
    if !uninstall && !deployment::security::check_path(&loc.dir, true)? {
        return Ok((false, false));
    }
    let snapshot = loc.snapshot(Scheduler::connect()?.read(&loc)?)?;
    Ok((snapshot.active(), snapshot.present()))
}

pub(in crate::window) fn available() -> bool {
    hub::is_owner() && oriel_core::identity::instance_scope().is_none()
}

pub(in crate::window) fn refresh(request: Option<bool>) -> (bool, Option<Failure>) {
    let _guard = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if !available() {
        return (false, None);
    }
    let mut error = None;
    if let Some(on) = request {
        publish(false);
        error = authorize(on).err();
    }
    let active = state(false).is_ok_and(|s| s.0);
    if request.is_some_and(|wanted| wanted != active) && error.is_none() {
        error = Some(Failure::Maintenance);
    }
    publish(active);
    (active, error)
}

pub(in crate::window) fn initialize() {
    if available() {
        let _ = std::thread::Builder::new()
            .name("oriel-helper-status".into())
            .spawn(|| refresh(None));
    }
}

pub fn uninstall_key_helper() -> u8 {
    match state(true) {
        Ok((_, false)) => 0,
        Ok((_, true)) if authorize(false).is_ok() && state(true) == Ok((false, false)) => 0,
        _ => 1,
    }
}

fn authorize(install: bool) -> std::result::Result<(), Failure> {
    let expected = EXPECTED
        .filter(|s| deployment::valid_hash(s))
        .ok_or(Failure::Verification)?;
    let path = std::env::current_exe()
        .map_err(|_| Failure::Verification)?
        .with_file_name(format!("{}.KeyHelper.exe", deployment::PRODUCT));
    // Keeping this file open through runas also blocks renaming its ancestors.
    let source = deployment::locked(&path).map_err(|_| Failure::Verification)?;
    let bytes = deployment::contents(&source).map_err(|_| Failure::Verification)?;
    deployment::verify(&bytes, expected).map_err(|_| Failure::Verification)?;
    let path = deployment::final_path(&source).map_err(|_| Failure::Verification)?;
    let args = if install {
        format!("--install {expected}")
    } else {
        "--remove".into()
    };
    deployment::require(deployment::final_path(&source).is_ok_and(|p| p == path))
        .map_err(|_| Failure::Verification)?;
    let result = runas(&path, &args);
    drop(source);
    match result {
        Ok(code) => {
            hub::hub_event("key_helper_exit", &[("code", &code.to_string())]);
            if code == 0 {
                Ok(())
            } else {
                Err(Failure::Maintenance)
            }
        }
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Err(Failure::Cancelled),
        _ => Err(Failure::Maintenance),
    }
}

fn runas(path: &Path, args: &str) -> Result<u32> {
    let file = HSTRING::from(path);
    let args = HSTRING::from(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        ..Default::default()
    };
    // SAFETY: fresh worker, all buffers live through the synchronous Shell call.
    // The returned process handle is owned until the child exits.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let launched = ShellExecuteExW(&mut info);
        CoUninitialize();
        launched?;
        deployment::require(!info.hProcess.is_invalid())?;
        let _process = OwnedHandle::from_raw_handle(info.hProcess.0);
        deployment::require(WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0)?;
        let mut code = 1;
        GetExitCodeProcess(info.hProcess, &mut code)?;
        Ok(code)
    }
}

#[cfg(all(test, not(feature = "release")))]
mod tests {
    use super::*;
    #[test]
    fn key_helper_lock_blocks_write_delete_and_rename_until_exit() {
        use std::fs;
        let dir = oriel_core::test_root::TestDir::new("key-helper", "lock");
        let grandparent = dir.path().join("outer");
        let parent = grandparent.join("inner");
        fs::create_dir_all(&parent).unwrap();
        let path = parent.join("test.exe");
        let other = parent.join("other.exe");
        fs::write(&path, b"abc").unwrap();
        let file = deployment::locked(&path).unwrap();
        assert_eq!(deployment::final_path(&file).unwrap(), path);
        let bytes = deployment::contents(&file).unwrap();
        deployment::verify(
            &bytes,
            "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD",
        )
        .unwrap();
        assert!(fs::write(&path, b"replacement").is_err());
        assert!(fs::remove_file(&path).is_err());
        assert!(fs::rename(&path, &other).is_err());
        let renamed = dir.path().join("renamed");
        assert!(fs::rename(&parent, &renamed).is_err());
        assert!(fs::rename(&grandparent, &renamed).is_err());
        drop(file);
        fs::rename(&path, &other).unwrap();
        fs::write(&other, b"changed").unwrap();
        fs::remove_file(other).unwrap();
        fs::rename(&parent, grandparent.join("moved")).unwrap();
        fs::rename(&grandparent, &renamed).unwrap();
    }
}

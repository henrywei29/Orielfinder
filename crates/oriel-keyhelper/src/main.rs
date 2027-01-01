#![windows_subsystem = "windows"]

mod deployment;
mod maintenance;
mod protocol;
mod target;
mod window;

use std::{
    ffi::OsString,
    os::windows::io::{FromRawHandle, OwnedHandle},
};
use windows::{
    core::w,
    Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
        System::{
            LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32},
            Threading::CreateMutexW,
        },
    },
};

fn maintenance_request(args: &[OsString]) -> Option<Option<&str>> {
    match args {
        [op] if op == "--remove" => Some(None),
        [op, hash] if op == "--install" => hash
            .to_str()
            .filter(|s| deployment::valid_hash(s))
            .map(Some),
        _ => None,
    }
}

fn main() {
    // SAFETY: process-wide loader policy, before any discovery or input setup.
    if unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) }.is_err() {
        std::process::exit(1);
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !args.is_empty() {
        let Some(hash) = maintenance_request(&args) else {
            std::process::exit(1);
        };
        let result = maintenance::run(hash);
        std::process::exit(result.err().map_or(0, |failure| failure as i32));
    }
    let name = if cfg!(feature = "release") {
        w!("Local\\OrielFolder.KeyHelper.v1")
    } else {
        w!("Local\\OrielFolderDev.KeyHelper.v1")
    };
    // SAFETY: Local scopes the name to this logon session. Keep exactly one
    // handle for the lifetime of the pump, without acquiring the mutex.
    let _instance = unsafe {
        let Ok(handle) = CreateMutexW(None, false, name) else {
            return;
        };
        let existed = GetLastError() == ERROR_ALREADY_EXISTS;
        let handle = OwnedHandle::from_raw_handle(handle.0);
        if existed {
            return;
        }
        handle
    };
    if let Some(owner) = target::Owner::elevated() {
        if let Ok(loc) = maintenance::resident() {
            window::run(owner, name, loc);
        }
    }
}

#[test]
fn maintenance_rejects_paths_and_extra_arguments() {
    let hash = "A".repeat(64);
    assert_eq!(maintenance_request(&["--remove".into()]), Some(None));
    assert_eq!(
        maintenance_request(&["--install".into(), hash.clone().into()]),
        Some(Some(hash.as_str()))
    );
    for args in [
        vec!["--install"],
        vec!["--remove", "extra"],
        vec!["--install", r"D:\fixture.exe"],
        vec!["--install", &hash, "extra"],
    ] {
        assert!(
            maintenance_request(&args.into_iter().map(Into::into).collect::<Vec<_>>()).is_none()
        );
    }
}

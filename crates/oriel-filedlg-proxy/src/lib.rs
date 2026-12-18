//! Self-healing per-user `InProcServer32` COM proxy for `CLSID_FileSaveDialog` and
//! `CLSID_FileOpenDialog`, with direct `%SystemRoot%\System32\comdlg32.dll` inner delegation.
#![allow(non_snake_case)]

use oriel_core::file_dialog::*;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::{c_void, OsString},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        System::{
            Com::*,
            Ole::{IOleWindow, IOleWindow_Impl},
        },
        UI::Shell::*,
    },
};

mod dialog;
mod items;
mod transport;

pub const ORIEL_SAVE: GUID = GUID::from_u128(0x8213157d_86bf_4acc_a892_329c6bbb6d64);
pub const ORIEL_OPEN: GUID = GUID::from_u128(0x594afc5c_3efa_4fec_b5e2_96e4d8536cb9);
static MODULE: AtomicUsize = AtomicUsize::new(0);
static ACTIVE_OBJECTS: AtomicUsize = AtomicUsize::new(0);
static SERVER_LOCKS: AtomicUsize = AtomicUsize::new(0);
struct Live;
impl Live {
    fn new() -> Self {
        ACTIVE_OBJECTS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        ACTIVE_OBJECTS.fetch_sub(1, Ordering::SeqCst);
    }
}

#[implement(IClassFactory)]
struct ProxyClassFactory {
    save: bool,
    _live: Live,
}

impl IClassFactory_Impl for ProxyClassFactory_Impl {
    fn CreateInstance(
        &self,
        outer: Option<&IUnknown>,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: COM caller provides writable storage for the new interface.
        unsafe { out.write(std::ptr::null_mut()) };
        if iid.is_null() {
            return Err(E_POINTER.into());
        }
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let proxy = dialog::create(self.save)?;
        // SAFETY: validated COM pointer arguments, QueryInterface adds the caller's reference.
        unsafe { proxy.query(iid, out) }.ok()
    }
    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            SERVER_LOCKS.fetch_add(1, Ordering::SeqCst);
        } else {
            let _ =
                SERVER_LOCKS.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
        }
        Ok(())
    }
}

/// # Safety
/// Called by the Windows loader with this DLL's module handle.
#[no_mangle]
pub unsafe extern "system" fn DllMain(
    module: HINSTANCE,
    reason: u32,
    _reserved: *mut c_void,
) -> BOOL {
    if reason == 1 {
        MODULE.store(module.0 as usize, Ordering::Release);
        // SAFETY: valid HMODULE attached by loader; avoids per-thread DllMain notifications.
        let _ = unsafe {
            windows::Win32::System::LibraryLoader::DisableThreadLibraryCalls(HMODULE(module.0))
        };
    }
    TRUE
}
/// # Safety
/// Caller must keep the module loaded during the call.
#[no_mangle]
pub unsafe extern "system" fn DllCanUnloadNow() -> HRESULT {
    if ACTIVE_OBJECTS.load(Ordering::SeqCst) == 0 && SERVER_LOCKS.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}
/// # Safety
/// Non-null GUIDs must be readable and the output slot writable per COM ABI.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    clsid: *const GUID,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: writable caller storage; initialize on every failure path.
    unsafe { out.write(std::ptr::null_mut()) };
    if clsid.is_null() || iid.is_null() {
        return E_POINTER;
    }
    // SAFETY: the provided GUID lives for this call.
    let id = unsafe { *clsid };
    let save = if id == FileSaveDialog || id == ORIEL_SAVE {
        true
    } else if id == FileOpenDialog || id == ORIEL_OPEN {
        false
    } else {
        return CLASS_E_CLASSNOTAVAILABLE;
    };
    let factory: IClassFactory = ProxyClassFactory {
        save,
        _live: Live::new(),
    }
    .into();
    // SAFETY: both arguments checked above, query transfers a new reference on success.
    unsafe { factory.query(iid, out) }
}
#[cfg(test)]
mod tests;

//! Worker-only OtterZip ABI 9 binding. RAR decompression contains UnRAR source code.
//! The UnRAR sources may not be used to recreate the RAR compression algorithm.
//! The complete license ships in Licenses/UNRAR-LICENSE.txt.
use oriel_core::catalogue::{current, Key};
use std::{
    ffi::{c_char, c_void, OsStr},
    os::windows::ffi::OsStrExt,
    panic::{catch_unwind, AssertUnwindSafe},
    path::Path,
    ptr,
};
use windows::{
    core::{s, PCWSTR},
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        System::LibraryLoader::{
            GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        },
    },
};

#[repr(C)]
struct ProgressView {
    bytes: u64,
    total: u64,
    entries: u32,
    total_entries: u32,
    name: *const u8,
    len: usize,
    phase: u32,
    elapsed: u64,
    entry_bytes: u64,
    entry_total: u64,
}
#[repr(C)]
#[derive(Default)]
struct ExtractOptions {
    dest: *const u8,
    len: usize,
    overwrite: u32,
    flatten: u8,
    permissions: u8,
    timestamps: u8,
    symlinks: u8,
    traversal: u8,
    zone: u8,
    reserved: [u8; 2],
    ratio: u32,
    total_ratio: u32,
    output_limit: u64,
    password: *const u8,
    password_len: usize,
    filter: *const u8,
    filter_len: usize,
}
#[repr(C)]
#[derive(Default)]
struct ExtractReport {
    extracted: u32,
    skipped: u32,
    bytes: u64,
    warnings: u32,
    elapsed: u64,
}
type Callback = extern "C" fn(*const ProgressView, *mut c_void) -> i32;
type Watch<'a> = &'a (dyn Fn(u64, u64) -> bool + Sync);
extern "C" fn callback(view: *const ProgressView, data: *mut c_void) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: extract_all borrows both arguments only for the duration of its call.
        let (Some(view), Some(watch)) = (unsafe { view.as_ref() }, unsafe {
            data.cast::<Watch>().as_ref()
        }) else {
            return 0;
        };
        i32::from(watch(view.bytes, view.total))
    }))
    .unwrap_or(0)
}
pub fn message(code: i32) -> &'static str {
    match code {
        -30 => current(Key::OperationCancelled),
        -22 => current(Key::Op_ArchivePasswordRequired),
        -21 => current(Key::Op_ArchiveCorrupted),
        -20 => current(Key::Op_ArchiveUnsupported),
        -23 => current(Key::Op_ArchiveMissingVolume),
        -24 => current(Key::Op_ArchiveEntryNotFound),
        -41 => current(Key::Op_ArchiveUnsafePath),
        -42 => current(Key::Op_ArchiveTooLarge),
        -13 => current(Key::Op_ArchiveDiskFull),
        -12 => current(Key::Op_ArchivePermissionDenied),
        -11 => current(Key::Op_ArchiveNotFound),
        _ => current(Key::Op_ExtractFailed),
    }
}
struct Module(HMODULE);
impl Drop for Module {
    fn drop(&mut self) {
        // SAFETY: owns the reference returned by LoadLibraryExW; archive handles have closed.
        let _ = unsafe { FreeLibrary(self.0) };
    }
}
type Open = unsafe extern "C" fn(*const u8, usize, u32, *const u8, usize, *mut *mut c_void) -> i32;
type Close = unsafe extern "C" fn(*mut c_void);
type Extract = unsafe extern "C" fn(
    *mut c_void,
    *const ExtractOptions,
    Callback,
    *mut c_void,
    *mut ExtractReport,
) -> i32;
type LastError = unsafe extern "C" fn() -> *const c_char;
struct Engine {
    open: Open,
    close: Close,
    extract: Extract,
    error: LastError,
    _module: Module,
}
impl Engine {
    fn load(path: &Path) -> Result<Self, i32> {
        if !cfg!(target_arch = "x86_64") || !path.is_absolute() {
            return Err(-20);
        }
        let wide: Vec<u16> = OsStr::encode_wide(path.as_os_str())
            .chain(Some(0))
            .collect();
        // SAFETY: absolute NUL-terminated application-owned DLL path; only its directory and System32 resolve dependencies.
        type Load =
            unsafe extern "system" fn(PCWSTR, windows::Win32::Foundation::HANDLE, u32) -> HMODULE;
        // Resolve the Windows loader as well: M8.3 does not statically import LoadLibraryExW.
        let module = unsafe {
            let kernel = GetModuleHandleW(windows::core::w!("kernel32.dll")).map_err(|_| -20)?;
            let address = GetProcAddress(kernel, s!("LoadLibraryExW")).ok_or(-20)?;
            let load = std::mem::transmute::<unsafe extern "system" fn() -> isize, Load>(address);
            let handle = load(
                PCWSTR(wide.as_ptr()),
                Default::default(),
                (LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32).0,
            );
            if handle.is_invalid() {
                return Err(-20);
            }
            Module(handle)
        };
        macro_rules! export {
            ($name:literal, $ty:ty) => {{
                // SAFETY: the literal export's signature is specified by the checked ABI version.
                unsafe {
                    let address = GetProcAddress(module.0, s!($name)).ok_or(-20)?;
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(address)
                }
            }};
        }
        let version = export!("otterzip_abi_version", unsafe extern "C" fn() -> u32);
        // SAFETY: no arguments, library still live.
        if unsafe { version() } != 9 {
            return Err(-20);
        }
        Ok(Self {
            open: export!("otterzip_archive_open", Open),
            close: export!("otterzip_archive_close", Close),
            extract: export!("otterzip_archive_extract_all", Extract),
            error: export!("otterzip_last_error_message", LastError),
            _module: module,
        })
    }
    fn check(&self, code: i32) -> Result<(), i32> {
        if code == 0 {
            return Ok(());
        }
        // SAFETY: read the thread-local message immediately on the failing thread, before closing the handle.
        let msg = unsafe { (self.error)() };
        if !msg.is_null() {
            // Bound diagnostic length. Read only through the first NUL in the ABI's thread-local string.
            let mut bytes = Vec::new();
            for i in 0..4096 {
                // SAFETY: the ABI guarantees a NUL terminator, and we stop on it.
                let byte = unsafe { *msg.add(i) } as u8;
                if byte == 0 {
                    break;
                }
                bytes.push(byte);
            }
            oriel_core::log::warn(&format!(
                "OtterZip ({code}): {}",
                String::from_utf8_lossy(&bytes)
            ));
        }
        Err(code)
    }
    fn run(&self, path: &Path, dest: &Path, watch: Watch<'_>) -> Result<u32, i32> {
        if watch(0, 0) {
            return Err(-30);
        }
        let source = path.to_str().ok_or(-11)?;
        let folder = dest.to_str().ok_or(-12)?;
        let options = ExtractOptions {
            dest: folder.as_ptr(),
            len: folder.len(),
            timestamps: 1,
            traversal: 1,
            output_limit: crate::path::disk_space(dest)
                .map_or(0, |s| s.available.saturating_sub(64 << 20)),
            ..Default::default()
        };
        let mut handle = ptr::null_mut();
        // SAFETY: all slices and out parameters remain live across these synchronous calls.
        self.check(unsafe {
            (self.open)(
                source.as_ptr(),
                source.len(),
                0,
                ptr::null(),
                0,
                &mut handle,
            )
        })?;
        if handle.is_null() {
            return Err(-21);
        }
        let mut report = ExtractReport::default();
        // SAFETY: handle is open, watch is Sync, and native callbacks finish before return.
        let result = self.check(unsafe {
            (self.extract)(
                handle,
                &options,
                callback,
                ptr::from_ref(&watch).cast_mut().cast(),
                &mut report,
            )
        });
        // SAFETY: this is the only close on this successfully opened handle.
        unsafe { (self.close)(handle) };
        result?;
        if report.skipped != 0 || report.warnings != 0 {
            oriel_core::log::warn(&format!(
                "OtterZip skipped {} entries, {} warnings",
                report.skipped, report.warnings
            ));
        }
        if report.extracted == 0 {
            return Err(-24);
        }
        Ok(report.extracted)
    }
}
pub fn extract(path: &Path, dest: &Path, watch: Watch<'_>) -> Result<u32, i32> {
    if watch(0, 0) {
        return Err(-30);
    }
    let exe = std::env::current_exe().map_err(|_| -20)?;
    Engine::load(&exe.with_file_name("otterzip_ffi.dll"))?.run(path, dest, watch)
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};
    #[test]
    fn abi_9_layout() {
        macro_rules! layout {($t:ty,$size:expr,$($field:ident:$off:expr),+)=>{{
            assert_eq!(size_of::<$t>(),$size);
            $(assert_eq!(offset_of!($t,$field),$off);)+
        }}}
        layout!(ProgressView,72,bytes:0,total:8,entries:16,total_entries:20,name:24,len:32,phase:40,elapsed:48,entry_bytes:56,entry_total:64);
        layout!(ExtractOptions,80,dest:0,len:8,overwrite:16,flatten:20,permissions:21,timestamps:22,symlinks:23,traversal:24,zone:25,reserved:26,ratio:28,total_ratio:32,output_limit:40,password:48,password_len:56,filter:64,filter_len:72);
        layout!(ExtractReport,32,extracted:0,skipped:4,bytes:8,warnings:16,elapsed:24);
    }
}

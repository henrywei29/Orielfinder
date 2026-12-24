//! Decision 7: undocumented menu APIs are loaded only after the first frame.
//! No uxtheme/ntdll import-library or delay-load dependency is introduced.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex, OnceLock,
};
use windows::{
    core::*,
    Win32::{Foundation::*, System::LibraryLoader::*},
};

type Preferred = unsafe extern "system" fn(i32) -> i32;
type Allow = unsafe extern "system" fn(HWND, BOOL) -> BOOL;
type Flush = unsafe extern "system" fn();
type WindowTheme = unsafe extern "system" fn(HWND, PCWSTR, PCWSTR) -> HRESULT;
type LoadSystem = unsafe extern "system" fn(PCWSTR, HANDLE, LOAD_LIBRARY_FLAGS) -> HMODULE;
struct Api {
    preferred: Preferred,
    allow: Allow,
    flush: Flush,
    theme: WindowTheme,
}
static API: OnceLock<Option<Api>> = OnceLock::new();
static MODE: Mutex<Option<i32>> = Mutex::new(None);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static FAILURE: OnceLock<&'static str> = OnceLock::new();
static REPORTED: AtomicBool = AtomicBool::new(false);

fn load() -> Option<Api> {
    #[repr(C)]
    struct Version {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        csd: [u16; 128],
    }
    let mut libraries = Vec::with_capacity(2);
    // SAFETY: System32-only libraries and fixed, OS-defined signatures. Successful
    // function pointers keep their modules loaded for process lifetime; failures
    // free every module. No untrusted DLL search or OS settings writes.
    let result = unsafe {
        (|| -> Option<Api> {
            // Use the already-imported module/procedure lookups, including for
            // LoadLibraryExW itself: zero additional static import symbols.
            let kernel = GetModuleHandleW(w!("kernel32.dll")).ok()?;
            let load_library: LoadSystem =
                std::mem::transmute(GetProcAddress(kernel, s!("LoadLibraryExW"))?);
            let nt = load_library(
                w!("ntdll.dll"),
                HANDLE::default(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if nt.is_invalid() {
                return None;
            }
            libraries.push(nt);
            let rtl = GetProcAddress(nt, s!("RtlGetVersion"))?;
            let rtl: unsafe extern "system" fn(*mut Version) -> i32 = std::mem::transmute(rtl);
            let mut version = Version {
                size: std::mem::size_of::<Version>() as u32,
                major: 0,
                minor: 0,
                build: 0,
                platform: 0,
                csd: [0; 128],
            };
            if rtl(&mut version) < 0
                || version.major < 10
                || (version.major == 10 && version.build < 18362)
            {
                return None;
            }
            let ux = load_library(
                w!("uxtheme.dll"),
                HANDLE::default(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if ux.is_invalid() {
                return None;
            }
            libraries.push(ux);
            Some(Api {
                preferred: std::mem::transmute::<unsafe extern "system" fn() -> isize, Preferred>(
                    GetProcAddress(ux, PCSTR(135usize as *const u8))?,
                ),
                allow: std::mem::transmute::<unsafe extern "system" fn() -> isize, Allow>(
                    GetProcAddress(ux, PCSTR(133usize as *const u8))?,
                ),
                flush: std::mem::transmute::<unsafe extern "system" fn() -> isize, Flush>(
                    GetProcAddress(ux, PCSTR(136usize as *const u8))?,
                ),
                theme: std::mem::transmute::<unsafe extern "system" fn() -> isize, WindowTheme>(
                    GetProcAddress(ux, s!("SetWindowTheme"))?,
                ),
            })
        })()
    };
    if result.is_none() {
        let _ = FAILURE.set("native dark mode unavailable (requires Windows build 18362 and uxtheme ordinals 133/135/136)");
        // SAFETY: no function pointer escaped on failure; release owned loads.
        unsafe {
            for library in libraries {
                let _ = FreeLibrary(library);
            }
        }
    }
    result
}
/// Call only after a presented first frame. Changes process-owned UI preference.
pub fn set_app(dark: bool, high_contrast: bool) {
    let Some(api) = API.get_or_init(load) else {
        return;
    };
    let mode = if high_contrast {
        0
    } else if dark {
        2
    } else {
        3
    };
    let mut previous = MODE.lock().unwrap_or_else(|e| e.into_inner());
    if *previous != Some(mode) {
        // SAFETY: version-checked pointers held by process-lifetime modules.
        unsafe {
            (api.preferred)(mode);
            (api.flush)();
        }
        *previous = Some(mode);
    }
    ACTIVE.store(dark && !high_contrast, Ordering::Release);
}
pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}
/// Creation of an EDIT before the first frame does not trigger any DLL loading.
pub fn apply_window(hwnd: HWND, dark: bool) {
    let Some(Some(api)) = API.get() else {
        return;
    };
    let dark = dark && is_active();
    // SAFETY: callers own a live HWND on this thread; static strings remain valid.
    unsafe {
        let _ = (api.allow)(hwnd, BOOL::from(dark));
        if (api.theme)(
            hwnd,
            if dark {
                w!("DarkMode_Explorer")
            } else {
                w!("Explorer")
            },
            PCWSTR::null(),
        )
        .is_err()
        {
            let _ = (api.allow)(hwnd, BOOL(0));
            let _ = (api.theme)(hwnd, w!("Explorer"), PCWSTR::null());
            (api.preferred)(3);
            (api.flush)();
            ACTIVE.store(false, Ordering::Release);
            let _ = FAILURE.set("SetWindowTheme failed; native surfaces fell back to light");
        }
    }
}
pub fn take_failure() -> Option<&'static str> {
    FAILURE
        .get()
        .copied()
        .filter(|_| !REPORTED.swap(true, Ordering::AcqRel))
}

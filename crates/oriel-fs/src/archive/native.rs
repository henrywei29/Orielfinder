//! Worker-only OtterZip ABI 9 binding. RAR decompression contains UnRAR source code.
//! The UnRAR sources may not be used to recreate the RAR compression algorithm.
//! The complete license ships in Licenses/UNRAR-LICENSE.txt.
use super::Format;
use crate::remote::Secret;
use oriel_core::catalogue::{current, Key};
use std::{
    ffi::{c_char, c_void, OsStr},
    os::windows::ffi::OsStrExt,
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    ptr, slice,
    sync::OnceLock,
    thread::{self, ThreadId},
};
use windows::{
    core::{s, PCWSTR},
    Win32::{
        Foundation::HMODULE,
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
#[repr(C)]
struct EntryView {
    path: *const u8,
    path_len: usize,
    directory: u8,
    symlink: u8,
    encrypted: u8,
    reserved: u8,
    size: u64,
    compressed: u64,
    compression: u32,
    encryption: u32,
    crc: u32,
    modified: i64,
    accessed: i64,
    created: i64,
    attributes: u32,
    host: u32,
    comment: *const u8,
    comment_len: usize,
}
type Callback = extern "C" fn(*const ProgressView, *mut c_void) -> i32;
type Watch<'a> = &'a (dyn Fn(u64, u64) -> bool + Sync);
/// Answers "stop?" for each progress report.
enum Hook<'a> {
    /// The engine may decode on its own threads.
    Shared(Watch<'a>),
    /// 7z and RAR report the entry they are about to write from the calling thread.
    /// A report from any other thread is refused before it touches the closure.
    Entries(ThreadId, &'a dyn Fn(&str, u64) -> bool),
}
extern "C" fn callback(view: *const ProgressView, data: *mut c_void) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: extract_all borrows both arguments only for the duration of its call.
        let (Some(view), Some(hook)) = (unsafe { view.as_ref() }, unsafe {
            data.cast::<Hook>().as_ref()
        }) else {
            return 0;
        };
        i32::from(match hook {
            Hook::Shared(watch) => watch(view.bytes, view.total),
            Hook::Entries(thread, _) if *thread != thread::current().id() => true,
            // SAFETY: the view's name stays valid until this callback returns.
            Hook::Entries(_, entry) => entry(&unsafe { text(view.name, view.len) }, view.bytes),
        })
    }))
    .unwrap_or(1)
}
/// # Safety
/// `ptr` is null or points to `len` readable bytes for the borrow's duration.
unsafe fn text<'a>(ptr: *const u8, len: usize) -> std::borrow::Cow<'a, str> {
    if ptr.is_null() {
        return "".into();
    }
    // SAFETY: the caller's contract.
    String::from_utf8_lossy(unsafe { slice::from_raw_parts(ptr, len) })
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
type IteratorNew = unsafe extern "C" fn(*const c_void, *mut *mut c_void) -> i32;
type IteratorNext = unsafe extern "C" fn(*mut c_void, *mut EntryView) -> i32;
type ReaderOpen = unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut *mut c_void) -> i32;
type ReaderRead = unsafe extern "C" fn(*mut c_void, *mut u8, usize) -> i64;
struct Engine {
    open: Open,
    close: Close,
    extract: Extract,
    error: LastError,
    iterator_new: IteratorNew,
    iterator_next: IteratorNext,
    iterator_free: Close,
    reader_open: ReaderOpen,
    reader_read: ReaderRead,
    reader_close: Close,
}
/// An engine object with its matching release function.
struct Handle(*mut c_void, Close);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: created by the engine that owns this release function, released only here.
        // Callers keep the engine (and a reader's or iterator's archive) alive longer.
        unsafe { (self.1)(self.0) }
    }
}
impl Engine {
    /// Loaded on first use and then kept: the engine's own worker threads can still be running
    /// after a call returned, and unloading the library under them crashes the process.
    fn get() -> Result<&'static Self, i32> {
        static ENGINE: OnceLock<Engine> = OnceLock::new();
        if let Some(engine) = ENGINE.get() {
            return Ok(engine);
        }
        let engine = Self::load(&library()?)?;
        Ok(ENGINE.get_or_init(|| engine))
    }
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
            handle
        };
        macro_rules! export {
            ($name:literal, $ty:ty) => {{
                // SAFETY: the literal export's signature is specified by the checked ABI version.
                unsafe {
                    let address = GetProcAddress(module, s!($name)).ok_or(-20)?;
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
            iterator_new: export!("otterzip_iterator_new", IteratorNew),
            iterator_next: export!("otterzip_iterator_next", IteratorNext),
            iterator_free: export!("otterzip_iterator_free", Close),
            reader_open: export!("otterzip_reader_open", ReaderOpen),
            reader_read: export!("otterzip_reader_read", ReaderRead),
            reader_close: export!("otterzip_reader_close", Close),
        })
    }
    fn check(&self, path: &Path, password: Option<&Secret>, code: i32) -> Result<(), i32> {
        if code == 0 {
            return Ok(());
        }
        // SAFETY: read the thread-local message immediately on the failing thread, before closing the handle.
        let msg = if password.is_some() {
            oriel_core::log::warn(&format!("OtterZip ({code})"));
            ptr::null()
        } else {
            unsafe { (self.error)() }
        };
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
        // ABI 9 can report file-not-found instead of missing-volume when opening
        // the first part via a later one, or listing through the last volume.
        if code == -11
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("rar"))
            && std::fs::File::open(path).is_ok()
        {
            return Err(-23);
        }
        Err(code)
    }
    fn open(&self, path: &Path, password: Option<&Secret>) -> Result<Handle, i32> {
        let source = path.to_str().ok_or(-11)?;
        let mut handle = ptr::null_mut();
        // SAFETY: all slices and out parameters remain live across these synchronous calls.
        self.check(path, password, unsafe {
            (self.open)(
                source.as_ptr(),
                source.len(),
                0,
                password.map_or(ptr::null(), |p| p.expose().as_ptr()),
                password.map_or(0, |p| p.expose().len()),
                &mut handle,
            )
        })?;
        if handle.is_null() {
            return Err(-21);
        }
        Ok(Handle(handle, self.close))
    }
    fn extract_all(
        &self,
        path: &Path,
        dest: &Path,
        password: Option<&Secret>,
        overwrite: u32,
        output_limit: u64,
        hook: &Hook<'_>,
    ) -> Result<ExtractReport, i32> {
        let folder = dest.to_str().ok_or(-12)?;
        let options = ExtractOptions {
            dest: folder.as_ptr(),
            len: folder.len(),
            overwrite,
            password: password.map_or(ptr::null(), |p| p.expose().as_ptr()),
            password_len: password.map_or(0, |p| p.expose().len()),
            timestamps: 1,
            traversal: 1,
            output_limit,
            ..Default::default()
        };
        let archive = self.open(path, password)?;
        let mut report = ExtractReport::default();
        // SAFETY: the archive is open, the hook outlives this call and is only shared with
        // other threads in its Sync form, and native callbacks finish before return.
        self.check(path, password, unsafe {
            (self.extract)(
                archive.0,
                &options,
                callback,
                ptr::from_ref(hook).cast_mut().cast(),
                &mut report,
            )
        })?;
        Ok(report)
    }
    fn run(&self, path: &Path, dest: &Path, watch: Watch<'_>) -> Result<u32, i32> {
        if watch(0, 0) {
            return Err(-30);
        }
        let password = super::passwords::for_path(path);
        let report = self
            .extract_all(
                path,
                dest,
                password.as_ref().map(|p| &p.secret),
                0,
                room(dest),
                &Hook::Shared(watch),
            )
            .map_err(|code| {
                if matches!(code, -21 | -22) && password.is_some_and(|p| p.retry()) {
                    -22
                } else {
                    code
                }
            })?;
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
/// Leave some space on the destination drive.
fn room(dest: &Path) -> u64 {
    crate::path::disk_space(dest).map_or(0, |s| s.available.saturating_sub(64 << 20))
}
fn library() -> Result<PathBuf, i32> {
    const NAME: &str = "otterzip_ffi.dll";
    let path = std::env::current_exe()
        .map_err(|_| -20)?
        .with_file_name(NAME);
    // Test hosts run from target\debug\deps, without the app's files beside them.
    #[cfg(debug_assertions)]
    if !path.exists() {
        return Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .map(|root| root.join(r"vendor\otterzip\x64").join(NAME))
            .ok_or(-20);
    }
    Ok(path)
}
pub fn extract(path: &Path, dest: &Path, watch: Watch<'_>) -> Result<u32, i32> {
    if watch(0, 0) {
        return Err(-30);
    }
    Engine::get()?.run(path, dest, watch)
}

/// One directory record, borrowed for the duration of the visit.
pub(super) struct Listed<'a> {
    pub name: &'a str,
    pub directory: bool,
    pub encrypted: bool,
    pub size: u64,
    pub compressed: u64,
    pub crc: u32,
    /// Milliseconds since 1970, or -1. RAR stores local time in this field.
    pub modified: i64,
    pub attributes: u32,
}
/// Visit every directory record without decoding file data.
pub(super) fn list<E: From<i32>>(
    path: &Path,
    password: Option<&Secret>,
    mut each: impl FnMut(Listed<'_>) -> Result<(), E>,
) -> Result<(), E> {
    let engine = Engine::get()?;
    let archive = engine.open(path, password)?;
    let mut iterator = ptr::null_mut();
    // SAFETY: the archive outlives the iterator, which is declared after it.
    engine.check(path, password, unsafe {
        (engine.iterator_new)(archive.0, &mut iterator)
    })?;
    let iterator = Handle(iterator, engine.iterator_free);
    loop {
        // SAFETY: all-zero is a valid EntryView: integers and null pointers.
        let mut view: EntryView = unsafe { std::mem::zeroed() };
        // SAFETY: live iterator, and the view is exclusively borrowed for this call.
        match unsafe { (engine.iterator_next)(iterator.0, &mut view) } {
            -25 => return Ok(()),
            code => engine.check(path, password, code)?,
        }
        // SAFETY: the engine keeps the name alive until the next iterator call.
        let name = unsafe { text(view.path, view.path_len) };
        each(Listed {
            name: &name,
            directory: view.directory != 0,
            encrypted: view.encrypted != 0,
            size: view.size,
            compressed: view.compressed,
            crc: view.crc,
            modified: view.modified,
            attributes: view.attributes,
        })?;
    }
}
/// Decode one entry in memory and hand it over in pieces. In a 7z this is only right for the
/// first entry of a block: the engine does not skip the ones before it.
pub(super) fn read<E: From<i32>>(
    path: &Path,
    name: &str,
    password: Option<&Secret>,
    mut each: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<(), E> {
    let engine = Engine::get()?;
    let archive = engine.open(path, password)?;
    let mut reader = ptr::null_mut();
    // SAFETY: the archive outlives the reader, which is declared after it.
    engine.check(path, password, unsafe {
        (engine.reader_open)(archive.0, name.as_ptr(), name.len(), &mut reader)
    })?;
    let reader = Handle(reader, engine.reader_close);
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        // SAFETY: live reader and an exclusively borrowed buffer of the given length.
        let count = unsafe { (engine.reader_read)(reader.0, buffer.as_mut_ptr(), buffer.len()) };
        if count < 0 {
            engine.check(path, password, count as i32)?;
        }
        let Some(piece) = buffer.get(..count as usize).filter(|p| !p.is_empty()) else {
            return Ok(());
        };
        each(piece)?;
    }
}
/// Extract a 7z or RAR in stored order. `next` sees each name just before it is written, with
/// the bytes written so far, and returns true to stop there. A name that is already taken
/// gets a " (2)" spelling.
pub(super) fn extract_in_order(
    path: &Path,
    dest: &Path,
    password: Option<&Secret>,
    next: &dyn Fn(&str, u64) -> bool,
) -> Result<(), i32> {
    let engine = Engine::get()?;
    let hook = Hook::Entries(thread::current().id(), next);
    engine.extract_all(path, dest, password, 4, room(dest), &hook)?;
    Ok(())
}

/// During password verification older engines also report a failed checksum.
fn verification_error(code: i32) -> super::staging::Error {
    match code {
        -21 | -22 => super::staging::Error::WrongPassword,
        _ => code.into(),
    }
}
struct Sample {
    size: u64,
    name: String,
    crc: u32,
    prefer_first: bool,
}
fn consider(sample: &mut Option<Sample>, entry: Listed<'_>) {
    if entry.directory
        || !entry.encrypted
        || !(1..=super::staging::DIRECT_LIMIT).contains(&entry.size)
    {
        return;
    }
    if sample
        .as_ref()
        .is_none_or(|s| !s.prefer_first && entry.size < s.size)
    {
        *sample = Some(Sample {
            size: entry.size,
            name: entry.name.to_owned(),
            crc: entry.crc,
            prefer_first: sample.is_none() && entry.size <= 4 << 20,
        });
    }
}
pub(super) fn verify(
    path: &Path,
    format: Format,
    headers: bool,
    password: &Secret,
    cancel: &impl Fn() -> bool,
) -> Result<bool, super::staging::Error> {
    let mut smallest = None;
    list(path, Some(password), |entry| {
        if cancel() {
            return Err(-30);
        }
        if !headers {
            consider(&mut smallest, entry);
        }
        Ok(())
    })
    .map_err(verification_error)?;
    // If listing itself required the password, it already proved the password.
    if let Some(Sample {
        size: expected,
        name,
        crc,
        ..
    }) = smallest
    {
        let mut len = 0;
        let mut actual = oriel_archive::Crc32::default();
        read(path, &name, Some(password), |piece| {
            if cancel() {
                return Err(-30);
            }
            len += piece.len() as u64;
            actual.update(piece);
            Ok(())
        })
        .map_err(|code| {
            // ABI 9 also reports -50 on a failed 7z data decode with a wrong password.
            if code == -50 && format == Format::SevenZ {
                super::staging::Error::WrongPassword
            } else {
                verification_error(code)
            }
        })?;
        if len != expected || (crc != 0 && format == Format::SevenZ && actual.finish() != crc) {
            return Err(super::staging::Error::WrongPassword);
        }
        return Ok(true);
    }
    Ok(headers)
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};
    #[test]
    fn library_stays_loaded_for_its_worker_threads() {
        if !library().is_ok_and(|path| path.is_file()) {
            return;
        }
        let first = Engine::get().ok().unwrap();
        // SAFETY: only looks up a module by name.
        assert!(unsafe { GetModuleHandleW(windows::core::w!("otterzip_ffi.dll")) }.is_ok());
        assert!(ptr::eq(first, Engine::get().ok().unwrap()));
    }
    #[test]
    fn verification_sample_prefers_small_first_and_skips_unbounded_reads() {
        let select = |sizes: &[(bool, u64)]| {
            let mut sample = None;
            for &(encrypted, size) in sizes {
                consider(
                    &mut sample,
                    Listed {
                        name: "x",
                        directory: false,
                        encrypted,
                        size,
                        compressed: 0,
                        crc: 0,
                        modified: 0,
                        attributes: 0,
                    },
                );
            }
            sample.map(|s| s.size)
        };
        let limit = crate::archive::staging::DIRECT_LIMIT;
        assert_eq!(select(&[(false, 1), (true, 0), (true, limit + 1)]), None);
        assert_eq!(select(&[(true, limit)]), Some(limit));
        assert_eq!(select(&[(true, 4 << 20), (true, 1)]), Some(4 << 20));
        assert_eq!(select(&[(true, 5 << 20), (true, 100), (true, 1)]), Some(1));
    }
    #[test]
    fn rar_password_errors_only_during_verification() {
        use crate::archive::staging::Error;
        for code in [-21, -22] {
            assert_eq!(verification_error(code), Error::WrongPassword);
        }
        assert_eq!(Error::from(-21), Error::ArchiveCorrupt);
        assert_eq!(Error::from(-22), Error::ArchiveEncrypted);
        assert_eq!(verification_error(-30), Error::Cancelled);
    }
    #[test]
    fn abi_9_layout() {
        macro_rules! layout {($t:ty,$size:expr,$($field:ident:$off:expr),+)=>{{
            assert_eq!(size_of::<$t>(),$size);
            $(assert_eq!(offset_of!($t,$field),$off);)+
        }}}
        layout!(ProgressView,72,bytes:0,total:8,entries:16,total_entries:20,name:24,len:32,phase:40,elapsed:48,entry_bytes:56,entry_total:64);
        layout!(ExtractOptions,80,dest:0,len:8,overwrite:16,flatten:20,permissions:21,timestamps:22,symlinks:23,traversal:24,zone:25,reserved:26,ratio:28,total_ratio:32,output_limit:40,password:48,password_len:56,filter:64,filter_len:72);
        layout!(ExtractReport,32,extracted:0,skipped:4,bytes:8,warnings:16,elapsed:24);
        layout!(EntryView,104,path:0,path_len:8,directory:16,symlink:17,encrypted:18,reserved:19,size:24,compressed:32,compression:40,encryption:44,crc:48,modified:56,accessed:64,created:72,attributes:80,host:84,comment:88,comment_len:96);
    }
}

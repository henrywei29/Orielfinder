//! Blocking archive reads run on provider/search workers. Navigation shares immutable indexes.
mod cng;
pub mod native;
mod passwords;
use crate::remote::Secret;
pub use passwords::{is_unlocked, needs_password, unlock, zip_password, ZipKey};
pub mod staging;
mod unpacked;
use crate::{
    route::{Provider, Registry},
    search::{WalkEntry, CORPUS_CAP},
    CancellationToken, Entry, ErrorKind, FolderListing, FsError, LoadOptions,
};
use oriel_archive::{
    Archive, ArchiveError, ArchiveIndex, CodePageDecoder, NativeEntry, NativeIndexBuilder,
};
use oriel_core::location::{LocationKind, VirtualLocation};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::{self, Read, Seek},
    os::windows::fs::MetadataExt,
    path::Path,
    sync::{Arc, Mutex, Once, OnceLock, Weak},
    time::{Duration, Instant},
};
pub use unpacked::release as release_unpacked;
use windows::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    Globalization::{GetACP, MultiByteToWideChar, MB_ERR_INVALID_CHARS},
    System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Time::{FileTimeToSystemTime, TIME_ZONE_INFORMATION},
    },
};
/// Reject virtual paths, UNC and mapped network drives without probing a selected file.
pub fn local_item(path: &Path) -> bool {
    if super::route::write_gate(path).is_err() {
        return false;
    }
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    if !path.is_absolute() {
        return false;
    }
    let root = [u16::from(letter), 58, 92, 0];
    type IsNetwork =
        unsafe extern "system" fn(windows::core::PCWSTR) -> windows::Win32::Foundation::BOOL;
    static CHECK: OnceLock<Option<IsNetwork>> = OnceLock::new();
    let check = CHECK.get_or_init(|| {
        // SAFETY: Shlwapi is already imported by the GUI. Resolve only on first use.
        unsafe {
            let module = GetModuleHandleW(windows::core::w!("shlwapi.dll")).ok()?;
            let address = GetProcAddress(module, windows::core::s!("PathIsNetworkPathW"))?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                IsNetwork,
            >(address))
        }
    });
    // SAFETY: the local drive-letter root is NUL-terminated. Shell checks the mapping
    // without connecting to the remote resource. Standalone worker/test hosts may lack Shlwapi.
    unsafe {
        let path = windows::core::PCWSTR(root.as_ptr());
        match check {
            Some(check) => !check(path).as_bool(),
            None => windows::Win32::Storage::FileSystem::GetDriveTypeW(path) != 4,
        }
    }
}
pub fn local_archive(path: &Path, dir: bool) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| oriel_archive::is_archive_file_name(n, dir))
        && local_item(path)
}
/// The system ANSI code page (legacy `Encoding.GetEncoding(0)`). Our manifest sets the
/// process `activeCodePage` to UTF-8, so `GetACP()` here always says 65001; the system
/// value (936 on Chinese Windows, 65001 only with the global UTF-8 option) is read once
/// from the NLS key, read-only.
pub fn system_ansi_code_page() -> u32 {
    static PAGE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *PAGE.get_or_init(|| {
        system_page(windows::core::w!("ACP")).unwrap_or_else(|| {
            // SAFETY: reads the process ANSI code page without caller-owned buffers.
            unsafe { GetACP() }
        })
    })
}

fn system_page(name: windows::core::PCWSTR) -> Option<u32> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut buffer = [0u16; 16];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: read-only query into a local buffer whose byte size is passed in.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            windows::core::w!("SYSTEM\\CurrentControlSet\\Control\\Nls\\CodePage"),
            name,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    let len = buffer.iter().position(|&unit| unit == 0)?;
    String::from_utf16(&buffer[..len])
        .ok()?
        .trim()
        .parse()
        .ok()
        .filter(|&page| page != 0)
}

struct WindowsDecoder;
impl CodePageDecoder for WindowsDecoder {
    fn system_ansi_code_page(&self) -> u32 {
        system_ansi_code_page()
    }
    fn decode_code_page(&self, cp: u32, bytes: &[u8]) -> Option<String> {
        decode_zip_code_page(cp, bytes)
    }
}
pub fn decode_zip_code_page(cp: u32, bytes: &[u8]) -> Option<String> {
    let cp = if cp == 0 { system_ansi_code_page() } else { cp };
    let mut out = vec![0; bytes.len()];
    // SAFETY: both slices live for this call and have independent bounds.
    let size = unsafe { MultiByteToWideChar(cp, MB_ERR_INVALID_CHARS, bytes, Some(&mut out)) };
    (size > 0).then(|| String::from_utf16_lossy(&out[..size as usize]))
}

type ToUtc = unsafe extern "system" fn(
    *const TIME_ZONE_INFORMATION,
    *const SYSTEMTIME,
    *mut SYSTEMTIME,
) -> windows::Win32::Foundation::BOOL;
type ToFiletime =
    unsafe extern "system" fn(*const SYSTEMTIME, *mut FILETIME) -> windows::Win32::Foundation::BOOL;
/// These two exports are absent from the M8.1 import table. Resolve from the already-loaded
/// kernel32 on the first ZIP timestamp, so archive support adds no startup imports.
fn time_functions() -> Option<(ToUtc, ToFiletime)> {
    static FNS: OnceLock<Option<(ToUtc, ToFiletime)>> = OnceLock::new();
    *FNS.get_or_init(|| {
        // SAFETY: kernel32 lives for the lifetime of the process. Both names and ABI signatures
        // are those of the corresponding documented Windows time-conversion functions.
        unsafe {
            let module = GetModuleHandleW(windows::core::w!("kernel32.dll")).ok()?;
            let utc = GetProcAddress(module, windows::core::s!("TzSpecificLocalTimeToSystemTime"))?;
            let ticks = GetProcAddress(module, windows::core::s!("SystemTimeToFileTime"))?;
            Some((
                std::mem::transmute::<unsafe extern "system" fn() -> isize, ToUtc>(utc),
                std::mem::transmute::<unsafe extern "system" fn() -> isize, ToFiletime>(ticks),
            ))
        }
    })
}
fn filetime(date: u16, time: u16) -> u64 {
    let local = SYSTEMTIME {
        wYear: 1980 + (date >> 9),
        wMonth: (date >> 5) & 15,
        wDay: date & 31,
        wHour: time >> 11,
        wMinute: (time >> 5) & 63,
        wSecond: (time & 31) * 2,
        ..Default::default()
    };
    local_filetime(&local)
}
fn local_filetime(local: &SYSTEMTIME) -> u64 {
    let mut utc = SYSTEMTIME::default();
    let mut ft = FILETIME::default();
    let Some((to_utc, to_filetime)) = time_functions() else {
        return 0;
    };
    // SAFETY: all inputs/outputs live on the stack; null selects the system timezone.
    unsafe {
        if !to_utc(std::ptr::null(), local, &mut utc).as_bool()
            || !to_filetime(&utc, &mut ft).as_bool()
        {
            return 0;
        }
    }
    u64::from(ft.dwHighDateTime) << 32 | u64::from(ft.dwLowDateTime)
}
/// The engine's milliseconds since 1970. RAR's are local civil time, like ZIP's.
fn native_filetime(ms: i64, local: bool) -> u64 {
    let Some(ticks) = u64::try_from(ms)
        .ok()
        .and_then(|ms| (ms + 11_644_473_600_000).checked_mul(10_000))
    else {
        return 0;
    };
    if !local {
        return ticks;
    }
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut civil = SYSTEMTIME::default();
    // SAFETY: both values live on this stack frame.
    match unsafe { FileTimeToSystemTime(&ft, &mut civil) } {
        Ok(()) => local_filetime(&civil),
        Err(_) => 0,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Zip,
    SevenZ,
    Rar { solid: bool },
}
/// A `.zip` is always read as ZIP. The others go by content, as their own tools do.
fn format(path: &Path, file: &mut File) -> Result<Format, ArchiveError> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        return Ok(Format::Zip);
    }
    let mut head = Vec::with_capacity(64);
    file.rewind()?;
    file.by_ref().take(64).read_to_end(&mut head)?;
    if head.starts_with(b"7z\xbc\xaf\x27\x1c") {
        Ok(Format::SevenZ)
    } else if head.starts_with(b"Rar!\x1a\x07")
        || head.starts_with(b"MZ")
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("rar"))
    {
        Ok(Format::Rar {
            solid: oriel_archive::rar_is_solid(&head),
        })
    } else if head.starts_with(b"PK") {
        Ok(Format::Zip)
    } else {
        Err(ArchiveError::Corrupt)
    }
}
/// Engine codes, with the message already in the log.
struct NativeError(ArchiveError);
impl From<i32> for NativeError {
    fn from(code: i32) -> Self {
        Self(match code {
            -20 => ArchiveError::Unsupported,
            -22 => ArchiveError::Encrypted,
            -23 => ArchiveError::MultiDisk,
            -30 => ArchiveError::Cancelled,
            -11 => ArchiveError::Io(io::ErrorKind::NotFound, Some(2)),
            -12 => ArchiveError::Io(io::ErrorKind::PermissionDenied, Some(5)),
            -13 | -42 => ArchiveError::Io(io::ErrorKind::StorageFull, Some(112)),
            // -10 is also how the engine reports a truncated file.
            _ => ArchiveError::Corrupt,
        })
    }
}
fn native_index(
    path: &Path,
    format: Format,
    password: Option<&Secret>,
    cancel: &impl Fn() -> bool,
) -> Result<ArchiveIndex, ArchiveError> {
    let mut builder = NativeIndexBuilder::new(ENTRY_LIMIT);
    let rar = matches!(format, Format::Rar { .. });
    let mut first_file = true;
    native::list(path, password, |e| {
        if cancel() {
            return Err(NativeError(ArchiveError::Cancelled));
        }
        // Even a solid RAR needs no earlier data to decode its first file.
        let first = first_file;
        first_file &= e.directory;
        builder
            .add(NativeEntry {
                name: e.name,
                directory: e.directory,
                encrypted: e.encrypted,
                // A RAR made on Unix carries a file mode in this field instead.
                attributes: if matches!(e.attributes & 0xf000, 0x4000 | 0x8000 | 0xa000) {
                    0
                } else {
                    e.attributes
                },
                modified: native_filetime(e.modified, rar),
                size: e.size,
                compressed: (!rar && e.compressed != 0).then_some(e.compressed),
                // RAR 5 may keep a BLAKE2 digest in the same field.
                crc: (!rar && e.crc != 0).then_some(e.crc),
                direct: match format {
                    Format::Rar { solid } => !solid || first,
                    // Only a block's first entry has a packed size, and only that one can be
                    // decoded alone. Its CRC is what proves the engine read the right bytes.
                    _ => e.compressed != 0 && e.crc != 0,
                },
            })
            .map_err(NativeError)
    })
    .map_err(|e: NativeError| e.0)?;
    let mut index = builder.finish();
    // With encrypted headers, no entry need advertise encryption.
    index.encrypted |= password.is_some();
    Ok(index)
}
/// Read a whole directory, including encrypted entries.
fn build_index(
    path: &Path,
    file: &mut File,
    page: u32,
    password: Option<&Secret>,
    cancel: impl Fn() -> bool,
) -> Result<ArchiveIndex, ArchiveError> {
    match format(path, file)? {
        Format::Zip => oriel_archive::read_staging_index(
            file,
            page,
            ENTRY_LIMIT,
            &WindowsDecoder,
            cancel,
            filetime,
        ),
        format => native_index(path, format, password, &cancel),
    }
}
/// The preview summary of a 7z or RAR, from the same cached index that browsing uses.
pub fn native_summary(path: &Path, cancel: impl Fn() -> bool) -> Result<Archive, ArchiveError> {
    let mut file = File::open(path)?;
    let key = Key::new(path, &file.metadata()?, code_page());
    let password = passwords::get(&key);
    let (index, _) = load(path, &mut file, &key, password.as_deref(), &cancel)?;
    if index.encrypted && password.is_none() {
        return Err(ArchiveError::Encrypted);
    }
    Ok(index.summary().clone())
}
pub fn extraction_entries(
    reader: &mut (impl io::Read + io::Seek),
    page: u32,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<oriel_archive::ExtractionEntry>, ArchiveError> {
    oriel_archive::extraction_entries(reader, page, ENTRY_LIMIT, &WindowsDecoder, cancelled)
}
const ENTRY_LIMIT: usize = 500_000;
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: String,
    size: u64,
    modified: u64,
    page: u32,
}
impl Key {
    fn new(path: &Path, meta: &std::fs::Metadata, page: u32) -> Self {
        Self {
            path: path.to_string_lossy().to_lowercase(),
            size: meta.file_size(),
            modified: meta.last_write_time(),
            page,
        }
    }
}
#[derive(Default)]
struct ArchiveCache {
    builds: HashMap<Key, Weak<Mutex<()>>>,
    items: VecDeque<(Key, Arc<ArchiveIndex>)>,
    entries: usize,
    page: u32,
    epoch: u64,
}
impl ArchiveCache {
    fn get(&mut self, key: &Key) -> Option<Arc<ArchiveIndex>> {
        let pos = self.items.iter().position(|(k, _)| k == key)?;
        let item = self.items.remove(pos)?;
        let index = item.1.clone();
        self.items.push_back(item);
        Some(index)
    }
    fn insert(&mut self, key: Key, index: Arc<ArchiveIndex>) {
        let weight = index.entry_count;
        if weight > ENTRY_LIMIT {
            return;
        }
        self.items.retain(|(k, v)| {
            if k.path == key.path {
                self.entries -= v.entry_count;
                false
            } else {
                true
            }
        });
        while !self.items.is_empty() && (self.items.len() >= 8 || self.entries + weight > 300_000) {
            if let Some((_, v)) = self.items.pop_front() {
                self.entries -= v.entry_count;
            }
        }
        self.entries += weight;
        self.items.push_back((key, index));
    }
    fn clear(&mut self) {
        self.items.clear();
        self.entries = 0;
        self.epoch = self.epoch.wrapping_add(1);
    }
}
fn cache() -> std::sync::MutexGuard<'static, ArchiveCache> {
    static CACHE: OnceLock<Mutex<ArchiveCache>> = OnceLock::new();
    CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}
pub fn set_code_page(cp: u32) -> u32 {
    let page = oriel_archive::normalize_zip_code_page(cp.into());
    let mut c = cache();
    if c.page != page {
        c.clear();
        c.page = page;
    }
    page
}
pub fn code_page() -> u32 {
    cache().page
}
pub fn invalidate_cache() {
    cache().clear();
}
pub fn cache_stats() -> (usize, usize) {
    let c = cache();
    (c.items.len(), c.entries)
}

#[derive(Default, Copy, Clone, Debug)]
pub struct ListMetrics {
    pub index_time: Option<Duration>,
    pub list_time: Duration,
    pub bytes: u64,
    pub indexed: usize,
    pub entries: usize,
    pub codepage: u32,
    pub from_cache: bool,
}
static LAST: Mutex<Option<ListMetrics>> = Mutex::new(None);
static OBSERVER: OnceLock<fn(ListMetrics)> = OnceLock::new();
pub fn observe_lists(f: fn(ListMetrics)) {
    let _ = OBSERVER.set(f);
}
pub fn last_list_metrics() -> Option<ListMetrics> {
    *LAST.lock().unwrap_or_else(|e| e.into_inner())
}

fn fs_error(kind: ErrorKind) -> FsError {
    FsError { kind, raw_code: 0 }
}
fn from_io(e: io::Error) -> FsError {
    let code = e.raw_os_error().unwrap_or(1) as u32;
    if matches!(code, 32 | 33) {
        FsError {
            kind: ErrorKind::ArchiveLocked,
            raw_code: code,
        }
    } else {
        FsError::from_win32(code, false)
    }
}
fn load(
    path: &Path,
    file: &mut File,
    key: &Key,
    password: Option<&passwords::Cached>,
    cancel: &impl Fn() -> bool,
) -> Result<(Arc<ArchiveIndex>, ListMetrics), ArchiveError> {
    let mut c = cache();
    let mut metrics = ListMetrics {
        codepage: key.page,
        ..Default::default()
    };
    let epoch = c.epoch;
    if let Some(index) = c.get(key).filter(|i| !i.encrypted || password.is_some()) {
        metrics.from_cache = true;
        return Ok((index, metrics));
    }
    // Serialize only readers of this exact version. A slow ZIP on a share cannot stall
    // a different archive, a hot cache hit, or a settings change.
    c.builds.retain(|_, slot| slot.strong_count() != 0);
    let build = c
        .builds
        .get(key)
        .and_then(Weak::upgrade)
        .unwrap_or_else(|| {
            let guard = Arc::new(Mutex::new(()));
            c.builds.insert(key.clone(), Arc::downgrade(&guard));
            guard
        });
    drop(c);
    let _build = loop {
        match build.try_lock() {
            Ok(guard) => break guard,
            Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) if cancel() => {
                return Err(ArchiveError::Cancelled)
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(5))
            }
        }
    };
    if cancel() {
        return Err(ArchiveError::Cancelled);
    }
    if let Some(index) = cache()
        .get(key)
        .filter(|i| !i.encrypted || password.is_some())
    {
        metrics.from_cache = true;
        return Ok((index, metrics));
    }
    let started = Instant::now();
    let index = Arc::new(
        build_index(path, file, key.page, password.map(|p| &p.secret), cancel)
            .map_err(|e| password.map_or(e, |p| p.read_error(e)))?,
    );
    metrics.index_time = Some(started.elapsed());
    metrics.indexed = index.entry_count;
    metrics.bytes = index.directory_bytes;
    let mut c = cache();
    if (!index.encrypted || password.is_some()) && c.epoch == epoch && c.page == key.page {
        c.insert(key.clone(), index.clone());
    }
    Ok((index, metrics))
}

fn folder_error(error: staging::Error) -> FsError {
    use staging::Error::*;
    match error {
        ArchiveEncrypted | WrongPassword => fs_error(ErrorKind::ArchiveEncrypted),
        ArchiveCorrupt => fs_error(ErrorKind::ArchiveCorrupt),
        NotFound => fs_error(ErrorKind::FolderNotFound),
        System(code) => from_io(io::Error::from_raw_os_error(code)),
        Folder(kind) => fs_error(kind),
        Io | Cancelled => fs_error(ErrorKind::LoadFailed),
    }
}
pub struct ArchiveProvider;
impl Provider for ArchiveProvider {
    fn list(
        &self,
        l: &VirtualLocation,
        opts: LoadOptions,
        cancel: &CancellationToken,
        _generation: u64,
    ) -> Result<Option<FolderListing>, FsError> {
        let started = Instant::now();
        let mut sources = staging::Sources::new(None);
        let (source, inner) = match sources.resolve(
            Path::new(l.uri_prefix()),
            l.inner(),
            staging::Target::Folder,
            &|| cancel.is_cancelled(),
        ) {
            Ok(result) => result,
            Err(staging::Error::Cancelled) => return Ok(None),
            Err(e) => return Err(folder_error(e)),
        };
        let index = &source.index;
        let mut m = source.metrics;
        let id = index
            .folder(inner)
            .ok_or_else(|| fs_error(ErrorKind::FolderNotFound))?;
        let mut entries = Vec::new();
        for &i in index.children(id) {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            let n = index.node(i);
            if !crate::should_hide(n.attributes, opts.show_hidden) {
                entries.push(Entry::new(
                    n.name.encode_utf16().collect(),
                    n.attributes,
                    n.size,
                    n.modified,
                )?);
            }
        }
        m.entries = entries.len();
        m.list_time = started.elapsed();
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(m);
        if let Some(f) = OBSERVER.get() {
            f(m);
        }
        Ok(Some(FolderListing {
            entries,
            directory_mtime: index.node(id).modified,
            timings: crate::Timings {
                enumerate: m.list_time,
                total: m.list_time,
                ..Default::default()
            },
        }))
    }
}
pub fn ensure_registered() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        Registry::shared().register(LocationKind::Archive, Arc::new(ArchiveProvider))
    });
}

pub fn list_subtree_for_search(
    archive_file: &Path,
    inner_prefix: &str,
    show_hidden: bool,
    cancel: &CancellationToken,
) -> Result<Vec<WalkEntry>, FsError> {
    search_scope(archive_file, inner_prefix, false, show_hidden, cancel).map(|(_, rows)| rows)
}

/// Return the virtual prefix used to construct result paths, even for an archive-root search.
pub fn search_scope<'a>(
    archive_file: &Path,
    inner_prefix: &'a str,
    from_root: bool,
    show_hidden: bool,
    cancel: &CancellationToken,
) -> Result<(&'a str, Vec<WalkEntry>), FsError> {
    let mut sources = staging::Sources::new(None);
    let (source, inner) =
        match sources.resolve(archive_file, inner_prefix, staging::Target::Folder, &|| {
            cancel.is_cancelled()
        }) {
            Ok(result) => result,
            Err(staging::Error::Cancelled) => return Ok((inner_prefix, vec![])),
            Err(e) => return Err(folder_error(e)),
        };
    let index = &source.index;
    let prefix = if from_root {
        inner_prefix
            .strip_suffix(inner)
            .unwrap_or(inner_prefix)
            .trim_end_matches('/')
    } else {
        inner_prefix
    };
    let root = index
        .folder(if from_root { "" } else { inner })
        .ok_or_else(|| fs_error(ErrorKind::FolderNotFound))?;
    let mut todo = vec![(root, None)];
    let mut result = vec![];
    while let Some((dir, parent)) = todo.pop() {
        for &child in index.children(dir) {
            if cancel.is_cancelled() {
                return Ok((prefix, vec![]));
            }
            let n = index.node(child);
            if crate::should_hide(n.attributes, show_hidden) {
                continue;
            }
            let id = result.len();
            result.push(WalkEntry {
                id,
                parent,
                name: oriel_search::PreparedName::new(&n.name),
                attributes: n.attributes,
                size: n.size,
                modified_ticks: n.modified,
                modified: crate::search::local_time(FILETIME {
                    dwLowDateTime: n.modified as u32,
                    dwHighDateTime: (n.modified >> 32) as u32,
                }),
            });
            if result.len() > CORPUS_CAP {
                return Ok((prefix, result));
            }
            if n.is_dir() {
                todo.push((child, Some(id)));
            }
        }
    }
    Ok((prefix, result))
}

// Key includes the process-wide ZIP code page. Hold one guard per test, never
// reacquire it in helpers while a writer may be waiting.
#[cfg(test)]
static CODE_PAGE_LOCK: std::sync::RwLock<()> = std::sync::RwLock::new(());

#[cfg(test)]
fn stable_code_page() -> std::sync::RwLockReadGuard<'static, ()> {
    CODE_PAGE_LOCK.read().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests;

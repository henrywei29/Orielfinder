//! Blocking ZIP reads run on provider/search workers. Navigation shares immutable indexes.
pub mod native;
pub mod staging;
use crate::{
    route::{Provider, Registry},
    search::{WalkEntry, CORPUS_CAP},
    CancellationToken, Entry, ErrorKind, FolderListing, FsError, LoadOptions,
};
use oriel_archive::{ArchiveError, ArchiveIndex, CodePageDecoder};
use oriel_core::location::{LocationKind, VirtualLocation};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io,
    os::windows::fs::MetadataExt,
    path::Path,
    sync::{Arc, Mutex, Once, OnceLock, Weak},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    Globalization::{GetACP, MultiByteToWideChar, MB_ERR_INVALID_CHARS},
    System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Time::TIME_ZONE_INFORMATION,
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
        system_page().unwrap_or_else(|| {
            // SAFETY: reads the process ANSI code page without caller-owned buffers.
            unsafe { GetACP() }
        })
    })
}

fn system_page() -> Option<u32> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut buffer = [0u16; 16];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: read-only query into a local buffer whose byte size is passed in.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            windows::core::w!("SYSTEM\\CurrentControlSet\\Control\\Nls\\CodePage"),
            windows::core::w!("ACP"),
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
    let mut utc = SYSTEMTIME::default();
    let mut ft = FILETIME::default();
    let Some((to_utc, to_filetime)) = time_functions() else {
        return 0;
    };
    // SAFETY: all inputs/outputs live on the stack; null selects the system timezone.
    unsafe {
        if !to_utc(std::ptr::null(), &local, &mut utc).as_bool()
            || !to_filetime(&utc, &mut ft).as_bool()
        {
            return 0;
        }
    }
    u64::from(ft.dwHighDateTime) << 32 | u64::from(ft.dwLowDateTime)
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
    cancel: &CancellationToken,
) -> Result<Option<(Arc<ArchiveIndex>, ListMetrics)>, FsError> {
    let mut file = File::open(path).map_err(from_io)?;
    let meta = file.metadata().map_err(from_io)?;
    let mut c = cache();
    let key = Key {
        path: path.to_string_lossy().to_lowercase(),
        size: meta.file_size(),
        modified: meta.last_write_time(),
        page: c.page,
    };
    let mut metrics = ListMetrics {
        codepage: c.page,
        ..Default::default()
    };
    let epoch = c.epoch;
    if let Some(index) = c.get(&key) {
        metrics.from_cache = true;
        return Ok(Some((index, metrics)));
    }
    // Serialize only readers of this exact version. A slow ZIP on a share cannot stall
    // a different archive, a hot cache hit, or a settings change.
    c.builds.retain(|_, slot| slot.strong_count() != 0);
    let build = c
        .builds
        .get(&key)
        .and_then(Weak::upgrade)
        .unwrap_or_else(|| {
            let guard = Arc::new(Mutex::new(()));
            c.builds.insert(key.clone(), Arc::downgrade(&guard));
            guard
        });
    drop(c);
    let _build = build.lock().unwrap_or_else(|e| e.into_inner());
    if cancel.is_cancelled() {
        return Ok(None);
    }
    if let Some(index) = cache().get(&key) {
        metrics.from_cache = true;
        return Ok(Some((index, metrics)));
    }
    let started = Instant::now();
    let index = match oriel_archive::read_index(
        &mut file,
        key.page,
        ENTRY_LIMIT,
        &WindowsDecoder,
        || cancel.is_cancelled(),
        filetime,
    ) {
        Ok(v) => Arc::new(v),
        Err(ArchiveError::Cancelled) => return Ok(None),
        Err(e) => {
            return Err(match e {
                ArchiveError::Io(_, Some(code)) => from_io(io::Error::from_raw_os_error(code)),
                ArchiveError::Io(..) => fs_error(ErrorKind::LoadFailed),
                ArchiveError::Encrypted => fs_error(ErrorKind::ArchiveEncrypted),
                ArchiveError::EntryLimit | ArchiveError::DirectoryTooLarge => {
                    fs_error(ErrorKind::ArchiveTooLarge)
                }
                _ => fs_error(ErrorKind::ArchiveCorrupt),
            })
        }
    };
    metrics.index_time = Some(started.elapsed());
    metrics.indexed = index.entry_count;
    metrics.bytes = index.directory_bytes;
    let mut c = cache();
    if c.epoch == epoch {
        c.insert(key, index.clone());
    }
    Ok(Some((index, metrics)))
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
        let Some((index, mut m)) = load(Path::new(l.uri_prefix()), cancel)? else {
            return Ok(None);
        };
        let id = index
            .folder(l.inner())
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
    let Some((index, _)) = load(archive_file, cancel)? else {
        return Ok(vec![]);
    };
    let root = index
        .folder(inner_prefix)
        .ok_or_else(|| fs_error(ErrorKind::FolderNotFound))?;
    let mut todo = vec![(root, None)];
    let mut result = vec![];
    while let Some((dir, parent)) = todo.pop() {
        for &child in index.children(dir) {
            if cancel.is_cancelled() {
                return Ok(vec![]);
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
                return Ok(result);
            }
            if n.is_dir() {
                todo.push((child, Some(id)));
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests;

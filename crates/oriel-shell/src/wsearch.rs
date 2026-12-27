//! Lazy SystemIndex queries. All provider interfaces live on one MTA thread.
use std::{
    fs::{self, File},
    io::Read,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, OnceLock,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{w, Interface, GUID, HRESULT, HSTRING},
    Win32::System::{Com::*, Search::*},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentBackend {
    WindowsSearch,
    ContentFallback,
}
pub struct ContentHit {
    pub path: PathBuf,
    pub size: u64,
    pub modified_ticks: u64,
    pub attributes: u32,
}
pub struct ContentSearchResult {
    pub hits: Vec<ContentHit>,
    pub backend: ContentBackend,
    pub reason: Option<FallbackReason>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FallbackReason {
    NotInScope,
    NoCatalogRows,
    Timeout,
    ComError(HRESULT),
    Cancelled,
    WorkerBusy,
    WorkerUnavailable,
}
impl From<windows::core::Error> for FallbackReason {
    fn from(error: windows::core::Error) -> Self {
        Self::ComError(error.code())
    }
}
impl std::fmt::Display for FallbackReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotInScope => "not_in_scope",
            Self::NoCatalogRows => "no_catalog_rows",
            Self::Timeout => "timeout",
            Self::ComError(code) => return write!(f, "com_error:0x{:08X}", code.0),
            Self::Cancelled => "cancelled",
            Self::WorkerBusy => "worker_busy",
            Self::WorkerUnavailable => "worker_unavailable",
        })
    }
}
const FILE_LIMIT: usize = 4 * 1024 * 1024;
fn plain_path(root: &Path) -> PathBuf {
    let p = root.to_string_lossy().replace('/', "\\");
    if let Some(unc) = p.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}").into()
    } else {
        p.strip_prefix(r"\\?\").unwrap_or(&p).into()
    }
}
fn scope(root: &Path) -> String {
    format!(
        "file:{}",
        plain_path(root).to_string_lossy().replace('\\', "/")
    )
}
fn item_path(url: &str) -> Option<PathBuf> {
    if !url.get(..5)?.eq_ignore_ascii_case("file:") {
        return None;
    }
    let path = &url[5..];
    let path = path.strip_prefix("///").unwrap_or(path);
    // SystemIndex can return literal Unicode and spaces alongside UTF-8 escapes.
    let mut bytes = Vec::with_capacity(path.len());
    let mut parts = path.split('%');
    bytes.extend_from_slice(parts.next()?.as_bytes());
    for part in parts {
        if let Some(hex) = part
            .get(..2)
            .filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            bytes.extend_from_slice(&part.as_bytes()[2..]);
        } else {
            bytes.push(b'%');
            bytes.extend_from_slice(part.as_bytes());
        }
    }
    oriel_core::tags::normalize_path(std::str::from_utf8(&bytes).ok()?)
}
fn relative_hit<'a>(root: &Path, path: &'a Path) -> Option<&'a Path> {
    let mut parts = path.components();
    for expected in root.components() {
        let actual = parts.next()?.as_os_str();
        let expected = expected.as_os_str();
        if !actual.eq_ignore_ascii_case(expected)
            && actual.to_str()?.to_lowercase() != expected.to_str()?.to_lowercase()
        {
            return None;
        }
    }
    Some(parts.as_path())
}
fn sql(root: &Path, term: &str) -> String {
    let scope = scope(root).replace('\'', "''");
    let phrase = term.replace('"', "\"\"").replace('\'', "''");
    format!("SELECT System.ItemUrl FROM SystemIndex WHERE SCOPE='{scope}' AND CONTAINS(System.Search.Contents, '\"{phrase}\"')")
}
type Cancel = Arc<dyn Fn() -> bool + Send + Sync>;
type ProviderResult = Result<Vec<ContentHit>, FallbackReason>;
struct Request {
    root: PathBuf,
    term: String,
    hidden: bool,
    cap: usize,
    require_full_scope: bool,
    cancel: Cancel,
    reply: mpsc::Sender<ProviderResult>,
}
static STOP: AtomicBool = AtomicBool::new(false);
static WORKER: OnceLock<Option<mpsc::SyncSender<Option<Request>>>> = OnceLock::new();
pub fn shutdown() {
    STOP.store(true, Ordering::Release);
    if let Some(Some(tx)) = WORKER.get() {
        let _ = tx.try_send(None);
    }
}
fn submit(request: Request) -> Result<(), FallbackReason> {
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Option<Request>>(1);
        std::thread::Builder::new()
            .name("windows-content-search".into())
            .spawn(move || {
                // SAFETY: this new dedicated worker owns its COM apartment through teardown.
                let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                while !STOP.load(Ordering::Acquire) {
                    let Ok(Some(q)) = rx.recv() else { break };
                    if STOP.load(Ordering::Acquire) {
                        break;
                    }
                    let result = if (q.cancel)() {
                        Err(FallbackReason::Cancelled)
                    } else if init.is_err() {
                        Err(FallbackReason::ComError(init))
                    } else {
                        provider(&q)
                    };
                    let _ = q.reply.send(result);
                }
                if init.is_ok() {
                    // SAFETY: balances successful initialization after all provider interfaces dropped.
                    unsafe {
                        CoUninitialize();
                    }
                }
            })
            .ok()?;
        Some(tx)
    });
    worker
        .as_ref()
        .ok_or(FallbackReason::WorkerUnavailable)?
        .try_send(Some(request))
        .map_err(|error| match error {
            mpsc::TrySendError::Full(_) => FallbackReason::WorkerBusy,
            mpsc::TrySendError::Disconnected(_) => FallbackReason::WorkerUnavailable,
        })
}
/// Called by the search owner; timeout also bounds a stalled provider activation or Execute.
pub fn search(
    root: &Path,
    term: &str,
    hidden: bool,
    cap: usize,
    cancel: Cancel,
) -> ContentSearchResult {
    match query_windows_search(root, term, hidden, cap, true, cancel.clone()) {
        Ok(hits) => ContentSearchResult {
            hits,
            backend: ContentBackend::WindowsSearch,
            reason: None,
        },
        Err(reason) => {
            let stopped = move || STOP.load(Ordering::Acquire) || cancel();
            ContentSearchResult {
                hits: fallback(root, term, hidden, cap, &stopped),
                backend: ContentBackend::ContentFallback,
                reason: Some(reason),
            }
        }
    }
}

/// Queries Windows Search only and never falls back to reading files on disk.
/// Partial crawl coverage (such as `C:\Users` inside `C:\`) still returns its indexed hits.
pub fn search_indexed_only(
    root: &Path,
    term: &str,
    hidden: bool,
    cap: usize,
    cancel: Cancel,
) -> ContentSearchResult {
    match query_windows_search(root, term, hidden, cap, false, cancel) {
        Ok(hits) => ContentSearchResult {
            hits,
            backend: ContentBackend::WindowsSearch,
            reason: None,
        },
        Err(reason) => ContentSearchResult {
            hits: Vec::new(),
            backend: ContentBackend::WindowsSearch,
            reason: Some(reason),
        },
    }
}

fn query_windows_search(
    root: &Path,
    term: &str,
    hidden: bool,
    cap: usize,
    require_full_scope: bool,
    cancel: Cancel,
) -> ProviderResult {
    let deadline = Instant::now() + Duration::from_secs(3);
    let (reply, rx) = mpsc::channel();
    let cancel: Cancel = Arc::new(move || STOP.load(Ordering::Acquire) || cancel());
    let stopped = cancel.clone();
    let expired: Cancel = Arc::new(move || stopped() || Instant::now() >= deadline);
    if cancel() {
        return Err(FallbackReason::Cancelled);
    }
    submit(Request {
        root: root.into(),
        term: term.into(),
        hidden,
        cap,
        require_full_scope,
        cancel: expired,
        reply,
    })
    .and_then(|()| loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let reply = rx.recv_timeout(remaining.min(Duration::from_millis(15)));
        if cancel() {
            break Err(FallbackReason::Cancelled);
        }
        if Instant::now() >= deadline {
            break Err(FallbackReason::Timeout);
        }
        match reply {
            Ok(result) => break result,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break Err(FallbackReason::WorkerUnavailable)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => (),
        }
    })
}
fn fallback_allowed(path: &Path, attributes: u32, hidden: bool) -> bool {
    (hidden || attributes & 2 == 0)
        && oriel_core::cloud::local_path(attributes, || crate::fileops::wide_path(path).ok())
}

// Catalog hits need only metadata. Unlike the fallback, they can include offline files.
fn catalog_allowed(attributes: u32, hidden: bool, tag: Option<u32>) -> bool {
    (hidden || attributes & 2 == 0)
        && (attributes & 0x400 == 0 || tag.is_some_and(oriel_core::cloud::is_cloud_tag))
}

fn catalog_path_allowed(path: &Path, hidden: bool) -> bool {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return false;
    };
    let attributes = metadata.file_attributes();
    if attributes & 0x400 == 0 {
        return catalog_allowed(attributes, hidden, None);
    }
    crate::fileops::wide_path(path)
        .ok()
        .and_then(|wide| oriel_core::cloud::reparse_data(&wide))
        .is_some_and(|(attributes, tag)| catalog_allowed(attributes, hidden, Some(tag)))
}
fn hit(path: PathBuf, m: &fs::Metadata) -> ContentHit {
    ContentHit {
        path,
        size: m.file_size(),
        modified_ticks: m.last_write_time(),
        attributes: m.file_attributes(),
    }
}
fn provider(q: &Request) -> ProviderResult {
    let failure = || windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL);
    let mut hits = Vec::new();
    let root = plain_path(&q.root);
    // The accessor offsets describe Row. GetNextRows uses a caller-owned HROW slot.
    // SAFETY: all COM objects, strings, and row buffers live through their calls on this worker's MTA.
    unsafe {
        let manager: ISearchManager = CoCreateInstance(&CSearchManager, None, CLSCTX_ALL)?;
        if q.require_full_scope {
            let crawl = manager
                .GetCatalog(w!("SystemIndex"))?
                .GetCrawlScopeManager()?;
            if !crawl
                .IncludedInCrawlScope(&HSTRING::from(scope(&q.root)))?
                .as_bool()
            {
                return Err(FallbackReason::NotInScope);
            }
        }
        let mut source = None;
        let init: IDataInitialize = CoCreateInstance(&MSDAINITIALIZE, None, CLSCTX_INPROC_SERVER)?;
        init.GetDataSource(
            None,
            CLSCTX_INPROC_SERVER.0,
            w!("Provider=Search.CollatorDSO;Extended Properties=\"Application=Windows\""),
            &windows::core::IUnknown::IID,
            &mut source,
        )?;
        let db: IDBInitialize = source.ok_or_else(failure)?.cast()?;
        db.Initialize()?;
        let session: IDBCreateCommand = db
            .cast::<IDBCreateSession>()?
            .CreateSession(None, &IDBCreateCommand::IID)?
            .cast()?;
        let execute = |statement: String| -> windows::core::Result<IRowset> {
            let command: ICommandText = session.CreateCommand(None, &ICommandText::IID)?.cast()?;
            command.SetCommandText(
                &GUID::from_u128(0xc8b521fb_5cf3_11ce_ade5_00aa0044773d),
                &HSTRING::from(statement),
            )?;
            let mut result = None;
            command.Execute(None, &IRowset::IID, None, None, Some(&mut result))?;
            result.ok_or_else(failure)?.cast()
        };
        let rows = execute(sql(&q.root, &q.term))?;
        let acc: IAccessor = rows.cast()?;
        #[repr(C)]
        struct Row {
            status: u32,
            path: [u16; 32768],
        }
        let mut row = Box::new(Row {
            status: 0,
            path: [0; 32768],
        });
        let binding = DBBINDING {
            iOrdinal: 1,
            obValue: std::mem::offset_of!(Row, path),
            obStatus: 0,
            dwPart: (DBPART_VALUE.0 | DBPART_STATUS.0) as u32,
            cbMaxLen: size_of_val(&row.path),
            wType: DBTYPE_WSTR.0 as u16,
            ..Default::default()
        };
        let mut accessor = HACCESSOR::default();
        acc.CreateAccessor(
            DBACCESSOR_ROWDATA.0 as u32,
            1,
            &binding,
            size_of::<Row>(),
            &mut accessor,
            None,
        )?;
        while hits.len() < q.cap && !(q.cancel)() {
            if !read_next(&rows, |handle| {
                rows.GetData(handle, accessor, std::ptr::from_mut(&mut *row).cast())
            })? {
                break;
            }
            if row.status != 0 {
                continue;
            }
            let len = row.path.iter().position(|c| *c == 0).ok_or_else(failure)?;
            let Some(path) = item_path(&String::from_utf16_lossy(&row.path[..len])) else {
                continue;
            };
            let Some(relative) = relative_hit(&root, &path) else {
                continue;
            };
            let p = q.root.join(relative);
            if !p
                .ancestors()
                .take_while(|a| *a != q.root)
                .all(|a| catalog_path_allowed(a, q.hidden))
            {
                continue;
            }
            if let Ok(m) = fs::symlink_metadata(&p) {
                if m.is_file() {
                    hits.push(hit(p, &m));
                }
            }
        }
        acc.ReleaseAccessor(accessor, None)?;
        // Crawl rules describe eligibility. A newly included scope can still have
        // no catalog rows. Distinguish that case from a covered, genuine no-match.
        if q.require_full_scope && hits.is_empty() && !(q.cancel)() {
            drop(acc);
            drop(rows);
            let scope = scope(&q.root).replace('\'', "''");
            let coverage = execute(format!(
                "SELECT TOP 1 System.ItemUrl FROM SystemIndex WHERE SCOPE='{scope}'"
            ))?;
            if !read_next(&coverage, |_| Ok(()))? {
                return Err(FallbackReason::NoCatalogRows);
            }
        }
    }
    Ok(hits)
}

fn read_next(
    rows: &IRowset,
    read: impl FnOnce(usize) -> windows::core::Result<()>,
) -> windows::core::Result<bool> {
    let mut count = 0;
    let mut handle = 0usize;
    let mut ptr = &mut handle as *mut usize;
    // SAFETY: request exactly one HROW into a live caller-owned slot and release it even when reading fails.
    unsafe {
        (rows.vtable().GetNextRows)(rows.as_raw(), 0, 0, 1, &mut count, &mut ptr).ok()?;
        if count == 0 {
            return Ok(false);
        }
        let data = read(handle);
        rows.ReleaseRows(
            1,
            &handle,
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )?;
        data.map(|_| true)
    }
}

fn fallback(
    root: &Path,
    term: &str,
    hidden: bool,
    cap: usize,
    cancel: &dyn Fn() -> bool,
) -> Vec<ContentHit> {
    let end = Instant::now() + Duration::from_secs(30);
    let stopped = || cancel() || Instant::now() >= end;
    let mut hits = Vec::new();
    let mut dirs = vec![root.to_owned()];
    let mut visited = 0;
    let needle = term.to_lowercase();
    while let Some(dir) = dirs.pop() {
        if stopped() || hits.len() >= cap {
            break;
        }
        if !fs::symlink_metadata(&dir)
            .is_ok_and(|m| fallback_allowed(&dir, m.file_attributes(), true))
        {
            continue;
        }
        let Ok(list) = fs::read_dir(dir) else {
            continue;
        };
        for entry in list.flatten() {
            if stopped() || hits.len() >= cap || visited >= 1_000_000 {
                return hits;
            }
            visited += 1;
            let Ok(m) = entry.metadata() else { continue };
            let p = entry.path();
            if !fallback_allowed(&p, m.file_attributes(), hidden) {
                continue;
            }
            if m.is_dir() {
                dirs.push(p)
            } else if m.is_file() && contains(&p, &needle, &stopped) {
                hits.push(hit(p, &m));
            }
        }
    }
    hits
}
fn contains(p: &Path, needle: &str, cancel: &dyn Fn() -> bool) -> bool {
    let Ok(mut file) = File::open(p) else {
        return false;
    };
    let mut chunk = [0u8; 16384];
    let mut carry = Vec::new();
    let mut tail = String::new();
    let mut total = 0;
    while total < FILE_LIMIT && !cancel() {
        let length = chunk.len().min(FILE_LIMIT - total);
        let Ok(n) = file.read(&mut chunk[..length]) else {
            return false;
        };
        if n == 0 {
            return false;
        }
        total += n;
        if chunk[..n].contains(&0) {
            return false;
        }
        carry.extend_from_slice(&chunk[..n]);
        let valid = match std::str::from_utf8(&carry) {
            Ok(s) => s.len(),
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => return false,
        };
        tail.push_str(
            &std::str::from_utf8(&carry[..valid])
                .expect("validated prefix")
                .to_lowercase(),
        );
        if tail.contains(needle) {
            return true;
        }
        let mut keep = tail.len().saturating_sub(needle.len());
        while !tail.is_char_boundary(keep) {
            keep -= 1;
        }
        tail.drain(..keep);
        carry.drain(..valid);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_accepts_cloud_ancestors_and_offline_hits_without_allowing_links() {
        for tag in [0x9000_301a, 0x9000_701a] {
            assert!(catalog_allowed(0x431, false, Some(tag)));
            assert!(catalog_allowed(0x1431, false, Some(tag)));
            assert!(catalog_allowed(0x0040_0420, false, Some(tag)));
            assert!(!catalog_allowed(0x433, false, Some(tag)));
            assert!(catalog_allowed(0x433, true, Some(tag)));
        }
        for tag in [None, Some(0xa000_0003), Some(0xa000_000c), Some(0x1234)] {
            assert!(!catalog_allowed(0x410, true, tag));
        }
        assert!(catalog_allowed(0x1020, false, None));
        assert!(!catalog_allowed(0x22, false, None));
    }

    #[test]
    fn fallback_skips_recall_even_without_a_reparse_point() {
        let path = Path::new("unused");
        for recall in [0x1000, 0x40000, 0x400000] {
            for attributes in [recall, recall | 0x10] {
                assert!(!fallback_allowed(path, attributes, true), "{attributes:#x}");
            }
        }
        assert!(fallback_allowed(path, 0x100020, false));
        assert!(!fallback_allowed(path, 0x22, false));
        assert!(fallback_allowed(path, 0x22, true));
    }

    #[test]
    fn fallback_skips_offline_files_and_whole_offline_directories() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_OFFLINE};
        let temp = oriel_core::test_root::TestDir::new("m79-it", "offline");
        let root = temp.path();
        let dir = root.join("offline");
        let file = root.join("offline.txt");
        fs::create_dir(&dir).unwrap();
        for path in [&file, &dir.join("nested.txt"), &root.join("local.txt")] {
            fs::write(path, b"needle").unwrap();
        }
        for path in [&file, &dir] {
            // SAFETY: only the two local fixtures are marked, no cloud provider is involved.
            unsafe { SetFileAttributesW(&HSTRING::from(path.as_os_str()), FILE_ATTRIBUTE_OFFLINE) }
                .unwrap();
            assert!(catalog_path_allowed(path, false));
        }
        let hits = fallback(root, "needle", true, 10, &|| false);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, root.join("local.txt"));
        assert!(fallback(&dir, "needle", true, 10, &|| false).is_empty());
    }

    #[test]
    fn normalized_scope_and_literal_sql() {
        let s = sql(Path::new(r"D:\Bob's files"), r#"a "quote" and it's"#);
        assert!(s.starts_with("SELECT System.ItemUrl "));
        assert!(s.contains("SCOPE='file:D:/Bob''s files'"));
        assert!(s.contains(r#"'"a ""quote"" and it''s"'"#));
    }
    #[test]
    fn item_urls_decode_to_filesystem_paths() {
        for (url, expected) in [
            (
                "file:C:/Downloads/中文/Bob''s + notes.txt",
                r"C:\Downloads\中文\Bob''s + notes.txt",
            ),
            (
                "file:///C:/%E4%B8%AD%E6%96%87/Bob%27%27s%20%2520.txt",
                r"C:\中文\Bob''s %20.txt",
            ),
            (
                "file://server/share/%E4%B8%AD/report%201.txt",
                r"\\server\share\中\report 1.txt",
            ),
        ] {
            assert_eq!(item_path(url).as_deref(), Some(Path::new(expected)));
        }
        for url in [
            "https://server/share/file",
            "file:relative",
            "file:///C:/bad%00name",
        ] {
            assert!(item_path(url).is_none());
        }
    }
    #[test]
    fn maps_only_descendants_and_preserves_the_requested_root() {
        for (root, url) in [
            (
                r"C:\Users\中文\Bob''s Files",
                "file:C:/USERS/中文/bob''s%20files/Child.txt",
            ),
            (
                r"\\?\C:\Users\中文\Bob''s Files",
                "file:///c:/users/中文/BOB''S FILES/Child.txt",
            ),
            (
                r"\\?\UNC\Server\Share\资料",
                "file://server/SHARE/资料/Child.txt",
            ),
            (r"C:\", "file:C:/Child.txt"),
        ] {
            let root = Path::new(root);
            let path = item_path(url).unwrap();
            assert_eq!(
                relative_hit(&plain_path(root), &path).map(|p| root.join(p)),
                Some(root.join("Child.txt"))
            );
        }
        let root = plain_path(Path::new(r"C:\Users\下载"));
        for url in [
            "file:C:/Users/下载-old/no",
            "file:C:/Users/下载/../outside",
            "file:D:/Users/下载/no",
        ] {
            assert!(item_path(url)
                .and_then(|p| relative_hit(&root, &p).map(Path::to_owned))
                .is_none());
        }
    }
    #[test]
    fn utf8_boundaries_binary_file_limit_and_cancellation() {
        let p_guard = oriel_core::test_root::TestDir::new("m79-it", "content");
        let p = p_guard.path().to_owned();
        let mut b = vec![b'x'; 16383];
        b.extend("预算 Report".as_bytes());
        fs::write(p.join("text.txt"), b).unwrap();
        fs::write(p.join("binary"), b"\0report").unwrap();
        let mut b = vec![b'x'; FILE_LIMIT];
        b.extend("预算 report".as_bytes());
        fs::write(p.join("late.txt"), b).unwrap();
        let hits = fallback(&p, "预算 REPORT", false, 5, &|| false);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, p.join("text.txt"));
        assert_eq!(fallback(&p, "report", false, 0, &|| false).len(), 0);
        assert!(fallback(&p, "report", false, 5, &|| true).is_empty());
        let cancelled = search(&p, "report", false, 5, Arc::new(|| true));
        assert!(cancelled.hits.is_empty());
        assert_eq!(cancelled.reason, Some(FallbackReason::Cancelled));
        let indexed_only = search_indexed_only(&p, "预算 REPORT", false, 5, Arc::new(|| true));
        assert!(indexed_only.hits.is_empty());
        assert_eq!(indexed_only.backend, ContentBackend::WindowsSearch);
        assert_eq!(indexed_only.reason, Some(FallbackReason::Cancelled));
    }
}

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
    core::{w, Interface, GUID, HSTRING},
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
}
const FILE_LIMIT: usize = 4 * 1024 * 1024;
fn scope(root: &Path) -> String {
    let p = root.to_string_lossy().replace('\\', "/");
    let plain = p.strip_prefix("//?/").unwrap_or(&p);
    if let Some(unc) = plain.strip_prefix("UNC/") {
        format!("file://{unc}")
    } else {
        format!("file:{plain}")
    }
}
fn sql(root: &Path, term: &str) -> String {
    let scope = scope(root).replace('\'', "''");
    let phrase = term.replace('"', "\"\"").replace('\'', "''");
    format!("SELECT System.ItemPathDisplay, System.Size, System.DateModified, System.FileAttributes FROM SystemIndex WHERE SCOPE='{scope}' AND CONTAINS(System.Search.Contents, '\"{phrase}\"')")
}
type Cancel = Arc<dyn Fn() -> bool + Send + Sync>;
struct Request {
    root: PathBuf,
    term: String,
    hidden: bool,
    cap: usize,
    cancel: Cancel,
    reply: mpsc::Sender<Option<Vec<ContentHit>>>,
}
static STOP: AtomicBool = AtomicBool::new(false);
static WORKER: OnceLock<Option<mpsc::SyncSender<Option<Request>>>> = OnceLock::new();
pub fn shutdown() {
    STOP.store(true, Ordering::Release);
    if let Some(Some(tx)) = WORKER.get() {
        let _ = tx.try_send(None);
    }
}
fn submit(request: Request) -> bool {
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Option<Request>>(1);
        std::thread::Builder::new()
            .name("windows-content-search".into())
            .spawn(move || {
                // SAFETY: this new dedicated worker owns its COM apartment through teardown.
                let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
                while !STOP.load(Ordering::Acquire) {
                    let Ok(Some(q)) = rx.recv() else { break };
                    if STOP.load(Ordering::Acquire) {
                        break;
                    }
                    let result = if init && !(q.cancel)() {
                        provider(&q, &STOP).ok()
                    } else {
                        None
                    };
                    let _ = q.reply.send(result);
                }
                if init {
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
        .is_some_and(|tx| tx.try_send(Some(request)).is_ok())
}
/// Called by the search owner; timeout also bounds a stalled provider activation or Execute.
pub fn search(
    root: &Path,
    term: &str,
    hidden: bool,
    cap: usize,
    cancel: Cancel,
) -> ContentSearchResult {
    let deadline = Instant::now() + Duration::from_secs(3);
    let (reply, rx) = mpsc::channel();
    let cancel: Cancel = Arc::new(move || STOP.load(Ordering::Acquire) || cancel());
    let stopped = cancel.clone();
    let expired: Cancel = Arc::new(move || stopped() || Instant::now() >= deadline);
    if !cancel()
        && submit(Request {
            root: root.into(),
            term: term.into(),
            hidden,
            cap,
            cancel: expired,
            reply,
        })
    {
        while !cancel() && Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(15)) {
                Ok(Some(hits)) => {
                    return ContentSearchResult {
                        hits,
                        backend: ContentBackend::WindowsSearch,
                    }
                }
                Ok(None) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
    let hits = fallback(root, term, hidden, cap, &*cancel);
    ContentSearchResult {
        hits,
        backend: ContentBackend::ContentFallback,
    }
}
fn allowed(attributes: u32, hidden: bool) -> bool {
    attributes & 0x400 == 0 && (hidden || attributes & 2 == 0)
}
fn hit(path: PathBuf, m: &fs::Metadata) -> ContentHit {
    ContentHit {
        path,
        size: m.file_size(),
        modified_ticks: m.last_write_time(),
        attributes: m.file_attributes(),
    }
}
fn provider(q: &Request, stop: &AtomicBool) -> windows::core::Result<Vec<ContentHit>> {
    let failure = || windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL);
    let mut hits = Vec::new();
    let root_url = scope(&q.root).trim_end_matches('/').to_lowercase();
    // The accessor offsets describe Row. GetNextRows uses a caller-owned HROW slot.
    // SAFETY: all COM objects, strings, and row buffers live through their calls on this worker's MTA.
    unsafe {
        let manager: ISearchManager = CoCreateInstance(&CSearchManager, None, CLSCTX_ALL)?;
        let crawl = manager
            .GetCatalog(w!("SystemIndex"))?
            .GetCrawlScopeManager()?;
        if !crawl
            .IncludedInCrawlScope(&HSTRING::from(scope(&q.root)))?
            .as_bool()
        {
            return Err(failure());
        }
        let clsid = CLSIDFromProgID(w!("Search.CollatorDSO"))
            .unwrap_or(GUID::from_u128(0xc7310722_ac80_11d1_8df3_00c04fb6ef4f));
        let mut source = Some(CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER)?);
        let init: IDataInitialize = CoCreateInstance(&MSDAINITIALIZE, None, CLSCTX_INPROC_SERVER)?;
        init.GetDataSource(
            None,
            CLSCTX_INPROC_SERVER.0,
            w!("Provider=Search.CollatorDSO;Extended Properties=\"Application=Windows\";Connect Timeout=3"),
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
        while hits.len() < q.cap && !(q.cancel)() && !stop.load(Ordering::Acquire) {
            if !read_next(&rows, |handle| {
                rows.GetData(handle, accessor, std::ptr::from_mut(&mut *row).cast())
            })? {
                break;
            }
            if row.status != 0 {
                continue;
            }
            let len = row.path.iter().position(|c| *c == 0).ok_or_else(failure)?;
            let p = PathBuf::from(String::from_utf16_lossy(&row.path[..len]));
            let Some(base) = p
                .ancestors()
                .find(|a| scope(a).trim_end_matches('/').to_lowercase() == root_url)
            else {
                continue;
            };
            let p = q.root.join(p.strip_prefix(base).map_err(|_| failure())?);
            if !p.ancestors().take_while(|a| *a != q.root).all(|a| {
                fs::symlink_metadata(a).is_ok_and(|m| allowed(m.file_attributes(), q.hidden))
            }) {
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
        if hits.is_empty() && !(q.cancel)() && !stop.load(Ordering::Acquire) {
            drop(acc);
            drop(rows);
            let scope = scope(&q.root).replace('\'', "''");
            let coverage = execute(format!(
                "SELECT TOP 1 System.ItemPathDisplay FROM SystemIndex WHERE SCOPE='{scope}'"
            ))?;
            if !read_next(&coverage, |_| Ok(()))? {
                return Err(failure());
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
        if fs::symlink_metadata(&dir).map_or(true, |m| m.file_attributes() & 0x400 != 0) {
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
            if !allowed(m.file_attributes(), hidden) {
                continue;
            }
            let p = entry.path();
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
    fn normalized_scope_and_literal_sql() {
        let s = sql(Path::new(r"D:\Bob's files"), r#"a "quote" and it's"#);
        assert!(s.contains("SCOPE='file:D:/Bob''s files'"));
        assert!(s.contains(r#"'"a ""quote"" and it''s"'"#));
    }
    #[test]
    fn utf8_boundaries_binary_file_limit_and_cancellation() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../build/m79-it")
            .join(format!(
                "content-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        fs::create_dir_all(&p).unwrap();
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
        assert!(search(&p, "report", false, 5, Arc::new(|| true))
            .hits
            .is_empty());
    }
}

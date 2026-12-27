//! Plain data adapter for M4.2's `ShellOps`. All COM objects stay on the calling
//! job STA; no dependency on oriel-ops. Never call mutations in automated tests.
use crate::{
    lock,
    native::Apartment,
    recycle::{
        self,
        native::{display, item_id, parse, wide},
        BinBackend, BinError, BinItemId, NativeBin,
    },
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{implement, Interface, HRESULT, HSTRING, PCWSTR},
    Win32::{
        Foundation::{ERROR_CLOUD_FILE_NOT_SUPPORTED, E_ABORT, E_FAIL},
        System::{
            Com::{CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER},
            Threading::GetCurrentThreadId,
        },
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeleteResult {
    Deleted { bin_id: Option<Vec<u8>> },
    NotRecyclable,
    Missing,
    Failed { code: u32, message: String },
}
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub current_file: PathBuf,
    pub percent: f64,
}
pub use recycle::ItemResult as RestoreResult;

/// Modal filesystem folder picker on the owning window's STA.
pub fn pick_folder(
    owner: windows::Win32::Foundation::HWND,
) -> windows::core::Result<Option<PathBuf>> {
    pick_folder_at(owner, false)
}

/// Settings' folder picker always starts at Desktop; the caller already owns an STA.
pub fn pick_folder_from_desktop(
    owner: windows::Win32::Foundation::HWND,
) -> windows::core::Result<Option<PathBuf>> {
    pick_folder_at(owner, true)
}
/// Lets the user pick one file. `patterns` such as `*.ico;*.exe` say which
/// files are listed, and `kinds` is what these are called.
pub fn pick_file(
    owner: windows::Win32::Foundation::HWND,
    kinds: &str,
    patterns: &str,
) -> windows::core::Result<Option<PathBuf>> {
    let _language = crate::ui_language::SystemUiLanguage::enter();
    let (kinds, patterns) = (HSTRING::from(kinds), HSTRING::from(patterns));
    // SAFETY: the dialog and its shell item stay on this STA. The owner is
    // live throughout Show, and the strings outlive the call that copies them.
    unsafe {
        let picker: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        picker.SetOptions(
            picker.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_NOCHANGEDIR,
        )?;
        picker.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: PCWSTR(kinds.as_ptr()),
            pszSpec: PCWSTR(patterns.as_ptr()),
        }])?;
        show(&picker, owner)
    }
}
fn pick_folder_at(
    owner: windows::Win32::Foundation::HWND,
    desktop: bool,
) -> windows::core::Result<Option<PathBuf>> {
    let _language = crate::ui_language::SystemUiLanguage::enter();
    // SAFETY: the dialog and its shell item stay on this STA. The owner is live throughout Show.
    unsafe {
        let picker: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        picker.SetOptions(
            picker.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR,
        )?;
        if desktop {
            let item: IShellItem = SHGetKnownFolderItem(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)?;
            picker.SetFolder(&item)?;
        }
        show(&picker, owner)
    }
}
/// `None` if the user cancelled.
fn show(
    picker: &IFileOpenDialog,
    owner: windows::Win32::Foundation::HWND,
) -> windows::core::Result<Option<PathBuf>> {
    // SAFETY: the dialog and its results stay on the STA that created it, and
    // the owner is a live window of the caller.
    unsafe {
        if let Err(e) = picker.Show(owner) {
            if code(&e) == 1223 {
                return Ok(None);
            }
            return Err(e);
        }
        let chosen = picker.GetResult()?;
        Ok(Some(PathBuf::from(display(&chosen, SIGDN_FILESYSPATH)?)))
    }
}
fn code(e: &windows::core::Error) -> u32 {
    let code = e.code().0 as u32;
    if code & 0xffff0000 == 0x80070000 {
        code & 0xffff
    } else {
        code
    }
}
const CLOUD_NOT_SUPPORTED: HRESULT = HRESULT::from_win32(ERROR_CLOUD_FILE_NOT_SUPPORTED.0);

fn delete_failure(recycle_only: bool, e: &windows::core::Error) -> DeleteResult {
    if recycle_only && e.code() == CLOUD_NOT_SUPPORTED {
        return DeleteResult::NotRecyclable;
    }
    DeleteResult::Failed {
        code: code(e),
        message: e.to_string(),
    }
}
struct Callbacks<'a> {
    progress: &'a mut dyn FnMut(Progress),
    cancel: &'a dyn Fn() -> bool,
    last: Option<Instant>,
    current: PathBuf,
    percent: f64,
}
struct State {
    recycle_only: bool,
    context: AtomicUsize,
    thread: u32,
    entered: AtomicBool,
    results: Mutex<HashMap<String, DeleteResult>>,
    /// Physical `$R…` path of each recycled item (`psiNewlyCreated`), turned into
    /// a Recycle Bin namespace identity after `PerformOperations`.
    recycled: Mutex<HashMap<String, PathBuf>>,
}
fn path_key(path: &Path) -> String {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let s = full.to_string_lossy().replace('/', "\\");
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}").to_lowercase()
    } else {
        s.trim_start_matches(r"\\?\").to_lowercase()
    }
}
impl State {
    fn notify(
        &self,
        name: Option<PathBuf>,
        percent: Option<f64>,
        force: bool,
    ) -> windows::core::Result<()> {
        // SAFETY: this just reads the current thread's identifier.
        if unsafe { GetCurrentThreadId() } != self.thread {
            return Err(E_ABORT.into());
        }
        let ptr = self.context.load(Ordering::Acquire);
        if ptr == 0 {
            return Err(E_ABORT.into());
        }
        if self.entered.swap(true, Ordering::AcqRel) {
            return Err(E_ABORT.into());
        }
        struct Exit<'a>(&'a AtomicBool);
        impl Drop for Exit<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _exit = Exit(&self.entered);
        // SAFETY: delete owns the pinned Box<Callbacks> until after Perform and
        // Unadvise. Thread check and entered guard prohibit foreign-thread access
        // and reentrant mutable aliases. Context is cleared before Box is dropped.
        let ctx = unsafe { &mut *(ptr as *mut Callbacks<'_>) };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if (ctx.cancel)() {
                return Err(E_ABORT.into());
            }
            if let Some(n) = name {
                ctx.current = n;
            }
            if let Some(p) = percent {
                ctx.percent = p;
            }
            // Shell may report 100% even when a veto left items unprocessed.
            // Only the forced event after result collection completes a batch.
            if force
                || (ctx.percent < 100.0
                    && ctx
                        .last
                        .is_none_or(|last| last.elapsed() >= Duration::from_millis(100)))
            {
                ctx.last = Some(Instant::now());
                (ctx.progress)(Progress {
                    current_file: ctx.current.clone(),
                    percent: ctx.percent,
                });
            }
            Ok(())
        }))
        .unwrap_or_else(|_| Err(E_ABORT.into()))
    }
}
/// Synchronous worker API. Initializes STA on this thread (nested STA init is
/// balanced); the borrowed callbacks are valid only during this call.
pub fn delete(
    paths: &[PathBuf],
    recycle: bool,
    progress: &mut dyn FnMut(Progress),
    cancel: &dyn Fn() -> bool,
) -> Vec<DeleteResult> {
    run_delete(paths, recycle, false, progress, cancel)
}

/// User Delete must never give the Shell permission to fall back to permanent deletion.
pub fn recycle_only(
    paths: &[PathBuf],
    progress: &mut dyn FnMut(Progress),
    cancel: &dyn Fn() -> bool,
) -> Vec<DeleteResult> {
    run_delete(paths, true, true, progress, cancel)
}

fn reject_delete(recycle_only: bool, flags: u32) -> bool {
    recycle_only && flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0
}

fn batch_vetoed(
    only: bool,
    results: &HashMap<String, DeleteResult>,
    batch_error: Option<HRESULT>,
    queued: usize,
) -> bool {
    // A batch error cannot identify which item the provider refused.
    only && (results.values().any(|r| *r == DeleteResult::NotRecyclable)
        || (queued > 1 && batch_error == Some(CLOUD_NOT_SUPPORTED)))
}

fn survivor_failure(
    only: bool,
    queued: usize,
    result: Option<&DeleteResult>,
    performed: &windows::core::Result<()>,
) -> DeleteResult {
    match result {
        Some(r @ (DeleteResult::NotRecyclable | DeleteResult::Failed { .. })) => r.clone(),
        // Only a single unreported item can inherit the provider's refusal.
        _ => match performed {
            Err(e) => delete_failure(only && queued == 1 && result.is_none(), e),
            Ok(()) => DeleteResult::Failed {
                code: E_FAIL.0 as u32,
                message: String::new(),
            },
        },
    }
}

fn retry_delete(vetoed: bool, exists: bool, result: Option<&DeleteResult>) -> bool {
    vetoed && exists && result.is_none()
}

fn retry_batches(pending: &[usize]) -> impl Iterator<Item = &[usize]> {
    pending.chunks(1)
}

fn run_delete(
    paths: &[PathBuf],
    recycle: bool,
    only: bool,
    progress: &mut dyn FnMut(Progress),
    cancel: &dyn Fn() -> bool,
) -> Vec<DeleteResult> {
    let mut out = paths
        .iter()
        .map(|p| {
            if p.exists() {
                DeleteResult::Failed {
                    code: E_FAIL.0 as u32,
                    message: String::new(),
                }
            } else {
                DeleteResult::Missing
            }
        })
        .collect::<Vec<_>>();
    if paths.is_empty() || cancel() {
        for result in &mut out {
            if let DeleteResult::Failed { code, .. } = result {
                *code = E_ABORT.0 as u32;
            }
        }
        return out;
    }
    let indices: Vec<_> = (0..paths.len()).collect();
    let pending = delete_batch(paths, &indices, &mut out, recycle, only, progress, cancel);
    // Only a veto leaves pending items. Queue each survivor just once more so
    // another veto cannot force us to parse the rest of a UNC selection again.
    for (i, batch) in retry_batches(&pending).enumerate() {
        if cancel() {
            break;
        }
        let completed = paths.len() - pending.len() + i;
        let mut report = |mut p: Progress| {
            p.percent = (completed as f64 * 100.0 + p.percent) / paths.len() as f64;
            progress(p);
        };
        delete_batch(paths, batch, &mut out, recycle, only, &mut report, cancel);
    }
    out
}

fn delete_batch(
    paths: &[PathBuf],
    indices: &[usize],
    out: &mut [DeleteResult],
    recycle: bool,
    only: bool,
    progress: &mut dyn FnMut(Progress),
    cancel: &dyn Fn() -> bool,
) -> Vec<usize> {
    let mut pending = Vec::new();
    let run = (|| -> windows::core::Result<()> {
        let _apartment = Apartment::initialize()?;
        // SAFETY: COM apartment is initialized, all interfaces are dropped before it.
        let op: IFileOperation =
            unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER) }?;
        let flags = FOF_SILENT
            | FOF_NOCONFIRMATION
            | FOF_NOERRORUI
            | if recycle {
                FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE
            } else {
                FILEOPERATION_FLAGS(0)
            };
        // SAFETY: local operation, no owner/UI, documented flags.
        unsafe {
            op.SetOperationFlags(flags)?;
        }
        let mut callbacks = Box::new(Callbacks {
            progress,
            cancel,
            last: None,
            current: PathBuf::new(),
            percent: 0.0,
        });
        // SAFETY: reads only the current thread's identifier.
        let state = Arc::new(State {
            recycle_only: only,
            context: AtomicUsize::new((&mut *callbacks as *mut Callbacks<'_>) as usize),
            thread: unsafe { GetCurrentThreadId() },
            entered: AtomicBool::new(false),
            results: Mutex::new(HashMap::new()),
            recycled: Mutex::new(HashMap::new()),
        });
        // Clear even on an early `?`; Shell may retain a sink reference after failure.
        struct Detach(Arc<State>);
        impl Drop for Detach {
            fn drop(&mut self) {
                self.0.context.store(0, Ordering::Release);
            }
        }
        let _detach = Detach(state.clone());
        let sink: IFileOperationProgressSink = Sink {
            state: state.clone(),
        }
        .into();
        // SAFETY: sink/state/callback storage live through synchronous Perform.
        let cookie = unsafe { op.Advise(&sink) }?;
        let mut queued = vec![];
        for &index in indices {
            let path = &paths[index];
            if !path.exists() {
                out[index] = DeleteResult::Missing;
                continue;
            }
            if cancel() {
                out[index] = DeleteResult::Failed {
                    code: E_ABORT.0 as u32,
                    message: String::new(),
                };
                continue;
            }
            // Shell parsing rejects '/' separators (E_INVALIDARG): absolute + '\'.
            let result = parse(shell_path(path).as_os_str()).and_then(|item| {
                // SAFETY: same STA, item remains retained by the operation's queue.
                unsafe { op.DeleteItem(&item, None) }
            });
            match result {
                Ok(()) => queued.push(index),
                Err(e) => out[index] = delete_failure(false, &e),
            }
        }
        // SAFETY: queue and sink belong to this STA. Always unadvise before scope exit.
        let performed = unsafe {
            let r = op.PerformOperations();
            let _ = op.Unadvise(cookie);
            r
        };
        let results = lock(&state.results);
        let recycled = lock(&state.recycled);
        let count = queued.len();
        let batch_error = performed.as_ref().err().map(|e| e.code());
        let vetoed = batch_vetoed(only, &results, batch_error, count);
        let bin = recycle_bin_folder().ok();
        for index in queued {
            let path = &paths[index];
            // Existence afterwards is the ground truth (M3.7 rule): a folder's own
            // callback may report a non-success copy-engine code although the whole
            // folder went to the bin, and a "done" callback never hides a survivor.
            let exists = path.exists();
            let result = results.get(&path_key(path));
            if retry_delete(vetoed, exists, result) {
                pending.push(index);
            }
            out[index] = if exists {
                survivor_failure(only, count, result, &performed)
            } else {
                DeleteResult::Deleted {
                    bin_id: recycled
                        .get(&path_key(path))
                        .zip(bin.as_ref())
                        .and_then(|(physical, bin)| bin_id(bin, physical)),
                }
            };
        }
        if pending.is_empty() {
            let _ = state.notify(None, Some(100.0), true);
        }
        Ok(())
    })();
    if let Err(e) = run {
        for &index in indices {
            let (p, r) = (&paths[index], &mut out[index]);
            if p.exists() && !matches!(r, DeleteResult::Missing) {
                *r = DeleteResult::Failed {
                    code: code(&e),
                    message: e.to_string(),
                };
            }
        }
    }
    pending
}
/// Absolute path with Windows separators, as Shell parsing expects.
fn shell_path(path: &Path) -> PathBuf {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    PathBuf::from(full.to_string_lossy().replace('/', "\\"))
}
/// The Recycle Bin folder (`FOLDERID_RecycleBinFolder`) of this STA.
fn recycle_bin_folder() -> windows::core::Result<IShellFolder> {
    // SAFETY: COM is initialised on the calling thread; objects stay on it.
    unsafe {
        let bin: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
        bin.BindToHandler(None, &BHID_SFObject)
    }
}
/// `psiNewlyCreated` of a recycle is the physical `$R…` file below `$Recycle.Bin`;
/// the bin folder parses that path into its own child, whose absolute PIDL is the
/// same identity M3.7 enumerates (parent = the Recycle Bin, original name / folder
/// properties readable). Verified with `examples/bin-id-probe.rs` (2026-11-15).
fn bin_id(bin: &IShellFolder, physical: &Path) -> Option<Vec<u8>> {
    let name = wide(physical.as_os_str()).ok()?;
    // SAFETY: live NUL-terminated path; the child PIDL is freed with the COM
    // allocator after the item (which copies it) is created.
    unsafe {
        let mut child = std::ptr::null_mut();
        bin.ParseDisplayName(
            None,
            None,
            PCWSTR(name.as_ptr()),
            None,
            &mut child,
            std::ptr::null_mut(),
        )
        .ok()?;
        let item = SHCreateItemWithParent(None, bin, child);
        CoTaskMemFree(Some(child as *const _));
        let item: IShellItem = item.ok()?;
        item_id(&item).ok().map(|id| id.as_bytes().to_vec())
    }
}
/// Exact-id restore reuses the M3.7 implementation and its existence checks.
pub fn restore(ids: &[Vec<u8>]) -> Vec<RestoreResult> {
    let ids = ids
        .iter()
        .map(|id| BinItemId::from_bytes(id))
        .collect::<Vec<_>>();
    let apartment = Apartment::initialize();
    let result = apartment
        .as_ref()
        .map_err(|e| BinError::Unavailable(e.code().0))
        .and_then(|_| NativeBin::new());
    match result {
        Ok(mut bin) => bin.restore(&ids),
        Err(error) => ids
            .into_iter()
            .map(|id| RestoreResult {
                id,
                result: Err(error.clone()),
            })
            .collect(),
    }
}
pub fn create_shortcut(target: &Path, lnk: &Path, working_dir: &Path) -> windows::core::Result<()> {
    let _apartment = Apartment::initialize()?;
    if lnk.exists() {
        return Err(HRESULT::from_win32(183).into());
    }
    let final_path = lnk;
    let parent = lnk
        .parent()
        .ok_or(windows::Win32::Foundation::E_INVALIDARG)?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| windows::core::Error::from_hresult(E_FAIL))?
        .as_nanos();
    let staging = parent.join(format!("~oriel-link-{}-{nonce}.lnk", std::process::id()));
    let reservation = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&staging)
        .map_err(|e| {
            windows::core::Error::from_hresult(HRESULT::from_win32(
                e.raw_os_error().unwrap_or(1) as u32
            ))
        })?;
    drop(reservation);
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _cleanup = Cleanup(staging.clone());
    let target = wide(target.as_os_str())?;
    let lnk = wide_path(&staging)?;
    let final_wide = wide_path(final_path)?;
    let dir = wide(working_dir.as_os_str())?;
    // SAFETY: local STA interfaces and live NUL-terminated strings. No interface
    // escapes this scope. Save uses the caller's preplanned destination.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(PCWSTR(target.as_ptr()))?;
        link.SetWorkingDirectory(PCWSTR(dir.as_ptr()))?;
        let persist: IPersistFile = link.cast()?;
        persist.Save(PCWSTR(lnk.as_ptr()), true)?;
        windows::Win32::Storage::FileSystem::MoveFileExW(
            PCWSTR(lnk.as_ptr()),
            PCWSTR(final_wide.as_ptr()),
            windows::Win32::Storage::FileSystem::MOVE_FILE_FLAGS(0),
        )?;
    }
    if !final_path.is_file() {
        return Err(E_FAIL.into());
    }
    Ok(())
}

/// Reads the stored filesystem target without Resolve (no UI, search, or link repair).
/// Call on a background thread and check the shortcut's attributes before loading it.
pub fn shortcut_target(path: &Path) -> windows::core::Result<PathBuf> {
    let _apartment = Apartment::initialize()?;
    stored_link(path).map(|(path, _)| path)
}

/// Called in the worker's STA. Never resolve or repair a link.
pub(crate) fn stored_link(path: &Path) -> windows::core::Result<(PathBuf, Option<bool>)> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::{
        Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, WIN32_FIND_DATAW},
        System::Com::STGM_READ,
        UI::Shell::SLGP_RAWPATH,
    };
    let mut data = WIN32_FIND_DATAW::default();
    let path = wide_path(path)?;
    let mut target = vec![0u16; 32_768];
    // SAFETY: the STA only uses local interfaces and live UTF-16 buffers.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let persist: IPersistFile = link.cast()?;
        persist.Load(PCWSTR(path.as_ptr()), STGM_READ)?;
        link.GetPath(&mut target, &mut data, SLGP_RAWPATH.0 as u32)?;
    }
    let end = target
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(target.len());
    Ok((
        PathBuf::from(std::ffi::OsString::from_wide(&target[..end])),
        (data.dwFileAttributes != 0)
            .then_some(data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0),
    ))
}
pub(crate) fn wide_path(path: &Path) -> windows::core::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let path = std::path::absolute(path).map_err(|e| {
        windows::core::Error::from_hresult(
            HRESULT::from_win32(e.raw_os_error().unwrap_or(1) as u32),
        )
    })?;
    let mut units = path
        .as_os_str()
        .encode_wide()
        .map(|c| if c == 47 { 92 } else { c })
        .collect::<Vec<_>>();
    if units.contains(&0) {
        return Err(windows::Win32::Foundation::E_INVALIDARG.into());
    }
    if units.len() >= 260 && !units.starts_with(&[92, 92, 63, 92]) {
        let unc = units.starts_with(&[92, 92]);
        let mut prefix = if unc { r"\\?\UNC\" } else { r"\\?\" }
            .encode_utf16()
            .collect::<Vec<_>>();
        prefix.extend_from_slice(if unc { &units[2..] } else { &units });
        units = prefix;
    }
    units.push(0);
    Ok(units)
}
/// Windows properties of one item (`ShellExecuteEx` "properties") or of several
/// (`SHMultiFileProperties` on their Shell data object). Both open modeless sheets
/// on Shell threads and return at once.
pub fn properties(owner: isize, paths: &[PathBuf]) -> windows::core::Result<()> {
    let _language = crate::ui_language::SystemUiLanguage::enter();
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    match paths {
        [] => Ok(()),
        [one] => {
            let file = wide(
                std::path::absolute(one)
                    .unwrap_or_else(|_| one.clone())
                    .as_os_str(),
            )?;
            let verb: Vec<u16> = "properties".encode_utf16().chain(Some(0)).collect();
            let mut info = SHELLEXECUTEINFOW {
                cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI,
                hwnd: windows::Win32::Foundation::HWND(owner as *mut _),
                lpVerb: PCWSTR(verb.as_ptr()),
                lpFile: PCWSTR(file.as_ptr()),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            // SAFETY: strings live through the synchronous call; no handles returned.
            unsafe { ShellExecuteExW(&mut info) }
        }
        many => {
            let data = crate::clipboard::data_object(many)?;
            // SAFETY: COM is initialised on the UI thread; the sheet copies the data.
            unsafe { SHMultiFileProperties(&data, 0) }
        }
    }
}
/// Conservative capability hint for conflict wording: only local fixed drives.
pub fn can_recycle(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumePathNameW};
    let p = path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let mut root = vec![0; 32768];
    // SAFETY: terminated input, live volume buffer; no mutation.
    unsafe {
        if GetVolumePathNameW(PCWSTR(p.as_ptr()), &mut root).is_err()
            || GetDriveTypeW(PCWSTR(root.as_ptr())) != 3
        {
            return false;
        }
        let mut info = SHQUERYRBINFO {
            cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        SHQueryRecycleBinW(PCWSTR(root.as_ptr()), &mut info).is_ok()
    }
}
#[implement(IFileOperationProgressSink)]
struct Sink {
    state: Arc<State>,
}
#[allow(clippy::too_many_arguments)] // Windows COM ABI signatures.
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> windows::core::Result<()> {
        self.state.notify(None, None, false)
    }
    fn FinishOperations(&self, _: HRESULT) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(
        &self,
        _: u32,
        _: Option<&IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        self.state.notify(None, None, false)
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Option<&IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Option<&IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: Option<&IShellItem>,
        _: Option<&IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        self.state.notify(None, None, false)
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Option<&IShellItem>,
        _: Option<&IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Option<&IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Option<&IShellItem>,
        _: Option<&IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        self.state.notify(None, None, false)
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Option<&IShellItem>,
        _: Option<&IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Option<&IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreDeleteItem(&self, flags: u32, item: Option<&IShellItem>) -> windows::core::Result<()> {
        let path = item
            .and_then(|i| display(i, SIGDN_FILESYSPATH).ok())
            .map(PathBuf::from);
        if reject_delete(self.state.recycle_only, flags) {
            self.state.notify(None, None, false)?;
            if let Some(path) = path {
                lock(&self.state.results).insert(path_key(&path), DeleteResult::NotRecyclable);
            }
            return Err(windows::Win32::Foundation::E_ACCESSDENIED.into());
        }
        self.state.notify(path, None, false)
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        item: Option<&IShellItem>,
        hr: HRESULT,
        new: Option<&IShellItem>,
    ) -> windows::core::Result<()> {
        if let Some(path) = item
            .and_then(|i| display(i, SIGDN_FILESYSPATH).ok())
            .map(PathBuf::from)
        {
            let result = if recycle::operation_status(hr.0).is_ok() {
                if let Some(physical) = new.and_then(|i| display(i, SIGDN_FILESYSPATH).ok()) {
                    lock(&self.state.recycled).insert(path_key(&path), PathBuf::from(physical));
                }
                DeleteResult::Deleted { bin_id: None }
            } else {
                let error = windows::core::Error::from_hresult(hr);
                delete_failure(self.state.recycle_only, &error)
            };
            let mut results = lock(&self.state.results);
            let key = path_key(&path);
            if results.get(&key) != Some(&DeleteResult::NotRecyclable) {
                results.insert(key, result);
            }
        }
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Option<&IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        self.state.notify(None, None, false)
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Option<&IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Option<&IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, total: u32, done: u32) -> windows::core::Result<()> {
        self.state.notify(
            None,
            Some(if total == 0 {
                0.0
            } else {
                (done as f64 * 100.0 / total as f64).min(100.0)
            }),
            false,
        )
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::test_root::TestDir;

    fn fixtures() -> TestDir {
        TestDir::under(
            Path::new(r"D:\project\Orielfolder\oriel-tests\runs\imp-007"),
            "shell",
        )
    }

    #[test]
    #[ignore = "manual: real Shell, disposable files only"]
    fn imp007_predelete_batch() {
        let dir = fixtures();
        let paths = ["first", "second"].map(|name| dir.path().join(name));
        for path in &paths {
            std::fs::write(path, b"probe").unwrap();
        }
        // Force no recycle flag, but keep the veto enabled. Observe just one
        // PerformOperations call, before the production retry logic.
        let mut out = vec![DeleteResult::Missing; 2];
        let pending = delete_batch(&paths, &[0, 1], &mut out, false, true, &mut |_| {}, &|| {
            false
        });
        eprintln!("one batch: {out:?}, pending: {pending:?}");
        assert!(paths.iter().all(|p| p.exists()));
        assert!(out.contains(&DeleteResult::NotRecyclable));
    }

    #[test]
    fn bug058_cloud_refusal_requires_confirmation_only_for_user_recycle() {
        let error = windows::core::Error::from_hresult(HRESULT::from_win32(379));
        // Permanent deletion and replacement recycling both pass only=false to run_delete.
        assert!(matches!(
            delete_failure(false, &error),
            DeleteResult::Failed { code: 379, .. }
        ));
        let denied = windows::core::Error::from_hresult(HRESULT::from_win32(395));
        assert!(matches!(
            delete_failure(true, &denied),
            DeleteResult::Failed { code: 395, .. }
        ));
        assert_eq!(delete_failure(true, &error), DeleteResult::NotRecyclable);
    }

    #[test]
    fn bug058_cloud_refusal_retries_only_unreported_survivors() {
        let error = windows::core::Error::from_hresult(HRESULT::from_win32(379));
        let refusal = delete_failure(true, &error);
        let results = HashMap::from([("cloud".to_owned(), refusal)]);
        let vetoed = batch_vetoed(true, &results, None, 4);
        let pending: Vec<_> = ["cloud", "local", "gone", "other"]
            .iter()
            .enumerate()
            .filter_map(|(i, &key)| {
                retry_delete(vetoed, key != "gone", results.get(key)).then_some(i)
            })
            .collect();
        assert_eq!(retry_batches(&pending).collect::<Vec<_>>(), [&[1], &[3]]);
    }

    #[test]
    fn bug058_batch_only_379_retries_ambiguous_items_once() {
        let results = HashMap::new();
        let hr = Some(HRESULT::from_win32(379));
        assert!(!batch_vetoed(false, &results, hr, 2));
        assert!(!batch_vetoed(true, &results, hr, 1));
        assert!(!batch_vetoed(true, &results, Some(E_ABORT), 2));
        assert!(batch_vetoed(true, &results, hr, 2));
    }

    #[test]
    fn bug058_only_a_single_unreported_survivor_inherits_379() {
        let performed = Err(windows::core::Error::from_hresult(HRESULT::from_win32(379)));
        assert_eq!(
            survivor_failure(true, 1, None, &performed),
            DeleteResult::NotRecyclable
        );
        let done = DeleteResult::Deleted { bin_id: None };
        for (only, count, result) in [(false, 1, None), (true, 2, None), (true, 1, Some(&done))] {
            assert!(matches!(
                survivor_failure(only, count, result, &performed),
                DeleteResult::Failed { code: 379, .. }
            ));
        }
    }

    #[test]
    fn imp007_retry_only_unreported_survivors_after_veto() {
        let veto = DeleteResult::NotRecyclable;
        let failure = DeleteResult::Failed {
            code: 5,
            message: String::new(),
        };
        assert!(retry_delete(true, true, None));
        assert!(!retry_delete(false, true, None));
        assert!(!retry_delete(true, false, None));
        assert!(!retry_delete(true, true, Some(&veto)));
        assert!(!retry_delete(true, true, Some(&failure)));
        assert!(!retry_delete(
            true,
            true,
            Some(&DeleteResult::Deleted { bin_id: None })
        ));
    }

    #[test]
    fn imp007_no_veto_needs_no_retry_batches() {
        // Only a veto can populate pending, even if the Shell omitted a result.
        let pending: Vec<_> = (0..4).filter(|_| retry_delete(false, true, None)).collect();
        assert_eq!(retry_batches(&pending).count(), 0);
    }

    #[test]
    fn imp007_veto_retries_each_remaining_index_once() {
        let pending: Vec<_> = (1..200).collect();
        let batches: Vec<_> = retry_batches(&pending).collect();
        assert_eq!(batches.len(), 199);
        for (batch, index) in batches.into_iter().zip(&pending) {
            assert_eq!(batch, std::slice::from_ref(index));
        }
    }

    #[test]
    fn imp007_flags_only_allow_a_recycle_in_guarded_mode() {
        let recycle = TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32;
        assert!(reject_delete(true, 0));
        assert!(reject_delete(true, !recycle));
        assert!(!reject_delete(true, recycle));
        assert!(!reject_delete(true, recycle | 1));
        assert!(!reject_delete(false, 0));
    }

    #[test]
    #[ignore = "manual: requires localhost D$ and a working local Recycle Bin"]
    fn imp007_unc_and_local() {
        check_unc_and_local(1);
    }

    #[test]
    #[ignore = "manual: requires localhost D$ and a working local Recycle Bin"]
    fn imp007_three_unc_then_local() {
        check_unc_and_local(3);
    }

    fn check_unc_and_local(count: usize) {
        let dir = fixtures();
        let mut paths = Vec::new();
        for i in 0..count {
            let network = dir.path().join(format!("network-{i}.txt"));
            std::fs::write(&network, b"keep").unwrap();
            let unc = Path::new(r"\\localhost\D$").join(network.strip_prefix(r"D:\").unwrap());
            assert_eq!(std::fs::read(&unc).unwrap(), b"keep");
            paths.push(unc);
        }
        let local = dir.path().join("local.txt");
        std::fs::write(&local, b"undo").unwrap();
        paths.push(local.clone());
        let mut events = Vec::new();
        let out = recycle_only(&paths, &mut |p| events.push(p.percent), &|| false);
        let ids: Vec<_> = out
            .iter()
            .filter_map(|row| match row {
                DeleteResult::Deleted { bin_id: Some(id) } => Some(id.clone()),
                _ => None,
            })
            .collect();
        let kept = paths[..count]
            .iter()
            .all(|p| std::fs::read(p).is_ok_and(|v| v == b"keep"));
        let removed = !local.exists();
        let restored = restore(&ids);
        assert_eq!(restored.len(), ids.len());
        assert!(restored.iter().all(|r| r.result.is_ok()));
        assert_eq!(out.len(), paths.len());
        assert_eq!(out[..count], vec![DeleteResult::NotRecyclable; count]);
        assert!(
            matches!(out[count], DeleteResult::Deleted { bin_id: Some(_) }),
            "{out:?}"
        );
        assert!(kept && removed);
        assert_eq!(std::fs::read(local).unwrap(), b"undo");
        assert_eq!(events.last(), Some(&100.0));
        assert_eq!(events.iter().filter(|&&p| p == 100.0).count(), 1);
    }
}

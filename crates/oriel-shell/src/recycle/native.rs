//! Thread-confined Shell boundary. No test executes this backend's mutations.
use super::*;
use crate::lock;
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::Path,
    sync::Mutex,
};
use windows::core::{implement, w, Interface, HRESULT, PCSTR, PCWSTR, PWSTR};
use windows::Win32::Storage::EnhancedStorage::{
    PKEY_DateModified, PKEY_FileName, PKEY_ItemTypeText, PKEY_Size,
};
use windows::Win32::{
    Foundation::{E_FAIL, E_INVALIDARG, E_UNEXPECTED, FILETIME, HWND},
    System::{
        Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER},
        SystemServices::{SFGAO_FOLDER, SFGAO_STREAM},
    },
    UI::{
        Shell::{
            PropertiesSystem::{PSGetPropertyKeyFromName, PROPERTYKEY},
            *,
        },
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

pub(crate) fn wide(text: &OsStr) -> windows::core::Result<Vec<u16>> {
    let mut out: Vec<_> = text.encode_wide().collect();
    if out.contains(&0) {
        return Err(E_INVALIDARG.into());
    }
    out.push(0);
    Ok(out)
}
pub(crate) fn owned_text(raw: PWSTR) -> OsString {
    // SAFETY: Shell's successful string getters return a NUL-terminated COM
    // allocation. Copy before freeing once, preserving unpaired UTF-16 units.
    unsafe {
        let text = OsString::from_wide(raw.as_wide());
        CoTaskMemFree(Some(raw.0.cast()));
        text
    }
}
pub(crate) fn key(name: PCWSTR) -> windows::core::Result<PROPERTYKEY> {
    let mut key = PROPERTYKEY::default();
    // SAFETY: static canonical property name and live initialized output.
    unsafe {
        PSGetPropertyKeyFromName(name, &mut key)?;
    }
    Ok(key)
}
pub(crate) fn display(item: &IShellItem, kind: SIGDN) -> windows::core::Result<OsString> {
    // SAFETY: item is used only in its STA; allocation is immediately owned/freed.
    unsafe { item.GetDisplayName(kind).map(owned_text) }
}
pub(crate) fn parse(path: &OsStr) -> windows::core::Result<IShellItem2> {
    let path = wide(path)?;
    // SAFETY: NUL-terminated path lives through the synchronous call; STA initialized.
    unsafe { SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None) }
}
pub(crate) fn children(item: &IShellItem) -> windows::core::Result<IEnumShellItems> {
    // SAFETY: Shell objects are bound and retained in this STA only.
    unsafe { item.BindToHandler(None, &BHID_EnumItems) }
}
pub(crate) fn next(enumerator: &IEnumShellItems) -> windows::core::Result<Option<IShellItem>> {
    let mut item = [None];
    let mut fetched = 0;
    // SAFETY: one initialized output slot and fetched counter, same STA.
    unsafe {
        enumerator.Next(&mut item, Some(&mut fetched))?;
    }
    Ok(item[0].take())
}
pub(crate) fn item_id(item: &IShellItem) -> windows::core::Result<BinItemId> {
    id_bytes(item).map(BinItemId)
}
/// The ID list of the item, with the terminator.
pub(crate) fn id_bytes(item: &IShellItem) -> windows::core::Result<Arc<[u8]>> {
    // SAFETY: Shell returns an owned absolute, terminated PIDL. ILGetSize includes
    // the terminator; copy its exact bytes before freeing with the COM allocator.
    unsafe {
        let raw = SHGetIDListFromObject(item)?;
        let len = ILGetSize(Some(raw)) as usize;
        let bytes = if raw.is_null() || len < 2 {
            None
        } else {
            Some(Arc::from(std::slice::from_raw_parts(raw.cast::<u8>(), len)))
        };
        CoTaskMemFree(Some(raw.cast()));
        bytes.ok_or_else(|| E_FAIL.into())
    }
}
fn filetime(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}
fn failed(error: windows::core::Error) -> BinError {
    BinError::Failed(error.code().0)
}

pub struct NativeBin {
    root: IShellItem,
    skipped: usize,
}
impl NativeBin {
    /// Called by the service factory, after the worker initialized its STA.
    pub fn new() -> Result<Self, BinError> {
        // SAFETY: the service initializes COM before invoking this factory; the
        // returned reference never crosses the worker's apartment boundary.
        let root =
            unsafe { SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None) }
                .map_err(|e| BinError::Unavailable(e.code().0))?;
        Ok(Self { root, skipped: 0 })
    }
    fn read(&self, item: &IShellItem) -> windows::core::Result<BinItem> {
        let item2: IShellItem2 = item.cast()?;
        let from = key(w!("System.Recycle.DeletedFrom"))?;
        let deleted = key(w!("System.Recycle.DateDeleted"))?;
        // SAFETY: all typed property getters use valid keys and a thread-local
        // shell item. Missing optional fields remain absent; strings are freed.
        let (name, original_folder, deleted, size, type_text, modified, is_folder) = unsafe {
            let attributes = item.GetAttributes(SFGAO_FOLDER | SFGAO_STREAM)?;
            let is_folder = attributes.contains(SFGAO_FOLDER) && !attributes.contains(SFGAO_STREAM);
            let name = item2
                .GetString(&PKEY_FileName)
                .map(owned_text)
                .ok()
                .filter(|n| !n.is_empty())
                .or_else(|| {
                    display(item, SIGDN_PARENTRELATIVEEDITING)
                        .ok()
                        .filter(|n| !n.is_empty())
                })
                .or_else(|| {
                    display(item, SIGDN_NORMALDISPLAY)
                        .ok()
                        .filter(|n| !n.is_empty())
                })
                .ok_or(E_FAIL)?;
            (
                name.to_string_lossy().into_owned(),
                item2
                    .GetString(&from)
                    .map(owned_text)
                    .map(PathBuf::from)
                    .unwrap_or_default(),
                item2.GetFileTime(&deleted).ok().map(filetime),
                if is_folder {
                    None
                } else {
                    item2.GetUInt64(&PKEY_Size).ok()
                },
                item2
                    .GetString(&PKEY_ItemTypeText)
                    .map(owned_text)
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                item2.GetFileTime(&PKEY_DateModified).ok().map(filetime),
                is_folder,
            )
        };
        Ok(BinItem {
            id: item_id(item)?,
            name,
            original_folder,
            deleted,
            size,
            type_text,
            modified,
            is_folder,
        })
    }
    fn resolve(&self, id: &BinItemId) -> Result<IShellItem2, BinError> {
        // IDs can only originate from enumeration (private constructor). The
        // packed ITEMIDLIST has byte alignment and the Arc retains all bytes.
        // SAFETY: complete absolute PIDL copied from Shell, including terminator;
        // new object stays on this STA. Update and parent check reject stale ids.
        if !id.is_well_formed() {
            return Err(BinError::Stale);
        }
        unsafe {
            let item: IShellItem2 =
                SHCreateItemFromIDList(id.0.as_ptr().cast()).map_err(|_| BinError::Stale)?;
            item.Update(None).map_err(|_| BinError::Stale)?;
            item.GetAttributes(SFGAO_FOLDER | SFGAO_STREAM)
                .map_err(|_| BinError::Stale)?;
            // A just-deleted / restored item's PIDL may still resolve; its
            // physical `$R…` file is the ground truth.
            if let Ok(path) = item.GetDisplayName(SIGDN_FILESYSPATH).map(owned_text) {
                if !path.is_empty() && !Path::new(&path).exists() {
                    return Err(BinError::Stale);
                }
            }
            let parent = item.GetParent().map_err(|_| BinError::Stale)?;
            if parent
                .Compare(&self.root, SICHINT_CANONICAL.0 as u32)
                .map_err(|_| BinError::Stale)?
                != 0
            {
                return Err(BinError::Stale);
            }
            Ok(item)
        }
    }
    fn operate(&mut self, ids: &[BinItemId], restore: bool) -> Vec<ItemResult> {
        let mut output = failed_items(ids, &BinError::Failed(E_FAIL.0));
        // SAFETY: worker STA is initialized; operation and sink are local and
        // released before COM uninitialization. No mutation runs until Perform.
        let setup = unsafe {
            CoCreateInstance::<_, IFileOperation>(&FileOperation, None, CLSCTX_INPROC_SERVER)
                .and_then(|op| {
                    let flags = if restore {
                        FOF_NOCONFIRMMKDIR | FOF_RENAMEONCOLLISION
                    } else {
                        FOF_NOCONFIRMATION
                    };
                    op.SetOperationFlags(flags | FOF_SILENT | FOF_NOERRORUI | FOFX_NOMINIMIZEBOX)?;
                    Ok(op)
                })
        };
        let operation = match setup {
            Ok(op) => op,
            Err(e) => return failed_items(ids, &failed(e)),
        };
        let callbacks = Arc::new(Mutex::new(HashMap::new()));
        let sink: IFileOperationProgressSink = Progress {
            results: callbacks.clone(),
        }
        .into();
        // SAFETY: advised sink lives through PerformOperations and Unadvise.
        let cookie = match unsafe { operation.Advise(&sink) } {
            Ok(c) => c,
            Err(e) => return failed_items(ids, &failed(e)),
        };
        let mut queued = Vec::new();
        // The item's physical `$R…` path inside `$Recycle.Bin`, captured before the
        // operation: its absence afterwards is the ground truth for "left the bin".
        // (A stale PIDL can still resolve right after a delete, and a folder's own
        // callback may report S_NOT_HANDLED while its children report done.)
        let mut physical: HashMap<usize, PathBuf> = HashMap::new();
        for (index, id) in ids.iter().enumerate() {
            let result = self.resolve(id).and_then(|source| {
                if let Ok(path) = display(&source, SIGDN_FILESYSPATH) {
                    if !path.is_empty() {
                        physical.insert(index, PathBuf::from(path));
                    }
                }
                if restore {
                    let item = self.read(&source).map_err(failed)?;
                    if item.original_folder.as_os_str().is_empty() {
                        return Err(BinError::Failed(E_FAIL.0));
                    }
                    // Shell properties are not trusted as path components.
                    if item.name.is_empty()
                        || Path::new(&item.name).components().count() != 1
                        || item.name.contains(['\\', '/', ':'])
                        || matches!(item.name.as_str(), "." | "..")
                    {
                        return Err(BinError::Failed(E_INVALIDARG.0));
                    }
                    std::fs::create_dir_all(&item.original_folder).map_err(|e| {
                        BinError::Failed(
                            HRESULT::from_win32(e.raw_os_error().unwrap_or(1) as u32).0,
                        )
                    })?;
                    let dest = parse(item.original_folder.as_os_str()).map_err(failed)?;
                    let name = wide(OsStr::new(&item.name)).map_err(failed)?;
                    // SAFETY: live source/destination in this STA, NUL-terminated
                    // original filename; collision flag renames instead of replacing.
                    unsafe { operation.MoveItem(&source, &dest, PCWSTR(name.as_ptr()), None) }
                        .map_err(failed)
                } else {
                    // SAFETY: exact resolved bin identity. Flags deliberately omit
                    // ALLOWUNDO, ADDUNDORECORD and RECYCLEONDELETE (permanent delete).
                    unsafe { operation.DeleteItem(&source, None) }.map_err(failed)
                }
            });
            match result {
                Ok(()) => queued.push(index),
                Err(error) => {
                    if let Some(row) = output.get_mut(index) {
                        row.result = Err(error);
                    }
                }
            }
        }
        // SAFETY: all operations were queued on this same STA. Always unadvise,
        // even when Perform fails, so the sink never outlives the batch.
        let (performed, aborted) = unsafe {
            let performed = if queued.is_empty() {
                Ok(())
            } else {
                operation.PerformOperations()
            };
            let aborted = operation
                .GetAnyOperationsAborted()
                .map(|b| b.as_bool())
                .unwrap_or(false);
            let _ = operation.Unadvise(cookie); // operation is dropped immediately below.
            (performed, aborted)
        };
        let callbacks = lock(&callbacks).clone();
        for index in queued {
            if let Some(row) = output.get_mut(index) {
                row.result = callbacks.get(&row.id).cloned().unwrap_or_else(|| {
                    Err(if aborted {
                        BinError::Aborted
                    } else {
                        BinError::Failed(performed.as_ref().err().map_or(E_FAIL.0, |e| e.code().0))
                    })
                });
                if let Some(path) = physical.get(&index) {
                    let gone = !path.exists();
                    if restore {
                        // Reported restored but still in the bin → not restored.
                        if row.result.is_ok() && !gone {
                            row.result = Err(BinError::Failed(E_FAIL.0));
                        }
                    } else if gone {
                        row.result = Ok(None);
                    } else if row.result.is_ok() {
                        row.result = Err(BinError::Failed(E_FAIL.0));
                    }
                }
            }
        }
        output
    }
}
impl BinBackend for NativeBin {
    fn enumerate(&mut self, cancel: &dyn Fn() -> bool) -> Result<Vec<BinItem>, BinError> {
        self.skipped = 0;
        if cancel() {
            return Err(BinError::Cancelled);
        }
        let enumerator = children(&self.root).map_err(failed)?;
        let mut items = Vec::new();
        loop {
            if cancel() {
                return Err(BinError::Cancelled);
            }
            let Some(item) = next(&enumerator).map_err(failed)? else {
                break;
            };
            match self.read(&item) {
                Ok(item) => items.push(item),
                Err(_) => self.skipped += 1,
            }
        }
        Ok(items)
    }
    fn skipped(&self) -> usize {
        self.skipped
    }
    fn restore(&mut self, ids: &[BinItemId]) -> Vec<ItemResult> {
        self.operate(ids, true)
    }
    fn delete(&mut self, ids: &[BinItemId]) -> Vec<ItemResult> {
        self.operate(ids, false)
    }
    fn empty(&mut self, owner: isize) -> Result<(), BinError> {
        // SAFETY: only entry point to empty the bin. Caller has confirmed; owner
        // is borrowed, and the operation stays on this long-lived worker STA.
        match unsafe {
            SHEmptyRecycleBinW(
                HWND(owner as *mut _),
                PCWSTR::null(),
                SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
            )
        } {
            Ok(()) => Ok(()),
            Err(e) if e.code() == E_UNEXPECTED => Ok(()),
            Err(e) => Err(failed(e)),
        }
    }
    fn totals(&mut self) -> Result<BinTotals, BinError> {
        query_totals()
    }
    fn properties(&mut self, id: &BinItemId, owner: isize) -> Result<(), BinError> {
        let item = self.resolve(id)?;
        // SAFETY: exact resolved item on its STA. Static ANSI/Unicode verb;
        // command struct remains live during InvokeCommand and thread keeps pumping.
        unsafe {
            let menu: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject).map_err(failed)?;
            let info = CMINVOKECOMMANDINFOEX {
                cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                fMask: 0x00004000, // CMIC_MASK_UNICODE
                hwnd: HWND(owner as *mut _),
                lpVerb: PCSTR(c"properties".as_ptr().cast()),
                lpVerbW: w!("properties"),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            menu.InvokeCommand((&info as *const CMINVOKECOMMANDINFOEX).cast())
                .map_err(failed)
        }
    }
}

type CallbackResults = Arc<Mutex<HashMap<BinItemId, Result<Option<PathBuf>, BinError>>>>;

/// Read aggregate size and count across all drives. Call on a worker thread.
pub fn query_totals() -> Result<BinTotals, BinError> {
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: initialized size-tagged output. Read-only aggregate query.
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }.map_err(failed)?;
    Ok(BinTotals {
        bytes: info.i64Size.max(0) as u64,
        items: info.i64NumItems.max(0) as u64,
    })
}
#[implement(IFileOperationProgressSink)]
struct Progress {
    results: CallbackResults,
}
impl Progress_Impl {
    fn record(
        &self,
        source: Option<&IShellItem>,
        hr: HRESULT,
        new: Option<&IShellItem>,
        restore: bool,
    ) {
        let Some(id) = source.and_then(|item| item_id(item).ok()) else {
            return;
        };
        let result = if let Err(error) = operation_status(hr.0) {
            Err(error)
        } else if restore {
            // A successful Shell status without a filesystem destination must not
            // be reported as a confirmed restore.
            new.and_then(|item| display(item, SIGDN_FILESYSPATH).ok())
                .map(|s| Some(PathBuf::from(s)))
                .ok_or(BinError::Failed(E_FAIL.0))
        } else {
            Ok(None)
        };
        lock(&self.results).insert(id, result);
    }
}
// COM fixes these signatures; argument count is imposed by the SDK interface.
#[allow(clippy::too_many_arguments)]
impl IFileOperationProgressSink_Impl for Progress_Impl {
    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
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
        Ok(())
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
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        source: Option<&IShellItem>,
        _: Option<&IShellItem>,
        _: &PCWSTR,
        hr: HRESULT,
        new: Option<&IShellItem>,
    ) -> windows::core::Result<()> {
        self.record(source, hr, new, true);
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Option<&IShellItem>,
        _: Option<&IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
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
    fn PreDeleteItem(&self, _: u32, _: Option<&IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        source: Option<&IShellItem>,
        hr: HRESULT,
        _: Option<&IShellItem>,
    ) -> windows::core::Result<()> {
        self.record(source, hr, None, false);
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Option<&IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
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
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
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

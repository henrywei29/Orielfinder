//! STA drag source. The Shell gets a fresh, independently owned medium for each request.
use super::*;
use std::{
    cell::{Cell, OnceCell},
    os::windows::io::AsRawHandle,
};
type Stage = Box<dyn FnOnce() -> Result<Vec<PathBuf>> + Send>;
use windows::{
    core::{implement, Interface, Result, HRESULT},
    Win32::{
        Foundation::{
            BOOL, DV_E_FORMATETC, E_FAIL, E_NOTIMPL, E_POINTER, OLE_E_ADVISENOTSUPPORTED, S_OK,
        },
        System::Com::{IAdviseSink, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, DATADIR_GET},
        System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
    },
};

#[implement(IDataObject)]
pub(crate) struct ArchiveDrag {
    paths: Vec<PathBuf>,
    stage: Cell<Option<Stage>>,
    staged: OnceCell<Result<Vec<PathBuf>>>,
    effect: u16,
}
pub(crate) fn object(
    paths: Vec<PathBuf>,
    stage: impl FnOnce() -> Result<Vec<PathBuf>> + Send + 'static,
) -> IDataObject {
    ArchiveDrag {
        paths,
        stage: Cell::new(Some(Box::new(stage))),
        staged: OnceCell::new(),
        effect: format(CFSTR_PREFERREDDROPEFFECT),
    }
    .into()
}
pub(crate) fn internal(data: &IDataObject) -> Option<Vec<PathBuf>> {
    data.cast_object_ref::<ArchiveDrag>()
        .ok()
        .map(|d| d.paths.clone())
}
/// The blocking GetData contract still has to service this STA (including WM_CLOSE).
/// Only owned paths and the producer cross to the worker; COM interfaces stay here.
fn run_stage(stage: Stage) -> Result<Vec<PathBuf>> {
    use windows::Win32::{
        Foundation::{E_ABORT, WAIT_OBJECT_0},
        UI::WindowsAndMessaging::*,
    };
    type Wait = unsafe extern "system" fn(u32, *const HANDLE, u32, u32, u32) -> u32;
    // SAFETY: user32 is a permanent static import of this Win32 UI process. Resolve the
    // documented MsgWaitForMultipleObjectsEx ABI only when a target asks for files.
    let wait = unsafe {
        let module = GetModuleHandleW(windows::core::w!("user32.dll"))?;
        let address = GetProcAddress(module, windows::core::s!("MsgWaitForMultipleObjectsEx"))
            .ok_or(E_FAIL)?;
        std::mem::transmute::<unsafe extern "system" fn() -> isize, Wait>(address)
    };
    let worker = std::thread::Builder::new()
        .name("archive-drag".into())
        .spawn(stage)
        .map_err(|_| windows::core::Error::from(E_FAIL))?;
    let handle = HANDLE(worker.as_raw_handle());
    loop {
        // SAFETY: worker owns this synchronization handle for the entire wait. The caller
        // holds no window-state or RefCell borrow across reentrant STA message dispatch.
        unsafe {
            let result = wait(1, &handle, u32::MAX, QS_ALLINPUT.0, MWMO_INPUTAVAILABLE.0);
            if result == WAIT_OBJECT_0.0 {
                return worker
                    .join()
                    .map_err(|_| windows::core::Error::from(E_FAIL))?;
            }
            if result != WAIT_OBJECT_0.0 + 1 {
                return Err(windows::core::Error::from_win32());
            }
            let mut msg = MSG::default();
            if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    PostQuitMessage(msg.wParam.0 as i32);
                    return Err(E_ABORT.into());
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
impl IDataObject_Impl for ArchiveDrag_Impl {
    fn QueryGetData(&self, p: *const FORMATETC) -> HRESULT {
        // SAFETY: COM supplies a readable FORMATETC for this call; do not retain it or dereference ptd.
        let Some(f) = (unsafe { p.as_ref() }) else {
            return E_POINTER;
        };
        if [CF_HDROP.0, self.effect].contains(&f.cfFormat)
            && f.tymed & TYMED_HGLOBAL.0 as u32 != 0
            && f.dwAspect == DVASPECT_CONTENT.0
            && f.lindex == -1
            && f.ptd.is_null()
        {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }
    fn GetData(&self, p: *const FORMATETC) -> Result<STGMEDIUM> {
        self.QueryGetData(p).ok()?;
        // SAFETY: QueryGetData just validated the caller's pointer; it lives until this method returns.
        let bytes = if unsafe { (*p).cfFormat } == self.effect {
            DROPEFFECT_COPY.to_le_bytes().to_vec()
        } else {
            if self.staged.get().is_none() {
                // A reentrant GetData can only observe the in-flight producer. It must never start another extraction.
                let stage = self
                    .stage
                    .take()
                    .ok_or(windows::Win32::Foundation::RPC_E_CALL_REJECTED)?;
                let _ = self.staged.set(run_stage(stage));
            }
            let paths = self
                .staged
                .get()
                .ok_or(E_FAIL)?
                .as_ref()
                .map_err(Clone::clone)?;
            if paths.is_empty() {
                return Err(E_FAIL.into());
            }
            // DROPFILES is a 20-byte header followed by double-NUL-terminated UTF-16 paths.
            let mut bytes = vec![0; 20];
            bytes[..4].copy_from_slice(&20u32.to_le_bytes());
            bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
            for path in paths {
                bytes.extend(
                    path.as_os_str()
                        .encode_wide()
                        .chain(Some(0))
                        .flat_map(u16::to_le_bytes),
                );
            }
            bytes.extend_from_slice(&[0, 0]);
            bytes
        };
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: windows::Win32::System::Com::STGMEDIUM_0 {
                hGlobal: hglobal_with(&bytes)?,
            },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        })
    }
    fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        type CreateEnum =
            unsafe extern "system" fn(u32, *const FORMATETC, *mut *mut c_void) -> HRESULT;
        let formats = [
            etc(CF_HDROP.0, TYMED_HGLOBAL, -1),
            etc(self.effect, TYMED_HGLOBAL, -1),
        ];
        // SAFETY: shell32 is already statically imported. The function has the documented
        // SHCreateStdEnumFmtEtc ABI. It copies the two device-independent descriptors and
        // transfers one IEnumFORMATETC reference into the initialized output on success.
        unsafe {
            let module = GetModuleHandleW(windows::core::w!("shell32.dll"))?;
            let address = GetProcAddress(module, windows::core::s!("SHCreateStdEnumFmtEtc"))
                .ok_or(E_NOTIMPL)?;
            let create =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateEnum>(address);
            let mut raw = std::ptr::null_mut();
            create(2, formats.as_ptr(), &mut raw).ok()?;
            if raw.is_null() {
                return Err(E_FAIL.into());
            }
            Ok(IEnumFORMATETC::from_raw(raw))
        }
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        // SAFETY: COM supplies one writable output structure; on failure no device descriptor is allocated.
        if !out.is_null() {
            unsafe {
                std::ptr::addr_of_mut!((*out).ptd).write(std::ptr::null_mut());
            }
        }
        E_NOTIMPL
    }
    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Option<&IAdviseSink>) -> Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn advertised_drag_defers_and_caches_materialization() {
        let _ole = Ole::new().unwrap();
        let count = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let make = || {
            let count = count.clone();
            object(vec![], move || {
                count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(vec![PathBuf::from(r"D:\test.txt")])
            })
        };
        let drag = make();
        // SAFETY: live STA object and a stack FORMATETC containing no borrowed target-device data.
        unsafe {
            drag.QueryGetData(&etc(CF_HDROP.0, TYMED_HGLOBAL, -1))
                .ok()
                .unwrap();
            drag.EnumFormatEtc(DATADIR_GET.0 as u32).unwrap();
        }
        assert_eq!(
            dword(&drag, CFSTR_PREFERREDDROPEFFECT),
            Some(DROPEFFECT_COPY)
        );
        drop(drag);
        assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed), 0);
        let drag = make();
        assert_eq!(hdrop_paths(&drag), [PathBuf::from(r"D:\test.txt")]);
        assert_eq!(hdrop_paths(&drag).len(), 1);
        assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
}

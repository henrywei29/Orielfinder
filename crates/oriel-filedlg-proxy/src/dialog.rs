use super::*;
use std::{cell::RefMut, rc::Rc};

#[implement(IFileSaveDialog, IFileDialog2, IOleWindow, IFileDialogCustomize)]
struct ProxyFileSaveDialog {
    dialog: Dialog,
}
#[implement(IFileOpenDialog, IFileDialog2, IOleWindow, IFileDialogCustomize)]
struct ProxyFileOpenDialog {
    dialog: Dialog,
}

struct Dialog {
    inner: IFileDialog,
    state: RefCell<State>,
    _live: Live,
}
struct State {
    request: PickerRequest,
    folder: std::result::Result<Option<PathBuf>, ()>,
    default_folder: std::result::Result<Option<PathBuf>, ()>,
    has_custom_shell_filter: bool,
    events: HashMap<u32, IFileDialogEvents>,
    // Absence of a compact result always delegates getters to the native instance.
    accepted: Option<Rc<Selection>>,
}
struct Selection {
    first: IShellItem,
    folder: IShellItem,
    name: HSTRING,
    index: u32,
    array: Option<IShellItemArray>,
}

fn create_native_comdlg32(save: bool) -> Result<IFileDialog> {
    use std::sync::OnceLock;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };

    type DllGetClassObjectFn =
        unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;

    static COMDLG_GET_CLASS: OnceLock<usize> = OnceLock::new();
    let addr = *COMDLG_GET_CLASS.get_or_init(|| {
        // SAFETY: LOAD_LIBRARY_SEARCH_SYSTEM32 resolves exclusively inside %SystemRoot%\System32
        // (immune to current-directory/PATH DLL planting); module stays pinned for process lifetime.
        unsafe {
            let Ok(module) = LoadLibraryExW(w!("comdlg32.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            else {
                return 0;
            };
            GetProcAddress(module, s!("DllGetClassObject"))
                .map(|f| f as usize)
                .unwrap_or(0)
        }
    });
    if addr == 0 {
        return Err(CLASS_E_CLASSNOTAVAILABLE.into());
    }
    // SAFETY: verified export address of system comdlg32.dll!DllGetClassObject.
    let get_class_object: DllGetClassObjectFn = unsafe { std::mem::transmute(addr) };
    let clsid = if save {
        &FileSaveDialog
    } else {
        &FileOpenDialog
    };
    let mut factory_raw = std::ptr::null_mut();
    // SAFETY: bypasses CoCreateInstance completely so HKCU CLSID registration never recurses;
    // transfers one owned IClassFactory reference on this STA.
    unsafe {
        get_class_object(clsid, &IClassFactory::IID, &mut factory_raw).ok()?;
        let factory = IClassFactory::from_raw(factory_raw);
        if save {
            factory
                .CreateInstance::<_, IFileSaveDialog>(None)?
                .cast::<IFileDialog>()
        } else {
            factory
                .CreateInstance::<_, IFileOpenDialog>(None)?
                .cast::<IFileDialog>()
        }
    }
}

pub(super) fn create(save: bool) -> Result<IUnknown> {
    let inner = create_native_comdlg32(save)?;
    // SAFETY: querying initial default options on the newly created STA dialog.
    let options = unsafe { inner.GetOptions()?.0 };
    let request = PickerRequest {
        mode: if save {
            PickerMode::Save
        } else {
            PickerMode::OpenSingle
        },
        options,
        title: None,
        ok_label: None,
        file_name_label: None,
        initial_folder: None,
        initial_file_name: String::new(),
        default_ext: None,
        file_types: Vec::new(),
        file_type_index: 1,
        owner_hwnd: 0,
    };
    let dialog = Dialog {
        inner,
        state: RefCell::new(State {
            request,
            folder: Ok(None),
            default_folder: Ok(None),
            has_custom_shell_filter: false,
            events: HashMap::new(),
            accepted: None,
        }),
        _live: Live::new(),
    };
    if save {
        let d: IFileSaveDialog = ProxyFileSaveDialog { dialog }.into();
        d.cast()
    } else {
        let d: IFileOpenDialog = ProxyFileOpenDialog { dialog }.into();
        d.cast()
    }
}
unsafe fn read_text(p: PCWSTR) -> Result<String> {
    if p.is_null() {
        return Err(E_POINTER.into());
    }
    // SAFETY: the caller supplies terminated UTF-16 for the duration of the setter.
    unsafe { p.to_string() }.map_err(|_| E_INVALIDARG.into())
}
fn on_file_ok_accepts(hr: HRESULT) -> bool {
    // Chromium registers a sink that leaves OnFileOk unimplemented. Like the
    // system dialog, treat that as no objection and keep asking the other sinks.
    hr == S_OK || hr == E_NOTIMPL
}

impl Dialog {
    fn state(&self) -> Result<RefMut<'_, State>> {
        self.state.try_borrow_mut().map_err(|_| E_UNEXPECTED.into())
    }
    fn result(&self) -> Result<Option<Rc<Selection>>> {
        Ok(self.state()?.accepted.clone())
    }

    fn show(&self, owner: HWND, public: IFileDialog) -> Result<()> {
        let previous = self.state()?.accepted.take();
        drop(previous);
        let request = {
            let state = self.state()?;
            let mut req = state.request.clone();
            if req.mode != PickerMode::Save {
                if req.options & FOS_PICKFOLDERS.0 != 0 {
                    req.mode = PickerMode::PickFolders
                } else if req.options & FOS_ALLOWMULTISELECT.0 != 0 {
                    req.mode = PickerMode::OpenMulti
                }
            }
            req.owner_hwnd = owner.0 as isize;
            req.initial_folder = state
                .folder
                .clone()
                .ok()
                .flatten()
                .or_else(|| state.default_folder.clone().ok().flatten());
            (!state.has_custom_shell_filter && state.folder.is_ok() && state.default_folder.is_ok())
                .then_some(req)
        };
        // Never keep a state borrow across a message pump, callback, or native Show.
        let reply = request.as_ref().and_then(transport::exchange);
        match reply {
            Some(PickerResponse::Cancelled) => return Err(ERROR_CANCELLED.to_hresult().into()),
            Some(PickerResponse::FallbackToNative {
                folder,
                file_name,
                file_type_index,
            }) => {
                let item = folder.as_deref().and_then(|p| items::item(p, false).ok());
                // SAFETY: same STA, temporary strings and shell item remain live through their calls.
                unsafe {
                    if let Some(folder) = item {
                        let _ = self.inner.SetFolder(&folder);
                    }
                    let _ = self.inner.SetFileTypeIndex(file_type_index);
                    let _ = self.inner.SetFileName(&HSTRING::from(file_name));
                }
            }
            Some(PickerResponse::Accepted {
                paths,
                file_type_index,
            }) => {
                if let Some(result) =
                    request.and_then(|r| Selection::new(&r, &paths, file_type_index).ok())
                {
                    let sinks = {
                        let mut state = self.state()?;
                        state.accepted = Some(Rc::new(result));
                        state.events.values().cloned().collect::<Vec<_>>()
                    };
                    for sink in sinks {
                        // SAFETY: both references are live on this STA. Preserve S_FALSE (veto).
                        let hr = unsafe {
                            let invoke = sink.vtable().OnFileOk;
                            invoke(sink.as_raw(), public.as_raw())
                        };
                        if !on_file_ok_accepts(hr) {
                            let rejected = self.state()?.accepted.take();
                            drop(rejected);
                            hr.ok()?;
                            return Err(ERROR_CANCELLED.to_hresult().into());
                        }
                    }
                    return Ok(());
                }
            }
            None => {}
        }
        #[cfg(test)]
        return Err(E_NOTIMPL.into());
        #[cfg(not(test))]
        // SAFETY: caller owns the optional owner HWND and the inner dialog belongs to this STA.
        unsafe {
            self.inner.Show(owner)
        }
    }
}
impl Selection {
    fn new(req: &PickerRequest, paths: &[PathBuf], index: u32) -> Result<Self> {
        let path = paths.first().ok_or(E_INVALIDARG)?;
        let save = req.mode == PickerMode::Save;
        if (paths.len() > 1 && (save || req.options & FOS_ALLOWMULTISELECT.0 == 0))
            || (!req.file_types.is_empty() && (index == 0 || index as usize > req.file_types.len()))
        {
            return Err(E_INVALIDARG.into());
        }
        for p in paths {
            if !p.is_absolute() || HSTRING::from(p.as_os_str()).as_wide().contains(&0) {
                return Err(E_INVALIDARG.into());
            }
        }
        Ok(Self {
            first: items::item(path, save)?,
            folder: items::item(path.parent().unwrap_or(path), false)?,
            name: HSTRING::from(path.file_name().unwrap_or(path.as_os_str())),
            index,
            array: if save {
                None
            } else {
                Some(items::array(paths)?)
            },
        })
    }
}

// Forward interfaces with no picker state. windows-rs borrows PCWSTR in the
// server trait and passes it by value to the client method.
macro_rules! forward {
    (@arg $arg:ident) => { $arg };
    (@arg $arg:ident, $value:expr) => { $value };
    ($iface:ident, $( $method:ident ( $( $arg:ident: $ty:ty $(=> $value:expr)? ),* ) -> $ret:ty; )*) => {
        $(fn $method(&self, $($arg:$ty),*) -> $ret {
            // SAFETY: all buffers and COM references are borrowed for this synchronous STA call.
            unsafe { self.dialog.inner.cast::<$iface>()?.$method($(forward!(@arg $arg $(,$value)?)),*) }
        })*
    }
}

macro_rules! common {
    ($ty:ident,$iface:ident) => {
        impl IModalWindow_Impl for $ty {
            fn Show(&self, owner: HWND) -> Result<()> {
                self.dialog
                    .show(owner, self.to_interface::<$iface>().cast()?)
            }
        }
        impl IFileDialog_Impl for $ty {
            fn SetFileTypes(
                &self,
                cfiletypes: u32,
                rgfilterspec: *const Common::COMDLG_FILTERSPEC,
            ) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    if cfiletypes == 0 || rgfilterspec.is_null() || cfiletypes > 65535 {
                        return Err(E_INVALIDARG.into());
                    }
                    let specs = std::slice::from_raw_parts(rgfilterspec, cfiletypes as usize);
                    let types = specs
                        .iter()
                        .map(|f| {
                            Ok(FileTypeFilter {
                                label: read_text(f.pszName)?,
                                spec: read_text(f.pszSpec)?,
                            })
                        })
                        .collect::<Result<Vec<_>>>()?;
                    self.dialog.inner.SetFileTypes(specs)?;
                    self.dialog.state()?.request.file_types = types;
                    Ok(())
                }
            }
            fn SetFileTypeIndex(&self, ifiletype: u32) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    self.dialog.inner.SetFileTypeIndex(ifiletype)?;
                    self.dialog.state()?.request.file_type_index = ifiletype;
                    Ok(())
                }
            }
            fn GetFileTypeIndex(&self) -> Result<u32> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    if let Some(r) = self.dialog.result()? {
                        return Ok(r.index);
                    }
                    self.dialog.inner.GetFileTypeIndex()
                }
            }
            fn Advise(&self, pfde: Option<&IFileDialogEvents>) -> Result<u32> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    let sink = pfde.ok_or(E_POINTER)?.clone();
                    let cookie = self.dialog.inner.Advise(pfde)?;
                    let previous = self.dialog.state()?.events.insert(cookie, sink);
                    drop(previous);
                    Ok(cookie)
                }
            }
            fn Unadvise(&self, dwcookie: u32) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    self.dialog.inner.Unadvise(dwcookie)?;
                    let removed = self.dialog.state()?.events.remove(&dwcookie);
                    drop(removed);
                    Ok(())
                }
            }
            fn SetOptions(&self, fos: FILEOPENDIALOGOPTIONS) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    self.dialog.inner.SetOptions(fos)?;
                    self.dialog.state()?.request.options = fos.0;
                    Ok(())
                }
            }
            fn GetOptions(&self) -> Result<FILEOPENDIALOGOPTIONS> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe { self.dialog.inner.GetOptions() }
            }
            fn SetDefaultFolder(&self, psi: Option<&IShellItem>) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    self.dialog.inner.SetDefaultFolder(psi)?;
                    let folder = psi.map(items::path).transpose();
                    let mut state = self.dialog.state()?;
                    state.default_folder = folder.map_err(|_| ());
                    Ok(())
                }
            }
            fn SetFolder(&self, psi: Option<&IShellItem>) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    self.dialog.inner.SetFolder(psi)?;
                    let folder = psi.map(items::path).transpose();
                    let mut state = self.dialog.state()?;
                    state.folder = folder.map_err(|_| ());
                    Ok(())
                }
            }
            fn GetFolder(&self) -> Result<IShellItem> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    if let Some(r) = self.dialog.result()? {
                        return Ok(r.folder.clone());
                    }
                    self.dialog.inner.GetFolder()
                }
            }
            fn GetCurrentSelection(&self) -> Result<IShellItem> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    if let Some(r) = self.dialog.result()? {
                        return Ok(r.first.clone());
                    }
                    self.dialog.inner.GetCurrentSelection()
                }
            }
            fn SetFileName(&self, pszname: &PCWSTR) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    let text = read_text(*pszname)?;
                    self.dialog.inner.SetFileName(*pszname)?;
                    self.dialog.state()?.request.initial_file_name = text;
                    Ok(())
                }
            }
            fn GetFileName(&self) -> Result<PWSTR> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    if let Some(r) = self.dialog.result()? {
                        return SHStrDupW(&r.name);
                    }
                    self.dialog.inner.GetFileName()
                }
            }
            fn SetTitle(&self, psztitle: &PCWSTR) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    let text = read_text(*psztitle)?;
                    self.dialog.inner.SetTitle(*psztitle)?;
                    self.dialog.state()?.request.title = Some(text);
                    Ok(())
                }
            }
            fn SetOkButtonLabel(&self, psztext: &PCWSTR) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    let text = read_text(*psztext)?;
                    self.dialog.inner.SetOkButtonLabel(*psztext)?;
                    self.dialog.state()?.request.ok_label = Some(text);
                    Ok(())
                }
            }
            fn SetFileNameLabel(&self, pszlabel: &PCWSTR) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    let text = read_text(*pszlabel)?;
                    self.dialog.inner.SetFileNameLabel(*pszlabel)?;
                    self.dialog.state()?.request.file_name_label = Some(text);
                    Ok(())
                }
            }
            fn GetResult(&self) -> Result<IShellItem> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    if let Some(r) = self.dialog.result()? {
                        return Ok(r.first.clone());
                    }
                    self.dialog.inner.GetResult()
                }
            }
            fn AddPlace(&self, psi: Option<&IShellItem>, fdap: FDAP) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe { self.dialog.inner.AddPlace(psi, fdap) }
            }
            fn SetDefaultExtension(&self, pszdefaultextension: &PCWSTR) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    let text = read_text(*pszdefaultextension)?;
                    self.dialog
                        .inner
                        .SetDefaultExtension(*pszdefaultextension)?;
                    self.dialog.state()?.request.default_ext = Some(text);
                    Ok(())
                }
            }
            fn Close(&self, hr: HRESULT) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe { self.dialog.inner.Close(hr) }
            }
            fn SetClientGuid(&self, guid: *const GUID) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe { self.dialog.inner.SetClientGuid(guid) }
            }
            fn ClearClientData(&self) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe { self.dialog.inner.ClearClientData() }
            }
            fn SetFilter(&self, pfilter: Option<&IShellItemFilter>) -> Result<()> {
                // SAFETY: COM supplies live input buffers and interfaces through this synchronous STA call.
                unsafe {
                    self.dialog.inner.SetFilter(pfilter)?;
                    self.dialog.state()?.has_custom_shell_filter = pfilter.is_some();
                    Ok(())
                }
            }
        }
        impl IFileDialog2_Impl for $ty {
            forward!(IFileDialog2,
                SetCancelButtonLabel(pszlabel: &PCWSTR => *pszlabel) -> Result<()>;
                SetNavigationRoot(psi: Option<&IShellItem>) -> Result<()>;
            );
        }
        impl IOleWindow_Impl for $ty {
            forward!(IOleWindow,
                GetWindow() -> Result<HWND>;
                ContextSensitiveHelp(fentermode: BOOL) -> Result<()>;
            );
        }
        impl IFileDialogCustomize_Impl for $ty {
            forward!(IFileDialogCustomize,
                EnableOpenDropDown(dwidctl: u32) -> Result<()>;
                AddMenu(dwidctl: u32, pszlabel: &PCWSTR => *pszlabel) -> Result<()>;
                AddPushButton(dwidctl: u32, pszlabel: &PCWSTR => *pszlabel) -> Result<()>;
                AddComboBox(dwidctl: u32) -> Result<()>;
                AddRadioButtonList(dwidctl: u32) -> Result<()>;
                AddCheckButton(dwidctl: u32, pszlabel: &PCWSTR => *pszlabel, bchecked: BOOL) -> Result<()>;
                AddEditBox(dwidctl: u32, psztext: &PCWSTR => *psztext) -> Result<()>;
                AddSeparator(dwidctl: u32) -> Result<()>;
                AddText(dwidctl: u32, psztext: &PCWSTR => *psztext) -> Result<()>;
                SetControlLabel(dwidctl: u32, pszlabel: &PCWSTR => *pszlabel) -> Result<()>;
                GetControlState(dwidctl: u32) -> Result<CDCONTROLSTATEF>;
                SetControlState(dwidctl: u32, dwstate: CDCONTROLSTATEF) -> Result<()>;
                GetEditBoxText(dwidctl: u32) -> Result<*mut u16>;
                SetEditBoxText(dwidctl: u32, psztext: &PCWSTR => *psztext) -> Result<()>;
                GetCheckButtonState(dwidctl: u32) -> Result<BOOL>;
                SetCheckButtonState(dwidctl: u32, bchecked: BOOL) -> Result<()>;
                AddControlItem(dwidctl: u32, dwiditem: u32, pszlabel: &PCWSTR => *pszlabel) -> Result<()>;
                RemoveControlItem(dwidctl: u32, dwiditem: u32) -> Result<()>;
                RemoveAllControlItems(dwidctl: u32) -> Result<()>;
                GetControlItemState(dwidctl: u32, dwiditem: u32) -> Result<CDCONTROLSTATEF>;
                SetControlItemState(dwidctl: u32, dwiditem: u32, dwstate: CDCONTROLSTATEF) -> Result<()>;
                GetSelectedControlItem(dwidctl: u32) -> Result<u32>;
                SetSelectedControlItem(dwidctl: u32, dwiditem: u32) -> Result<()>;
                StartVisualGroup(dwidctl: u32, pszlabel: &PCWSTR => *pszlabel) -> Result<()>;
                EndVisualGroup() -> Result<()>;
                MakeProminent(dwidctl: u32) -> Result<()>;
                SetControlItemText(dwidctl: u32, dwiditem: u32, pszlabel: &PCWSTR => *pszlabel) -> Result<()>;
            );
        }
    };
}
common!(ProxyFileSaveDialog_Impl, IFileSaveDialog);
common!(ProxyFileOpenDialog_Impl, IFileOpenDialog);

impl IFileSaveDialog_Impl for ProxyFileSaveDialog_Impl {
    forward!(IFileSaveDialog,
        SetSaveAsItem(psi: Option<&IShellItem>) -> Result<()>;
        SetProperties(pstore: Option<&PropertiesSystem::IPropertyStore>) -> Result<()>;
        SetCollectedProperties(plist: Option<&PropertiesSystem::IPropertyDescriptionList>, fappenddefault: BOOL) -> Result<()>;
        GetProperties() -> Result<PropertiesSystem::IPropertyStore>;
        ApplyProperties(psi: Option<&IShellItem>, pstore: Option<&PropertiesSystem::IPropertyStore>, hwnd: HWND, psink: Option<&IFileOperationProgressSink>) -> Result<()>;
    );
}
impl IFileOpenDialog_Impl for ProxyFileOpenDialog_Impl {
    fn GetResults(&self) -> Result<IShellItemArray> {
        if let Some(r) = self.dialog.result()? {
            return r.array.clone().ok_or_else(|| E_FAIL.into());
        }
        // SAFETY: same-apartment delegation after native fallback.
        unsafe { self.dialog.inner.cast::<IFileOpenDialog>()?.GetResults() }
    }
    fn GetSelectedItems(&self) -> Result<IShellItemArray> {
        if let Some(r) = self.dialog.result()? {
            return r.array.clone().ok_or_else(|| E_FAIL.into());
        }
        // SAFETY: same-apartment delegation after native fallback.
        unsafe {
            self.dialog
                .inner
                .cast::<IFileOpenDialog>()?
                .GetSelectedItems()
        }
    }
}

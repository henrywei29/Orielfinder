//! Only the browser/document/view chain used by the Shell is implemented.
use super::Listener;
use std::{ffi::c_void, sync::Arc, time::Instant};
use windows::{
    core::{implement, IUnknownImpl, Interface, Result, BSTR, GUID, HRESULT, PCWSTR, VARIANT},
    Win32::{
        Foundation::{
            BOOL, E_NOINTERFACE, E_NOTIMPL, E_POINTER, HWND, LPARAM, RECT, SHANDLE_PTR,
            VARIANT_BOOL,
        },
        System::{Com::*, Ole::IOleWindow_Impl},
        UI::{
            Controls::LPFNSVADDPROPSHEETPAGE,
            Shell::{Common::ITEMIDLIST, *},
            WindowsAndMessaging::MSG,
        },
    },
};

#[implement(IWebBrowserApp, IServiceProvider, IShellView)]
pub(super) struct View(pub(super) Arc<Listener>);

macro_rules! unsupported {
    ($($method:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {
        $(fn $method(&self, $($arg: $ty),*) -> Result<$ret> { Err(E_NOTIMPL.into()) })*
    };
}

impl IDispatch_Impl for View_Impl {
    unsupported! {
        GetTypeInfoCount() -> u32;
        GetTypeInfo(_index: u32, _locale: u32) -> ITypeInfo;
        GetIDsOfNames(_iid: *const GUID, _names: *const PCWSTR, _count: u32, _locale: u32, _ids: *mut i32) -> ();
        Invoke(_id: i32, _iid: *const GUID, _locale: u32, _flags: DISPATCH_FLAGS, _params: *const DISPPARAMS, _result: *mut VARIANT, _ex: *mut EXCEPINFO, _arg: *mut u32) -> ();
    }
}

impl IWebBrowser_Impl for View_Impl {
    fn Document(&self) -> Result<IDispatch> {
        // Leave delivery and diagnostics to the STA pump, outside the COM call.
        if self.0.contacted.set(Instant::now()).is_ok() {
            self.0.wake();
        }
        self.Application()
    }
    fn Application(&self) -> Result<IDispatch> {
        Ok(self.to_interface::<IWebBrowserApp>().into())
    }
    fn Parent(&self) -> Result<IDispatch> {
        self.Application()
    }
    fn Container(&self) -> Result<IDispatch> {
        self.Application()
    }
    fn LocationName(&self) -> Result<BSTR> {
        Ok(BSTR::new())
    }
    fn LocationURL(&self) -> Result<BSTR> {
        Ok(BSTR::new())
    }
    fn Busy(&self) -> Result<VARIANT_BOOL> {
        Ok(VARIANT_BOOL(0))
    }
    unsupported! {
        GoBack() -> ();
        GoForward() -> ();
        GoHome() -> ();
        GoSearch() -> ();
        Navigate(_url: &BSTR, _flags: *const VARIANT, _target: *const VARIANT, _data: *const VARIANT, _headers: *const VARIANT) -> ();
        Refresh() -> ();
        Refresh2(_level: *const VARIANT) -> ();
        Stop() -> ();
        TopLevelContainer() -> VARIANT_BOOL;
        Type() -> BSTR;
        Left() -> i32;
        SetLeft(_left: i32) -> ();
        Top() -> i32;
        SetTop(_top: i32) -> ();
        Width() -> i32;
        SetWidth(_width: i32) -> ();
        Height() -> i32;
        SetHeight(_height: i32) -> ();
    }
}

impl IWebBrowserApp_Impl for View_Impl {
    // A real HWND would let the caller show and activate our hidden window.
    fn HWND(&self) -> Result<SHANDLE_PTR> {
        Ok(SHANDLE_PTR(0))
    }
    fn Visible(&self) -> Result<VARIANT_BOOL> {
        Ok(VARIANT_BOOL(0))
    }
    fn Quit(&self) -> Result<()> {
        Ok(())
    }
    unsupported! {
        ClientToWindow(_x: *mut i32, _y: *mut i32) -> ();
        PutProperty(_name: &BSTR, _value: &VARIANT) -> ();
        GetProperty(_name: &BSTR) -> VARIANT;
        Name() -> BSTR;
        FullName() -> BSTR;
        Path() -> BSTR;
        SetVisible(_value: VARIANT_BOOL) -> ();
        StatusBar() -> VARIANT_BOOL;
        SetStatusBar(_value: VARIANT_BOOL) -> ();
        StatusText() -> BSTR;
        SetStatusText(_text: &BSTR) -> ();
        ToolBar() -> i32;
        SetToolBar(_value: i32) -> ();
        MenuBar() -> VARIANT_BOOL;
        SetMenuBar(_value: VARIANT_BOOL) -> ();
        FullScreen() -> VARIANT_BOOL;
        SetFullScreen(_value: VARIANT_BOOL) -> ();
    }
}

impl IServiceProvider_Impl for View_Impl {
    fn QueryService(
        &self,
        service: *const GUID,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        const FOLDER_VIEW: GUID = GUID::from_u128(0xcde725b0_ccc9_4519_917e_325d72fab4ce);
        if out.is_null() || service.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: COM supplies live GUIDs and a writable output. Transfer one owned reference.
        unsafe {
            *out = std::ptr::null_mut();
            if *service != FOLDER_VIEW || *iid != IShellView::IID {
                return Err(E_NOINTERFACE.into());
            }
            *out = self.to_interface::<IShellView>().into_raw();
        }
        Ok(())
    }
}

impl IOleWindow_Impl for View_Impl {
    unsupported! {
        GetWindow() -> HWND;
        ContextSensitiveHelp(_enter: BOOL) -> ();
    }
}

impl IShellView_Impl for View_Impl {
    fn SelectItem(&self, child: *const ITEMIDLIST, flags: u32) -> Result<()> {
        if child.is_null() || flags & SVSI_SELECT.0 as u32 == 0 {
            return Ok(());
        }
        // SAFETY: COM lends this packed PIDL for the call. Only copy its bytes here.
        let bytes = unsafe {
            // Reject empty or nested PIDLs before they can clear an earlier selection.
            let size = ILGetSize(Some(child)) as usize;
            if size <= 2 || !std::ptr::eq(ILFindLastID(child), child) {
                return Ok(());
            }
            std::slice::from_raw_parts(child.cast::<u8>(), size).to_vec()
        };
        let mut batch = self.0.batch.lock().unwrap_or_else(|e| e.into_inner());
        if flags & SVSI_DESELECTOTHERS.0 as u32 != 0 {
            batch.children.clear();
        }
        batch.children.push(bytes);
        batch.last = Some(Instant::now());
        drop(batch);
        self.0.wake();
        Ok(())
    }

    fn TranslateAccelerator(&self, _: *const MSG) -> HRESULT {
        E_NOTIMPL
    }
    unsupported! {
        EnableModeless(_enable: BOOL) -> ();
        UIActivate(_state: u32) -> ();
        Refresh() -> ();
        CreateViewWindow(_previous: Option<&IShellView>, _settings: *const FOLDERSETTINGS, _browser: Option<&IShellBrowser>, _view: *const RECT) -> HWND;
        DestroyViewWindow() -> ();
        GetCurrentInfo() -> FOLDERSETTINGS;
        AddPropertySheetPages(_reserved: u32, _callback: LPFNSVADDPROPSHEETPAGE, _data: LPARAM) -> ();
        SaveViewState() -> ();
        GetItemObject(_item: &_SVGIO, _iid: *const GUID, _out: *mut *mut c_void) -> ();
    }
}

//! Name and help annotations augment the native HWND proxy without replacing its type,
//! children or Value/Text patterns. No UIAutomationCore or oleacc import.
use windows::{
    core::{Result, PCWSTR},
    Win32::{
        Foundation::HWND,
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
        UI::{
            Accessibility::{
                CLSID_AccPropServices, HelpText_Property_GUID, IAccPropServices, Name_Property_GUID,
            },
            WindowsAndMessaging::{CHILDID_SELF, OBJID_CLIENT},
        },
    },
};

pub(in crate::window) fn set(hwnd: HWND, name: &str) -> Result<()> {
    set_text(hwnd, Name_Property_GUID, name)
}

pub(in crate::window) fn help(hwnd: HWND, text: &str) -> Result<()> {
    set_text(hwnd, HelpText_Property_GUID, text)
}

fn set_text(hwnd: HWND, property: windows::core::GUID, text: &str) -> Result<()> {
    let wide: Vec<_> = text.encode_utf16().chain(Some(0)).collect();
    // SAFETY: called on the native child's COM-initialized UI thread, outside
    // APP/settings borrows. The service copies the terminated text. Keep no
    // apartment-bound interface alive beyond this call or COM uninitialization.
    unsafe {
        let service: IAccPropServices =
            CoCreateInstance(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER)?;
        service.SetHwndPropStr(
            hwnd,
            OBJID_CLIENT.0 as u32,
            CHILDID_SELF,
            property,
            PCWSTR(wide.as_ptr()),
        )
    }
}

pub(in crate::window) fn clear(hwnd: HWND) {
    // SAFETY: WM_DESTROY on the native child's UI thread, before DefSubclassProc
    // destroys its proxy. No holder borrow spans COM activation/annotation.
    unsafe {
        if let Ok(service) = CoCreateInstance::<_, IAccPropServices>(
            &CLSID_AccPropServices,
            None,
            CLSCTX_INPROC_SERVER,
        ) {
            let _ = service.ClearHwndProps(
                hwnd,
                OBJID_CLIENT.0 as u32,
                CHILDID_SELF,
                &[Name_Property_GUID, HelpText_Property_GUID],
            );
        }
    }
}

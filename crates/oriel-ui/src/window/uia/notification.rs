//! Optional Win10 1709 export. Resolve only from the already loaded, delayed
//! UIAutomationCore module; no loader work or UIA call in the toast producer.
use super::*;
use windows::{
    core::{w, BSTR},
    Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
};
pub(super) fn raise(link: &Arc<WindowLink>, text: &str) {
    type Raise = unsafe extern "system" fn(
        *mut std::ffi::c_void,
        NotificationKind,
        NotificationProcessing,
        *const u16,
        *const u16,
    ) -> HRESULT;
    // SAFETY: read-only lookup of an already loaded module after a positive
    // UIA listening query. Missing module/export is deliberately a no-op.
    let Some(symbol) = (unsafe {
        GetModuleHandleW(w!("UIAutomationCore.dll"))
            .ok()
            .and_then(|m| GetProcAddress(m, windows::core::s!("UiaRaiseNotificationEvent")))
    }) else {
        return;
    };
    // SAFETY: signature is the SDK's UiaRaiseNotificationEvent ABI; BSTR values
    // below remain owned and live throughout the synchronous call.
    let raise: Raise = unsafe { std::mem::transmute(symbol) };
    let Ok(root) = provider::get(link, Node::ROOT) else {
        return;
    };
    let text = BSTR::from(text);
    let activity = BSTR::from("OrielFolder.Toast");
    // SAFETY: live root, owned BSTRs, no APP/TLS/cache borrow across callout.
    let _ = unsafe {
        raise(
            windows::core::Interface::as_raw(&root),
            NotificationKind_Other,
            NotificationProcessing_ImportantMostRecent,
            text.as_ptr(),
            activity.as_ptr(),
        )
        .ok()
    };
}

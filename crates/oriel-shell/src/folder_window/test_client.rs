//! STA client shared with the isolated Dev process test.
use std::{
    path::Path,
    time::{Duration, Instant},
};
use windows::{
    core::{Interface, GUID, HSTRING, VARIANT},
    Win32::{
        System::{Com::*, Variant::InitVariantFromBuffer},
        UI::Shell::*,
    },
};

pub fn on_sta(run: impl FnOnce()) {
    // SAFETY: the test thread owns this apartment and drops all interfaces inside run.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap() };
    run();
    // SAFETY: balances the successful initialization above.
    unsafe { CoUninitialize() };
}

pub fn shell_view(dispatch: &IDispatch) -> IShellView {
    let app: IWebBrowserApp = dispatch.cast().unwrap();
    // SAFETY: local or marshalled proxies are used on their acquiring STA.
    unsafe {
        assert_eq!(app.HWND().unwrap().0, 0);
        let provider: IServiceProvider = app.Document().unwrap().cast().unwrap();
        let service = GUID::from_u128(0xcde725b0_ccc9_4519_917e_325d72fab4ce);
        provider.QueryService(&service).unwrap()
    }
}

pub fn find(folder: &Path, timeout: Duration) -> Option<IShellView> {
    // SAFETY: STA; the variant copies the complete PIDL before we free it.
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).unwrap();
        let mut pidl = std::ptr::null_mut();
        SHParseDisplayName(&HSTRING::from(folder), None, &mut pidl, 0, None).unwrap();
        let loc = InitVariantFromBuffer(pidl.cast(), ILGetSize(Some(pidl))).unwrap();
        CoTaskMemFree(Some(pidl.cast()));
        let start = Instant::now();
        loop {
            if let Ok(dispatch) = windows.FindWindowSW(
                &loc,
                &VARIANT::default(),
                SWC_BROWSER,
                &mut 0,
                SWFO_NEEDDISPATCH,
            ) {
                return Some(shell_view(&dispatch));
            }
            if start.elapsed() >= timeout {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

pub fn select(view: &IShellView, folder: &Path, name: &str, flags: u32) {
    // SAFETY: both PIDLs live through the synchronous call using the borrowed suffix.
    unsafe {
        let mut root = std::ptr::null_mut();
        let mut item = std::ptr::null_mut();
        SHParseDisplayName(&HSTRING::from(folder), None, &mut root, 0, None).unwrap();
        SHParseDisplayName(
            &HSTRING::from(folder.join(name).as_path()),
            None,
            &mut item,
            0,
            None,
        )
        .unwrap();
        let child = ILFindChild(root, item);
        assert!(!child.is_null());
        let result = view.SelectItem(child, flags);
        CoTaskMemFree(Some(item.cast()));
        CoTaskMemFree(Some(root.cast()));
        result.unwrap();
    }
}

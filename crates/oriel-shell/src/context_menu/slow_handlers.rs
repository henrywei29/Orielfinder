//! Shell extensions that Windows menus are built without, because they do not answer.
//! Directory Opus leaves out the same one for the same reason since version 12.31.
use std::sync::Once;
use windows::{
    core::{implement, GUID},
    Win32::{
        Foundation::E_ACCESSDENIED,
        System::Com::{CoRegisterActivationFilter, IActivationFilter, IActivationFilter_Impl},
    },
};

/// "iCloud Photos" stays registered while Photos is switched off in iCloud. Its program
/// then quits at once, and Windows waits half a minute for it on every file in iCloud.
const ICLOUD_PHOTOS: GUID = GUID::from_u128(0x1454bee1_ec6d_4d38_bcfd_1da1f91ba46e);

#[implement(IActivationFilter)]
struct SkipHandlers;

impl IActivationFilter_Impl for SkipHandlers_Impl {
    fn HandleActivation(&self, _kind: u32, class: *const GUID) -> windows::core::Result<GUID> {
        // SAFETY: COM passes a valid class id for the duration of the call.
        let class = unsafe { *class };
        if class == ICLOUD_PHOTOS {
            // Whatever the error here, the caller gets this one.
            Err(E_ACCESSDENIED.into())
        } else {
            Ok(class)
        }
    }
}

/// COM asks the filter before it starts any extension in this process. It accepts only
/// one filter, for as long as the process runs.
pub(super) fn skip() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        let filter: IActivationFilter = SkipHandlers.into();
        // Without the filter menus still work, only slowly.
        // SAFETY: The filter has no state, so any thread may call it, and it is never freed.
        let _ = unsafe { CoRegisterActivationFilter(&filter) };
        // COM goes on calling the filter without holding a reference to it.
        std::mem::forget(filter);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context_menu::native::Ole;
    use std::time::{Duration, Instant};
    use windows::{
        core::IUnknown,
        Win32::{System::Com::*, UI::Shell::ShellLink},
    };

    #[test]
    fn icloud_photos_is_refused_at_once_and_other_extensions_still_start() {
        // Written out again, so that a typo in `ICLOUD_PHOTOS` fails here.
        let icloud_photos = GUID::from("1454BEE1-EC6D-4D38-BCFD-1DA1F91BA46E");
        let _ole = Ole::init();
        // SAFETY: `Ole` keeps COM ready on this thread and the objects drop before it.
        unsafe {
            let started = Instant::now();
            let refused = CoCreateInstance::<_, IUnknown>(&icloud_photos, None, CLSCTX_ALL);
            assert_eq!(refused.unwrap_err().code(), E_ACCESSDENIED);
            assert!(started.elapsed() < Duration::from_secs(1));
            assert!(CoCreateInstance::<_, IUnknown>(&ShellLink, None, CLSCTX_ALL).is_ok());
        }
    }
}

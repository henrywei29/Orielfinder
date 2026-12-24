//! Preserve the OS language for Shell UI even when the app selects another language.
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::Globalization::*,
};

pub struct SystemUiLanguage {
    previous: Vec<u16>,
    id: u16,
    // Resource preferences belong to the calling thread.
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}
impl SystemUiLanguage {
    pub fn enter() -> Self {
        let mut count = 0;
        let mut size = 0;
        // SAFETY: size query, then caller-owned MULTI_SZ; no global settings are changed.
        let previous = unsafe {
            let _ = GetThreadPreferredUILanguages(
                MUI_LANGUAGE_NAME,
                &mut count,
                PWSTR::null(),
                &mut size,
            );
            let mut buffer = vec![0; size.max(2) as usize];
            if GetThreadPreferredUILanguages(
                MUI_LANGUAGE_NAME,
                &mut count,
                PWSTR(buffer.as_mut_ptr()),
                &mut size,
            )
            .is_err()
            {
                buffer = vec![0, 0];
            }
            buffer
        };
        let mut os = [0u16; 4096];
        size = os.len() as u32;
        // SAFETY: initialized bounded output; the list is consumed synchronously.
        let id = unsafe {
            let id = GetThreadUILanguage();
            if GetUserPreferredUILanguages(
                MUI_LANGUAGE_NAME,
                &mut count,
                PWSTR(os.as_mut_ptr()),
                &mut size,
            )
            .is_ok()
            {
                let _ = SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME, PCWSTR(os.as_ptr()), None);
            }
            SetThreadUILanguage(GetUserDefaultUILanguage());
            id
        };
        Self {
            previous,
            id,
            _thread: std::marker::PhantomData,
        }
    }
}
impl Drop for SystemUiLanguage {
    fn drop(&mut self) {
        // SAFETY: same thread, preserved double-NUL buffer, no retained pointers.
        unsafe {
            let _ = SetThreadPreferredUILanguages(
                MUI_LANGUAGE_NAME,
                PCWSTR(self.previous.as_ptr()),
                None,
            );
            SetThreadUILanguage(self.id);
        }
    }
}

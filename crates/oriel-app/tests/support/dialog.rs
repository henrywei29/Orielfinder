//! Clicks a button of a child process's own Win32 confirmation dialog.
#![allow(dead_code)]
use crate::support::Run;
use std::time::{Duration, Instant};
use windows::{
    core::w,
    Win32::{
        Foundation::{BOOL, HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::*,
    },
};

pub const PRIMARY: usize = 100;
pub const CANCEL: usize = 2;

pub fn confirm(run: &Run, button: usize) {
    unsafe extern "system" fn dialog(hwnd: HWND, out: LPARAM) -> BOOL {
        let mut class = [0u16; 16];
        // SAFETY: EnumWindows passes live windows; `out` is the caller's (pid, found) pair.
        unsafe {
            let found = &mut *(out.0 as *mut (u32, Option<HWND>));
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let n = GetClassNameW(hwnd, &mut class) as usize;
            if pid == found.0
                && IsWindowVisible(hwnd).as_bool()
                && class[..n] == *w!("#32770").as_wide()
            {
                found.1 = Some(hwnd);
            }
        }
        true.into()
    }
    const TDM_CLICK_BUTTON: u32 = WM_USER + 102;
    let start = Instant::now();
    let mut pressed = false;
    loop {
        let mut found = (run.child.id(), None::<HWND>);
        // SAFETY: `found` outlives the synchronous enumeration.
        unsafe {
            let _ = EnumWindows(Some(dialog), LPARAM(&mut found as *mut _ as isize));
            if let Some(hwnd) = found.1 {
                PostMessageW(hwnd, TDM_CLICK_BUTTON, WPARAM(button), LPARAM(0)).unwrap();
                pressed = true;
            } else if pressed {
                return;
            }
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no confirmation");
        std::thread::sleep(Duration::from_millis(20));
    }
}

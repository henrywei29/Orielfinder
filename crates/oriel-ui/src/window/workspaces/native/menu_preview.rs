//! Drive only the thread's own popup. Do not move the cursor or inject input.
use super::*;
use std::{cell::RefCell, time::Duration};
use windows::Win32::System::Threading::GetCurrentThreadId;

const TIMER: usize = 30;
const MNEMONIC: usize = 0xe000;
const FIRST_SUBMENU: usize = 2;

struct MenuPreview {
    root: HMENU,
    submenu: Option<HMENU>,
    preview: Preview,
    start: Instant,
    requested: bool,
    shown: Option<Instant>,
}

thread_local! {
    static ACTIVE: RefCell<Option<MenuPreview>> = const { RefCell::new(None) };
}

pub(super) fn begin(owner: HWND, root: HMENU, preview: &Preview) -> Option<usize> {
    // SAFETY: root owns any submenu. The callback runs on this UI thread.
    let (timer, submenu) = unsafe {
        let submenu = GetSubMenu(root, FIRST_SUBMENU as i32);
        (
            SetTimer(owner, TIMER, 16, Some(tick)),
            (!submenu.is_invalid()).then_some(submenu),
        )
    };
    if timer == 0 {
        return None;
    }
    ACTIVE.with_borrow_mut(|slot| {
        *slot = Some(MenuPreview {
            root,
            submenu,
            preview: Preview {
                what: preview.what,
                ms: preview.ms,
                diag: preview.diag.clone(),
            },
            start: Instant::now(),
            requested: false,
            shown: None,
        })
    });
    Some(timer)
}

pub(super) fn end(owner: HWND, timer: usize) {
    // SAFETY: stops this preview timer on the owning thread.
    let _ = unsafe { KillTimer(owner, timer) };
    ACTIVE.with_borrow_mut(|slot| *slot = None);
}

pub(in crate::window) fn menu_char(wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    ACTIVE.with_borrow(|slot| {
        let state = slot.as_ref()?;
        (state.requested && wp.0 & 0xffff == MNEMONIC && lp.0 == state.root.0 as isize).then_some(
            LRESULT(((MNC_EXECUTE as usize) << 16 | FIRST_SUBMENU) as isize),
        )
    })
}

unsafe extern "system" fn tick(owner: HWND, _: u32, _: usize, _: u32) {
    let close = ACTIVE.with_borrow_mut(|slot| {
        let Some(state) = slot.as_mut() else {
            return false;
        };
        if let Some(shown) = state.shown {
            return shown.elapsed() >= Duration::from_millis(state.preview.ms.into());
        }
        if let Some(submenu) = state.submenu {
            if let Some(hwnd) = popup_window(submenu) {
                state.preview.record(hwnd);
                state.shown = Some(Instant::now());
                return false;
            }
        }
        if let Some(hwnd) = popup_window(state.root) {
            if state.submenu.is_none() || state.start.elapsed() >= Duration::from_millis(500) {
                state.preview.record(hwnd);
                state.shown = Some(Instant::now());
            } else if !state.requested {
                state.requested = true;
                // SAFETY: posts an owner-local menu mnemonic. User input and
                // the physical cursor are untouched.
                let _ = unsafe { PostMessageW(owner, WM_CHAR, WPARAM(MNEMONIC), LPARAM(1)) };
            }
            false
        } else {
            state.start.elapsed() >= Duration::from_millis(500)
        }
    });
    if close {
        // SAFETY: only exits the active menu loop on this thread.
        let _ = unsafe { EndMenu() };
    }
}

fn popup_window(menu: HMENU) -> Option<HWND> {
    let mut item = RECT::default();
    // SAFETY: HWND is discovered by User32 for the displayed popup. Both
    // rectangles and the enumeration context live through synchronous calls.
    unsafe {
        GetMenuItemRect(None, menu, 0, &mut item).ok()?;
        let mut found = (item, HWND::default());
        let _ = EnumThreadWindows(
            GetCurrentThreadId(),
            Some(find),
            LPARAM((&mut found as *mut (RECT, HWND)) as isize),
        );
        (!found.1.is_invalid()).then_some(found.1)
    }
}

unsafe extern "system" fn find(hwnd: HWND, lp: LPARAM) -> BOOL {
    // SAFETY: synchronous enumeration passes the stack context from popup_window.
    unsafe {
        let (item, found) = &mut *(lp.0 as *mut (RECT, HWND));
        let mut name = [0u16; 8];
        let mut rect = RECT::default();
        if IsWindowVisible(hwnd).as_bool()
            && GetClassNameW(hwnd, &mut name) == 6
            && name[..6] == [35, 51, 50, 55, 54, 56] // #32768, the system menu class.
            && GetWindowRect(hwnd, &mut rect).is_ok()
            && rect.left <= item.left && rect.top <= item.top
            && rect.right >= item.right && rect.bottom >= item.bottom
        {
            *found = hwnd;
            BOOL(0)
        } else {
            BOOL(1)
        }
    }
}

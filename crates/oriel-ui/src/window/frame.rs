//! Shared main/settings custom frame: resize, system menu, caption buttons and Snap.
use super::*;

fn change<R>(
    hwnd: HWND,
    paint: bool,
    f: impl FnOnce(&mut Option<Hit>, &mut Option<Hit>) -> R,
) -> Option<R> {
    if file_dialog_picker::THREAD.get() {
        let before = file_dialog_picker::CAPTION.get();
        let (mut hover, mut pressed) = before;
        let result = f(&mut hover, &mut pressed);
        if before != (hover, pressed) {
            file_dialog_picker::CAPTION.set((hover, pressed));
            invalidate(hwnd);
        }
        Some(result)
    } else if settings_window::THREAD.get() {
        settings_window::with(|s| {
            let before = (s.hover_caption, s.pressed_caption);
            let result = f(&mut s.hover_caption, &mut s.pressed_caption);
            if before != (s.hover_caption, s.pressed_caption) {
                s.dirty = true;
                if paint {
                    s.paint();
                } else {
                    invalidate(hwnd);
                }
            }
            result
        })
    } else {
        with_app(|a| {
            let before = (a.hover, a.pressed);
            let result = f(&mut a.hover, &mut a.pressed);
            if before != (a.hover, a.pressed) {
                a.dirty = true;
                if paint {
                    a.paint();
                } else {
                    invalidate(hwnd);
                }
            }
            result
        })
    }
}
pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_NCCALCSIZE if wp.0 != 0 => {
            if FULLSCREEN.get() {
                return Some(LRESULT(0));
            }
            // SAFETY: Win32 supplies NCCALCSIZE_PARAMS for this synchronous callback.
            let result = unsafe {
                let params = lp.0 as *mut NCCALCSIZE_PARAMS;
                let original = (*params).rgrc[0];
                let result = default_proc(hwnd, msg, wp, lp);
                (*params).rgrc[0].top = if IsZoomed(hwnd).as_bool() {
                    original.top + ((*params).rgrc[0].left - original.left).max(0)
                } else {
                    original.top
                };
                result
            };
            return Some(result);
        }
        WM_NCHITTEST => return Some(nc_hit(hwnd, wp, lp)),
        WM_NCRBUTTONDOWN if wp.0 as u32 == HTCAPTION => {}
        WM_NCRBUTTONUP if wp.0 as u32 == HTCAPTION => system_menu(hwnd, screen_point(lp)),
        WM_CONTEXTMENU if lp.0 != -1 && nc_hit(hwnd, WPARAM(0), lp).0 as u32 == HTCAPTION => {
            system_menu(hwnd, screen_point(lp))
        }
        WM_NCLBUTTONDBLCLK if wp.0 as u32 == HTCAPTION => {
            if !FULLSCREEN.get() {
                toggle_maximize(hwnd);
            }
        }
        WM_SYSCOMMAND
            if FULLSCREEN.get()
                && matches!(wp.0 as u32 & 0xfff0, SC_SIZE | SC_MOVE | SC_MAXIMIZE) => {}
        WM_NCMOUSEMOVE | WM_NCMOUSELEAVE => {
            let hover = if msg == WM_NCMOUSEMOVE {
                hit_from_native(wp.0)
            } else {
                None
            };
            change(hwnd, false, |h, p| {
                *h = hover;
                if msg == WM_NCMOUSELEAVE {
                    *p = None;
                }
            });
            return Some(default_proc(hwnd, msg, wp, lp));
        }
        WM_NCLBUTTONDOWN if hit_from_native(wp.0).is_some() => {
            change(hwnd, true, |h, p| {
                *p = hit_from_native(wp.0);
                *h = *p;
            });
        }
        WM_NCLBUTTONUP if hit_from_native(wp.0).is_some() => {
            let hit = hit_from_native(wp.0);
            let pressed = change(hwnd, false, |_, p| p.take()).flatten();
            if pressed == hit || hit == Some(Hit::Maximize) {
                match hit {
                    Some(Hit::Minimize) => {
                        // SAFETY: UI-owned HWND, all state borrows have ended.
                        unsafe {
                            let _ = ShowWindow(hwnd, SW_MINIMIZE);
                        }
                    }
                    Some(Hit::Maximize) => toggle_maximize(hwnd),
                    Some(Hit::Close) => post_close(hwnd),
                    _ => {}
                }
            }
        }
        WM_ERASEBKGND => return Some(LRESULT(1)),
        _ => return None,
    }
    Some(LRESULT(0))
}

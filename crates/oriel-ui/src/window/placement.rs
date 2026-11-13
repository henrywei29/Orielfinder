//! Restore at creation, in DIPs; GetWindowPlacement normal rect survives minimize/maximize.
use oriel_core::settings::Placement;
use windows::{
    core::Result,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};

fn work(monitor: HMONITOR) -> MONITORINFO {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: live monitor handle from MonitorFromRect/Window, writable stack info.
    unsafe {
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    info
}
fn dpi(monitor: HMONITOR) -> f64 {
    let (mut x, mut y) = (96, 96);
    // SAFETY: query-only monitor DPI; initialized stack outputs, no retained pointers.
    unsafe {
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_err() {
            x = GetDpiForSystem().max(96);
        }
    }
    x.max(96) as f64 / 96.0
}

fn thumb_bench_bounds(work: RECT, frame: [i32; 2]) -> RECT {
    let width = (work.right - work.left).max(1);
    let height = (work.bottom - work.top).max(1);
    let w = 1920i32.saturating_add(frame[0].max(0)).min(width);
    let h = 1080i32.saturating_add(frame[1].max(0)).min(height);
    let left = work.left + (width - w) / 2;
    let top = work.top + (height - h) / 2;
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}
/// Bench-only client sizing after frame recalculation and before graphics/state
/// creation. Uses actual non-client extents, never modifies caption geometry.
pub fn size_for_thumb_bench(hwnd: HWND) -> Result<()> {
    // SAFETY: newly created UI-thread HWND, initialized stack output rectangles.
    unsafe {
        let mut outer = RECT::default();
        let mut client = RECT::default();
        GetWindowRect(hwnd, &mut outer)?;
        GetClientRect(hwnd, &mut client)?;
        let frame = [
            (outer.right - outer.left) - (client.right - client.left),
            (outer.bottom - outer.top) - (client.bottom - client.top),
        ];
        let bounds = thumb_bench_bounds(
            work(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)).rcWork,
            frame,
        );
        SetWindowPos(
            hwnd,
            HWND::default(),
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )?;
    }
    Ok(())
}

pub(crate) fn miller_resize_bounds(hwnd: HWND, dpi: f32) -> Option<(i32, i32, i32)> {
    // SAFETY: query only, own live HWND and initialized stack outputs.
    unsafe {
        if IsZoomed(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;
        let current = rect.right.checked_sub(rect.left)?;
        let maximum = work(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST))
            .rcWork
            .right
            .checked_sub(rect.left)?;
        let minimum = (480.0 * dpi / 96.0).round() as i32;
        (maximum >= minimum).then_some((current, minimum, maximum))
    }
}

pub(crate) fn resize_miller_window(hwnd: HWND, width: i32) -> Result<()> {
    let mut bounds = RECT::default();
    // SAFETY: called with APP borrow released; sizing may dispatch messages.
    unsafe {
        GetWindowRect(hwnd, &mut bounds)?;
        if width != bounds.right - bounds.left {
            SetWindowPos(
                hwnd,
                HWND::default(),
                0,
                0,
                width,
                bounds.bottom - bounds.top,
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
            )?;
        }
    }
    Ok(())
}

pub fn restore(p: Option<Placement>) -> Option<(RECT, bool)> {
    let p = p?;
    // Screen origin remains in physical coordinates; offsets and dimensions are
    // DIPs. This avoids scaling the distance between monitors with different DPI.
    let hint = RECT {
        left: p.x as i32,
        top: p.y as i32,
        right: (p.x as i32).saturating_add(1),
        bottom: (p.y as i32).saturating_add(1),
    };
    // SAFETY: stack hint rectangle; returns the nearest visible monitor even if removed.
    let monitor = unsafe { MonitorFromRect(&hint, MONITOR_DEFAULTTONEAREST) };
    let info = work(monitor);
    let scale = dpi(monitor);
    let w = info.rcWork;
    let dip_work = [
        w.left as f64,
        w.top as f64,
        w.left as f64 + (w.right - w.left) as f64 / scale,
        w.top as f64 + (w.bottom - w.top) as f64 / scale,
    ];
    let p = p.clamp(dip_work);
    let left = w.left + ((p.x - w.left as f64) * scale).round() as i32;
    let top = w.top + ((p.y - w.top as f64) * scale).round() as i32;
    Some((
        RECT {
            left,
            top,
            right: left + (p.width * scale).round() as i32,
            bottom: top + (p.height * scale).round() as i32,
        },
        p.maximized,
    ))
}

pub fn capture(hwnd: HWND) -> Result<Placement> {
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: own live window; GetWindowPlacement writes initialized stack storage.
    unsafe {
        GetWindowPlacement(hwnd, &mut placement)?;
    }
    let mut rect = placement.rcNormalPosition;
    // SAFETY: own live HWND, nearest monitor lookup only.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let info = work(monitor);
    let scale = dpi(monitor);
    // WINDOWPLACEMENT uses workspace coordinates for this non-tool window.
    rect.left += info.rcWork.left - info.rcMonitor.left;
    rect.top += info.rcWork.top - info.rcMonitor.top;
    rect.right += info.rcWork.left - info.rcMonitor.left;
    rect.bottom += info.rcWork.top - info.rcMonitor.top;
    Ok(Placement {
        x: info.rcWork.left as f64 + (rect.left - info.rcWork.left) as f64 / scale,
        y: info.rcWork.top as f64 + (rect.top - info.rcWork.top) as f64 / scale,
        width: (rect.right - rect.left) as f64 / scale,
        height: (rect.bottom - rect.top) as f64 / scale,
        maximized: placement.showCmd == SW_SHOWMAXIMIZED.0 as u32
            || (placement.showCmd == SW_SHOWMINIMIZED.0 as u32
                && placement.flags.contains(WPF_RESTORETOMAXIMIZED)),
    })
}

#[cfg(test)]
mod bench_tests {
    use super::*;
    #[test]
    fn client_target_includes_frame_and_caps_to_work_area() {
        let r = thumb_bench_bounds(
            RECT {
                left: -2560,
                top: 0,
                right: 0,
                bottom: 1440,
            },
            [16, 8],
        );
        assert_eq!((r.right - r.left - 16, r.bottom - r.top - 8), (1920, 1080));
        assert!(r.left >= -2560 && r.right <= 0);
        let r = thumb_bench_bounds(
            RECT {
                left: 0,
                top: 0,
                right: 1366,
                bottom: 728,
            },
            [0, 0],
        );
        assert_eq!((r.right, r.bottom), (1366, 728));
    }
}

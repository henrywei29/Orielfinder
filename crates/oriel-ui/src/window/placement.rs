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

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

pub(crate) fn work(monitor: HMONITOR) -> MONITORINFO {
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
pub(super) fn dpi(monitor: HMONITOR) -> f64 {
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
    if super::FULLSCREEN.get() {
        return None;
    }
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
    restore_impl(p?, false)
}

pub(super) fn restore_visible(p: Option<Placement>) -> Option<(RECT, bool)> {
    restore_impl(p?, true)
}

fn restore_impl(p: Placement, visible_only: bool) -> Option<(RECT, bool)> {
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
    if visible_only {
        let left = w
            .left
            .saturating_add(((p.x - w.left as f64) * scale).round() as i32);
        let top = w
            .top
            .saturating_add(((p.y - w.top as f64) * scale).round() as i32);
        let saved = RECT {
            left,
            top,
            right: left.saturating_add(((p.width * scale).round() as i32).max(1)),
            bottom: top.saturating_add(((p.height * scale).round() as i32).max(1)),
        };
        // SAFETY: stack rectangle; query only. No intersection means the
        // saved window is off-screen (e.g. the monitor was disconnected).
        if unsafe { MonitorFromRect(&saved, MONITOR_DEFAULTTONULL) }.is_invalid() {
            return None;
        }
    }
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

/// Source window state for a Ctrl+N placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceState {
    Normal,
    Minimized,
    Maximized,
}

/// Ctrl+N placement (01 §新建窗口, 02 §3.9): the source's size (at least
/// 400 × 300 DIP), offset `round(30 × dpi / 96)` px right / down, clamped to the
/// work area — shrink first, then move. A minimized / maximized source keeps
/// the default placement (`None`). Rects are `[left, top, right, bottom]`.
pub(crate) fn new_window_rect(
    source: [i32; 4],
    state: SourceState,
    dpi: u32,
    work: [i32; 4],
) -> Option<[i32; 4]> {
    if state != SourceState::Normal {
        return None;
    }
    let scale = dpi.max(96) as f64 / 96.0;
    let offset = (30.0 * scale).round() as i32;
    let min_w = (400.0 * scale).round() as i32;
    let min_h = (300.0 * scale).round() as i32;
    let work_w = (work[2] - work[0]).max(1);
    let work_h = (work[3] - work[1]).max(1);
    let w = (source[2] - source[0]).max(min_w).min(work_w);
    let h = (source[3] - source[1]).max(min_h).min(work_h);
    let x = (source[0] + offset).clamp(work[0], work[2] - w);
    let y = (source[1] + offset).clamp(work[1], work[3] - h);
    Some([x, y, x + w, y + h])
}

/// Ctrl+N bounds from a live source window (its monitor's work area).
pub(crate) fn new_window_bounds(hwnd: HWND) -> Option<RECT> {
    // SAFETY: query only, own live HWND and initialized stack outputs.
    unsafe {
        let state = if IsIconic(hwnd).as_bool() {
            SourceState::Minimized
        } else if IsZoomed(hwnd).as_bool() {
            SourceState::Maximized
        } else {
            SourceState::Normal
        };
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;
        let w = work(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)).rcWork;
        let r = new_window_rect(
            [rect.left, rect.top, rect.right, rect.bottom],
            state,
            GetDpiForWindow(hwnd),
            [w.left, w.top, w.right, w.bottom],
        )?;
        Some(RECT {
            left: r[0],
            top: r[1],
            right: r[2],
            bottom: r[3],
        })
    }
}

#[cfg(test)]
mod new_window_tests {
    use super::*;
    const WORK: [i32; 4] = [0, 0, 1920, 1040];
    #[test]
    fn offset_scales_with_dpi_and_keeps_the_size() {
        assert_eq!(
            new_window_rect([100, 100, 1100, 800], SourceState::Normal, 96, WORK),
            Some([130, 130, 1130, 830])
        );
        assert_eq!(
            new_window_rect([100, 100, 1100, 800], SourceState::Normal, 144, WORK),
            Some([145, 145, 1145, 845])
        );
    }
    #[test]
    fn clamps_at_the_work_area_edge_by_moving_back() {
        assert_eq!(
            new_window_rect([900, 300, 1920, 1040], SourceState::Normal, 96, WORK),
            Some([900, 300, 1920, 1040])
        );
        // Second monitor to the left (negative coordinates).
        let left = [-1920, 0, 0, 1040];
        assert_eq!(
            new_window_rect([-1000, 0, -10, 700], SourceState::Normal, 96, left),
            Some([-990, 30, 0, 730])
        );
    }
    #[test]
    fn shrinks_first_when_larger_than_the_work_area() {
        assert_eq!(
            new_window_rect([-50, -20, 2000, 1200], SourceState::Normal, 96, WORK),
            Some([0, 0, 1920, 1040])
        );
    }
    #[test]
    fn enforces_the_minimum_size() {
        assert_eq!(
            new_window_rect([10, 10, 110, 60], SourceState::Normal, 96, WORK),
            Some([40, 40, 440, 340])
        );
        assert_eq!(
            new_window_rect([10, 10, 110, 60], SourceState::Normal, 192, WORK),
            Some([70, 70, 870, 670])
        );
    }
    #[test]
    fn minimized_or_maximized_source_keeps_the_default_placement() {
        for state in [SourceState::Minimized, SourceState::Maximized] {
            assert_eq!(new_window_rect([0, 0, 800, 600], state, 96, WORK), None);
        }
    }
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

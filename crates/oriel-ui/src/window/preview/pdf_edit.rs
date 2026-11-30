//! Native inline page editor owned by the main window.
use super::{panel::ScrollArea, *};
use windows::Win32::UI::{Controls::EM_SETLIMITTEXT, Shell::DefSubclassProc};

pub(in crate::window) const PDF_PAGE_EDIT_ID: u16 = 105;
#[cfg(not(feature = "release"))]
pub(in crate::window) const WM_TEST_PDF_PAGE_EDIT: u32 = WM_APP + 68;

pub(in crate::window) struct PageEdit {
    pub(super) pane: PaneId,
    host: edit::EditHost,
    cancelling: bool,
}

impl App {
    pub(super) fn cancel_preview_pdf_edit(&mut self) {
        let Some(field) = &mut self.win.preview_pdf_edit else {
            return;
        };
        if !field.cancelling {
            field.cancelling = true;
            post_cancel(self.hwnd, field.host.hwnd);
        }
    }

    pub(super) fn check_preview_pdf_edit(&mut self) {
        if self.win.preview_pdf_edit.as_ref().is_some_and(|field| {
            field.pane != self.win.panes.active_id()
                || !self.win.panes.get(field.pane).is_some_and(|pane| {
                    pane.preview.focused && pane.preview.visible() && pane.preview.pdf.is_some()
                })
        }) {
            self.cancel_preview_pdf_edit();
        }
    }
}

pub(super) fn start(parent: HWND, pane: PaneId) -> bool {
    let old = with_app(|a| {
        a.win
            .preview_pdf_edit
            .as_ref()
            .map(|field| (field.pane, field.host.hwnd, field.cancelling))
    })
    .flatten();
    if let Some((owner, child, cancelling)) = old {
        if owner == pane && !cancelling {
            edit::focus(child, true);
            return true;
        }
        finish(parent, child, false);
    }

    let Some((bounds, dpi, page)) = with_app(|a| {
        let reader = a.win.panes.get(pane)?.preview.pdf.as_ref()?;
        Some((
            reader.control_rect(pdf::Control::Page)?,
            a.g.dpi(),
            reader.page() + 1,
        ))
    })
    .flatten() else {
        return false;
    };
    with_app(|a| {
        a.focus_preview(pane, None);
        a.win.active_mut().preview.focused_card = Some(ScrollArea::Type);
    });
    sync_focus(false);
    let [left, top, right, bottom] = bounds.map(|v| (v * dpi / 96.).round() as i32);
    let rect = Rect {
        left,
        top,
        right,
        bottom,
    };
    let text: Vec<_> = page.to_string().encode_utf16().chain([0]).collect();
    let font_dip = (12. * (bounds[3] - bounds[1]) / 23.).clamp(8., 12.);
    let Ok(host) = edit::EditHost::create_styled(
        parent,
        rect,
        dpi as u32,
        &text,
        PDF_PAGE_EDIT_ID.into(),
        subclass,
        (WINDOW_STYLE(ES_NUMBER as u32 | ES_CENTER as u32), font_dip),
    ) else {
        return false;
    };
    let child = host.hwnd;
    let mut unowned = Some(PageEdit {
        pane,
        host,
        cancelling: false,
    });
    with_app(|a| a.win.preview_pdf_edit = unowned.take());
    // SAFETY: UI-owned EDIT, with no App borrow across child messages or visibility changes.
    unsafe {
        if unowned.is_some() {
            let _ = DestroyWindow(child);
            return false;
        }
        SendMessageW(child, EM_SETLIMITTEXT, WPARAM(6), LPARAM(0));
        let _ = ShowWindow(child, SW_SHOW);
    }
    edit::focus(child, true);
    true
}

pub(in crate::window) fn cancel(parent: HWND) {
    if let Some(child) = current_child() {
        finish(parent, child, false);
    }
}

fn current_child() -> Option<HWND> {
    with_app(|a| a.win.preview_pdf_edit.as_ref().map(|field| field.host.hwnd)).flatten()
}

pub(in crate::window) fn finish(parent: HWND, child: HWND, commit: bool) {
    let Some(field) = with_app(|a| {
        if a.win
            .preview_pdf_edit
            .as_ref()
            .is_some_and(|field| field.host.hwnd == child)
        {
            a.win.preview_pdf_edit.take()
        } else {
            None
        }
    })
    .flatten() else {
        return;
    };
    if commit && !field.cancelling {
        if let Some(page) = edit::text(child)
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
        {
            with_app(|a| {
                if a.win.panes.active_id() != field.pane {
                    return;
                }
                let Some(pane) = a.win.panes.get_mut(field.pane) else {
                    return;
                };
                let p = &mut pane.preview;
                let stamp = p.start_input(&a.diag, InputKind::Key);
                if let Some(reader) = p.pdf.as_mut().filter(|_| p.focused) {
                    reader.jump(page);
                    p.queue_input(stamp);
                    changed(a, true);
                }
            });
        }
    }
    // SAFETY: this is the live UI-owned child we just removed from App. Destruction may re-enter.
    unsafe {
        if GetFocus() == child {
            edit::focus(parent, false);
        }
        let _ = DestroyWindow(child);
    }
    drop(field);
    invalidate(parent);
}

fn post_cancel(parent: HWND, child: HWND) {
    // SAFETY: both HWNDs are UI-owned. The posted LPARAM carries the handle value, not a pointer.
    unsafe {
        let _ = PostMessageW(
            parent,
            WM_COMMAND,
            WPARAM(PDF_PAGE_EDIT_ID.into()),
            LPARAM(child.0 as isize),
        );
    }
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: comctl32 calls this with the live EDIT, on its owning UI thread.
    unsafe {
        match msg {
            WM_KEYDOWN if matches!(wp.0, 0x0D | 0x1B) => return LRESULT(0),
            WM_CHAR if matches!(wp.0, 0x0D | 0x1B) => {
                if let Ok(parent) = GetParent(hwnd) {
                    if wp.0 == 0x0D {
                        finish(parent, hwnd, true);
                    } else {
                        post_cancel(parent, hwnd);
                    }
                }
                return LRESULT(0);
            }
            WM_KILLFOCUS => {
                if let Ok(parent) = GetParent(hwnd) {
                    post_cancel(parent, hwnd);
                }
            }
            WM_GETDLGCODE => return LRESULT(DLGC_WANTALLKEYS as isize),
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

#[cfg(not(feature = "release"))]
pub(in crate::window) fn test_step(hwnd: HWND, action: usize, pane: PaneId) {
    if action == 0 {
        start(hwnd, pane);
        return;
    }
    let Some(child) = current_child() else { return };
    // SAFETY: live UI-owned EDIT outside App. WM_SETTEXT reads the live NUL-terminated buffer.
    unsafe {
        if action == 1 {
            SendMessageW(child, WM_CHAR, WPARAM(0x1B), LPARAM(0));
        } else {
            let text: Vec<_> = (action - 1).to_string().encode_utf16().chain([0]).collect();
            SendMessageW(child, WM_SETTEXT, WPARAM(0), LPARAM(text.as_ptr() as isize));
            SendMessageW(child, WM_CHAR, WPARAM(0x0D), LPARAM(0));
        }
    }
}

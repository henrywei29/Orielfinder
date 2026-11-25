use super::{
    native::{window, Drag},
    *,
};
use crate::geometry::Rect;
use windows::Win32::UI::{Controls::EM_SETLIMITTEXT, Shell::DefSubclassProc};

/// Posted to the Quick Look parent to retire the inline page EDIT after blur.
pub(super) const CANCEL_EDIT: u16 = 104;

impl Window {
    pub(super) fn pdf_key(&mut self, key: Key) -> bool {
        let vk = match key {
            Key::Up => 0x26,
            Key::Down => 0x28,
            Key::PageUp => 0x21,
            Key::PageDown => 0x22,
            Key::Home => 0x24,
            Key::End => 0x23,
            _ => return false,
        };
        if self.state.pdf.as_mut().is_some_and(|reader| reader.key(vk)) {
            self.pdf_input(InputKind::Key);
            return true;
        }
        false
    }

    pub(super) fn pdf_ctrl_key(&mut self, vk: usize) -> bool {
        let Some(reader) = &mut self.state.pdf else {
            return false;
        };
        match vk {
            0x41 => reader.select(reader.page(), 0, None),
            0x43 => reader.copy(self.hwnd, &self.diag),
            0x6B | 0xBB => reader.zoom(pdf::Zoom::In, None),
            0x6D | 0xBD => reader.zoom(pdf::Zoom::Out, None),
            0x30 | 0x60 => reader.zoom(pdf::Zoom::Fit, None),
            _ => return false,
        }
        self.pdf_input(InputKind::Key);
        true
    }

    fn pdf_input(&mut self, kind: InputKind) {
        self.input(kind);
        self.cancel_pdf_edit();
        invalidate(self.hwnd);
    }

    pub(super) fn pdf_wheel(
        &mut self,
        point: [f32; 2],
        delta: f32,
        horizontal: bool,
        tilt: bool,
    ) -> bool {
        let Some(reader) = &mut self.state.pdf else {
            return false;
        };
        // SAFETY: read-only input state on the owning UI thread.
        let [ctrl, alt, shift] =
            unsafe { [VK_CONTROL, VK_MENU, VK_SHIFT].map(|key| GetKeyState(i32::from(key.0)) < 0) };
        if reader.scroll_thumbs(point, -delta * 72.) {
            self.pdf_input(InputKind::Scroll);
        } else if reader.contains(point) {
            if !tilt
                && oriel_preview::zoom::zoom_modifier(self.state.zoom_modifier, ctrl, alt, shift)
            {
                reader.zoom(pdf::Zoom::Wheel(delta), Some(point));
            } else if horizontal {
                reader.pan([delta * 48., 0.]);
            } else {
                reader.pan([0., -delta * 48.]);
            }
            self.pdf_input(InputKind::Scroll);
        }
        true
    }

    pub(super) fn pdf_pointer_down(&mut self, point: [f32; 2], middle: bool) -> Option<bool> {
        let reader = self.state.pdf.as_mut()?;
        if !middle {
            if let Some(control) = reader.control_at(point) {
                reader.control(control);
                self.pdf_input(InputKind::Drag);
                return Some(false);
            }
            if let Some(page) = reader.thumb_at(point) {
                reader.jump(page);
                self.pdf_input(InputKind::Drag);
                return Some(false);
            }
        }
        if !reader.contains(point) {
            return None;
        }
        self.pressed = None;
        self.drag = Some(if middle {
            Drag::PdfPan(point)
        } else if let Some(start) = reader.begin_selection(point) {
            Drag::PdfSelect(start)
        } else if reader.fetching_at(point) {
            Drag::PdfProbe {
                start: point,
                last: point,
            }
        } else {
            Drag::PdfPan(point)
        });
        self.pdf_input(InputKind::Drag);
        Some(true)
    }

    pub(super) fn pdf_pointer_move(&mut self, point: [f32; 2]) -> bool {
        let Some(reader) = &mut self.state.pdf else {
            return false;
        };
        match self.drag {
            Some(Drag::PdfPan(previous)) => {
                reader.pan([previous[0] - point[0], previous[1] - point[1]]);
                self.drag = Some(Drag::PdfPan(point));
            }
            Some(Drag::PdfSelect(start)) => reader.drag_selection(start, point),
            Some(Drag::PdfProbe { start, .. }) => {
                self.drag = Some(Drag::PdfProbe { start, last: point });
                self.resolve_pdf_drag();
            }
            _ => {
                reader.hover_text(point);
                return false;
            }
        }
        self.pdf_input(InputKind::Drag);
        true
    }

    pub(super) fn resolve_pdf_drag(&mut self) {
        let Some(Drag::PdfProbe { start, last }) = self.drag else {
            return;
        };
        let Some(reader) = &mut self.state.pdf else {
            return;
        };
        if let Some(caret) = reader.begin_selection(start) {
            reader.drag_selection(caret, last);
            self.drag = Some(Drag::PdfSelect(caret));
        } else if !reader.fetching_at(start) {
            reader.pan([start[0] - last[0], start[1] - last[1]]);
            self.drag = Some(Drag::PdfPan(last));
        }
    }

    pub(super) fn cancel_pdf_edit(&self) {
        if let Some(edit) = &self.pdf_edit {
            // SAFETY: post only scalar values to our parent. The handler validates the child.
            unsafe {
                let _ = PostMessageW(
                    self.hwnd,
                    WM_COMMAND,
                    WPARAM(CANCEL_EDIT.into()),
                    LPARAM(edit.hwnd.0 as isize),
                );
            }
        }
    }
}

pub(super) fn try_start_edit(hwnd: HWND, point: [f32; 2]) -> bool {
    let Some((bounds, dpi, page, old)) = window(hwnd, |view| {
        let reader = view.state.pdf.as_ref()?;
        let bounds = reader.control_rect(pdf::Control::Page)?;
        panel::inside(bounds, point).then(|| {
            (
                bounds,
                view.gfx.dpi(),
                reader.page() + 1,
                view.pdf_edit.as_ref().map(|edit| edit.hwnd),
            )
        })
    })
    .flatten() else {
        return false;
    };
    if let Some(old) = old {
        edit::focus(old, true);
        return true;
    }
    let bounds = bounds.map(|v| (v * dpi / 96.).round() as i32);
    let rect = Rect {
        left: bounds[0],
        top: bounds[1],
        right: bounds[2],
        bottom: bounds[3],
    };
    let text: Vec<_> = page.to_string().encode_utf16().chain([0]).collect();
    let Ok(edit) = edit::EditHost::create_styled(
        hwnd,
        rect,
        dpi as u32,
        &text,
        CANCEL_EDIT.into(),
        subclass,
        (WINDOW_STYLE(ES_NUMBER as u32 | ES_CENTER as u32), 12.),
    ) else {
        return true;
    };
    let child = edit.hwnd;
    let mut unowned = Some(edit);
    window(hwnd, |view| view.pdf_edit = unowned.take());
    // SAFETY: child was created by this thread. No App borrow survives across Win32 calls.
    unsafe {
        if unowned.is_some() {
            let _ = DestroyWindow(child);
            return true;
        }
        SendMessageW(child, EM_SETLIMITTEXT, WPARAM(6), LPARAM(0));
        let _ = ShowWindow(child, SW_SHOW);
    }
    edit::focus(child, true);
    true
}

pub(super) fn finish_edit(parent: HWND, child: HWND, commit: bool) {
    let Some(edit) = window(parent, |view| {
        if view
            .pdf_edit
            .as_ref()
            .is_some_and(|edit| edit.hwnd == child)
        {
            view.pdf_edit.take()
        } else {
            None
        }
    })
    .flatten() else {
        return;
    };
    let page = commit
        .then(|| edit::text(child).trim().parse::<usize>().ok())
        .flatten();
    if let Some(page) = page.and_then(|page| page.checked_sub(1)) {
        window(parent, |view| {
            if let Some(reader) = &mut view.state.pdf {
                reader.jump(page);
            }
            view.input(InputKind::Key);
        });
    }
    // SAFETY: we retained ownership of the child and released the App borrow.
    unsafe {
        if GetFocus() == child {
            edit::focus(parent, false);
        }
        let _ = DestroyWindow(child);
    }
    drop(edit);
    invalidate(parent);
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: invoked for the page EDIT by comctl32. The parent owns the control.
    unsafe {
        match msg {
            WM_KEYDOWN if wp.0 == 0x0D || wp.0 == 0x1B => return LRESULT(0),
            WM_CHAR if wp.0 == 0x0D || wp.0 == 0x1B => {
                if let Ok(parent) = GetParent(hwnd) {
                    finish_edit(parent, hwnd, wp.0 == 0x0D);
                }
                return LRESULT(0);
            }
            WM_KILLFOCUS => {
                if let Ok(parent) = GetParent(hwnd) {
                    let _ = PostMessageW(
                        parent,
                        WM_COMMAND,
                        WPARAM(CANCEL_EDIT.into()),
                        LPARAM(hwnd.0 as isize),
                    );
                }
            }
            WM_GETDLGCODE => return LRESULT(DLGC_WANTALLKEYS as isize),
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

pub(super) fn set_cursor(hwnd: HWND) -> bool {
    let mut point = POINT::default();
    // SAFETY: query cursor/client position and use only system-owned cursors.
    unsafe {
        if GetCursorPos(&mut point).is_err() || !ScreenToClient(hwnd, &mut point).as_bool() {
            return false;
        }
        let cursor = window(hwnd, |view| {
            let point = [
                point.x as f32 * 96. / view.gfx.dpi(),
                point.y as f32 * 96. / view.gfx.dpi(),
            ];
            let reader = view.state.pdf.as_mut()?;
            if reader.control_at(point) == Some(pdf::Control::Page) || reader.hover_text(point) {
                Some(IDC_IBEAM)
            } else if reader.contains(point)
                || reader.control_at(point).is_some()
                || reader.thumb_at(point).is_some()
            {
                Some(IDC_HAND)
            } else {
                None
            }
        })
        .flatten();
        if let Some(cursor) = cursor.and_then(|cursor| LoadCursorW(None, cursor).ok()) {
            SetCursor(cursor);
            return true;
        }
    }
    false
}

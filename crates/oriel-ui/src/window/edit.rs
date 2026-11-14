//! UI-thread owned EDIT and font; native messages other than bound keys pass through.
use super::{edit_focus, handle_key, suppress_char};
use crate::{demo::EDIT_FONT_DIP, geometry::Rect};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::EM_SETSEL,
            Input::{Ime::*, KeyboardAndMouse::*},
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
};

pub(super) struct EditHost {
    pub hwnd: HWND,
    font: HFONT,
    dpi: u32,
    font_dip: f32,
}
/// Subclass procedure of a hosted EDIT.
pub(super) type SubclassProc =
    unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM, usize, usize) -> LRESULT;
impl EditHost {
    pub fn create(parent: HWND, rect: Rect, dpi: u32, text: &[u16]) -> Result<Self> {
        Self::create_child(parent, rect, dpi, text, 101, subclass)
    }
    /// An EDIT child with its own control id and subclass (the filter bar uses 102).
    pub fn create_child(
        parent: HWND,
        rect: Rect,
        dpi: u32,
        text: &[u16],
        id: usize,
        proc: SubclassProc,
    ) -> Result<Self> {
        Self::create_styled(
            parent,
            rect,
            dpi,
            text,
            id,
            proc,
            (WINDOW_STYLE(ES_AUTOHSCROLL as u32), EDIT_FONT_DIP),
        )
    }
    pub fn create_styled(
        parent: HWND,
        rect: Rect,
        dpi: u32,
        text: &[u16],
        id: usize,
        proc: SubclassProc,
        appearance: (WINDOW_STYLE, f32),
    ) -> Result<Self> {
        let (style, font_dip) = appearance;
        // SAFETY: UI-owned parent; text is NUL-terminated for this synchronous call.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                PCWSTR(text.as_ptr()),
                WS_CHILD | WS_BORDER | style,
                rect.left,
                rect.top,
                (rect.right - rect.left).max(0),
                (rect.bottom - rect.top).max(0),
                parent,
                HMENU(id as *mut _),
                GetModuleHandleW(None)?,
                None,
            )?
        };
        // SAFETY: install exactly once on our own child; app delay-loads comctl32.
        if !unsafe { SetWindowSubclass(hwnd, Some(proc), 1, 0) }.as_bool() {
            // SAFETY: child creation failed before publication; normal destruction.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(Error::from_win32());
        }
        let mut edit = Self {
            hwnd,
            font: HFONT::default(),
            dpi: 0,
            font_dip,
        };
        if let Err(error) = edit.set_font(dpi) {
            // SAFETY: unwind only the child this constructor owns, before font drop.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(error);
        }
        Ok(edit)
    }
    pub fn update(&mut self, rect: Rect, dpi: u32) -> Result<()> {
        if dpi != self.dpi {
            self.set_font(dpi)?;
        }
        // SAFETY: UI-owned child; caller holds no APP borrow across re-entrancy.
        unsafe {
            SetWindowPos(
                self.hwnd,
                HWND::default(),
                rect.left,
                rect.top,
                (rect.right - rect.left).max(0),
                (rect.bottom - rect.top).max(0),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        Ok(())
    }
    pub fn update_sized(&mut self, rect: Rect, dpi: u32, font_dip: f32) -> Result<()> {
        if self.font_dip != font_dip {
            self.font_dip = font_dip;
            self.dpi = 0;
        }
        self.update(rect, dpi)
    }
    fn set_font(&mut self, dpi: u32) -> Result<()> {
        let mut desc = LOGFONTW {
            lfHeight: -(self.font_dip * dpi.max(96) as f32 / 96.0).round() as i32,
            lfWeight: FW_NORMAL.0 as i32,
            ..Default::default()
        };
        for (dst, src) in desc.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
            *dst = src;
        }
        // SAFETY: descriptor stays alive through CreateFontIndirectW; the new font
        // is selected by the EDIT before deleting the previous owned font.
        unsafe {
            let font = CreateFontIndirectW(&desc);
            if font.is_invalid() {
                return Err(Error::from_win32());
            }
            SendMessageW(self.hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            let old = std::mem::replace(&mut self.font, font);
            if !old.is_invalid() {
                let _ = DeleteObject(old);
            }
        }
        self.dpi = dpi;
        Ok(())
    }
}
impl Drop for EditHost {
    fn drop(&mut self) {
        // SAFETY: parent destroys the child before App is taken and dropped;
        // constructor failure also destroys the child before dropping its font.
        unsafe {
            if !self.font.is_invalid() {
                let _ = DeleteObject(self.font);
            }
        }
    }
}
pub(super) fn focus(hwnd: HWND, select_all: bool) {
    // SAFETY: caller copied a live UI-owned HWND, releasing APP first.
    unsafe {
        if GetFocus() != hwnd {
            let _ = SetFocus(hwnd);
        }
        if select_all {
            SendMessageW(hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1));
        }
    }
}
pub(super) fn text(hwnd: HWND) -> String {
    // SAFETY: UI-owned EDIT, bounded buffer includes room for terminating NUL.
    unsafe {
        let length = GetWindowTextLengthW(hwnd).max(0) as usize;
        let mut text = vec![0u16; length.saturating_add(1)];
        let copied = GetWindowTextW(hwnd, &mut text).max(0) as usize;
        String::from_utf16_lossy(text.get(..copied).unwrap_or_default())
    }
}
pub(crate) fn composing(hwnd: HWND) -> bool {
    // SAFETY: borrow/release this EDIT's IME context without altering composition.
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.is_invalid() {
            return false;
        }
        let composing = ImmGetCompositionStringW(context, GCS_COMPSTR, None, 0) > 0;
        let _ = ImmReleaseContext(hwnd, context);
        composing
    }
}
unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN if wp.0 != VK_PROCESSKEY.0 as usize => {
            // Composition Enter/Esc still belong to the native IME.
            if !(matches!(wp.0, 13 | 27) && composing(hwnd)) && handle_key(hwnd, msg, wp, lp) {
                return LRESULT(0);
            }
        }
        WM_CHAR | WM_SYSCHAR if suppress_char(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_LBUTTONDOWN => edit_focus(true),
        WM_SETFOCUS => edit_focus(false),
        WM_KILLFOCUS => {
            // SAFETY: defer state changes until the outer focus/APP borrow ends.
            unsafe {
                let _ = PostMessageW(
                    GetParent(hwnd).unwrap_or_default(),
                    super::WM_EDIT_BLUR,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        WM_NCDESTROY => {
            // SAFETY: remove our exact callback before forwarding final destruction.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(subclass), 1);
            }
        }
        _ => {}
    }
    // SAFETY: unchanged arguments on the EDIT's thread; all IME/PROCESSKEY
    // messages and unhandled keys reach the original control procedure.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

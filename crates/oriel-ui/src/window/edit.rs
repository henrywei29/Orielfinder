//! UI-thread owned EDIT and font; native messages other than bound keys pass through.
use super::{edit_focus, handle_key, suppress_char};
use crate::{demo::EDIT_FONT_DIP, geometry::Rect};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{EM_SETMARGINS, EM_SETSEL},
            Input::{Ime::*, KeyboardAndMouse::*},
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
};

pub(super) fn line_rect(outer: Rect, dpi: u32, height: i32, left_dip: f32) -> Rect {
    let scale = dpi as f32 / 96.;
    let height = height.min((outer.bottom - outer.top - 2).max(0));
    let top = outer.top + (outer.bottom - outer.top - height) / 2;
    let right = (outer.right - (crate::theme::metrics::FIELD_PADDING * scale).round() as i32)
        .max(outer.left);
    Rect {
        left: (outer.left + (left_dip * scale).round() as i32).min(right),
        top,
        right,
        bottom: top + height,
    }
}

const ADDRESS_ID: usize = 101;

pub(super) struct EditHost {
    pub hwnd: HWND,
    accessible_name: String,
    font: Rc<RefCell<EditFont>>,
}
struct EditFont {
    pub hwnd: HWND,
    font: HFONT,
    dpi: u32,
    font_dip: f32,
    family: String,
    line_height: i32,
    line: Option<(Rect, f32)>,
    sidebar_clip: Option<[i32; 3]>,
}
// A main window and its Quick Look editors share a UI thread. Weak references
// let an asset notification remeasure live children without owning their HWNDs
// or borrowing App across WM_SETFONT. Settings and pickers have their own sync.
thread_local! {
    static SHARED: RefCell<Vec<Weak<RefCell<EditFont>>>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn refresh_fonts() {
    let fonts = SHARED.with_borrow(|fonts| fonts.clone());
    for font in fonts.into_iter().filter_map(|f| f.upgrade()) {
        if let Ok(mut font) = font.try_borrow_mut() {
            let _ = font.apply_ui_font();
        }
    }
}
/// Clip only our main-window editors. The password field owns its own region.
pub(super) fn clip_sidebar(parent: HWND, edge: i32) {
    let fonts = SHARED.with_borrow(|fonts| fonts.clone());
    for font in fonts.into_iter().filter_map(|f| f.upgrade()) {
        let Ok(editor) = font.try_borrow() else {
            continue;
        };
        let hwnd = editor.hwnd;
        // SAFETY: all editors are weakly registered by this UI thread. No APP
        // borrow is held. SetWindowRgn takes ownership only on success.
        unsafe {
            if GetParent(hwnd).ok() != Some(parent)
                || GetWindowLongW(hwnd, GWL_STYLE) & ES_PASSWORD != 0
            {
                continue;
            }
            let mut bounds = RECT::default();
            if GetWindowRect(hwnd, &mut bounds).is_err() {
                continue;
            }
            let mut origin = POINT {
                x: bounds.left,
                y: bounds.top,
            };
            if !ScreenToClient(parent, &mut origin).as_bool() {
                continue;
            }
            let cut = if edge == 0 {
                0
            } else {
                (edge - origin.x).max(0)
            };
            let width = bounds.right - bounds.left;
            let clip = (cut > 0).then_some([cut.min(width), width, bounds.bottom - bounds.top]);
            if clip == editor.sidebar_clip {
                continue;
            }
            drop(editor);
            let region = if let Some([left, right, bottom]) = clip {
                let region = CreateRectRgn(left, 0, right, bottom);
                if region.is_invalid() {
                    continue;
                }
                region
            } else {
                HRGN::default()
            };
            if SetWindowRgn(hwnd, region, true) != 0 {
                font.borrow_mut().sidebar_clip = clip;
            } else if !region.is_invalid() {
                let _ = DeleteObject(region);
            }
        }
    }
}

/// Subclass procedure of a hosted EDIT.
pub(super) type SubclassProc =
    unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM, usize, usize) -> LRESULT;
impl EditHost {
    pub fn create(parent: HWND, rect: Rect, dpi: u32, text: &[u16]) -> Result<Self> {
        Self::create_child(parent, rect, dpi, text, ADDRESS_ID, subclass)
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
        Self::create_borderless(parent, rect, dpi, text, id, proc, EDIT_FONT_DIP)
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
        Self::create_with_border(parent, rect, dpi, text, id, proc, appearance, true)
    }

    pub fn create_borderless(
        parent: HWND,
        rect: Rect,
        dpi: u32,
        text: &[u16],
        id: usize,
        proc: SubclassProc,
        font_dip: f32,
    ) -> Result<Self> {
        Self::create_with_border(
            parent,
            rect,
            dpi,
            text,
            id,
            proc,
            (WINDOW_STYLE(ES_AUTOHSCROLL as u32), font_dip),
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_with_border(
        parent: HWND,
        rect: Rect,
        dpi: u32,
        text: &[u16],
        id: usize,
        proc: SubclassProc,
        appearance: (WINDOW_STYLE, f32),
        border: bool,
    ) -> Result<Self> {
        let (style, font_dip) = appearance;
        let base_style = if border {
            WS_CHILD | WS_BORDER | style
        } else {
            WS_CHILD | style
        };
        // SAFETY: UI-owned parent; text is NUL-terminated for this synchronous call.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                PCWSTR(text.as_ptr()),
                base_style,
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
        oriel_shell::dark_mode::apply_window(hwnd, oriel_shell::dark_mode::is_active());
        // SAFETY: install exactly once on our own child; app delay-loads comctl32.
        if !unsafe { SetWindowSubclass(hwnd, Some(proc), 1, 0) }.as_bool() {
            // SAFETY: child creation failed before publication; normal destruction.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(Error::from_win32());
        }
        let mut font = EditFont {
            hwnd,
            font: HFONT::default(),
            dpi: 0,
            font_dip,
            family: "Segoe UI".into(),
            line_height: 0,
            line: None,
            sidebar_clip: None,
        };
        if let Err(error) = font.set_font(dpi) {
            // SAFETY: unwind only the child this constructor owns, before font drop.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(error);
        }
        let mut edit = Self {
            hwnd,
            font: Rc::new(RefCell::new(font)),
            accessible_name: String::new(),
        };
        // The startup address EDIT is created hidden. Subscribe only when
        // it first receives focus, long after the first frame.
        if id != ADDRESS_ID && super::APP.with(|app| app.try_borrow().is_ok_and(|a| a.is_some())) {
            edit.follow_ui_font();
        }
        Ok(edit)
    }

    pub fn follow_ui_font(&mut self) {
        SHARED.with_borrow_mut(|fonts| {
            let weak = Rc::downgrade(&self.font);
            if !fonts.iter().any(|f| f.ptr_eq(&weak)) {
                fonts.push(weak);
            }
        });
        let _ = self.font.borrow_mut().apply_ui_font();
    }
    /// Called outside the owner state borrow, only by lazily opened surfaces.
    pub fn set_accessible_name(&mut self, name: &str) -> Result<()> {
        if self.accessible_name != name {
            super::uia::annotation::set(self.hwnd, name)?;
            self.accessible_name.clear();
            self.accessible_name.push_str(name);
        }
        Ok(())
    }
    pub fn update_line(
        &mut self,
        outer: Rect,
        dpi: u32,
        font_dip: f32,
        left_dip: f32,
    ) -> Result<()> {
        self.font
            .borrow_mut()
            .update_line(outer, dpi, font_dip, left_dip)
    }
    pub fn update_sized(&mut self, rect: Rect, dpi: u32, font_dip: f32) -> Result<()> {
        self.font.borrow_mut().update_sized(rect, dpi, font_dip)
    }
    pub fn update_position(&mut self, rect: Rect, dpi: u32) -> Result<()> {
        self.font.borrow_mut().update(rect, dpi)
    }
    pub fn configure_font(&mut self, dpi: u32, font_dip: f32, family: &str) -> Result<bool> {
        self.font.borrow_mut().configure_font(dpi, font_dip, family)
    }
    pub fn line_height(&mut self) -> i32 {
        self.font.borrow_mut().line_height()
    }
    #[cfg(not(feature = "release"))]
    pub fn font_family(&self) -> String {
        self.font.borrow().family.clone()
    }
}
impl Drop for EditHost {
    fn drop(&mut self) {
        let weak = Rc::downgrade(&self.font);
        let _ = SHARED.try_with(|fonts| fonts.borrow_mut().retain(|f| !f.ptr_eq(&weak)));
    }
}
impl EditFont {
    fn update(&mut self, rect: Rect, dpi: u32) -> Result<()> {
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
    /// Single-line EDIT ignores EM_SETRECT. Centre the child itself and let
    /// the parent own the complete rounded field, including its focus stroke.
    pub fn update_line(
        &mut self,
        outer: Rect,
        dpi: u32,
        font_dip: f32,
        left_dip: f32,
    ) -> Result<()> {
        self.line = Some((outer, left_dip));
        self.update_sized_font(dpi, font_dip)?;
        let rect = line_rect(outer, dpi, self.line_height(), left_dip);
        // SAFETY: synchronous message to our own live child, both margins zero.
        unsafe {
            SendMessageW(self.hwnd, EM_SETMARGINS, WPARAM(3), LPARAM(0));
        }
        self.update(rect, dpi)
    }
    pub fn update_sized(&mut self, rect: Rect, dpi: u32, font_dip: f32) -> Result<()> {
        self.update_sized_font(dpi, font_dip)?;
        self.update(rect, dpi)
    }
    fn update_sized_font(&mut self, dpi: u32, font_dip: f32) -> Result<()> {
        if self.dpi != dpi || self.font_dip != font_dip {
            self.font_dip = font_dip;
            self.set_font(dpi)?;
        }
        Ok(())
    }
    /// Called outside APP, only for shared editors in use. Settings and the
    /// picker resolve their own preference, and licence text stays monospaced.
    fn apply_ui_font(&mut self) -> Result<()> {
        let config = super::appearance_assets::snapshot().font;
        let family = match config.as_ref().filter(|f| f.plan.bundled.is_some()) {
            Some(config) => super::settings_window::edit_faces::resolve(
                self.hwnd,
                config.plan.key,
                super::language::strings().lang().code(),
            ),
            None => "Segoe UI".into(),
        };
        self.apply_family(&family)
    }
    fn apply_family(&mut self, family: &str) -> Result<()> {
        if self.configure_font(self.dpi, self.font_dip, family)? {
            if let Some((outer, left_dip)) = self.line {
                self.update_line(outer, self.dpi, self.font_dip, left_dip)?;
            }
        }
        Ok(())
    }
    /// Measure the new font before choosing the final child bounds.
    pub fn configure_font(&mut self, dpi: u32, font_dip: f32, family: &str) -> Result<bool> {
        if self.dpi == dpi && self.font_dip == font_dip && self.family == family {
            return Ok(false);
        }
        if self.family != family {
            self.family = family.into();
        }
        self.font_dip = font_dip;
        self.dpi = 0;
        self.set_font(dpi)?;
        Ok(true)
    }
    pub fn line_height(&mut self) -> i32 {
        if self.line_height > 0 {
            return self.line_height;
        }
        self.line_height = (self.font_dip * self.dpi.max(96) as f32 / 96.).round() as i32;
        // SAFETY: lazily borrow our child window's DC, select its owned font,
        // restore the previous font and release the DC on this UI thread.
        unsafe {
            let dc = GetDC(self.hwnd);
            if !dc.is_invalid() {
                let previous = SelectObject(dc, self.font);
                let mut metrics = TEXTMETRICW::default();
                if GetTextMetricsW(dc, &mut metrics).as_bool() {
                    self.line_height = metrics.tmHeight;
                }
                SelectObject(dc, previous);
                ReleaseDC(self.hwnd, dc);
            }
        }
        self.line_height
    }
    fn set_font(&mut self, dpi: u32) -> Result<()> {
        let desc = font_descriptor(&self.family, self.font_dip, dpi);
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
        self.line_height = 0;
        self.dpi = dpi;
        Ok(())
    }
}
pub(super) fn font_descriptor(family: &str, size: f32, dpi: u32) -> LOGFONTW {
    let mut desc = LOGFONTW {
        // Negative height selects the character height, in this window's pixels.
        lfHeight: -(size * dpi.max(96) as f32 / 96.).round() as i32,
        lfWeight: FW_NORMAL.0 as i32,
        lfCharSet: DEFAULT_CHARSET,
        ..Default::default()
    };
    for (dst, src) in desc
        .lfFaceName
        .iter_mut()
        .take(31)
        .zip(family.encode_utf16())
    {
        *dst = src;
    }
    desc
}
impl Drop for EditFont {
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
pub(super) fn set_cue_banner(hwnd: HWND, text: &str) {
    const EM_SETCUEBANNER: u32 = 0x1501;
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    // SAFETY: UI-owned EDIT; EM_SETCUEBANNER copies the string synchronously.
    unsafe {
        let _ = SendMessageW(
            hwnd,
            EM_SETCUEBANNER,
            WPARAM(1),
            LPARAM(wide.as_ptr() as isize),
        );
    }
}

pub(super) fn insert_question_mark(hwnd: HWND) {
    // SAFETY: the focused EDIT is owned by this UI thread and no App borrow is held.
    unsafe {
        SendMessageW(
            hwnd,
            windows::Win32::UI::Controls::EM_REPLACESEL,
            WPARAM(1),
            LPARAM(w!("?").as_ptr() as isize),
        );
    }
}

pub(super) fn focus(hwnd: HWND, select_all: bool) {
    // SAFETY: caller copied a live UI-owned HWND, releasing APP first.
    unsafe {
        if GetFocus() != hwnd {
            let _ = SetFocus(hwnd);
        }
    }
    if select_all {
        select(hwnd, 0, -1);
    }
}
pub(super) fn select(hwnd: HWND, start: i32, end: i32) {
    // SAFETY: UI-owned EDIT, scalar UTF-16 offsets, outside the APP borrow.
    unsafe {
        SendMessageW(
            hwnd,
            EM_SETSEL,
            WPARAM(start as usize),
            LPARAM(end as isize),
        )
    };
}
pub(super) fn can_select_all(hwnd: HWND) -> bool {
    // SAFETY: reads focus on the owning UI thread.
    (unsafe { GetFocus() } == hwnd) && !composing(hwnd)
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
pub(super) fn cancel_composition(hwnd: HWND) {
    // SAFETY: borrow and release this EDIT's own IME context on its UI thread.
    // The notification can re-enter the EDIT, so the caller holds no APP borrow.
    unsafe {
        let context = ImmGetContext(hwnd);
        if !context.is_invalid() {
            if ImmGetCompositionStringW(context, GCS_COMPSTR, None, 0) > 0 {
                let _ = ImmNotifyIME(context, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
            }
            let _ = ImmReleaseContext(hwnd, context);
        }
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
            let handled =
                !(matches!(wp.0, 13 | 27) && composing(hwnd)) && handle_key(hwnd, msg, wp, lp);
            #[cfg(not(feature = "release"))]
            test_chord::capture(hwnd, msg, wp, handled);
            if handled {
                return LRESULT(0);
            }
        }
        WM_CHAR | WM_SYSCHAR => {
            let suppressed = suppress_char(hwnd, msg, wp, lp);
            #[cfg(not(feature = "release"))]
            test_chord::capture(hwnd, msg, wp, suppressed);
            if suppressed {
                return LRESULT(0);
            }
        }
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

#[cfg(not(feature = "release"))]
pub(super) use test_chord::{override_key as test_chord_override, send as send_test_chord};

#[cfg(not(feature = "release"))]
mod test_chord {
    use super::*;
    use crate::command::KeyChord;
    use std::cell::Cell;

    #[derive(Clone, Copy)]
    struct TestMessage {
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        handled: Option<bool>,
    }

    thread_local! {
        static MESSAGE: Cell<Option<TestMessage>> = const { Cell::new(None) };
    }

    fn pending(hwnd: HWND, msg: u32, wp: WPARAM) -> Option<TestMessage> {
        MESSAGE.get().filter(|test| {
            test.hwnd == hwnd && test.msg == msg && test.wp == wp && test.handled.is_none()
        })
    }

    pub(in crate::window) fn override_key(hwnd: HWND, msg: u32, wp: WPARAM) -> Option<KeyChord> {
        (msg == WM_KEYDOWN && pending(hwnd, msg, wp).is_some()).then_some(KeyChord {
            ctrl: true,
            alt: false,
            shift: false,
            vk: wp.0 as u16,
        })
    }

    pub(super) fn capture(hwnd: HWND, msg: u32, wp: WPARAM, handled: bool) {
        if let Some(mut test) = pending(hwnd, msg, wp) {
            test.handled = Some(handled);
            MESSAGE.set(Some(test));
        }
    }

    pub(in crate::window) fn send(hwnd: HWND, key: u8) -> Option<(bool, bool)> {
        // SAFETY: query the scan code for this virtual key without altering input state.
        let scan = unsafe { MapVirtualKeyW(u32::from(key), MAPVK_VK_TO_VSC) };
        let lp = LPARAM(((scan << 16) | 1) as isize);
        let send = |msg, wp| {
            MESSAGE.set(Some(TestMessage {
                hwnd,
                msg,
                wp,
                handled: None,
            }));
            // SAFETY: synchronous messages to the visible UI-owned EDIT, outside APP.
            unsafe { SendMessageW(hwnd, msg, wp, lp) };
            MESSAGE.take()?.handled
        };
        let handled = send(WM_KEYDOWN, WPARAM(usize::from(key)))?;
        let character = usize::from(key - b'A' + 1);
        let suppressed = send(WM_CHAR, WPARAM(character))?;
        Some((!handled, suppressed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_line_edit_centers_measured_text_and_scales_padding() {
        let outer = Rect {
            left: 20,
            top: 10,
            right: 320,
            bottom: 52,
        };
        let r = line_rect(outer, 144, 24, 8.);
        assert_eq!(
            r,
            Rect {
                left: 32,
                top: 19,
                right: 308,
                bottom: 43
            }
        );
    }

    #[test]
    fn ui_edit_font_uses_negative_window_dpi_height_and_natural_width() {
        for (dpi, level, expected) in [
            (96, 0., -14),
            (144, 0., -21),
            (144, 5., -29),
            (192, 5., -38),
        ] {
            let font = font_descriptor("Segoe UI Variable", 14. + level, dpi);
            assert_eq!(font.lfHeight, expected);
            assert_eq!(
                font.lfWidth, 0,
                "GDI must use the font's natural glyph widths"
            );
            assert_eq!(font.lfEscapement, 0);
            assert_eq!(font.lfCharSet.0, DEFAULT_CHARSET.0);
            let end = font.lfFaceName.iter().position(|c| *c == 0).unwrap();
            assert_eq!(
                String::from_utf16_lossy(&font.lfFaceName[..end]),
                "Segoe UI Variable"
            );
        }
    }

    unsafe extern "system" fn pass_through(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        // SAFETY: forward the unmodified callback arguments for this owned EDIT.
        unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
    }

    #[test]
    fn shared_edit_releases_replaced_fonts_and_unsubscribes_on_close() {
        // SAFETY: test-only hidden parent and EDIT on this thread. Flush this
        // thread's batched GDI deletions before querying each replaced HFONT.
        unsafe {
            let parent = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                400,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let rect = Rect::new(0, 0, 300, 60);
            let mut edit =
                EditHost::create_borderless(parent, rect, 96, &[0], 310, pass_through, 14.)
                    .unwrap();
            edit.follow_ui_font();
            edit.follow_ui_font();
            assert_eq!(SHARED.with_borrow(Vec::len), 1);
            edit.update_line(rect, 96, 14., 4.).unwrap();
            let selected =
                || HFONT(SendMessageW(edit.hwnd, WM_GETFONT, WPARAM(0), LPARAM(0)).0 as *mut _);
            // GetObjectType and a size-only query can still report OBJ_FONT
            // after deletion. Require an actual LOGFONT read to succeed.
            let readable = |font: HFONT| {
                let mut desc = LOGFONTW::default();
                GetObjectW(
                    font,
                    std::mem::size_of_val(&desc) as i32,
                    Some((&mut desc as *mut LOGFONTW).cast()),
                ) > 0
            };
            for (dpi, size, family) in [
                (144, 14., "Arial"),
                (144, 18., "Consolas"),
                (192, 14., "Segoe UI"),
            ]
            .into_iter()
            .cycle()
            .take(96)
            {
                let old = selected();
                assert!(readable(old));
                edit.font.borrow_mut().apply_family(family).unwrap();
                let _ = GdiFlush();
                assert!(!readable(old));
                let old = selected();
                assert!(readable(old));
                edit.font
                    .borrow_mut()
                    .update_line(rect, dpi, size, 4.)
                    .unwrap();
                let _ = GdiFlush();
                assert!(!readable(old));
                assert!(edit.font.borrow().line_height > 0);
            }
            let last = selected();
            assert!(readable(last));
            DestroyWindow(parent).unwrap();
            drop(edit);
            let _ = GdiFlush();
            assert!(!readable(last));
            assert_eq!(SHARED.with_borrow(Vec::len), 0);
        }
    }

    #[test]
    fn borderless_edit_selects_shared_font_and_measures_its_line_at_150_percent() {
        // SAFETY: hidden test-only system-class parent and child, owned and
        // destroyed synchronously on this test thread; no desktop input changes.
        unsafe {
            let parent = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                400,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let mut edit = EditHost::create_borderless(
                parent,
                Rect::new(8, 8, 300, 40),
                144,
                &[0],
                309,
                pass_through,
                14.,
            )
            .unwrap();
            edit.configure_font(144, 14., "Segoe UI").unwrap();
            edit.update_position(Rect::new(8, 8, 300, 40), 144).unwrap();
            let selected =
                HFONT(SendMessageW(edit.hwnd, WM_GETFONT, WPARAM(0), LPARAM(0)).0 as *mut _);
            let mut descriptor = LOGFONTW::default();
            let copied = GetObjectW(
                selected,
                std::mem::size_of::<LOGFONTW>() as i32,
                Some((&mut descriptor as *mut LOGFONTW).cast()),
            );
            assert_eq!(
                edit.font.borrow().line_height,
                0,
                "normal EDIT creation must not measure before first frame"
            );
            let line = edit.line_height();
            let style = GetWindowLongW(edit.hwnd, GWL_STYLE) as u32;
            let _ = DestroyWindow(parent);
            assert_eq!(copied as usize, std::mem::size_of::<LOGFONTW>());
            assert_eq!(descriptor.lfHeight, -21);
            assert_eq!(descriptor.lfWidth, 0);
            assert!((21..=32).contains(&line), "actual GDI line height: {line}");
            assert_eq!(style & WS_BORDER.0, 0);
        }
    }
}

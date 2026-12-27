//! The text box at the top of the window. It is a native one, so that input methods,
//! the clipboard and screen readers work as everywhere.

use super::{
    input::TextBox,
    layout::{Layout, ICON_GAP},
    native::TEXT_BOX,
};
use crate::{
    geometry::Rect,
    window::{
        appearance_assets::chrome_font, edit, platform::strings, settings_window::edit_faces, uia,
    },
};
use oriel_core::{catalogue::Key, settings::Settings};
use windows::{
    core::{w, Result},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Controls::EM_GETSEL,
            Shell::{DefSubclassProc, RemoveWindowSubclass},
            WindowsAndMessaging::{
                SendMessageW, SetWindowTextW, ShowWindow, SW_SHOWNA, WM_DESTROY, WM_NCDESTROY,
            },
        },
    },
};

const FONT_SIZE: f32 = 14.0;

pub(super) struct SearchBox {
    host: edit::EditHost,
}

impl SearchBox {
    pub fn new(parent: HWND, dpi: u32) -> Result<Self> {
        let nowhere = Rect::new(0, 0, 0, 0);
        let host = edit::EditHost::create_borderless(
            parent,
            nowhere,
            dpi,
            &[0],
            TEXT_BOX as usize,
            text_box_procedure,
            FONT_SIZE,
        )?;
        // SAFETY: a child of a hidden window on the same thread.
        let _ = unsafe { ShowWindow(host.hwnd, SW_SHOWNA) };
        Ok(Self { host })
    }

    pub fn hwnd(&self) -> HWND {
        self.host.hwnd
    }

    pub fn follow_settings(&mut self, settings: &Settings, dpi: u32) -> Result<()> {
        let family = edit_faces::for_settings(self.hwnd(), settings);
        self.host
            .configure_font(dpi, chrome_font(FONT_SIZE), &family)?;
        let label = strings().t(Key::Shortcut_Search);
        edit::set_cue_banner(self.hwnd(), label);
        self.host.set_accessible_name(label)
    }

    pub fn place(&mut self, layout: &Layout, dpi: u32) -> Result<()> {
        let pixels = |dip: f32| (dip * dpi as f32 / 96.0).round() as i32;
        let [left, top, right, bottom] = layout.input.map(pixels);
        self.host.update_line(
            Rect::new(left, top, right, bottom),
            dpi,
            chrome_font(FONT_SIZE),
            ICON_GAP,
        )
    }

    pub fn focus(&self) {
        edit::focus(self.hwnd(), false);
    }

    pub fn text(&self) -> String {
        edit::text(self.hwnd())
    }

    pub fn clear(&self) {
        edit::cancel_composition(self.hwnd());
        // SAFETY: this thread's own child. The empty text lives as long as the program.
        let _ = unsafe { SetWindowTextW(self.hwnd(), w!("")) };
    }

    pub fn state(&self) -> TextBox {
        TextBox {
            composing: edit::composing(self.hwnd()),
            caret_at_end: self.caret_at_end(),
        }
    }

    fn caret_at_end(&self) -> bool {
        let (mut start, mut end) = (0u32, 0u32);
        // SAFETY: the text box writes both numbers on the stack before the call returns.
        unsafe {
            SendMessageW(
                self.hwnd(),
                EM_GETSEL,
                WPARAM(&raw mut start as usize),
                LPARAM(&raw mut end as isize),
            );
        }
        start == end && end as usize == self.text().encode_utf16().count()
    }
}

/// The keys of the window never get here: the message loop takes them out before.
unsafe extern "system" fn text_box_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_DESTROY => uia::annotation::clear(hwnd),
        WM_NCDESTROY => {
            // SAFETY: removes this very procedure while the text box is being destroyed.
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(text_box_procedure), id) };
        }
        _ => {}
    }
    // SAFETY: the original arguments.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

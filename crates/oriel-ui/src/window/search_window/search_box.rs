//! The text box at the top of the window. It is a native one, so that input methods,
//! the clipboard and screen readers work as everywhere.

use super::{input::TextBox, layout::Layout, native::TEXT_BOX};
use crate::{
    geometry::Rect,
    window::{
        appearance_assets::chrome_font, edit, platform::strings, settings_window::edit_faces, uia,
    },
};
use oriel_core::{catalogue::Key, settings::Settings};
use std::cell::RefCell;
use windows::{
    core::{w, Result},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Controls::EM_GETSEL,
            Shell::{DefSubclassProc, RemoveWindowSubclass},
            WindowsAndMessaging::{
                SendMessageW, SetWindowTextW, ShowWindow, SW_SHOWNA, WM_DESTROY,
                WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_NCDESTROY,
            },
        },
    },
};

pub(super) const FONT_SIZE: f32 = 20.0;

thread_local! {
    // A native EDIT may include unconfirmed IME text in WM_GETTEXT.
    static BEFORE_COMPOSITION: RefCell<Option<String>> = const { RefCell::new(None) };
}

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
            0.0,
        )
    }

    pub fn focus(&self) {
        edit::focus(self.hwnd(), false);
    }

    pub fn text(&self) -> String {
        edit::text(self.hwnd())
    }

    pub fn committed_text(&self) -> String {
        // Read the edit itself: a shortcut can arrive before the last change is processed.
        edit::cancel_composition(self.hwnd());
        text_after_cancel(|| self.text())
    }

    pub fn clear(&self) {
        edit::cancel_composition(self.hwnd());
        BEFORE_COMPOSITION.set(None);
        // SAFETY: this thread's own child. The empty text lives as long as the program.
        let _ = unsafe { SetWindowTextW(self.hwnd(), w!("")) };
    }

    pub fn composing(&self) -> bool {
        BEFORE_COMPOSITION.with_borrow(Option::is_some) || edit::composing(self.hwnd())
    }

    pub fn state(&self) -> TextBox {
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
        TextBox {
            composing: self.composing(),
            caret_at_end: start == end && end as usize == self.text().encode_utf16().count(),
            has_selection: start != end,
        }
    }
}

fn text_after_cancel(read_edit: impl FnOnce() -> String) -> String {
    // Some input methods send the end notification later.
    BEFORE_COMPOSITION
        .with_borrow(Clone::clone)
        .unwrap_or_else(read_edit)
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
        WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION => {
            // EN_CHANGE alone misses both a pause before typing and a commit of
            // the same characters that were already visible during composition.
            let before = (message == WM_IME_STARTCOMPOSITION).then(|| edit::text(hwnd));
            BEFORE_COMPOSITION.set(before);
            super::native::text_changed(hwnd);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shortcut_skips_unconfirmed_text_until_the_ime_finishes() {
        for before in ["", "  notes  "] {
            BEFORE_COMPOSITION.set(Some(before.to_owned()));
            assert_eq!(text_after_cancel(|| panic!("still composing")), before);
        }
        BEFORE_COMPOSITION.set(None);
        assert_eq!(text_after_cancel(|| "  notes 天  ".into()), "  notes 天  ");
    }
}

//! What the cards that cover the window have in common. While one is open, it
//! gets every key and click.
use super::*;

impl App {
    /// The keyboard help, the command palette or the icon picker is open.
    pub(super) fn overlay_open(&self) -> bool {
        self.help.is_some() || self.palette.is_open() || self.icon_picker.is_some()
    }

    /// Takes the focus out of the address bar, search box and filter, so no
    /// caret blinks behind the card.
    pub(super) fn leave_text_boxes(&mut self) {
        self.search.release_focus();
        self.hide_search_tooltip();
        self.win.active_mut().filter_bar.focus = None;
        if self.ui.input.focused == Some(self.ui.path) {
            self.ui
                .input
                .focus(&self.ui.tree, Some(self.ui.content), false);
        }
    }

    fn text_boxes(&self) -> Vec<HWND> {
        [
            self.edit.as_ref().map(|e| e.hwnd),
            self.filter_edit.as_ref().map(|e| e.hwnd),
            self.password.hwnd(),
            self.rename_edit.as_ref().map(|e| e.hwnd),
            self.search.edit_hwnd(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// Text boxes are windows of their own and would show through a card.
pub(super) fn hide_text_boxes() {
    for hwnd in with_app(|a| a.text_boxes()).unwrap_or_default() {
        // SAFETY: UI-owned child EDITs; the APP borrow is released.
        unsafe {
            if IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
}

/// After a card was closed: the keys go to the window again, and the text
/// boxes that belong there come back.
pub(super) fn return_to_window(main: HWND) {
    edit::focus(main, false);
    if with_app(|a| a.win.active().filter_bar.open).unwrap_or(false) {
        let _ = platform::post(main, filter::WM_FILTER_SYNC);
    }
    with_app(|a| a.schedule_search_sync());
}

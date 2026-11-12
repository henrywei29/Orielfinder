//! List Win32 input wiring; policies stay in pure details modules.
use super::*;
use crate::details::{double_click::ClickConfig, selection::Move};
use windows::Win32::Globalization::{CompareStringEx, CSTR_EQUAL, NORM_IGNORECASE};

fn equal_prefix(a: &[u16], b: &[u16]) -> bool {
    // SAFETY: counted live UTF-16 slices, default user locale, no retained data.
    unsafe {
        CompareStringEx(PCWSTR::null(), NORM_IGNORECASE, a, b, None, None, LPARAM(0)) == CSTR_EQUAL
    }
}
impl App {
    pub(super) fn browse_key(&mut self, chord: KeyChord) -> bool {
        if chord.alt && !chord.ctrl && chord.vk == 0x26 {
            self.navigate_parent();
            return true;
        }
        if self.ui.input.focused != Some(self.ui.content) {
            return false;
        }
        if self.details.panel.loading {
            return false;
        }
        if self.details.load_error && !chord.ctrl && !chord.alt && matches!(chord.vk, 13 | 32) {
            self.refresh();
            return true;
        }
        if chord.vk == 0x5d || (chord.vk == 0x79 && chord.shift) {
            return true;
        }
        // Keep navigation/Enter/Space with the IME while composition is active.
        if !chord.ctrl && !chord.alt && edit::composing(self.hwnd) {
            return false;
        }
        if chord.alt {
            return false;
        }
        let movement = match chord.vk {
            0x26 => Some(Move::Up),
            0x28 => Some(Move::Down),
            0x24 => Some(Move::Home),
            0x23 => Some(Move::End),
            0x21 => Some(Move::PageUp),
            0x22 => Some(Move::PageDown),
            _ => None,
        };
        if let Some(movement) = movement {
            self.details.key_move(movement, chord.ctrl, chord.shift);
        } else if chord.ctrl && !chord.shift && chord.vk == 0x41 {
            self.details.selection.select_all(&self.details.indices);
            self.details.ensure_focus_visible();
        } else if chord.ctrl && chord.vk == 0x20 {
            self.details.typeahead.clear();
            self.details.selection.space(true);
            self.details.ensure_focus_visible();
        } else if !chord.ctrl && chord.vk == 0x0d {
            if let Some(id) = self.details.selection.focus {
                self.open_row(id);
            }
        } else if !chord.ctrl && chord.vk == 0x08 {
            self.navigate_parent();
        } else if matches!(chord.vk, 0x25 | 0x27) {
            self.details.horizontal_key(chord.vk == 0x27);
        } else {
            return false;
        }
        self.ui.input.keyboard_cues = true;
        changed(self, true);
        true
    }
    pub(super) fn list_press(&mut self, point: POINT, keys: usize) {
        if self.details.panel.page(self.details.indices.len()) != crate::details::state::Page::Rows
        {
            return;
        }
        let row = if self.details.in_body(point.x as f32, point.y as f32) {
            self.details.select_pointer(
                point.x as f32,
                point.y as f32,
                keys & 8 != 0,
                keys & 4 != 0,
            )
        } else {
            None
        };
        // SAFETY: query native double-click preferences and current message time;
        // all positions are physical client pixels, no cursor/input is changed.
        let (time, config) = unsafe {
            (
                GetMessageTime() as u32,
                ClickConfig {
                    time_ms: GetDoubleClickTime(),
                    width: GetSystemMetricsForDpi(SM_CXDOUBLECLK, self.g.dpi() as u32),
                    height: GetSystemMetricsForDpi(SM_CYDOUBLECLK, self.g.dpi() as u32),
                },
            )
        };
        if self
            .details
            .double_click
            .press(row, time, [point.x, point.y], config)
        {
            if let Some(id) = row {
                self.open_row(id);
            }
        }
    }
    pub(super) fn list_character(&mut self, unit: usize) -> bool {
        if self.ui.input.focused != Some(self.ui.content) {
            return false;
        }
        // SAFETY: inspect only modifiers; Ctrl/Alt chords never become search text.
        if unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 || GetKeyState(VK_MENU.0 as i32) < 0 } {
            return true;
        }
        let Some(c) = u16::try_from(unit)
            .ok()
            .and_then(|unit| self.list_utf16.feed(unit))
        else {
            return true;
        };
        let now = self
            .diag
            .try_borrow()
            .map_or(0, |d| d.clock.elapsed().as_millis() as u64);
        if self.details.character(c, now, equal_prefix) {
            self.ui.input.keyboard_cues = true;
            changed(self, true);
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_prefix_comparison_supports_case_and_cjk() {
        let wide = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        let matched = equal_prefix(&wide("AbC"), &wide("aBc"));
        // SAFETY: immediate diagnostic for this test thread's native comparison.
        let code = unsafe { GetLastError() };
        assert!(matched, "CompareStringEx error {code:?}");
        assert!(equal_prefix(&wide("中文"), &wide("中文")));
        assert!(!equal_prefix(&wide("中"), &wide("文")));
    }
}

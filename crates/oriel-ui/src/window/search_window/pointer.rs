//! The mouse on the result list.

use super::{
    choosing::OpenedWith,
    footer::{contains, FooterAction},
    input::Action,
    layout::Layout,
    native,
    opening::Phase,
    pending::RowAction,
    thread::SearchWindow,
};
use std::mem::size_of;
use windows::Win32::{
    Foundation::{HWND, POINT},
    UI::{
        Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT},
        WindowsAndMessaging::*,
    },
};

const MK_CONTROL: usize = 0x8;

#[derive(Default)]
pub(super) struct Pointer {
    /// In device-independent units, while it is over the window.
    position: Option<[f32; 2]>,
    /// Where it was on the screen when the window appeared below it. Until it moves, it
    /// points at nothing.
    resting: Option<POINT>,
    pressed: Option<Press>,
}

/// A click counts only if the button comes up on the same row or footer item.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Press {
    button: Button,
    target: PressTarget,
}

impl Press {
    fn is_on_footer(self) -> bool {
        matches!(self.target, PressTarget::Footer(_))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PressTarget {
    Row { results: u64, row: usize },
    Footer(FooterAction),
    Drag,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Left,
    Right,
}

fn can_drag(layout: &Layout, point: [f32; 2], action: Option<FooterAction>) -> bool {
    if contains(layout.footer, point) {
        return action.is_none();
    }
    contains(layout.window, point) && point[1] < layout.input[3] && !contains(layout.input, point)
}

impl Pointer {
    pub fn resting_at(point: POINT) -> Self {
        Self {
            resting: Some(point),
            ..Self::default()
        }
    }

    pub fn position(&self) -> Option<[f32; 2]> {
        self.position
    }

    pub fn left(&mut self) {
        self.position = None;
    }

    /// True if there is something new to draw.
    fn moved(&mut self, on_screen: POINT, position: [f32; 2]) -> bool {
        // Windows also sends a message when only the window has moved.
        if self.resting == Some(on_screen) {
            return false;
        }
        self.resting = None;
        self.position.replace(position) != Some(position)
    }
}

impl SearchWindow {
    pub fn mouse(&mut self, message: &MSG) {
        if self.phase == Phase::Hidden {
            return;
        }
        let [x, y] = client_point(message);
        let position = self.surface.in_dip(x, y);
        match message.message {
            WM_MOUSEMOVE => {
                if self.pointer.position().is_none() {
                    tell_when_it_leaves(self.hwnd);
                }
                self.dirty |= self.pointer.moved(message.pt, position);
            }
            WM_LBUTTONDOWN => self.press(Button::Left, position, message.pt),
            WM_RBUTTONDOWN => self.press(Button::Right, position, message.pt),
            WM_LBUTTONUP => match self.release(Button::Left, position) {
                Some(PressTarget::Row { row, .. }) => {
                    let with_ctrl = message.wParam.0 & MK_CONTROL != 0;
                    let action = if with_ctrl {
                        Action::Reveal
                    } else {
                        Action::Open
                    };
                    self.act(RowAction { action, row });
                }
                Some(PressTarget::Footer(action)) => self.run_footer(action),
                Some(PressTarget::Drag) | None => {}
            },
            WM_RBUTTONUP => {
                if let Some(PressTarget::Row { row, .. }) = self.release(Button::Right, position) {
                    self.open_menu(row, [x, y], OpenedWith::Mouse);
                }
            }
            _ => {}
        }
    }

    fn press(&mut self, button: Button, position: [f32; 2], point: POINT) {
        self.pending.cancel();
        let pressed = self.press_at(button, position);
        let is_on_footer = pressed.is_some_and(Press::is_on_footer);
        // Anywhere else, the first click only takes the message away.
        if !is_on_footer && self.dismiss_failure() {
            return;
        }
        if pressed.is_some_and(|press| press.target == PressTarget::Drag) {
            self.pointer.pressed = None;
            self.drag(point);
        } else {
            self.pointer.pressed = pressed;
        }
    }

    fn drag(&mut self, point: POINT) {
        // The system move loop consumes frame messages without running our dispatcher.
        self.stop_scrolling();
        self.dirty = true;
        if let Some(position) = native::drag(self.hwnd, point) {
            if self
                .store
                .set_search_window_position(Some(position))
                .is_err()
            {
                super::report_failure("save search window position");
            }
            self.place_again();
        }
        if native::is_foreground(self.hwnd) {
            self.search_box.focus();
        }
    }

    fn release(&mut self, button: Button, position: [f32; 2]) -> Option<PressTarget> {
        let pressed = self.pointer.pressed.take()?;
        let released = self.press_at(button, position)?;
        (pressed == released).then_some(released.target)
    }

    fn press_at(&mut self, button: Button, position: [f32; 2]) -> Option<Press> {
        let action = self.surface.footer_action_at(position, self.footer());
        let target = if button == Button::Left && can_drag(&self.surface.layout, position, action) {
            PressTarget::Drag
        } else if let Some(action) = action {
            PressTarget::Footer(action)
        } else {
            PressTarget::Row {
                results: self.shown_results,
                row: self.row_at(position)?,
            }
        };
        Some(Press { button, target })
    }

    fn row_at(&self, position: [f32; 2]) -> Option<usize> {
        let (scroll, count) = (self.list.scroll(), self.list.count());
        self.surface.layout.row_at(position, scroll, count)
    }

    pub fn wheel(&mut self, message: &MSG) {
        if self.failure.is_some() {
            return;
        }
        let delta = (message.wParam.0 >> 16) as i16;
        let now = self.now_ms();
        self.list.wheel(
            delta,
            self.wheel_lines,
            &self.surface.layout,
            now,
            self.animate,
        );
        if self.list.is_scrolling() && !self.scroll_frames.start(self.hwnd) {
            self.list.finish_scrolling(&self.surface.layout);
        }
        self.dirty = true;
    }

    pub fn scroll_on(&mut self) {
        let now = self.now_ms();
        if !self.list.tick(now) {
            self.scroll_frames.stop(self.hwnd);
        }
        self.dirty = true;
    }

    pub fn stop_scrolling(&mut self) {
        self.scroll_frames.stop(self.hwnd);
        self.list.finish_scrolling(&self.surface.layout);
    }
}

fn client_point(message: &MSG) -> [i32; 2] {
    let position = message.lParam.0 as u32;
    [position as i16, (position >> 16) as i16].map(i32::from)
}

fn tell_when_it_leaves(hwnd: HWND) {
    let mut request = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    // SAFETY: the request is read before the call returns.
    let _ = unsafe { TrackMouseEvent(&mut request) };
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::{
        footer,
        layout::{BoxDip, Sizes},
        shortcut::Shortcut,
    };
    use oriel_core::view_mode::Metrics;

    fn center([left, top, right, bottom]: BoxDip) -> [f32; 2] {
        [(left + right) / 2., (top + bottom) / 2.]
    }

    fn layout(metrics: Metrics) -> Layout {
        let sizes = Sizes::new(metrics);
        Layout::new([680., sizes.window_height(9)], sizes)
    }

    #[test]
    fn only_the_space_around_the_edit_and_the_empty_footer_can_move_the_window() {
        for metrics in [Metrics::default(), Metrics::new(2., 5.)] {
            let layout = layout(metrics);
            for area in [
                layout.input,
                layout.separator,
                layout.list,
                layout.footer_separator,
            ] {
                assert!(!can_drag(&layout, center(area), None));
            }
            assert!(can_drag(&layout, [1., 10.], None));
            assert!(can_drag(&layout, center(layout.glass), None));
            assert!(can_drag(&layout, center(layout.footer), None));
        }
    }

    #[test]
    fn only_visible_footer_actions_block_a_drag() {
        for metrics in [Metrics::default(), Metrics::new(2., 5.)] {
            let layout = layout(metrics);
            let buttons = |has_results| {
                let state = footer::Footer::new("", false, has_results, Shortcut::DoubleCtrl);
                let items = footer::items(&crate::strings::EN, state);
                footer::place(layout.footer, metrics, &items, |_, _| 50.)
            };
            let full = buttons(true);
            let empty = buttons(false);
            for item in &full {
                let point = center(item.hit_box);
                assert!(!can_drag(&layout, point, footer::action_at(&full, point)));
                assert_eq!(
                    can_drag(&layout, point, footer::action_at(&empty, point)),
                    item.action == FooterAction::OpenMenu
                );
            }
        }
    }

    #[test]
    fn a_mouse_that_only_rests_there_points_at_nothing() {
        let resting = POINT { x: 500, y: 400 };
        let mut pointer = Pointer::resting_at(resting);
        assert!(!pointer.moved(resting, [10.0, 20.0]));
        assert_eq!(pointer.position(), None);

        assert!(pointer.moved(POINT { x: 501, y: 400 }, [11.0, 20.0]));
        assert_eq!(pointer.position(), Some([11.0, 20.0]));
        assert!(pointer.moved(resting, [10.0, 20.0]));
    }
}

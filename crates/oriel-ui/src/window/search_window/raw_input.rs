//! Listens to the keyboard while other programs are in front. Windows calls this raw
//! input. Nothing is held back from the program that the user is typing in.
//!
//! Privacy: which key was pressed never leaves `key_input`. Everything else only learns
//! "Ctrl" or "another one".

use super::double_ctrl::Input;
use std::{ffi::c_void, mem::size_of};
use windows::{
    core::Result,
    Win32::{
        Foundation::{HWND, LPARAM},
        UI::{
            Input::{
                GetRawInputData,
                KeyboardAndMouse::{
                    GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LBUTTON, VK_LCONTROL, VK_MBUTTON,
                    VK_MENU, VK_RBUTTON, VK_RCONTROL, VK_RWIN, VK_SHIFT, VK_SPACE, VK_XBUTTON1,
                    VK_XBUTTON2,
                },
                RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
                RAWKEYBOARD, RAWMOUSE, RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT, RIM_TYPEKEYBOARD,
                RIM_TYPEMOUSE,
            },
            WindowsAndMessaging::{
                RI_KEY_BREAK, RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_5_DOWN,
                RI_MOUSE_LEFT_BUTTON_DOWN, RI_MOUSE_MIDDLE_BUTTON_DOWN, RI_MOUSE_RIGHT_BUTTON_DOWN,
            },
        },
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Device {
    Keyboard,
    Mouse,
}

impl Device {
    /// The numbers that the USB standard gives to these devices.
    fn usage(self) -> (u16, u16) {
        const GENERIC_DESKTOP: u16 = 1;
        match self {
            Self::Keyboard => (GENERIC_DESKTOP, 6),
            Self::Mouse => (GENERIC_DESKTOP, 2),
        }
    }

    /// `hwnd` gets a `WM_INPUT` for every input, whichever program is in front.
    pub fn listen(self, hwnd: HWND) -> Result<()> {
        self.register(RIDEV_INPUTSINK, hwnd)
    }

    pub fn stop(self) -> Result<()> {
        self.register(RIDEV_REMOVE, HWND::default())
    }

    fn register(
        self,
        flags: windows::Win32::UI::Input::RAWINPUTDEVICE_FLAGS,
        hwnd: HWND,
    ) -> Result<()> {
        let (page, usage) = self.usage();
        let device = RAWINPUTDEVICE {
            usUsagePage: page,
            usUsage: usage,
            dwFlags: flags,
            hwndTarget: hwnd,
        };
        // SAFETY: the one device is read before the call returns.
        unsafe { RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32) }
    }
}

/// What a `WM_INPUT` means for the gesture. Moving the mouse means nothing.
pub(super) fn read(lparam: LPARAM) -> Option<Input> {
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    // SAFETY: the handle belongs to the current message. Keyboard and mouse input fits
    // into the structure on the stack. For anything bigger the call fails.
    let copied = unsafe {
        GetRawInputData(
            HRAWINPUT(lparam.0 as *mut c_void),
            RID_INPUT,
            Some((&raw mut raw).cast()),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if copied == u32::MAX {
        return None;
    }
    // SAFETY: the type says which part of the union Windows has written.
    unsafe {
        match raw.header.dwType {
            kind if kind == RIM_TYPEKEYBOARD.0 => key_input(&raw.data.keyboard),
            kind if kind == RIM_TYPEMOUSE.0 => mouse_input(&raw.data.mouse),
            _ => None,
        }
    }
}

/// The only place that sees which key it was. Letting go of another key means nothing:
/// fast typists still hold the last letter when they press Ctrl.
fn key_input(keyboard: &RAWKEYBOARD) -> Option<Input> {
    /// Some keys send it in front of their own code.
    const NO_KEY: u16 = 0xFF;
    let is_release = u32::from(keyboard.Flags) & RI_KEY_BREAK != 0;
    let is_ctrl = [VK_CONTROL, VK_LCONTROL, VK_RCONTROL].contains(&VIRTUAL_KEY(keyboard.VKey));
    match (is_ctrl, is_release) {
        _ if keyboard.VKey == NO_KEY => None,
        (true, false) => Some(Input::CtrlDown),
        (true, true) => Some(Input::CtrlUp),
        (false, false) => Some(Input::Other),
        (false, true) => None,
    }
}

fn mouse_input(mouse: &RAWMOUSE) -> Option<Input> {
    const BUTTON_DOWN: u32 = RI_MOUSE_LEFT_BUTTON_DOWN
        | RI_MOUSE_RIGHT_BUTTON_DOWN
        | RI_MOUSE_MIDDLE_BUTTON_DOWN
        | RI_MOUSE_BUTTON_4_DOWN
        | RI_MOUSE_BUTTON_5_DOWN;
    // SAFETY: both views of the union are plain numbers.
    let buttons = u32::from(unsafe { mouse.Anonymous.Anonymous.usButtonFlags });
    (buttons & BUTTON_DOWN != 0).then_some(Input::Other)
}

/// Whether the user is holding a mouse button, a letter, or a key like Shift. It was
/// already down before Ctrl, so there was no input for it. Which one it is does not matter.
pub(super) fn another_key_is_down() -> bool {
    const BUTTONS_AND_MODIFIERS: [VIRTUAL_KEY; 7] = [
        VK_LBUTTON,
        VK_RBUTTON,
        VK_MBUTTON,
        VK_XBUTTON1,
        VK_XBUTTON2,
        VK_SHIFT,
        VK_MENU,
    ];
    // Arrows, digits, letters and the Windows keys are between these two.
    let from_space_to_windows = VK_SPACE.0..=VK_RWIN.0;
    // SAFETY: a query about the keyboard without any pointers.
    let is_down = |key: u16| unsafe { GetAsyncKeyState(i32::from(key)) } < 0;
    BUTTONS_AND_MODIFIERS
        .iter()
        .map(|key| key.0)
        .chain(from_space_to_windows)
        .any(is_down)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::{
        Input::{RAWMOUSE_0, RAWMOUSE_0_0},
        WindowsAndMessaging::{RI_KEY_E0, RI_MOUSE_LEFT_BUTTON_UP, RI_MOUSE_WHEEL},
    };

    fn key(code: u16, flags: u32) -> Option<Input> {
        key_input(&RAWKEYBOARD {
            VKey: code,
            Flags: flags as u16,
            ..Default::default()
        })
    }

    fn mouse(buttons: u32) -> Option<Input> {
        mouse_input(&RAWMOUSE {
            Anonymous: RAWMOUSE_0 {
                Anonymous: RAWMOUSE_0_0 {
                    usButtonFlags: buttons as u16,
                    usButtonData: 0,
                },
            },
            ..Default::default()
        })
    }

    #[test]
    fn empty_mouse_input_neither_starts_nor_breaks_double_ctrl() {
        use super::super::double_ctrl::DoubleCtrl;
        let mut gesture = DoubleCtrl::default();
        let empty = mouse_input(&RAWMOUSE::default());
        let mut count = 0;
        for (at, event) in [
            empty,
            Some(Input::CtrlDown),
            empty,
            Some(Input::CtrlUp),
            empty,
            Some(Input::CtrlDown),
            empty,
            Some(Input::CtrlUp),
            empty,
        ]
        .into_iter()
        .enumerate()
        {
            if event.is_some_and(|input| gesture.input(input, at as u32, 500)) {
                count += 1;
                assert_eq!(at, 7);
            }
        }
        assert_eq!(count, 1);
        assert!(!gesture.is_waiting());
    }

    #[test]
    fn both_ctrl_keys_are_the_same() {
        // The right one is marked by E0.
        for flags in [0, RI_KEY_E0] {
            assert_eq!(key(VK_CONTROL.0, flags), Some(Input::CtrlDown));
            assert_eq!(key(VK_CONTROL.0, flags | RI_KEY_BREAK), Some(Input::CtrlUp));
        }
    }

    #[test]
    fn all_other_keys_look_the_same() {
        for code in [b'C'.into(), VK_SHIFT.0, VK_MENU.0, VK_RWIN.0, 0x70] {
            assert_eq!(key(code, 0), Some(Input::Other));
            assert_eq!(key(code, RI_KEY_BREAK), None);
        }
    }

    #[test]
    fn a_code_without_a_key_means_nothing() {
        assert_eq!(key(0xFF, 0), None);
        assert_eq!(key(0xFF, RI_KEY_BREAK), None);
    }

    #[test]
    fn only_pressing_a_mouse_button_counts() {
        let motion = RAWMOUSE {
            lLastX: 20,
            lLastY: -5,
            ..Default::default()
        };
        assert_eq!(mouse_input(&motion), None);
        assert_eq!(mouse(RI_MOUSE_LEFT_BUTTON_DOWN), Some(Input::Other));
        assert_eq!(mouse(RI_MOUSE_BUTTON_5_DOWN), Some(Input::Other));
        for nothing in [0, RI_MOUSE_LEFT_BUTTON_UP, RI_MOUSE_WHEEL] {
            assert_eq!(mouse(nothing), None);
        }
    }
}

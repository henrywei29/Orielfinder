//! Whether a game, a film or a presentation fills the screen in front of the user.

use crate::geometry::Rect;
use crate::window::placement;
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST},
    System::Threading::GetCurrentProcessId,
    UI::{
        Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN},
        WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetShellWindow, GetWindowLongPtrW, GetWindowRect,
            GetWindowThreadProcessId, GWL_STYLE, WS_CAPTION,
        },
    },
};

/// What decides whether a window fills the screen.
#[derive(Clone, Copy, Debug)]
struct Front {
    window: Rect,
    /// The whole screen that the window is on, with the taskbar.
    screen: Rect,
    has_caption: bool,
    is_desktop: bool,
    /// The user can always search in OrielFolder itself.
    is_own: bool,
}

impl Front {
    /// A maximized window covers the whole screen too if the taskbar hides itself. But
    /// it has a caption.
    fn fills_the_screen(self) -> bool {
        let (window, screen) = (self.window, self.screen);
        let covers = window.left <= screen.left
            && window.top <= screen.top
            && window.right >= screen.right
            && window.bottom >= screen.bottom;
        covers && !self.has_caption && !self.is_desktop && !self.is_own
    }
}

pub(super) fn is_in_front() -> bool {
    front().is_some_and(Front::fills_the_screen) || a_game_owns_the_screen()
}

fn front() -> Option<Front> {
    // SAFETY: queries about a window that may belong to any program and may be gone at
    // any time. Then they fail or give empty answers. All results are on the stack.
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut window = RECT::default();
        GetWindowRect(hwnd, &mut window).ok()?;
        let screen = placement::work(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)).rcMonitor;
        let mut process = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut process));
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        Some(Front {
            window: rect(window),
            screen: rect(screen),
            has_caption: style & WS_CAPTION.0 == WS_CAPTION.0,
            is_desktop: hwnd == GetShellWindow() || is_desktop_class(&class_name(hwnd)),
            is_own: process == GetCurrentProcessId(),
        })
    }
}

fn rect(rect: RECT) -> Rect {
    Rect::new(rect.left, rect.top, rect.right, rect.bottom)
}

/// The desktop belongs to one of these windows, depending on the wallpaper.
fn is_desktop_class(class: &str) -> bool {
    matches!(class, "Progman" | "WorkerW")
}

fn class_name(hwnd: HWND) -> String {
    let mut name = [0u16; 64];
    // SAFETY: Windows writes at most the length of the array.
    let length = unsafe { GetClassNameW(hwnd, &mut name) };
    String::from_utf16_lossy(&name[..length.max(0) as usize])
}

/// Such a game may have no window of the usual kind.
fn a_game_owns_the_screen() -> bool {
    // SAFETY: a query without any arguments.
    unsafe { SHQueryUserNotificationState() }
        .is_ok_and(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::new(0, 0, 2560, 1440);
    const SECOND_SCREEN: Rect = Rect::new(-1920, 0, 0, 1080);
    const GAME: Front = Front {
        window: SCREEN,
        screen: SCREEN,
        has_caption: false,
        is_desktop: false,
        is_own: false,
    };

    #[test]
    fn a_window_without_a_caption_that_covers_its_screen_fills_it() {
        assert!(GAME.fills_the_screen());
        let bigger_than_the_screen = Front {
            window: Rect::new(-8, -8, 2568, 1448),
            ..GAME
        };
        assert!(bigger_than_the_screen.fills_the_screen());
        let on_the_second_screen = Front {
            window: SECOND_SCREEN,
            screen: SECOND_SCREEN,
            ..GAME
        };
        assert!(on_the_second_screen.fills_the_screen());
    }

    #[test]
    fn a_part_of_the_screen_is_not_enough() {
        for window in [
            Rect::new(0, 0, 2560, 1392),
            Rect::new(1, 0, 2560, 1440),
            SECOND_SCREEN,
        ] {
            assert!(!Front { window, ..GAME }.fills_the_screen());
        }
    }

    #[test]
    fn a_maximized_window_has_a_caption() {
        let maximized = Front {
            window: Rect::new(-8, -8, 2568, 1448),
            has_caption: true,
            ..GAME
        };
        assert!(!maximized.fills_the_screen());
    }

    #[test]
    fn the_desktop_and_oriel_itself_do_not_count() {
        let desktop = Front {
            is_desktop: true,
            ..GAME
        };
        let own = Front {
            is_own: true,
            ..GAME
        };
        assert!(!desktop.fills_the_screen());
        assert!(!own.fills_the_screen());
        assert!(is_desktop_class("Progman") && is_desktop_class("WorkerW"));
        assert!(!is_desktop_class("UnityWndClass"));
    }
}

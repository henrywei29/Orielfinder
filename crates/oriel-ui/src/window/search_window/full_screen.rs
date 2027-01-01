//! Suppress search only for exclusive games or a full-screen game known to Windows.

use crate::geometry::Rect;
use crate::window::{placement, platform};
use std::{
    collections::HashSet,
    path::Path,
    sync::{LazyLock, Mutex},
};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::{
    Foundation::{ERROR_NO_MORE_ITEMS, HWND, RECT},
    Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST},
    System::{
        Registry::{
            RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
            KEY_READ, RRF_RT_REG_SZ,
        },
        Threading::GetCurrentProcessId,
    },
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
    pid: u32,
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

#[derive(Default)]
struct GameList {
    paths: Mutex<HashSet<String>>,
}

impl GameList {
    fn refresh(&self, read: impl FnOnce() -> HashSet<String>) {
        // Keep the previous snapshot usable throughout registry enumeration.
        let mut next = read();
        let mut current = self.paths.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::swap(&mut *current, &mut next);
    }

    fn contains(&self, image: Option<&Path>) -> bool {
        let paths = self.paths.lock().unwrap_or_else(|e| e.into_inner());
        listed(&paths, image)
    }
}

static GAMES: LazyLock<GameList> = LazyLock::new(GameList::default);

pub(super) fn refresh_games() {
    GAMES.refresh(read_games);
}

fn image_key(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    let text = text.strip_prefix(r"\\?\").unwrap_or(text);
    Path::new(text)
        .is_absolute()
        .then(|| text.replace('/', "\\").to_lowercase())
}

fn listed(games: &HashSet<String>, image: Option<&Path>) -> bool {
    // An elevated process may deny even limited queries. A basename alone is ambiguous.
    image
        .and_then(image_key)
        .is_some_and(|key| games.contains(&key))
}

fn read_games() -> HashSet<String> {
    let mut root = HKEY::default();
    let path = w!(r"System\GameConfigStore\Children");
    // SAFETY: a terminated literal and valid output storage, read access only.
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path, 0, KEY_READ, &mut root) }.is_err() {
        return HashSet::new();
    }
    let mut games = HashSet::new();
    let mut image = vec![0u16; 32768];
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut length = name.len() as u32;
        // SAFETY: the name buffer holds 255 UTF-16 code units and the terminator.
        let status = unsafe {
            RegEnumKeyExW(
                root,
                index,
                PWSTR(name.as_mut_ptr()),
                &mut length,
                None,
                PWSTR::null(),
                None,
                None,
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        if status.is_err() {
            games.clear();
            break;
        }
        let mut bytes = size_of_val(image.as_slice()) as u32;
        // SAFETY: the enumerated subkey is terminated. On success RegGetValueW
        // returns a terminated REG_SZ and the number of bytes including that NUL.
        let read = unsafe {
            RegGetValueW(
                root,
                PCWSTR(name.as_ptr()),
                w!("MatchedExeFullPath"),
                RRF_RT_REG_SZ,
                None,
                Some(image.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if read.is_ok() && bytes >= 2 {
            if let Ok(path) = String::from_utf16(&image[..bytes as usize / 2 - 1]) {
                games.extend(image_key(Path::new(&path)));
            }
        }
    }
    // SAFETY: the only handle opened by this function, after its final use.
    let _ = unsafe { RegCloseKey(root) };
    games
}

pub(super) fn is_in_front() -> bool {
    should_ignore(a_game_owns_the_screen(), front(), |pid| {
        GAMES.contains(platform::process_image(pid).as_deref())
    })
}

fn should_ignore(exclusive: bool, front: Option<Front>, listed: impl FnOnce(u32) -> bool) -> bool {
    exclusive || front.is_some_and(|app| app.fills_the_screen() && listed(app.pid))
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
            pid: process,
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
        pid: 42,
        window: SCREEN,
        screen: SCREEN,
        has_caption: false,
        is_desktop: false,
        is_own: false,
    };

    #[test]
    fn refreshing_games_replaces_old_paths_and_handles_an_unreadable_list() {
        let games = GameList::default();
        let old = Path::new(r"D:\Games\Old.exe");
        let new = Path::new(r"D:\Games\New.exe");
        let ignored = |path| should_ignore(false, Some(GAME), |_| games.contains(Some(path)));
        games.refresh(|| HashSet::from([image_key(old).unwrap()]));
        assert!(ignored(old));
        games.refresh(|| {
            assert!(ignored(old));
            HashSet::from([image_key(new).unwrap()])
        });
        assert!(ignored(new));
        assert!(!ignored(old));
        games.refresh(HashSet::new);
        assert!(!ignored(new));
        assert!(should_ignore(true, None, |_| false));
    }

    #[test]
    fn game_matching_requires_a_known_full_path_and_the_right_process() {
        let games = HashSet::from([image_key(Path::new(r"D:\Games\Play.exe")).unwrap()]);
        for (image, expected) in [
            (Some(r"\\?\d:\GAMES\play.EXE"), true),
            (Some("D:/Games/play.exe"), true),
            (Some(r"D:\Other\play.exe"), false),
            (Some("play.exe"), false),
            (None, false),
        ] {
            let ignored = should_ignore(false, Some(GAME), |pid| {
                assert_eq!(pid, 42);
                listed(&games, image.map(Path::new))
            });
            assert_eq!(ignored, expected);
        }
        let empty = HashSet::new();
        for exclusive in [true, false] {
            let ignore = should_ignore(exclusive, Some(GAME), |_| {
                listed(&empty, Some(Path::new(r"D:\Games\Play.exe")))
            });
            assert_eq!(ignore, exclusive);
        }
    }

    #[test]
    fn full_screen_video_slides_and_browsers_are_not_games() {
        assert!(!should_ignore(false, Some(GAME), |_| false));
        assert!(should_ignore(false, Some(GAME), |_| true));
        assert!(should_ignore(true, None, |_| false));
        let window = Front {
            has_caption: true,
            ..GAME
        };
        assert!(!should_ignore(false, Some(window), |_| panic!(
            "not full screen"
        )));
    }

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

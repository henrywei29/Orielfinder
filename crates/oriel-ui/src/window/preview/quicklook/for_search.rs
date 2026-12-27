//! Quick Look beside the search window. That window has a thread of its own and none of
//! the services that a preview needs, so a main window shows the preview for it.

use super::{actions::Act, *};
use crate::{geometry, window::search_window};
use std::path::{Path, PathBuf};

/// What the search window asks a main window for.
#[derive(Debug)]
pub(crate) struct SearchPreview {
    pub caller: Caller,
    pub ask: Ask,
}

#[derive(Debug)]
pub(crate) enum Ask {
    /// Opens at this place on the screen. The keyboard stays with the search window.
    Open {
        item: Item,
        place: geometry::Rect,
    },
    /// Another item in the same window.
    Show(Item),
    MoveTo(geometry::Rect),
    Close,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Item {
    pub path: PathBuf,
    pub is_dir: bool,
}

/// The search window, and which of its previews this is: an answer about the last one
/// may arrive when it has already asked for the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Caller {
    pub hwnd: isize,
    pub ticket: u32,
}

/// What the search window has to know about its preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::window) enum Answer {
    Shown {
        hwnd: isize,
    },
    /// Another window has come to the front, maybe the search window.
    LostFront,
    /// By the user, together with its main window, or it could not be opened.
    Closed,
}

impl Caller {
    pub(super) fn answer(self, answer: Answer) {
        search_window::preview_answered(self.ticket, answer);
    }

    /// Before the preview disappears: the user goes on in the search window.
    pub(super) fn give_front_back(self, preview: HWND) {
        let search_window = HWND(self.hwnd as *mut _);
        // SAFETY: queries, and a window that is gone makes the last call fail.
        unsafe {
            if GetForegroundWindow() == preview && IsWindowVisible(search_window).as_bool() {
                let _ = SetForegroundWindow(search_window);
            }
        }
    }
}

/// Runs on the thread of the main window, without a borrowed App.
pub(in crate::window) fn answer_search_window(main: HWND, preview: SearchPreview) {
    let SearchPreview { caller, ask } = preview;
    match ask {
        Ask::Open { item, place } => open(main, caller, item, place),
        Ask::Show(item) => show(caller, item),
        Ask::MoveTo(place) => move_to(caller, place),
        Ask::Close => close_for(caller),
    }
}

fn preview_rect(place: geometry::Rect) -> rules::Rect {
    rules::Rect {
        left: place.left,
        top: place.top,
        right: place.right,
        bottom: place.bottom,
    }
}

fn open(main: HWND, caller: Caller, item: Item, place: geometry::Rect) {
    // A main window has only one Quick Look, and this may be its own.
    close();
    with_app(|app| {
        app.quick_look_requested = Some(OpenRequest {
            selected: selected(caller, item, &app.settings),
            beside_search: Some(preview_rect(place)),
            started: Instant::now(),
        });
    });
    open_requested(main);
    let shown = with_window_of(caller, |window| window.hwnd.0 as isize);
    caller.answer(shown.map_or(Answer::Closed, |hwnd| Answer::Shown { hwnd }));
}

fn move_to(caller: Caller, place: geometry::Rect) {
    let Some(hwnd) = with_window_of(caller, |window| window.hwnd) else {
        return;
    };
    if native::set_bounds(hwnd, preview_rect(place)).is_err() {
        close_for(caller);
    }
}

fn show(caller: Caller, item: Item) {
    with_app(|app| {
        if app.shows_for(caller) {
            let selected = selected(caller, item, &app.settings);
            app.show_in_quick_look(selected);
        }
    });
}

fn close_for(caller: Caller) {
    let window = with_app(|app| {
        app.shows_for(caller)
            .then(|| app.win.quick_look.take())
            .flatten()
            .map(|window| (window, app.closing))
    })
    .flatten();
    if let Some((window, exiting)) = window {
        close_window(*window, !exiting, !exiting);
    }
}

fn with_window_of<R>(caller: Caller, read: impl FnOnce(&Window) -> R) -> Option<R> {
    with_app(|app| {
        app.shows_for(caller)
            .then(|| app.win.quick_look.as_deref().map(read))
            .flatten()
    })
    .flatten()
}

impl App {
    fn shows_for(&self, caller: Caller) -> bool {
        self.win
            .quick_look
            .as_ref()
            .is_some_and(|window| window.selection.source == Source::SearchWindow(caller))
    }
}

/// The preview reads the size and the date itself, on its own thread.
fn selected(caller: Caller, item: Item, settings: &Settings) -> Selected {
    Selected {
        source: Source::SearchWindow(caller),
        target: Target {
            path: item.path,
            entry_meta: None,
            folder: item.is_dir,
            show_hidden: settings.bool_value("showHiddenFiles").unwrap_or(false),
        },
        siblings: Siblings::ALONE,
    }
}

impl Act {
    /// Everything else would do something in a pane of the main window. The search window
    /// has its own keys and its own menu for that.
    pub(super) fn is_for_search(self, path: &Path) -> bool {
        match self {
            Self::Rotate | Self::SaveRotation | Self::CopyText | Self::CopyPath => true,
            // A pane shows the ones of a file inside an archive.
            Self::Properties => oriel_core::location::archive_location(path).is_none(),
            Self::Open
            | Self::OpenWith
            | Self::NewTab
            | Self::Terminal
            | Self::ExtractHere
            | Self::ExtractToFolder => false,
        }
    }
}

/// Without an owner, because the main window may be hidden or behind other programs.
pub(super) fn show_properties(path: &Path, diag: &SharedDiagnostics) {
    if let Err(failure) = oriel_shell::fileops::properties(0, &[path.to_path_buf()]) {
        error(diag, &format!("properties: {failure}"));
    }
}

impl ParkedQuickLook {
    /// Beside the search window it is like that window: on top of everything, and
    /// neither in the taskbar nor in Alt+Tab. Only while it is hidden.
    pub(super) fn take_role(&mut self, beside_search: Option<rules::Rect>) -> Result<()> {
        set_tool_window(self.hwnd, beside_search.is_some())?;
        beside_search.map_or(Ok(()), |place| self.move_to(place))
    }
}

fn set_tool_window(hwnd: HWND, is_tool: bool) -> Result<()> {
    // SAFETY: this thread's own hidden window, and no pointers.
    unsafe {
        let style = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
        if style.contains(WS_EX_TOOLWINDOW) == is_tool {
            return Ok(());
        }
        let (add, remove) = if is_tool {
            (WS_EX_TOOLWINDOW, WS_EX_APPWINDOW)
        } else {
            (WS_EX_APPWINDOW, WS_EX_TOOLWINDOW)
        };
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ((style & !remove) | add).0 as isize);
        let only_the_order = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        // Always this one first: without it, Windows may ignore HWND_TOPMOST from a program
        // in the background, and reports no error.
        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, only_the_order)?;
        if is_tool {
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, only_the_order)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CALLER: Caller = Caller { hwnd: 1, ticket: 7 };

    fn item(path: &str, is_dir: bool) -> Item {
        Item {
            path: path.into(),
            is_dir,
        }
    }

    #[test]
    fn what_the_search_window_shows_is_never_taken_for_the_selection_of_a_pane() {
        let file = selected(CALLER, item(r"D:\b.txt", false), &Settings::default());
        assert!(!file.source.is_main_window());
        assert_eq!(file.source.pane(), PaneId::WINDOW);
    }

    #[test]
    fn there_is_no_next_and_no_previous_item() {
        let file = selected(CALLER, item(r"D:\b.txt", false), &Settings::default());
        assert!(!file.siblings.show_buttons());
        assert_eq!(file.siblings.next(), None);
        assert_eq!(file.siblings.previous(), None);
    }

    #[test]
    fn the_item_is_shown_without_reading_the_disk() {
        let mut settings = Settings::default();
        settings.set_bool("showHiddenFiles", true);
        let folder = selected(CALLER, item(r"\\not-there\share\folder", true), &settings);
        assert!(folder.target.folder && folder.target.show_hidden);
        assert_eq!(folder.target.entry_meta, None);
    }

    #[test]
    fn buttons_that_change_a_pane_are_not_there() {
        let file = Path::new(r"D:\b.zip");
        for act in [
            Act::Rotate,
            Act::SaveRotation,
            Act::CopyText,
            Act::CopyPath,
            Act::Properties,
        ] {
            assert!(act.is_for_search(file), "{act:?}");
        }
        for act in [
            Act::Open,
            Act::OpenWith,
            Act::NewTab,
            Act::Terminal,
            Act::ExtractHere,
            Act::ExtractToFolder,
        ] {
            assert!(!act.is_for_search(file), "{act:?}");
        }
        let in_archive = Path::new(r"archive://D:\b.zip\a.txt");
        assert!(!Act::Properties.is_for_search(in_archive));
        assert!(Act::CopyPath.is_for_search(in_archive));
    }

    #[test]
    fn only_folders_of_this_computer_and_archives_can_be_shown() {
        for path in [
            r"D:\b.txt",
            r"\\server\share\b.txt",
            r"archive://D:\b.zip\a.txt",
        ] {
            assert!(can_show(Path::new(path)), "{path}");
        }
        assert!(!can_show(Path::new("sftp://host/b.txt")));
    }

    /// Far away from every screen.
    fn window(role: WINDOW_EX_STYLE, style: WINDOW_STYLE) -> HWND {
        const AWAY: i32 = -32_000;
        const SIZE: i32 = 8;
        let (class, title) = (w!("STATIC"), w!(""));
        // SAFETY: a class of Windows, and no pointers but the two texts.
        unsafe {
            CreateWindowExW(
                role, class, title, style, AWAY, AWAY, SIZE, SIZE, None, None, None, None,
            )
        }
        .unwrap()
    }

    #[test]
    fn the_window_changes_its_role_and_back() {
        const TOP: WINDOW_EX_STYLE = WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0);
        // From now on Windows ignores HWND_TOPMOST the first time, as in the real program,
        // where the main window is there before the preview.
        let main_window = window(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, WS_POPUP | WS_VISIBLE);
        let hwnd = window(WS_EX_APPWINDOW, WS_POPUP);
        let role = || {
            // SAFETY: a query about the window from above.
            let style = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32);
            style & (TOP | WS_EX_APPWINDOW)
        };
        for _ in 0..2 {
            set_tool_window(hwnd, false).unwrap();
            assert_eq!(role(), WS_EX_APPWINDOW);
            set_tool_window(hwnd, true).unwrap();
            assert_eq!(role(), TOP);
        }
        for window in [hwnd, main_window] {
            // SAFETY: created above on this thread.
            unsafe { DestroyWindow(window) }.unwrap();
        }
    }
}

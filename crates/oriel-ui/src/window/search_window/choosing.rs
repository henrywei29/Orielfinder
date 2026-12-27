//! What the user does with the results: the keys, opening a result, and its menu.

use super::{
    input::{key_command, Action, KeyCommand, Modifiers},
    native,
    opening::Closing,
    pending::RowAction,
    rows::Row,
    thread::{rows_in, shown, SearchWindow},
};
use crate::{
    pane::{
        context_menu::{search_result_menu, Cmd, SearchResultInfo},
        menus::{Origin, Popup},
    },
    window::{platform::strings, popup},
};
use oriel_core::{launch::select_parent, location::VirtualLocation};
use std::time::Instant;
use windows::Win32::UI::{
    Input::KeyboardAndMouse::{GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_MENU, VK_SHIFT},
    WindowsAndMessaging::MSG,
};

/// With the keyboard, the first command of the menu is already selected.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OpenedWith {
    Keyboard,
    Mouse,
}

impl SearchWindow {
    /// True if the key belongs to the window and not to the text box.
    pub fn key(&mut self, message: &MSG) -> bool {
        let key = VIRTUAL_KEY(message.wParam.0 as u16);
        let Some(command) = key_command(key, modifiers(), self.search_box.state()) else {
            return false;
        };
        // Several keys can arrive in one turn. The ones before may have changed the text.
        self.notice_text();
        match command {
            KeyCommand::Nothing => {}
            KeyCommand::Close => self.close(Closing::Dismissed),
            // The first key only takes the message away.
            _ if self.dismiss_failure() => {}
            KeyCommand::Move(movement) => {
                self.pending.cancel();
                let rows = rows_in(&self.results);
                self.list
                    .move_selection(movement, rows, &self.surface.layout);
                self.dirty = true;
            }
            KeyCommand::Preview if is_repeated(message) => {}
            KeyCommand::Preview => self.toggle_preview(),
            KeyCommand::Act(action) => {
                let shown = self.results.as_ref().map(shown);
                let (current, selected) = (self.query.generation, self.list.selected);
                if let Some(action) = self.pending.press(action, current, shown, selected) {
                    self.act(action);
                }
            }
        }
        true
    }

    pub fn act(&mut self, RowAction { action, row }: RowAction) {
        match action {
            Action::Open => self.run_command(&Cmd::Open, row),
            Action::Reveal => self.run_command(&Cmd::OpenContainingFolder, row),
            Action::Menu => {
                let boxes = self.surface.layout.row(row, self.list.scroll());
                let below_the_name = [boxes.text[0], boxes.text[3]];
                let point = self.surface.in_pixels(below_the_name);
                self.open_menu(row, point, OpenedWith::Keyboard);
            }
        }
    }

    fn run_command(&mut self, command: &Cmd, index: usize) {
        let Some(row) = self.rows().get(index).cloned() else {
            return;
        };
        let was_chosen = matches!(command, Cmd::Open | Cmd::OpenContainingFolder);
        if let (true, Some(results)) = (was_chosen, &self.results) {
            self.engine.record_pick(&results.text, &row.path);
        }
        native::let_others_come_to_front();
        match self.actions.run(command, &row) {
            Ok(()) => self.close(closing_after(command)),
            Err(text) => self.show_failure(text),
        }
    }

    /// `point` is in pixels of the window. Windows runs its own message loop until the
    /// menu is closed. Results that arrive meanwhile wait, so the menu always belongs to
    /// the row it was opened for.
    pub fn open_menu(&mut self, index: usize, point: [i32; 2], opened_with: OpenedWith) {
        let Some(row) = self.rows().get(index).cloned() else {
            return;
        };
        self.select_and_paint(index);
        let menu = Popup {
            nodes: search_result_menu(strings(), menu_info(&row)),
            point,
            origin: Origin::Folder {
                blank: false,
                items: vec![row.path.clone()],
                only_folders: row.is_dir,
                clicked: None,
                folder: row.path.parent().unwrap_or(&row.path).to_owned(),
            },
            kind: "search_window",
            keyboard: opened_with == OpenedWith::Keyboard,
            lang: strings().lang(),
            icons: Vec::new(),
        };
        let (command, _) = popup::track(self.hwnd, &menu, Instant::now());
        if let Some(command) = command {
            self.run_command(&command, index);
        }
    }

    fn select_and_paint(&mut self, index: usize) {
        self.stop_scrolling();
        self.pending.cancel();
        let rows = rows_in(&self.results);
        self.list.select(index, rows, &self.surface.layout);
        let _ = self.paint();
    }
}

/// The user is still holding the key down.
fn is_repeated(message: &MSG) -> bool {
    const WAS_DOWN_BEFORE: isize = 1 << 30;
    message.lParam.0 & WAS_DOWN_BEFORE != 0
}

/// Copying opens nothing, so the user goes on where they were before.
fn closing_after(command: &Cmd) -> Closing {
    match command {
        Cmd::Copy | Cmd::CopyPath => Closing::Dismissed,
        _ => Closing::ResultOpened,
    }
}

fn menu_info(row: &Row) -> SearchResultInfo<'_> {
    SearchResultInfo {
        dir: row.is_dir,
        ext: &row.extension,
        in_folder: select_parent(&row.path).is_some(),
        local: VirtualLocation::from_path(&row.path).is_none(),
    }
}

fn modifiers() -> Modifiers {
    // SAFETY: a query about the keys of this thread's current message.
    let is_down = |key: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(key.0)) } < 0;
    Modifiers {
        ctrl: is_down(VK_CONTROL),
        shift: is_down(VK_SHIFT),
        alt: is_down(VK_MENU),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn info(path: &str) -> (bool, bool) {
        let row = Row {
            name: String::new(),
            path: PathBuf::from(path),
            folder_display: String::new(),
            is_dir: false,
            extension: "txt".into(),
            attributes: 0,
            matched_utf16: Vec::new(),
        };
        let info = menu_info(&row);
        (info.in_folder, info.local)
    }

    #[test]
    fn the_menu_knows_drives_and_archives() {
        assert_eq!(info(r"D:\Work\notes.txt"), (true, true));
        assert_eq!(info(r"D:\"), (false, true));
        assert!(!info(r"archive://D:\Work\old.zip\notes.txt").1);
        assert!(!info(r"sftp://host/notes.txt").1);
    }

    #[test]
    fn after_copying_the_user_is_back_where_they_were() {
        for command in [Cmd::Copy, Cmd::CopyPath] {
            assert_eq!(closing_after(&command), Closing::Dismissed);
        }
        for command in [Cmd::Open, Cmd::OpenContainingFolder, Cmd::Properties] {
            assert_eq!(closing_after(&command), Closing::ResultOpened);
        }
    }
}

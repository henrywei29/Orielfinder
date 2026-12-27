//! What the user does with the results: the keys, opening a result, and its menu.

use super::{
    actions::Started,
    custom_actions::{actions_for, ActionForRow},
    footer::FooterAction,
    input::{key_command, Action, KeyCommand, Modifiers},
    native,
    opening::Closing,
    pending::RowAction,
    rows::{Results, Row, Target},
    thread::{rows_in, shown, SearchWindow},
};
use crate::{
    pane::{
        context_menu::{
            append_custom_actions, runs_as_admin, search_result_menu, Cmd, FoundFileInfo,
            SearchResultInfo,
        },
        menus::{Origin, Popup},
    },
    window::{file_dialog_picker::FoundItem, hub, platform::strings, popup},
};
use oriel_shell::clipboard;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    time::Instant,
};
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

#[derive(Default)]
pub(super) struct CutFile {
    mark: Option<(PathBuf, u32)>,
}

impl CutFile {
    pub fn write(
        &mut self,
        row: &Row,
        cut: bool,
        write: impl FnOnce(&[PathBuf], bool) -> windows::core::Result<u32>,
    ) -> Started {
        let Some(file) = row.file() else {
            return Ok(());
        };
        if !file.is_local() || (cut && !file.in_folder()) {
            return Ok(());
        }
        // set_files returns the sequence immediately after flushing the clipboard.
        let sequence = write(std::slice::from_ref(&file.path), cut)
            .map_err(|_| strings().clipboard_failed().to_owned())?;
        self.mark = cut.then(|| (file.path.clone(), sequence));
        Ok(())
    }

    pub fn path_if_current(&self, sequence: impl FnOnce() -> u32) -> Option<&Path> {
        let (path, written) = self.mark.as_ref()?;
        (*written == sequence()).then_some(path)
    }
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
            KeyCommand::Act(action) => self.press_action(action),
            KeyCommand::OpenNumber(number) => self.press_number(number),
        }
        true
    }

    pub fn press_action(&mut self, action: Action) {
        let shown = self.results.as_ref().map(shown);
        let (current, selected) = (self.query.generation, self.list.selected);
        if let Some(action) = self.pending.press(action, current, shown, selected) {
            self.act(action);
        }
    }

    /// `number` is the one beside a row, from 1 to 9.
    pub fn press_number(&mut self, number: u8) {
        let shown = self.results.as_ref().map(shown);
        let (scroll, count) = (self.list.scroll(), self.list.count());
        let row = self.surface.layout.numbered_row(number, scroll, count);
        let current = self.query.generation;
        if let Some(action) = self.pending.press_number(number, current, shown, row) {
            self.act(action);
        }
    }

    pub fn run_footer(&mut self, action: FooterAction) {
        match action {
            FooterAction::OpenSettings => {
                native::let_others_come_to_front();
                hub::open_settings(self.hwnd, Some(super::notice::SETTINGS_PAGE));
                self.close(Closing::ResultOpened);
            }
            FooterAction::AllResults => self.show_all_results(),
            FooterAction::OpenMenu => self.press_action(Action::Menu),
        }
    }

    pub fn act(&mut self, RowAction { action, row }: RowAction) {
        match action {
            Action::Open => self.run_command(&Cmd::Open, row),
            Action::OpenAsAdmin if self.rows().get(row).is_some_and(can_start_as_admin) => {
                self.run_command(&Cmd::RunAsAdmin, row)
            }
            Action::OpenAsAdmin => {}
            Action::Reveal => self.run_command(&Cmd::OpenContainingFolder, row),
            Action::Copy | Action::Cut => {
                let Some(row) = rows_in(&self.results).get(row) else {
                    return;
                };
                let cut = action == Action::Cut;
                match self.cut_file.write(row, cut, clipboard::set_files) {
                    Ok(()) => self.dirty = true,
                    Err(text) => self.show_failure(text),
                }
            }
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
        self.learn_from(command, &row);
        if *command == Cmd::Open && self.give_to_dialog(&row) {
            self.close(Closing::Dismissed);
            return;
        }
        native::let_others_come_to_front();
        let started = self.actions.run(command, &row);
        self.close_after(command, started);
    }

    fn run_custom_action(&mut self, command: &Cmd, action: &ActionForRow, row: &Row) {
        self.learn_from(command, row);
        native::let_others_come_to_front();
        let started = self.actions.start_command_line(&action.command, false);
        self.close_after(command, started);
    }

    fn learn_from(&self, command: &Cmd, row: &Row) {
        let query = self.results.as_ref().and_then(Results::query_for_history);
        if let (true, Some(query)) = (is_choice(command, row), query) {
            self.engine.record_pick(query, &row.address());
        }
    }

    fn close_after(&mut self, command: &Cmd, started: Started) {
        match started {
            Ok(()) => self.close(closing_after(command)),
            Err(text) => self.show_failure(text),
        }
    }

    /// If the user has come from one of the program's own open and save dialogs, the
    /// result is for that dialog. False if not, or if the dialog cannot show it.
    pub fn give_to_dialog(&self, row: &Row) -> bool {
        match &row.target {
            Target::File(file) if file.is_local() => {
                let item = FoundItem {
                    path: file.path.clone(),
                    is_dir: file.is_dir,
                };
                hub::give_to_file_dialog(self.front_before, item)
            }
            _ => false,
        }
    }

    /// `point` is in pixels of the window. Windows runs its own message loop until the
    /// menu is closed. Results that arrive meanwhile wait, so the menu always belongs to
    /// the row it was opened for.
    pub fn open_menu(&mut self, index: usize, point: [i32; 2], opened_with: OpenedWith) {
        if self.actions.menu_open() {
            return;
        }
        let Some(row) = self.rows().get(index).cloned() else {
            return;
        };
        self.select_and_paint(index);
        if opened_with == OpenedWith::Mouse
            && modifiers().shift
            && self.show_shell_menu(&row, point, true)
        {
            return;
        }
        let actions = actions_for(&row, &self.store.snapshot(), &self.engine.program_files());
        let menu = result_popup(&row, &actions, point, opened_with);
        let (command, _) = popup::track(self.hwnd, &menu, Instant::now());
        match command {
            Some(Cmd::Delete) => self.delete_result(&row),
            Some(Cmd::ShellMenu) => {
                self.show_shell_menu(&row, point, false);
            }
            Some(command @ (Cmd::Cut | Cmd::Copy)) => {
                let started = self
                    .cut_file
                    .write(&row, command == Cmd::Cut, clipboard::set_files);
                self.close_after(&command, started);
            }
            Some(command @ Cmd::CustomAction(number)) => {
                self.run_custom_action(&command, &actions[number], &row);
            }
            Some(command) => self.run_command(&command, index),
            None => {}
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

fn result_popup(
    row: &Row,
    actions: &[ActionForRow],
    point: [i32; 2],
    opened_with: OpenedWith,
) -> Popup {
    let mut nodes = search_result_menu(strings(), menu_info(row));
    append_custom_actions(&mut nodes, actions.iter().map(ActionForRow::menu_item));
    Popup {
        nodes,
        point,
        // Search acts on the captured row without asking a pane for a selection.
        origin: Origin::Folder {
            blank: false,
            items: Vec::new(),
            only_folders: false,
            clicked: None,
            folder: PathBuf::new(),
        },
        kind: "search_window",
        keyboard: opened_with == OpenedWith::Keyboard,
        lang: strings().lang(),
        icons: Vec::new(),
    }
}

/// The user is still holding the key down.
fn is_repeated(message: &MSG) -> bool {
    const WAS_DOWN_BEFORE: isize = 1 << 30;
    message.lParam.0 & WAS_DOWN_BEFORE != 0
}

/// Whether the search learns from this what the user means with the text. The rows for a
/// keyword are the first anyway, and what the user has typed behind it is not kept.
fn is_choice(command: &Cmd, row: &Row) -> bool {
    let is_for_keyword = matches!(row.target, Target::Website(_) | Target::Command(_));
    let is_opened = matches!(
        command,
        Cmd::Open
            | Cmd::RunAsAdmin
            | Cmd::OpenContainingFolder
            | Cmd::OpenTerminal
            | Cmd::CustomAction(_)
    );
    is_opened && !is_for_keyword
}

/// The same rows that have this in their menu. Programs from the Store have no file that
/// would tell, so Windows has to say if it cannot.
fn can_start_as_admin(row: &Row) -> bool {
    match &row.target {
        Target::File(file) => runs_as_admin(&file.extension),
        Target::Program(program) => {
            let file = program.file.as_deref();
            file.is_none_or(|file| runs_as_admin(extension_of(file)))
        }
        Target::Command(_) => true,
        Target::Setting(_) | Target::Website(_) => false,
    }
}

/// Copying opens nothing, so the user goes on where they were before.
fn closing_after(command: &Cmd) -> Closing {
    match command {
        Cmd::Cut | Cmd::Copy | Cmd::CopyPath | Cmd::CopyAddress | Cmd::CopyCommandLine => {
            Closing::Dismissed
        }
        _ => Closing::ResultOpened,
    }
}

fn menu_info(row: &Row) -> SearchResultInfo<'_> {
    match &row.target {
        Target::File(file) => SearchResultInfo::File(FoundFileInfo {
            dir: file.is_dir,
            ext: &file.extension,
            in_folder: file.in_folder(),
            local: file.is_local(),
        }),
        Target::Program(program) => {
            SearchResultInfo::Program(program.file.as_deref().map(extension_of))
        }
        Target::Setting(_) => SearchResultInfo::Setting,
        Target::Website(_) => SearchResultInfo::Website,
        Target::Command(_) => SearchResultInfo::Command,
    }
}

fn extension_of(file: &Path) -> &str {
    let extension = file.extension().and_then(OsStr::to_str);
    extension.unwrap_or_default()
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
    use crate::window::search_window::rows::Setting;
    use oriel_core::{command_line::ReadyCommand, custom_command::CustomCommand};
    use oriel_shell::{
        system_items::{Program, WindowsSetting},
        ItemId,
    };
    use std::sync::Arc;

    fn row_for(target: Target) -> Row {
        let (name, matched_utf16) = (String::new(), Vec::new());
        Row {
            name,
            matched_utf16,
            target,
        }
    }

    fn program(file: Option<&str>) -> Row {
        row_for(Target::Program(Arc::new(Program {
            name: "Editor".into(),
            app_id: "editor".into(),
            file: file.map(PathBuf::from),
            item: ItemId::desktop_for_test(),
        })))
    }

    fn command() -> Row {
        let command = CustomCommand::from_fields("tool", "tool.exe").unwrap();
        let ready = ReadyCommand {
            line: command.line().clone(),
            texts: Vec::new(),
            folder: PathBuf::new(),
        };
        Row::command(ready, None)
    }

    fn setting() -> Row {
        row_for(Target::Setting(Arc::new(Setting::Windows(
            WindowsSetting {
                name: "Display".into(),
                link: "ms-settings:display".into(),
                glyph: None,
                is_page: true,
                keywords: Default::default(),
            },
        ))))
    }

    fn website() -> Row {
        row_for(Target::Website("https://example.com".into()))
    }

    #[test]
    fn only_programs_and_commands_start_as_administrator() {
        const FOLDER: u32 = 0x10;
        for (row, expected) in [
            (command(), true),
            (program(Some(r"C:\Editor\editor.exe")), true),
            (program(Some(r"C:\Editor\help.chm")), false),
            (program(None), true),
            (Row::at(r"D:\setup.EXE", 0), true),
            (Row::at(r"D:\run.cmd", 0), true),
            (Row::at(r"D:\notes.txt", 0), false),
            (Row::at(r"D:\folder.exe", FOLDER), false),
            (setting(), false),
            (website(), false),
        ] {
            assert_eq!(can_start_as_admin(&row), expected, "{row:?}");
        }
    }

    #[test]
    fn the_search_learns_from_what_is_opened_but_not_from_keywords() {
        let file = Row::at(r"D:\setup.exe", 0);
        for command in [
            Cmd::Open,
            Cmd::RunAsAdmin,
            Cmd::OpenContainingFolder,
            Cmd::OpenTerminal,
            Cmd::CustomAction(0),
        ] {
            assert!(is_choice(&command, &file), "{command:?}");
            assert!(!is_choice(&command, &self::command()), "{command:?}");
            assert!(!is_choice(&command, &website()), "{command:?}");
        }
        assert!(!is_choice(&Cmd::CopyPath, &file));
    }

    fn info(path: &str) -> (bool, bool) {
        match menu_info(&Row::at(path, 0)) {
            SearchResultInfo::File(info) => (info.in_folder, info.local),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_menu_knows_drives_and_archives() {
        assert_eq!(info(r"D:\Work\notes.txt"), (true, true));
        assert_eq!(info(r"D:\"), (false, true));
        assert!(!info(r"archive://D:\Work\old.zip\notes.txt").1);
        assert!(!info(r"sftp://host/notes.txt").1);
    }

    #[test]
    fn clipboard_shortcuts_ignore_non_files_and_virtual_paths() {
        for row in [
            program(Some(r"D:\Editor.exe")),
            setting(),
            website(),
            command(),
            Row::at(r"archive://D:\Work\old.zip\notes.txt", 0),
            Row::at("sftp://host/file", 0),
        ] {
            for cut in [false, true] {
                let mut mark = CutFile::default();
                mark.write(&row, cut, |_, _| panic!("unexpected write"))
                    .unwrap();
            }
        }
    }

    #[test]
    fn drive_roots_can_only_be_copied() {
        let drive = Row::at(r"D:\", 0x10);
        let mut mark = CutFile::default();
        mark.write(&drive, true, |_, _| panic!("unexpected cut"))
            .unwrap();
        let mut copied = false;
        mark.write(&drive, false, |_, cut| {
            copied = !cut;
            Ok(7)
        })
        .unwrap();
        assert!(copied);
    }

    #[test]
    fn only_the_cut_row_fades() {
        let row = Row::at(r"D:\notes.txt", 0);
        let mut mark = CutFile::default();
        mark.write(&row, true, |_, _| Ok(7)).unwrap();
        assert_eq!(mark.path_if_current(|| 7), Some(Path::new(r"D:\notes.txt")));
    }

    #[test]
    fn another_clipboard_write_ends_the_fade() {
        let mut mark = CutFile::default();
        mark.write(&Row::at(r"D:\notes.txt", 0), true, |_, _| Ok(7))
            .unwrap();
        assert_eq!(mark.path_if_current(|| 8), None);
    }

    #[test]
    fn copying_clears_the_cut_mark() {
        let row = Row::at(r"D:\notes.txt", 0);
        let mut mark = CutFile::default();
        mark.write(&row, true, |_, _| Ok(7)).unwrap();
        mark.write(&row, false, |_, _| Ok(8)).unwrap();
        assert_eq!(mark.path_if_current(|| 8), None);
    }

    #[test]
    fn after_copying_the_user_is_back_where_they_were() {
        for command in [Cmd::Cut, Cmd::Copy, Cmd::CopyPath, Cmd::CopyCommandLine] {
            assert_eq!(closing_after(&command), Closing::Dismissed);
        }
        for command in [
            Cmd::Open,
            Cmd::OpenContainingFolder,
            Cmd::Properties,
            Cmd::CustomAction(0),
        ] {
            assert_eq!(closing_after(&command), Closing::ResultOpened);
        }
    }
}

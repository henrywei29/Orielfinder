//! What happens to a chosen result. The rules are those of the file list in a main
//! window. Files, programs and dialogs start on background threads.

use super::{
    commands::{command_start, CommandStart},
    rows::{FileTarget, Row, Setting, Target},
};
use crate::{
    pane::{
        context_menu::Cmd,
        menus::text_of_path,
        shell::{
            archive_behind_shortcut, error_text, local_open, note_recent_file, LocalOpen, Poster,
        },
    },
    window::{explorer::allow_explicit_explorer, hub, platform::strings},
};
use oriel_core::{
    command_line::ReadyCommand,
    launch::select_parent,
    location::{local_zip_root, VirtualLocation},
    settings::SettingsStore,
};
use oriel_fs::route::WriteRefusal;
use oriel_shell::{
    clipboard,
    context_menu::{Action as ShellAction, Event, Outcome, Request, ShellMenus, Terminal},
    fileops, find_program,
    system_items::Program,
    IconService,
};
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc,
    time::Instant,
};
use windows::Win32::Foundation::WIN32_ERROR;

/// An error is a text for the user.
pub(super) type Started = Result<(), String>;

pub(super) struct Actions {
    store: SettingsStore,
    service: Rc<IconService>,
    dialogs: ShellMenus,
    /// The Windows menu that is open or on its way.
    menu: Option<u64>,
    wake: Poster,
    checked: (mpsc::Sender<Checked>, mpsc::Receiver<Checked>),
    /// What was started and has not answered yet.
    running: HashMap<u64, Running>,
    last_id: u64,
}

struct Running {
    name: String,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Usual,
    /// Explorer is one of the programs that can open it.
    Archive,
    Terminal,
}

/// What a command does with a program.
#[derive(Debug, PartialEq, Eq)]
enum ProgramAction<'a> {
    ShowInFolder(&'a Path),
    CopyPath(&'a Path),
    Start { as_admin: bool },
}

/// What a background thread has found out about something before it starts.
enum Checked {
    Shortcut {
        name: String,
        path: PathBuf,
        /// Where it leads, if that is an archive.
        archive: Option<PathBuf>,
    },
    Command {
        program: String,
        start: Result<CommandStart, WIN32_ERROR>,
        as_admin: bool,
    },
}

/// What has answered since the last look.
#[derive(Default)]
pub(super) struct Answers {
    /// For the user, if something could not be done.
    pub failure: Option<String>,
    /// How the Windows menu was closed.
    pub menu_closed: Option<Outcome>,
}

impl Actions {
    pub fn new(store: SettingsStore, service: Rc<IconService>, wake: Poster) -> Self {
        let dialogs_wake = wake.clone();
        Self {
            store,
            service,
            dialogs: ShellMenus::new(move || dialogs_wake.post()),
            menu: None,
            wake,
            checked: mpsc::channel(),
            running: HashMap::new(),
            last_id: 0,
        }
    }

    pub fn run(&mut self, command: &Cmd, row: &Row) -> Started {
        match &row.target {
            Target::File(file) => self.run_on_file(command, &row.name, file),
            Target::Program(program) => self.run_on_program(command, program),
            Target::Setting(setting) => {
                self.open_setting(setting);
                Ok(())
            }
            Target::Website(address) if *command == Cmd::CopyAddress => {
                copied(clipboard::set_text(0, address))
            }
            Target::Website(address) => {
                self.start_dialog(&row.name, launch(address));
                Ok(())
            }
            Target::Command(_) if *command == Cmd::CopyCommandLine => {
                copied(clipboard::set_text(0, &row.name))
            }
            Target::Command(target) => {
                self.start_command_line(&target.command, *command == Cmd::RunAsAdmin)
            }
        }
    }

    fn run_on_program(&mut self, command: &Cmd, program: &Program) -> Started {
        match program_action(command, program) {
            ProgramAction::ShowInFolder(file) => show_in_folder(file),
            ProgramAction::CopyPath(file) => {
                return copied(clipboard::set_text(0, &text_of_path(file)))
            }
            ProgramAction::Start { as_admin } => {
                let item = program.item.clone();
                self.start_dialog(&program.name, ShellAction::OpenItem { item, as_admin });
            }
        }
        Ok(())
    }

    fn open_setting(&mut self, setting: &Setting) {
        let action = match setting {
            Setting::Windows(setting) => launch(&setting.link),
            Setting::ControlPanel(item) => ShellAction::OpenItem {
                item: item.item.clone(),
                as_admin: false,
            },
        };
        self.start_dialog(setting.name(), action);
    }

    fn run_on_file(&mut self, command: &Cmd, name: &str, file: &FileTarget) -> Started {
        let path = &file.path;
        match command {
            Cmd::Open if file.is_dir => hub::open_in_main(path.clone()),
            Cmd::Open => return self.open_file(name, path),
            Cmd::OpenContainingFolder => show_in_folder(path),
            Cmd::OpenWith => self.start_dialog(name, ShellAction::OpenWith(path.clone())),
            Cmd::RunAsAdmin => self.start_dialog(name, ShellAction::RunAsAdmin(path.clone())),
            Cmd::OpenTerminal => self.open_terminal(file.folder()),
            Cmd::CopyPath => return copied(clipboard::set_text(0, &text_of_path(path))),
            // Without an owner the dialog does not disappear together with this window.
            Cmd::Properties => {
                return fileops::properties(0, std::slice::from_ref(path))
                    .map_err(|error| strings().open_failed(name, &error_text(&error)))
            }
            _ => {}
        }
        Ok(())
    }

    fn open_file(&mut self, name: &str, path: &Path) -> Started {
        if VirtualLocation::from_path(path).is_some() {
            return Err(strings().write_refusal(WriteRefusal::Unsupported).into());
        }
        note_recent_file(Some(&self.store), path);
        match local_open(path) {
            LocalOpen::Folder(archive) => hub::open_in_main(archive),
            LocalOpen::Shortcut if self.check_shortcut(name, path).is_ok() => {}
            LocalOpen::Shortcut | LocalOpen::Program => self.start_program(name, path),
        }
        Ok(())
    }

    fn start_program(&mut self, name: &str, path: &Path) {
        let id = self.remember(name, Kind::Usual);
        self.service.open_default(0, id, path);
    }

    /// The same one as in a main window.
    fn open_terminal(&mut self, folder: &Path) {
        let settings = self.store.snapshot();
        let terminal = Terminal::from_setting(settings.string_value("DefaultTerminal"));
        let id = self.remember(terminal.program(), Kind::Terminal);
        self.dialogs.run(id, terminal.open_in(folder));
    }

    fn start_dialog(&mut self, name: &str, action: ShellAction) {
        let is_archive =
            matches!(&action, ShellAction::OpenWith(path) if local_zip_root(path, false).is_some());
        let kind = if is_archive {
            allow_explicit_explorer();
            Kind::Archive
        } else {
            Kind::Usual
        };
        let id = self.remember(name, kind);
        self.dialogs.run(id, action);
    }

    fn remember(&mut self, name: &str, kind: Kind) -> u64 {
        self.last_id += 1;
        let running = Running {
            name: name.to_owned(),
            kind,
        };
        self.running.insert(self.last_id, running);
        self.last_id
    }

    fn check_shortcut(&self, name: &str, link: &Path) -> io::Result<()> {
        let (name, path) = (name.to_owned(), link.to_owned());
        self.check_in_background(move || Checked::Shortcut {
            archive: archive_behind_shortcut(&path),
            name,
            path,
        })
    }

    /// Finds the program first. Only then is it certain that it cannot misunderstand a text.
    pub fn start_command_line(&self, command: &ReadyCommand, as_admin: bool) -> Started {
        let (command, program) = (command.clone(), command.line.program());
        let checked = program.clone();
        self.check_in_background(move || Checked::Command {
            program: checked,
            start: command_start(&command, find_program),
            as_admin,
        })
        .map_err(|error| strings().open_failed(&program, &error.to_string()))
    }

    /// The disk or the server with the file can take long to answer.
    fn check_in_background(
        &self,
        check: impl FnOnce() -> Checked + Send + 'static,
    ) -> io::Result<()> {
        let (sender, wake) = (self.checked.0.clone(), self.wake.clone());
        let thread = std::thread::Builder::new().name("search-window-check".into());
        thread.spawn(move || {
            if sender.send(check()).is_ok() {
                wake.post();
            }
        })?;
        Ok(())
    }

    fn start_command(&mut self, program: &str, start: CommandStart, as_admin: bool) {
        match start {
            CommandStart::OpenFolder(folder) => hub::open_in_main(folder),
            CommandStart::Launch {
                file,
                arguments,
                folder,
            } => {
                // The user has asked for Explorer and not for a window of OrielFolder.
                if is_explorer(&file) {
                    allow_explicit_explorer();
                }
                let action = ShellAction::Launch {
                    file: file.to_string_lossy().into_owned(),
                    params: arguments,
                    dir: Some(folder),
                    require_dir: false,
                    as_admin,
                };
                self.start_dialog(program, action);
            }
        }
    }

    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    pub fn cancel_menu(&mut self) {
        if self.menu.take().is_some() {
            self.dialogs.cancel_all();
        }
    }

    /// Keep the ID only when the owner may need to return focus or report a choice.
    pub fn dismiss_menu(&mut self) -> bool {
        if self.menu.is_some_and(|id| self.dialogs.dismiss(id)) {
            return true;
        }
        self.menu = None;
        false
    }

    pub fn cancel_unless_chosen(&mut self) -> bool {
        let Some(id) = self.menu else {
            return false;
        };
        if !self.dialogs.cancel_unless_chosen(id) {
            return false;
        }
        self.menu = None;
        true
    }

    pub fn show_menu(&mut self, build: impl FnOnce(u64) -> Option<Request>) -> bool {
        let Some(request) = build(self.last_id + 1) else {
            return false;
        };
        self.last_id += 1;
        self.menu = Some(request.id);
        self.dialogs.show(request);
        true
    }

    /// Goes on with everything that has answered.
    pub fn answers(&mut self) -> Answers {
        let mut answers = Answers::default();
        while let Ok(checked) = self.checked.1.try_recv() {
            answers.failure = self.go_on_with(checked).err().or(answers.failure);
        }
        for event in self.dialogs.take_events() {
            match event {
                Event::Action { id, result } => {
                    answers.failure = self.dialog_finished(id, result).or(answers.failure);
                }
                // An answer for the menu of an earlier opening must not close the window.
                Event::Closed { id, outcome } if self.menu == Some(id) => {
                    self.menu = None;
                    answers.menu_closed = Some(outcome);
                }
                _ => {}
            }
        }
        answers
    }

    fn go_on_with(&mut self, checked: Checked) -> Started {
        match checked {
            Checked::Shortcut {
                archive: Some(archive),
                ..
            } => hub::open_in_main(archive),
            Checked::Shortcut { name, path, .. } => self.start_program(&name, &path),
            Checked::Command {
                program,
                start: Ok(start),
                as_admin,
            } => self.start_command(&program, start, as_admin),
            Checked::Command {
                program,
                start: Err(error),
                ..
            } => return Err(strings().open_failed(&program, &error_text(&error.into()))),
        }
        Ok(())
    }

    fn dialog_finished(&mut self, id: u64, result: Result<(), String>) -> Option<String> {
        let running = self.running.remove(&id);
        let kind = running.as_ref().map(|running| running.kind);
        let Err(error) = result else {
            // The user may have taken longer to choose a program than the permission lasts.
            if kind == Some(Kind::Archive) {
                allow_explicit_explorer();
            }
            return None;
        };
        Some(match running {
            Some(Running {
                name,
                kind: Kind::Terminal,
            }) => strings().terminal_failed(&name),
            _ => strings().shell_action_failed(&error),
        })
    }

    /// The icon service has tried to open a file.
    pub fn program_started(
        &mut self,
        id: u64,
        result: windows::core::Result<()>,
    ) -> Option<String> {
        let running = self.running.remove(&id)?;
        let error = result.err()?;
        Some(strings().open_failed(&running.name, &error_text(&error)))
    }
}

/// A program from the Store has no file to show, so every command starts it.
fn program_action<'a>(command: &Cmd, program: &'a Program) -> ProgramAction<'a> {
    match (command, &program.file) {
        (Cmd::OpenContainingFolder, Some(file)) => ProgramAction::ShowInFolder(file),
        (Cmd::CopyPath, Some(file)) => ProgramAction::CopyPath(file),
        _ => ProgramAction::Start {
            as_admin: *command == Cmd::RunAsAdmin,
        },
    }
}

/// Opens the folder and selects the item in it. What is in no folder opens itself.
pub(in crate::window) fn show_in_folder(path: &Path) {
    let place = VirtualLocation::from_path(path)
        .is_none()
        .then(|| select_parent(path))
        .flatten();
    let Some((parent, name)) = place else {
        hub::open_in_main(path.to_owned());
        return;
    };
    hub::submit(hub::Delivery {
        forward: hub::Forward::Select { parent, name },
        foreground: None,
        received: Instant::now(),
    });
}

/// Windows opens the link with the program that is responsible for this kind.
fn launch(link: &str) -> ShellAction {
    ShellAction::Launch {
        file: link.to_owned(),
        params: String::new(),
        dir: None,
        require_dir: false,
        as_admin: false,
    }
}

fn is_explorer(file: &Path) -> bool {
    let name = file.file_name();
    name.is_some_and(|name| name.eq_ignore_ascii_case("explorer.exe"))
}

fn copied(result: windows::core::Result<u32>) -> Started {
    result
        .map(drop)
        .map_err(|_| strings().clipboard_failed().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_shell::system_items::ItemId;

    fn program(file: Option<&str>) -> Program {
        Program {
            name: "Editor".into(),
            app_id: "editor".into(),
            file: file.map(PathBuf::from),
            item: ItemId::desktop_for_test(),
        }
    }

    #[test]
    fn a_program_can_show_the_file_that_it_starts() {
        const FILE: &str = r"C:\Program Files\Editor\editor.exe";
        let program = program(Some(FILE));
        let action = |command| program_action(&command, &program);
        let file = Path::new(FILE);
        assert_eq!(
            action(Cmd::OpenContainingFolder),
            ProgramAction::ShowInFolder(file)
        );
        assert_eq!(action(Cmd::CopyPath), ProgramAction::CopyPath(file));
        assert_eq!(action(Cmd::Open), ProgramAction::Start { as_admin: false });
        assert_eq!(
            action(Cmd::RunAsAdmin),
            ProgramAction::Start { as_admin: true }
        );
    }

    #[test]
    fn only_explorer_itself_may_open_a_window_of_explorer() {
        for (file, expected) in [
            (r"C:\Windows\explorer.exe", true),
            (r"C:\WINDOWS\EXPLORER.EXE", true),
            (r"D:\Tools\my explorer.exe", false),
            (r"C:\Windows\explorer.exe\tool.exe", false),
        ] {
            assert_eq!(is_explorer(Path::new(file)), expected, "{file}");
        }
    }

    #[test]
    fn a_program_without_a_file_is_started() {
        let program = program(None);
        assert_eq!(
            program_action(&Cmd::OpenContainingFolder, &program),
            ProgramAction::Start { as_admin: false }
        );
    }
}

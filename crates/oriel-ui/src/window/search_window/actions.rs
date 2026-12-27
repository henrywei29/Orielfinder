//! What happens to a chosen result. The rules are those of the file list in a main
//! window. Files, programs and dialogs start on background threads.

use super::rows::{FileTarget, Row, Setting, Target};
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
    launch::select_parent,
    location::{local_zip_root, VirtualLocation},
    settings::SettingsStore,
};
use oriel_fs::route::WriteRefusal;
use oriel_shell::{
    clipboard,
    context_menu::{Action as ShellAction, Event, ShellMenus},
    fileops,
    system_items::Program,
    IconService,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc,
    time::Instant,
};

/// An error is a text for the user.
type Started = Result<(), String>;

pub(super) struct Actions {
    store: SettingsStore,
    service: Rc<IconService>,
    dialogs: ShellMenus,
    wake: Poster,
    shortcuts: (mpsc::Sender<Shortcut>, mpsc::Receiver<Shortcut>),
    /// What was started and has not answered yet.
    running: HashMap<u64, Running>,
    last_id: u64,
}

struct Running {
    name: String,
    /// Explorer is one of the programs that can open an archive.
    may_open_explorer: bool,
}

/// What a command does with a program.
#[derive(Debug, PartialEq, Eq)]
enum ProgramAction<'a> {
    ShowInFolder(&'a Path),
    CopyPath(&'a Path),
    Start { as_admin: bool },
}

/// A shortcut after a look at where it leads.
struct Shortcut {
    name: String,
    path: PathBuf,
    archive: Option<PathBuf>,
}

impl Actions {
    pub fn new(store: SettingsStore, service: Rc<IconService>, wake: Poster) -> Self {
        let dialogs_wake = wake.clone();
        Self {
            store,
            service,
            dialogs: ShellMenus::new(move || dialogs_wake.post()),
            wake,
            shortcuts: mpsc::channel(),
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
            Cmd::Copy => return copied(clipboard::set_files(std::slice::from_ref(path), false)),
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
            LocalOpen::Shortcut if self.check_shortcut(name, path) => {}
            LocalOpen::Shortcut | LocalOpen::Program => self.start_program(name, path),
        }
        Ok(())
    }

    fn start_program(&mut self, name: &str, path: &Path) {
        let id = self.remember(name, false);
        self.service.open_default(0, id, path);
    }

    fn start_dialog(&mut self, name: &str, action: ShellAction) {
        let is_archive =
            matches!(&action, ShellAction::OpenWith(path) if local_zip_root(path, false).is_some());
        if is_archive {
            allow_explicit_explorer();
        }
        let id = self.remember(name, is_archive);
        self.dialogs.run(id, action);
    }

    fn remember(&mut self, name: &str, may_open_explorer: bool) -> u64 {
        self.last_id += 1;
        let running = Running {
            name: name.to_owned(),
            may_open_explorer,
        };
        self.running.insert(self.last_id, running);
        self.last_id
    }

    /// False if no thread could be started.
    fn check_shortcut(&self, name: &str, link: &Path) -> bool {
        let (sender, wake) = (self.shortcuts.0.clone(), self.wake.clone());
        let (name, path) = (name.to_owned(), link.to_owned());
        std::thread::Builder::new()
            .name("search-window-shortcut".into())
            .spawn(move || {
                let archive = archive_behind_shortcut(&path);
                let checked = Shortcut {
                    name,
                    path,
                    archive,
                };
                if sender.send(checked).is_ok() {
                    wake.post();
                }
            })
            .is_ok()
    }

    /// Goes on with everything that has answered. The result is for the user, if
    /// something could not be done.
    pub fn answers(&mut self) -> Option<String> {
        while let Ok(shortcut) = self.shortcuts.1.try_recv() {
            match shortcut.archive {
                Some(archive) => hub::open_in_main(archive),
                None => self.start_program(&shortcut.name, &shortcut.path),
            }
        }
        let mut failure = None;
        for event in self.dialogs.take_events() {
            if let Event::Action { id, result } = event {
                failure = self.dialog_finished(id, result).or(failure);
            }
        }
        failure
    }

    fn dialog_finished(&mut self, id: u64, result: Result<(), String>) -> Option<String> {
        let running = self.running.remove(&id);
        match result {
            Ok(()) => {
                // The user may have taken longer to choose a program than the permission lasts.
                if running.is_some_and(|running| running.may_open_explorer) {
                    allow_explicit_explorer();
                }
                None
            }
            Err(error) => Some(strings().shell_action_failed(&error)),
        }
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
    }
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
    fn a_program_without_a_file_is_started() {
        let program = program(None);
        assert_eq!(
            program_action(&Cmd::OpenContainingFolder, &program),
            ProgramAction::Start { as_admin: false }
        );
    }
}

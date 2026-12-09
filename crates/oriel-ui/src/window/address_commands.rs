//! Worker-only address command existence checks and ShellExecute; no process
//! launch is performed by the UI thread, including the unknown-word fallback.
use super::*;
use crate::{pane::address_command::AddressCommand, workspace::PaneId};
use std::path::{Path, PathBuf};

pub(super) struct Result {
    pane: PaneId,
    serial: u64,
    origin: PathBuf,
    command: AddressCommand,
    outcome: Outcome,
    dry_run: bool,
}
enum Outcome {
    Path(PathBuf),
    Launched,
    Failed,
    VirtualTerminal,
}

impl nav_popup::State {
    pub(crate) fn address_command(
        &mut self,
        window: Arc<AtomicIsize>,
        pane: PaneId,
        origin: PathBuf,
        input: String,
        command: AddressCommand,
        terminal: Option<String>,
    ) -> io::Result<()> {
        self.command_serial = self.command_serial.wrapping_add(1);
        let serial = self.command_serial;
        let (send, wake) = self.sender(window);
        std::thread::Builder::new()
            .name("address-command".into())
            .spawn(move || {
                #[cfg(not(feature = "release"))]
                let dry_run = std::env::var_os("ORIEL_LAUNCH_DRY_RUN").is_some_and(|s| s == "1");
                #[cfg(feature = "release")]
                let dry_run = false;
                let mut command = command;
                // Existing files/directories always retain M2-M8 path semantics.
                // This may probe UNC; it runs exclusively on this short-lived worker.
                let existing = crate::pane::navigation::address_input(&input, &origin)
                    .ok()
                    .filter(|p| p.exists());
                let outcome = if let Some(path) = existing {
                    Outcome::Path(path)
                } else if command.kind == "terminal" && command.cwd.is_none() {
                    Outcome::VirtualTerminal
                } else {
                    if command.kind == "terminal" && command.file == "wt.exe" {
                        let kind =
                            oriel_shell::context_menu::Terminal::from_setting(terminal.as_deref());
                        if let Some(cwd) = &command.cwd {
                            (command.file, command.params) = kind.command(cwd);
                        }
                    }
                    if command.kind == "terminal"
                        && command.cwd.as_ref().is_none_or(|p| !p.is_dir())
                    {
                        Outcome::Failed
                    } else if dry_run || launch(&command).is_ok() {
                        Outcome::Launched
                    } else {
                        Outcome::Failed
                    }
                };
                if send
                    .send(nav_popup::Delivery::Address(Result {
                        pane,
                        serial,
                        origin,
                        command,
                        outcome,
                        dry_run,
                    }))
                    .is_ok()
                {
                    wake.post();
                }
            })
            .map(|_| ())
    }
}

fn launch(command: &AddressCommand) -> windows::core::Result<()> {
    use windows::Win32::{
        System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        UI::Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW},
    };
    // SAFETY: this is a new worker with no COM objects; balance successful init.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let file = HSTRING::from(&command.file);
    let params = HSTRING::from(&command.params);
    let directory = command
        .cwd
        .as_deref()
        .map(Path::as_os_str)
        .map(HSTRING::from);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        lpDirectory: directory
            .as_ref()
            .map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: owned, NUL-terminated input buffers outlive this synchronous worker
    // call; no process handle is requested and nothing is retained by the UI.
    let result = unsafe { ShellExecuteExW(&mut info) };
    // SAFETY: same worker, successful init above, all Shell call inputs are owned.
    unsafe {
        CoUninitialize();
    }
    result
}

impl App {
    pub(super) fn address_command_result(&mut self, result: Result) {
        let Result {
            pane,
            serial,
            origin,
            command,
            outcome,
            dry_run,
        } = result;
        if serial != self.nav_popup.command_serial
            || self
                .win
                .panes
                .get(pane)
                .is_none_or(|s| s.navigation.current != origin)
        {
            return;
        }
        if matches!(outcome, Outcome::Launched) {
            record(
                &self.diag,
                "address_command",
                &[
                    ("kind", command.kind),
                    ("file", &command.file),
                    (
                        "cwd",
                        &command
                            .cwd
                            .as_ref()
                            .map_or_else(String::new, |p| p.to_string_lossy().into_owned()),
                    ),
                    ("dry_run", &dry_run.to_string()),
                    ("pane", &pane.0.to_string()),
                ],
            );
        }
        self.with_pane_id(pane, |p, ctx| match outcome {
            Outcome::Path(path) => p.navigate_address_folder(ctx, path),
            Outcome::Failed | Outcome::VirtualTerminal => {
                let key = if matches!(outcome, Outcome::VirtualTerminal) {
                    oriel_core::catalogue::Key::Nav_TerminalNeedsFolder
                } else {
                    oriel_core::catalogue::Key::Op_PathNotFoundShort
                };
                p.toast(
                    ctx,
                    p.s.model.strings.t(key),
                    crate::pane::toast::ToastKind::Error,
                    None,
                );
                record(
                    ctx.diag,
                    "address_command_failed",
                    &[("kind", command.kind), ("pane", &pane.0.to_string())],
                );
            }
            Outcome::Launched => {}
        });
    }
}

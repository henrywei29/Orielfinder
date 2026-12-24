//! Windows login startup status and registration for the current identity.

use crate::identity::CURRENT;
use std::{fmt, io, path::Path};
use windows::{
    core::HSTRING,
    Win32::{Foundation::*, System::Registry::*},
};

#[path = "autostart_task.rs"]
mod task;
use task::{Info, Task};

/// How the app starts when the user signs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    Registry,
    Task,
}

impl Mode {
    pub fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Registry => "registry",
            Self::Task => "task",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        [Self::Off, Self::Registry, Self::Task]
            .into_iter()
            .find(|m| m.id() == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Enabled,
    Disabled,
    DisabledByUser,
    /// The task exists but was turned off in Task Scheduler.
    TaskDisabled,
    DisabledByPolicy,
    EnabledByPolicy,
    Unavailable,
}

impl State {
    pub fn on(self) -> bool {
        matches!(self, Self::Enabled | Self::EnabledByPolicy)
    }

    pub fn changeable(self) -> bool {
        matches!(self, Self::Enabled | Self::Disabled | Self::TaskDisabled)
    }
}

#[derive(Clone, Copy, Default)]
pub struct Facts {
    pub exe_available: bool,
    pub run_present: bool,
    pub user_disabled: bool,
    pub policy_disabled: bool,
    pub policy_enabled: bool,
}

pub fn describe(facts: io::Result<Facts>) -> State {
    match facts {
        Err(_)
        | Ok(Facts {
            exe_available: false,
            ..
        }) => State::Unavailable,
        Ok(Facts {
            policy_disabled: true,
            ..
        }) => State::DisabledByPolicy,
        Ok(Facts {
            policy_enabled: true,
            ..
        }) => State::EnabledByPolicy,
        Ok(Facts {
            user_disabled: true,
            ..
        }) => State::DisabledByUser,
        Ok(Facts {
            run_present: true, ..
        }) => State::Enabled,
        Ok(_) => State::Disabled,
    }
}

/// The self-launch arguments, when present, include their leading space.
pub fn run_command(exe: &Path, self_args: &str) -> io::Result<String> {
    let exe = exe
        .as_os_str()
        .to_str()
        .filter(|s| !s.contains(['"', '\0']))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid startup executable path",
            )
        })?;
    Ok(format!("\"{exe}\" --startup{self_args}"))
}

pub struct Status {
    pub state: State,
    pub mode: Mode,
    pub command: Option<String>,
    /// The program recorded in this identity's logon task, if there is one.
    pub task_exe: Option<String>,
}

/// Windows (Task Manager or policy) refuses the change; the UI explains the state.
#[derive(Debug)]
pub struct Blocked(pub State);

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

impl std::error::Error for Blocked {}

/// The state behind a refusal, when `error` is one.
pub fn blocked_by(error: &io::Error) -> Option<State> {
    error.get_ref()?.downcast_ref::<Blocked>().map(|b| b.0)
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const POLICY: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";

struct RunKeys {
    run: String,
    approved: String,
    policy_hkcu: String,
    // A read-only location. Tests inject a second HKCU path instead.
    policy_hklm: Option<(HKEY, String)>,
}

impl RunKeys {
    fn current() -> io::Result<Self> {
        #[cfg(not(feature = "release"))]
        if let Some(root) = std::env::var_os("ORIEL_AUTOSTART_TEST_ROOT") {
            return Self::test_root(&root.to_string_lossy());
        }
        Ok(Self::real())
    }

    #[cfg(any(test, not(feature = "release")))]
    fn test_root(root: &str) -> io::Result<Self> {
        let prefix = r"Software\OrielFolderDevTest\";
        let tail = root.get(prefix.len()..).filter(|_| {
            root.get(..prefix.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
        });
        if tail.is_none_or(|s| {
            s.is_empty() || s.split('\\').any(|p| p.is_empty() || p == "." || p == "..")
        }) || root.contains(['/', '\0'])
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid autostart test root",
            ));
        }
        Ok(Self {
            run: format!(r"{root}\Run"),
            approved: format!(r"{root}\StartupApproved\Run"),
            policy_hkcu: format!(r"{root}\UserPolicy"),
            policy_hklm: Some((HKEY_CURRENT_USER, format!(r"{root}\MachinePolicy"))),
        })
    }
    fn real() -> Self {
        Self {
            run: RUN.into(),
            approved: APPROVED.into(),
            policy_hkcu: POLICY.into(),
            policy_hklm: Some((HKEY_LOCAL_MACHINE, POLICY.into())),
        }
    }

    fn read(&self, exe_available: bool) -> io::Result<(Facts, Option<String>)> {
        let name = CURRENT.run_value_name;
        let run = read_value(
            HKEY_CURRENT_USER,
            &self.run,
            name,
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
        )?;
        let approved = read_value(HKEY_CURRENT_USER, &self.approved, name, RRF_RT_REG_BINARY)?;
        let (mut policy_disabled, mut policy_enabled) =
            policy(HKEY_CURRENT_USER, &self.policy_hkcu)?;
        if let Some((root, path)) = &self.policy_hklm {
            let (disabled, enabled) = policy(*root, path)?;
            policy_disabled |= disabled;
            policy_enabled |= enabled;
        }
        let command = run.as_ref().map(|bytes| {
            let (units, _) = bytes.as_chunks::<2>();
            let units: Vec<_> = units
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .take_while(|&u| u != 0)
                .collect();
            String::from_utf16_lossy(&units)
        });
        let facts = Facts {
            exe_available,
            run_present: run.is_some(),
            user_disabled: approved
                .as_deref()
                .and_then(|v| v.first())
                .is_some_and(|b| b & 1 != 0),
            policy_disabled,
            policy_enabled,
        };
        Ok((facts, command))
    }

    fn state(&self, exe_available: bool) -> Status {
        match self.read(exe_available) {
            Ok((facts, command)) => {
                let state = describe(Ok(facts));
                Status {
                    state,
                    mode: if state.on() {
                        Mode::Registry
                    } else {
                        Mode::Off
                    },
                    command,
                    task_exe: None,
                }
            }
            Err(error) => Status {
                state: describe(Err(error)),
                mode: Mode::Off,
                command: None,
                task_exe: None,
            },
        }
    }

    fn enable(&self, exe: &Path, self_args: &str) -> io::Result<()> {
        let state = self.state(exe.is_file()).state;
        if !state.changeable() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                Blocked(state),
            ));
        }
        let command = HSTRING::from(run_command(exe, self_args)?);
        // SAFETY: fixed identity value name and an HKCU-relative Run path. The UTF-16
        // buffer, including its terminator, stays live through the call.
        let result = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(self.run.as_str()),
                &HSTRING::from(CURRENT.run_value_name),
                REG_SZ.0,
                Some(command.as_ptr().cast()),
                (command.len() as u32 + 1) * 2,
            )
        };
        result.ok().map_err(io::Error::other)
    }

    fn disable(&self) -> io::Result<()> {
        // SAFETY: only the current identity's value in the HKCU-relative Run path.
        let result = unsafe {
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(self.run.as_str()),
                &HSTRING::from(CURRENT.run_value_name),
            )
        };
        if absent(result) {
            return Ok(());
        }
        result.ok().map_err(io::Error::other)
    }
}

fn policy(root: HKEY, path: &str) -> io::Result<(bool, bool)> {
    let disabled = read_value(root, path, "DisableCurrentUserRun", RRF_RT_REG_DWORD)?
        .is_some_and(|bytes| bytes == 1u32.to_le_bytes());
    let enabled = read_value(
        root,
        &format!("{path}\\Run"),
        CURRENT.run_value_name,
        RRF_RT_ANY,
    )?
    .is_some();
    Ok((disabled, enabled))
}

fn absent(code: WIN32_ERROR) -> bool {
    matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)
}

fn read_value(
    root: HKEY,
    path: &str,
    name: &str,
    kind: REG_ROUTINE_FLAGS,
) -> io::Result<Option<Vec<u8>>> {
    let key = HSTRING::from(path);
    let value = HSTRING::from(name);
    let mut size = 0;
    let flags = kind | RRF_NOEXPAND;
    // SAFETY: RegGetValueW opens the subkey for a read only. First obtain the
    // required size, then pass an owned writable buffer of that size.
    let result = unsafe { RegGetValueW(root, &key, &value, flags, None, None, Some(&mut size)) };
    if absent(result) {
        return Ok(None);
    }
    result.ok().map_err(io::Error::other)?;
    let mut data = vec![0u8; size as usize];
    if size != 0 {
        let result = unsafe {
            RegGetValueW(
                root,
                &key,
                &value,
                flags,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if absent(result) {
            return Ok(None);
        }
        result.ok().map_err(io::Error::other)?;
        data.truncate(size as usize);
    }
    Ok(Some(data))
}

/// The two places a start can be registered. Tests replace them with a fake.
trait Entries {
    fn run(&self) -> Status;
    fn set_run(&self) -> io::Result<()>;
    fn clear_run(&self) -> io::Result<()>;
    fn task(&self) -> io::Result<Option<Info>>;
    fn set_task(&self, enabled: bool) -> io::Result<()>;
    fn clear_task(&self) -> io::Result<()>;
    fn exe(&self) -> &str;
    fn exists(&self, exe: &str) -> bool;
}

/// Combines both registrations into the one state the user sees.
fn resolve(run: Status, task: io::Result<Option<Info>>) -> Status {
    let task = match task {
        Ok(Some(task)) => task,
        Ok(None) => return run,
        // Never report "off" when the task could not be read.
        Err(_) if run.state == State::Disabled => {
            return Status {
                state: State::Unavailable,
                ..run
            }
        }
        Err(_) => return run,
    };
    let task_exe = Some(task.exe.clone());
    if run.state == State::Unavailable || (!task.enabled && run.state.on()) {
        return Status { task_exe, ..run };
    }
    Status {
        state: if task.enabled {
            State::Enabled
        } else {
            State::TaskDisabled
        },
        mode: Mode::Task,
        command: Some(format!("\"{}\" {}", task.exe, task.args)),
        task_exe,
    }
}

fn undo(error: io::Error, undone: io::Result<()>) -> io::Error {
    match undone {
        Ok(()) => error,
        Err(second) => io::Error::other(format!("{error}; undo: {second}")),
    }
}

/// Adds the new registration first and removes the old one last, so a failure
/// keeps what worked before and both never stay active.
fn switch(entries: &impl Entries, mode: Mode) -> io::Result<()> {
    let run = entries.run();
    if mode == Mode::Off {
        let (task, run) = (entries.clear_task(), entries.clear_run());
        return match (task, run) {
            (Err(a), Err(b)) => Err(io::Error::other(format!("{a}; {b}"))),
            (a, b) => a.and(b),
        };
    }
    let task = entries.task()?;
    let task_on = task.as_ref().is_some_and(|t| t.enabled);
    if !run.state.changeable() && !(mode == Mode::Task && task_on) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            Blocked(run.state),
        ));
    }
    let not_kept = || io::Error::other("Windows did not keep the new startup entry");
    if mode == Mode::Registry {
        let undo_run = |error| {
            if run.state.on() {
                error
            } else {
                undo(error, entries.clear_run())
            }
        };
        entries.set_run().map_err(undo_run)?;
        if !entries.run().state.on() {
            return Err(undo_run(not_kept()));
        }
        if task.is_some() {
            entries.clear_task().map_err(undo_run)?;
        }
    } else {
        let undo_task = |error| {
            if task_on {
                error
            } else {
                undo(error, entries.clear_task())
            }
        };
        entries.set_task(true).map_err(undo_task)?;
        let kept = entries.task().map_err(undo_task)?;
        if !kept.is_some_and(|t| t.enabled && same_path(&t.exe, entries.exe())) {
            return Err(undo_task(not_kept()));
        }
        if run.command.is_some() {
            entries.clear_run().map_err(undo_task)?;
        }
    }
    Ok(())
}

fn same_path(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Points the task at this program when its old one is gone. A copy that still
/// exists keeps the task, and a task the user turned off stays off.
fn repair(entries: &impl Entries) -> io::Result<bool> {
    let Some(task) = entries.task()? else {
        return Ok(false);
    };
    if task.exe.is_empty() || same_path(&task.exe, entries.exe()) || entries.exists(&task.exe) {
        return Ok(false);
    }
    entries.set_task(task.enabled)?;
    Ok(true)
}

struct Windows {
    keys: RunKeys,
    task: Task,
    exe: String,
    self_args: String,
}

impl Windows {
    fn current() -> io::Result<Self> {
        use crate::identity::{instance_scope, self_launch_args};
        let exe = std::env::current_exe()?;
        let scope = instance_scope();
        let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from);
        let self_args = self_launch_args(scope.as_deref(), base.as_deref())?;
        // Rejects the paths that neither registration can express.
        run_command(&exe, &self_args)?;
        Ok(Self {
            keys: RunKeys::current()?,
            task: current_task(),
            exe: exe.to_string_lossy().into_owned(),
            self_args,
        })
    }
}

fn current_task() -> Task {
    #[cfg(not(feature = "release"))]
    if let Some(root) = std::env::var_os("ORIEL_AUTOSTART_TEST_ROOT") {
        return test_task(&root.to_string_lossy());
    }
    Task {
        name: format!("{} Startup", CURRENT.run_value_name),
        expires: None,
    }
}

/// A name no real task uses, distinct for every test root.
#[cfg(any(test, not(feature = "release")))]
fn test_task(root: &str) -> Task {
    let tail: String = root
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    Task {
        name: format!("OrielFolderDevTest {tail}"),
        expires: Some(task::expiry(10)),
    }
}

impl Entries for Windows {
    fn run(&self) -> Status {
        self.keys.state(self.exists(&self.exe))
    }
    fn set_run(&self) -> io::Result<()> {
        self.keys.enable(Path::new(&self.exe), &self.self_args)
    }
    fn clear_run(&self) -> io::Result<()> {
        self.keys.disable()
    }
    fn task(&self) -> io::Result<Option<Info>> {
        self.task.read()
    }
    fn set_task(&self, enabled: bool) -> io::Result<()> {
        self.task.write(&Info {
            exe: self.exe.clone(),
            args: format!("--startup{}", self.self_args),
            enabled,
        })
    }
    fn clear_task(&self) -> io::Result<()> {
        self.task.delete()
    }
    fn exe(&self) -> &str {
        &self.exe
    }
    fn exists(&self, exe: &str) -> bool {
        Path::new(exe).is_file()
    }
}

/// Reads both registrations. Uses COM: call it from a worker thread.
pub fn state() -> Status {
    Windows::current().map_or(
        Status {
            state: State::Unavailable,
            mode: Mode::Off,
            command: None,
            task_exe: None,
        },
        |entries| resolve(entries.run(), entries.task()),
    )
}

/// Switches the startup method. Uses COM: call it from a worker thread.
pub fn set_mode(mode: Mode) -> io::Result<()> {
    switch(&Windows::current()?, mode)
}

/// Follows a moved program. Uses COM: call it from a worker thread.
pub fn repair_task() -> io::Result<bool> {
    repair(&Windows::current()?)
}

/// Cheap check for a normal launch: `recorded` is the program the task was created for.
pub fn task_moved(recorded: &str) -> bool {
    !recorded.is_empty()
        && std::env::current_exe().is_ok_and(|exe| !same_path(&exe.to_string_lossy(), recorded))
}

#[cfg(not(feature = "release"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    On,
    Task,
    Off,
    State,
}

#[cfg(not(feature = "release"))]
impl Action {
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "on" => Some(Self::On),
            "task" => Some(Self::Task),
            "off" => Some(Self::Off),
            "state" => Some(Self::State),
            _ => None,
        }
    }

    pub fn apply(self) -> io::Result<Status> {
        // Dev automation may only mutate an isolated subtree, never the real Run key.
        if self != Self::State {
            let root = std::env::var("ORIEL_AUTOSTART_TEST_ROOT").map_err(|_| {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "autostart hook requires a test root",
                )
            })?;
            RunKeys::test_root(&root)?;
        }
        match self {
            Self::On => set_mode(Mode::Registry)?,
            Self::Task => set_mode(Mode::Task)?,
            Self::Off => set_mode(Mode::Off)?,
            Self::State => {}
        }
        Ok(state())
    }
}

#[cfg(test)]
#[path = "autostart_tests.rs"]
mod tests;

//! Windows login startup status and Dev registration.

use crate::identity::CURRENT;
use std::{io, path::Path};
use windows::{
    core::HSTRING,
    Win32::{Foundation::*, System::Registry::*},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Enabled,
    Disabled,
    DisabledByUser,
    DisabledByPolicy,
    EnabledByPolicy,
    Unavailable,
}

impl State {
    pub fn on(self) -> bool {
        matches!(self, Self::Enabled | Self::EnabledByPolicy)
    }

    pub fn changeable(self) -> bool {
        matches!(self, Self::Enabled | Self::Disabled)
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
    pub command: Option<String>,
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

    #[cfg(not(feature = "release"))]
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
            Ok((facts, command)) => Status {
                state: describe(Ok(facts)),
                command,
            },
            Err(error) => Status {
                state: describe(Err(error)),
                command: None,
            },
        }
    }

    #[cfg(not(feature = "release"))]
    fn enable(&self, exe: &Path, self_args: &str) -> io::Result<()> {
        let state = self.state(exe.is_file()).state;
        if !state.changeable() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{state:?}"),
            ));
        }
        let command = HSTRING::from(run_command(exe, self_args)?);
        // SAFETY: fixed Dev value name and an HKCU-relative Run path. The UTF-16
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

    #[cfg(not(feature = "release"))]
    fn disable(&self) -> io::Result<()> {
        // SAFETY: only the Dev value in the HKCU-relative Run path.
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

pub fn state() -> Status {
    RunKeys::current().map_or(
        Status {
            state: State::Unavailable,
            command: None,
        },
        |keys| keys.state(std::env::current_exe().is_ok_and(|path| path.is_file())),
    )
}

#[cfg(not(feature = "release"))]
pub fn enable() -> io::Result<()> {
    use crate::identity::{instance_scope, self_launch_args};
    let exe = std::env::current_exe()?;
    let scope = instance_scope();
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from);
    let self_args = self_launch_args(scope.as_deref(), base.as_deref())?;
    RunKeys::current()?.enable(&exe, &self_args)
}

#[cfg(not(feature = "release"))]
pub fn disable() -> io::Result<()> {
    RunKeys::current()?.disable()
}

#[cfg(not(feature = "release"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    On,
    Off,
    State,
}

#[cfg(not(feature = "release"))]
impl Action {
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "on" => Some(Self::On),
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
            Self::On => enable()?,
            Self::Off => disable()?,
            Self::State => {}
        }
        Ok(state())
    }
}

#[cfg(all(test, not(feature = "release")))]
#[path = "autostart_tests.rs"]
mod tests;

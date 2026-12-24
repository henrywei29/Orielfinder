//! The current user's logon task, through the Task Scheduler COM interface.
//! No elevation: an interactive-token task for the signed-in user.

use crate::identity::CURRENT;
use std::{io, path::Path};
use windows::{
    core::{BSTR, HRESULT, VARIANT},
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, RPC_E_CHANGED_MODE},
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                COINIT_MULTITHREADED,
            },
            TaskScheduler::*,
        },
    },
};

/// What is registered now. `exe` is empty when the task is not a single program start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Info {
    pub exe: String,
    pub args: String,
    pub enabled: bool,
}

pub(super) struct Task {
    pub name: String,
    /// Test tasks expire by themselves, so a killed test cannot leave one behind.
    pub expires: Option<String>,
}

/// Balances a successful CoInitializeEx on the worker thread.
struct Com(bool);

impl Com {
    fn enter() -> io::Result<Self> {
        // SAFETY: paired with CoUninitialize in Drop only when this call succeeded.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if result == RPC_E_CHANGED_MODE {
            return Ok(Self(false));
        }
        result.ok()?;
        Ok(Self(true))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful call in `enter` on this same thread.
            unsafe { CoUninitialize() };
        }
    }
}

fn missing(error: &windows::core::Error) -> bool {
    [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND]
        .into_iter()
        .any(|code| error.code() == HRESULT::from_win32(code.0))
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// Starts at logon without a delay, at normal priority and with no time or battery limit.
pub(super) fn definition(user: &str, info: &Info, expires: Option<&str>) -> String {
    let user = escape(user);
    let folder = Path::new(&info.exe)
        .parent()
        .map(|p| escape(&p.to_string_lossy()))
        .unwrap_or_default();
    let end = expires.map_or(String::new(), |at| {
        format!("<EndBoundary>{at}</EndBoundary>")
    });
    let delete = expires.map_or("", |_| {
        "<DeleteExpiredTaskAfter>PT0S</DeleteExpiredTaskAfter>"
    });
    format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-16"?>"#,
            r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">"#,
            "<RegistrationInfo><Description>Starts {name} when you sign in.</Description></RegistrationInfo>",
            "<Triggers><LogonTrigger><Enabled>true</Enabled>{end}<UserId>{user}</UserId></LogonTrigger></Triggers>",
            r#"<Principals><Principal id="Author"><UserId>{user}</UserId>"#,
            "<LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>",
            "<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>",
            "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>",
            "<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>",
            "<AllowHardTerminate>false</AllowHardTerminate>",
            "<StartWhenAvailable>false</StartWhenAvailable>",
            "<RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>",
            "<IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>",
            "<AllowStartOnDemand>true</AllowStartOnDemand><Enabled>{enabled}</Enabled><Hidden>false</Hidden>",
            "<RunOnlyIfIdle>false</RunOnlyIfIdle><WakeToRun>false</WakeToRun>",
            "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>{delete}<Priority>4</Priority></Settings>",
            r#"<Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>{args}</Arguments>"#,
            "<WorkingDirectory>{folder}</WorkingDirectory></Exec></Actions></Task>",
        ),
        name = CURRENT.display_name,
        end = end,
        user = user,
        enabled = info.enabled,
        delete = delete,
        exe = escape(&info.exe),
        args = escape(&info.args),
        folder = folder,
    )
}

/// UTC time `minutes` from now, in the form the task schema expects.
#[cfg(any(test, not(feature = "release")))]
pub(super) fn expiry(minutes: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let at = now + minutes * 60;
    let (days, secs) = ((at / 86_400) as i64, at % 86_400);
    // Days since 1970-01-01 to a Gregorian date (era of 400 years, year starting in March).
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

impl Task {
    fn with<T>(
        &self,
        run: impl FnOnce(&ITaskService, &ITaskFolder) -> windows::core::Result<T>,
    ) -> io::Result<T> {
        let _com = Com::enter()?;
        // SAFETY: COM is initialized on this thread for the lifetime of every interface
        // below; all of them are released before `_com` drops.
        let result = unsafe {
            CoCreateInstance::<_, ITaskService>(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
                .and_then(|service| {
                    let empty = VARIANT::default();
                    service.Connect(&empty, &empty, &empty, &empty)?;
                    let folder = service.GetFolder(&BSTR::from("\\"))?;
                    run(&service, &folder)
                })
        };
        Ok(result?)
    }

    pub fn read(&self) -> io::Result<Option<Info>> {
        self.with(|_, folder| {
            // SAFETY: live interfaces and owned strings only.
            let task = match unsafe { folder.GetTask(&BSTR::from(self.name.as_str())) } {
                Ok(task) => task,
                Err(error) if missing(&error) => return Ok(None),
                Err(error) => return Err(error),
            };
            read_info(&task).map(Some)
        })
    }

    pub fn write(&self, info: &Info) -> io::Result<()> {
        self.with(|service, folder| {
            let empty = VARIANT::default();
            // SAFETY: live interfaces; every string outlives the call that borrows it.
            unsafe {
                let user = format!(
                    "{}\\{}",
                    service.ConnectedDomain()?,
                    service.ConnectedUser()?
                );
                folder.RegisterTask(
                    &BSTR::from(self.name.as_str()),
                    &BSTR::from(definition(&user, info, self.expires.as_deref())),
                    TASK_CREATE_OR_UPDATE.0,
                    &empty,
                    &empty,
                    TASK_LOGON_INTERACTIVE_TOKEN,
                    &empty,
                )?;
            }
            Ok(())
        })
    }

    pub fn delete(&self) -> io::Result<()> {
        self.with(|_, folder| {
            // SAFETY: only this identity's task name (or an isolated test name).
            match unsafe { folder.DeleteTask(&BSTR::from(self.name.as_str()), 0) } {
                Err(error) if !missing(&error) => Err(error),
                _ => Ok(()),
            }
        })
    }

    /// Registered XML and a start on demand, for the real round-trip test.
    #[cfg(test)]
    pub fn xml_and_run(&self) -> io::Result<String> {
        self.with(|_, folder| {
            // SAFETY: live interfaces and an isolated test task.
            unsafe {
                let task = folder.GetTask(&BSTR::from(self.name.as_str()))?;
                let xml = task.Xml()?.to_string();
                task.Run(&VARIANT::default())?;
                Ok(xml)
            }
        })
    }
}

fn read_info(task: &IRegisteredTask) -> windows::core::Result<Info> {
    use windows::core::Interface;
    // SAFETY: live interfaces; each out pointer is a valid owned BSTR.
    unsafe {
        let actions = task.Definition()?.Actions()?;
        let (mut exe, mut args) = (BSTR::new(), BSTR::new());
        let mut count = 0;
        actions.Count(&mut count)?;
        if count == 1 {
            if let Ok(action) = actions.get_Item(1)?.cast::<IExecAction>() {
                action.Path(&mut exe)?;
                action.Arguments(&mut args)?;
            }
        }
        Ok(Info {
            exe: exe.to_string(),
            args: args.to_string(),
            enabled: task.Enabled()?.as_bool(),
        })
    }
}

use super::{require, security, valid_hash, Location, Task};
use windows::{
    core::{Interface, Result, BSTR, HRESULT, VARIANT},
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, VARIANT_BOOL},
        System::{Com::*, TaskScheduler::*},
    },
};

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: created only after successful initialization, dropped last on this thread.
        unsafe { CoUninitialize() }
    }
}

pub struct Scheduler {
    pub folder: ITaskFolder,
    pub service: ITaskService,
    _com: Apartment,
}

impl Scheduler {
    pub fn connect() -> Result<Self> {
        // SAFETY: a dedicated worker or maintenance thread owns all COM interfaces.
        // Empty variants select the local scheduler and the caller's identity.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let com = Apartment;
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            let empty = VARIANT::default();
            service.Connect(&empty, &empty, &empty, &empty)?;
            Ok(Self {
                folder: service.GetFolder(&BSTR::from("\\"))?,
                service,
                _com: com,
            })
        }
    }

    pub fn find(&self, loc: &Location) -> Result<Option<IRegisteredTask>> {
        // SAFETY: the folder is live and the name is fixed by the local token.
        match unsafe { self.folder.GetTask(&BSTR::from(loc.name.as_str())) } {
            Ok(task) => Ok(Some(task)),
            Err(e)
                if [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND]
                    .iter()
                    .any(|c| e.code() == HRESULT::from_win32(c.0)) =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    pub fn read(&self, loc: &Location) -> Result<Option<Task>> {
        let Some(task) = self.find(loc)? else {
            return Ok(None);
        };
        // SAFETY: the task is from our local folder and all COM outputs are owned.
        unsafe {
            security::check_task(&task.GetSecurityDescriptor(5)?.to_string(), &loc.sid)?;
            let mut checked = self.expected(loc)?.verify(&task.Definition()?)?;
            checked.enabled = task.Enabled()?.as_bool();
            Ok(Some(checked))
        }
    }

    pub fn expected<'a>(&self, loc: &'a Location) -> Result<ExpectedTask<'a>> {
        // SAFETY: both names come from the same live local connection.
        unsafe {
            let user = self.service.ConnectedUser()?.to_string();
            require(!user.is_empty())?;
            Ok(ExpectedTask {
                loc,
                account: format!("{}\\{user}", self.service.ConnectedDomain()?),
                user,
            })
        }
    }
}

pub struct ExpectedTask<'a> {
    loc: &'a Location,
    user: String,
    account: String,
}

impl ExpectedTask<'_> {
    fn matches(&self, id: &str) -> bool {
        // Windows may return just the local name. The task name and checked ACL
        // already bind it to our SID and only admins or SYSTEM can change it.
        id == self.loc.sid
            || id.eq_ignore_ascii_case(&self.account)
            || id.eq_ignore_ascii_case(&self.user)
    }

    pub fn verify(&self, def: &ITaskDefinition) -> Result<Task> {
        let loc = self.loc;
        // SAFETY: owned outputs, with QueryInterface checking trigger and action types.
        unsafe {
            let principal = def.Principal()?;
            let mut level = TASK_RUNLEVEL_TYPE::default();
            let mut logon = TASK_LOGON_TYPE::default();
            let mut user = BSTR::new();
            principal.RunLevel(&mut level)?;
            principal.LogonType(&mut logon)?;
            principal.UserId(&mut user)?;
            require(
                self.matches(&user.to_string())
                    && level == TASK_RUNLEVEL_HIGHEST
                    && logon == TASK_LOGON_INTERACTIVE_TOKEN,
            )?;

            let mut count = 0;
            let mut flag = VARIANT_BOOL::default();
            let triggers = def.Triggers()?;
            triggers.Count(&mut count)?;
            require(count == 1)?;
            let trigger = triggers.get_Item(1)?.cast::<ILogonTrigger>()?;
            let mut user = BSTR::new();
            trigger.UserId(&mut user)?;
            trigger.Enabled(&mut flag)?;
            require(self.matches(&user.to_string()) && flag.as_bool())?;

            let settings = def.Settings()?;
            let mut limit = BSTR::new();
            let mut policy = TASK_INSTANCES_POLICY::default();
            settings.MultipleInstances(&mut policy)?;
            settings.ExecutionTimeLimit(&mut limit)?;
            require(policy == TASK_INSTANCES_IGNORE_NEW && limit == "PT0S")?;
            settings.DisallowStartIfOnBatteries(&mut flag)?;
            require(!flag.as_bool())?;
            settings.StopIfGoingOnBatteries(&mut flag)?;
            require(!flag.as_bool())?;
            settings.AllowHardTerminate(&mut flag)?;
            require(!flag.as_bool())?;

            let actions = def.Actions()?;
            actions.Count(&mut count)?;
            require(count == 1)?;
            let exe = actions.get_Item(1)?.cast::<IExecAction>()?;
            let (mut path, mut args, mut cwd) = (BSTR::new(), BSTR::new(), BSTR::new());
            exe.Path(&mut path)?;
            exe.Arguments(&mut args)?;
            exe.WorkingDirectory(&mut cwd)?;
            require(
                path == loc.exe.to_string_lossy().as_ref()
                    && args.is_empty()
                    && cwd == loc.dir.to_string_lossy().as_ref(),
            )?;
            let mut description = BSTR::new();
            def.RegistrationInfo()?.Description(&mut description)?;
            let marker = description.to_string();
            let (version, hash) = marker
                .strip_prefix(&format!("{}/v", loc.name))
                .and_then(|text| text.split_once('/'))
                .ok_or_else(windows::core::Error::empty)?;
            require(valid_hash(hash))?;
            settings.Enabled(&mut flag)?;
            Ok(Task {
                version: version.parse().map_err(|_| windows::core::Error::empty())?,
                hash: hash.into(),
                enabled: flag.as_bool(),
            })
        }
    }
}

#[test]
fn account_matches_only_the_three_scheduler_spellings() {
    let loc = Location {
        sid: "S-1-5-21-1".into(),
        name: "test".into(),
        dir: "test".into(),
        exe: "test.exe".into(),
    };
    let expected = ExpectedTask {
        loc: &loc,
        user: "Alice".into(),
        account: r"local\Alice".into(),
    };
    for id in ["S-1-5-21-1", "alice", r"LOCAL\Alice"] {
        assert!(expected.matches(id));
    }
    for id in ["", "Bob", r"other\Alice", "S-1-5-21-2"] {
        assert!(!expected.matches(id));
    }
}

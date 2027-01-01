use super::{Failure, System, Task};
use crate::deployment::{
    require,
    scheduler::Scheduler,
    security::{self, Descriptor},
    Location, Snapshot,
};
use std::{
    fs::{self, File},
    io::Write,
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::Path,
    time::{Duration, Instant},
};
use windows::{
    core::{Result, BSTR, HSTRING, VARIANT},
    Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS, GENERIC_WRITE, VARIANT_FALSE},
        Security::SECURITY_ATTRIBUTES,
        Storage::FileSystem::*,
        System::{TaskScheduler::*, Threading::CreateMutexW},
    },
};

pub struct Windows {
    loc: Location,
    registered: Option<IRegisteredTask>,
    scheduler: Scheduler,
}

pub fn exclusive(loc: &Location) -> Result<OwnedHandle> {
    let name = HSTRING::from(format!("Global\\{}.Maintenance", loc.name));
    // SAFETY: the mutex is only a concurrency guard. A pre-existing object,
    // including a squatted name, always aborts before the first mutation.
    unsafe {
        let raw = CreateMutexW(None, false, &name)?;
        let handle = OwnedHandle::from_raw_handle(raw.0);
        require(GetLastError() != ERROR_ALREADY_EXISTS)?;
        Ok(handle)
    }
}

fn sddl(reader: &str) -> String {
    format!("O:BAG:BAD:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;FRFX;;;{reader})")
}

fn protected<T>(create: impl FnOnce(&SECURITY_ATTRIBUTES) -> Result<T>) -> Result<T> {
    let sd = Descriptor::parse(&sddl("BU"))?;
    create(&SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0 .0,
        ..Default::default()
    })
}

fn create_file(path: &Path, flags: FILE_FLAGS_AND_ATTRIBUTES) -> Result<File> {
    protected(|sa| {
        // SAFETY: descriptor and path live through CreateFile. CREATE_NEW never
        // opens a pre-existing link. File takes sole ownership on success.
        unsafe {
            let handle = CreateFileW(
                &HSTRING::from(path),
                GENERIC_WRITE.0,
                FILE_SHARE_READ | FILE_SHARE_DELETE,
                Some(sa),
                CREATE_NEW,
                flags,
                None,
            )?;
            Ok(File::from_raw_handle(handle.0))
        }
    })
}

pub fn ready(loc: &Location) -> Result<File> {
    create_file(&loc.dir.join("running"), FILE_FLAG_DELETE_ON_CLOSE)
}

fn wait(mut done: impl FnMut() -> Result<bool>) -> Result<()> {
    let start = Instant::now();
    while !done()? {
        require(start.elapsed() < Duration::from_secs(12))?;
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

impl Windows {
    pub fn new(loc: Location) -> Result<Self> {
        Ok(Self {
            loc,
            registered: None,
            scheduler: Scheduler::connect()?,
        })
    }
}

impl System for Windows {
    fn inspect(&mut self) -> super::Outcome<Snapshot> {
        let task = self
            .scheduler
            .read(&self.loc)
            .map_err(|_| Failure::VerifyTask)?;
        self.loc.snapshot(task).map_err(|_| Failure::Directory)
    }

    fn cleanup_temp(&mut self) -> Result<()> {
        let temp = self.loc.dir.join("KeyHelper.new");
        if security::check_path(&temp, false)? {
            fs::remove_file(temp)?;
        }
        Ok(())
    }

    fn create_dir(&mut self) -> Result<()> {
        // SAFETY: the system copies the protected descriptor at creation.
        protected(|sa| unsafe {
            CreateDirectoryW(&HSTRING::from(self.loc.dir.as_path()), Some(sa))
        })?;
        let checked = security::check_path(&self.loc.dir, true).and_then(require);
        if checked.is_err() {
            let _ = fs::remove_dir(&self.loc.dir);
        }
        checked
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let temp = self.loc.dir.join("KeyHelper.new");
        let mut file = create_file(&temp, FILE_ATTRIBUTE_NORMAL)?;
        let written = file.write_all(bytes).and_then(|_| file.sync_all());
        drop(file);
        let result = (|| {
            written?;
            require(security::check_path(&temp, false)?)?;
            // SAFETY: fixed names in the same checked directory, no cross-volume copy.
            unsafe {
                MoveFileExW(
                    &HSTRING::from(temp.as_path()),
                    &HSTRING::from(self.loc.exe.as_path()),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            }
        })();
        if result.is_err() {
            self.cleanup_temp()?;
        }
        result
    }

    fn stop(&mut self) -> Result<()> {
        // A failed read-back must still allow rollback of the exact registration.
        let task = match &self.registered {
            Some(task) => task.clone(),
            None => {
                if self.scheduler.read(&self.loc)?.is_none() {
                    return Ok(());
                }
                let Some(task) = self.scheduler.find(&self.loc)? else {
                    return Ok(());
                };
                task
            }
        };
        // SAFETY: only the verified per-account task is disabled. The resident
        // sees the change and unwinds its own hooks. No PID or window command.
        unsafe {
            task.SetEnabled(VARIANT_FALSE)?;
            wait(|| {
                Ok(task.GetInstances(0)?.Count()? == 0
                    && !self.loc.dir.join("running").try_exists()?)
            })
        }
    }

    fn register(&mut self, task: &Task, update: bool) -> Result<()> {
        let mode = if update { TASK_UPDATE } else { TASK_CREATE };
        let empty = VARIANT::default();
        let acl = VARIANT::from(BSTR::from(sddl(&self.loc.sid)));
        // SAFETY: local folder and owned strings. Supply the entire DACL at
        // registration; never allow the scheduler to append a principal ACE.
        unsafe {
            self.registered = Some(self.scheduler.folder.RegisterTask(
                &BSTR::from(self.loc.name.as_str()),
                &BSTR::from(xml(&self.loc, task)),
                mode.0 | TASK_DONT_ADD_PRINCIPAL_ACE.0,
                &empty,
                &empty,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &acl,
            )?);
        }
        Ok(())
    }

    fn verify_registration(&mut self, task: &Task) -> Result<()> {
        require(self.scheduler.read(&self.loc)?.as_ref() == Some(task))
    }

    fn start(&mut self) -> Result<()> {
        let Some(task) = self.scheduler.find(&self.loc)? else {
            return require(false);
        };
        // SAFETY: the verified task has one fixed Exec action without arguments.
        unsafe {
            task.Run(&VARIANT::default())?;
            wait(|| {
                Ok(task.GetInstances(0)?.Count()? == 1
                    && self.loc.dir.join("running").try_exists()?)
            })
        }
    }

    fn delete_task(&mut self) -> Result<()> {
        if self.registered.is_some() || self.scheduler.read(&self.loc)?.is_some() {
            // SAFETY: delete only the verified task belonging to this SID and product.
            unsafe {
                self.scheduler
                    .folder
                    .DeleteTask(&BSTR::from(self.loc.name.as_str()), 0)?;
            }
        }
        Ok(())
    }

    fn delete_file(&mut self) -> Result<()> {
        wait(|| Ok(!self.loc.dir.join("running").try_exists()?))?;
        fs::remove_file(&self.loc.exe)?;
        Ok(())
    }

    fn remove_dir(&mut self) -> Result<()> {
        fs::remove_dir(&self.loc.dir)?;
        Ok(())
    }
}

fn xml(loc: &Location, task: &Task) -> String {
    let escape = |path: &Path| {
        path.to_string_lossy()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    format!(
        concat!(
            r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">"#,
            "<RegistrationInfo><Description>{name}/v{version}/{hash}</Description></RegistrationInfo>",
            "<Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{sid}</UserId></LogonTrigger></Triggers>",
            r#"<Principals><Principal id="User"><UserId>{sid}</UserId>"#,
            "<LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>",
            "<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>",
            "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>",
            "<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>",
            "<AllowHardTerminate>false</AllowHardTerminate><AllowStartOnDemand>true</AllowStartOnDemand>",
            "<Enabled>{enabled}</Enabled><ExecutionTimeLimit>PT0S</ExecutionTimeLimit></Settings>",
            r#"<Actions Context="User"><Exec><Command>{exe}</Command>"#,
            "<WorkingDirectory>{dir}</WorkingDirectory></Exec></Actions></Task>"
        ),
        name = loc.name, version = task.version, hash = task.hash, sid = loc.sid,
        enabled = task.enabled, exe = escape(&loc.exe), dir = escape(&loc.dir),
    )
}

#[test]
fn task_definition_round_trip_without_registration() -> Result<()> {
    use windows::core::Interface;
    let scheduler = Scheduler::connect().expect("connect to local scheduler");
    let loc = Location::current().expect("resolve current location");
    let expected = scheduler.expected(&loc)?;
    let task = Task {
        enabled: true,
        version: 1,
        hash: "A".repeat(64),
    };
    // SAFETY: these definitions live only in this thread's COM apartment.
    // NewTask and the property setters never register or run a task.
    unsafe {
        let fresh = || -> Result<ITaskDefinition> {
            let def = scheduler.service.NewTask(0)?;
            def.SetXmlText(&BSTR::from(xml(&loc, &task)))?;
            Ok(def)
        };
        assert_eq!(expected.verify(&fresh()?)?, task);
        let other = BSTR::from("S-1-5-18");
        let def = fresh()?;
        def.Principal()?.SetUserId(&other)?;
        assert!(expected.verify(&def).is_err());
        let def = fresh()?;
        def.Triggers()?
            .get_Item(1)?
            .cast::<ILogonTrigger>()?
            .SetUserId(&other)?;
        assert!(expected.verify(&def).is_err());
        let def = fresh()?;
        def.Actions()?.Create(TASK_ACTION_EXEC)?;
        assert!(expected.verify(&def).is_err());
        let def = fresh()?;
        def.Actions()?
            .get_Item(1)?
            .cast::<IExecAction>()?
            .SetArguments(&BSTR::from("--remove"))?;
        assert!(expected.verify(&def).is_err());
    }
    Ok(())
}

#[test]
fn task_runs_one_fixed_action_only_for_its_interactive_owner() {
    let loc = Location {
        sid: "S-1-5-21-1".into(),
        name: "fixture".into(),
        dir: r"D:\A&B".into(),
        exe: r"D:\A&B\KeyHelper.exe".into(),
    };
    let task = Task {
        enabled: true,
        version: 1,
        hash: "A".repeat(64),
    };
    let text = xml(&loc, &task);
    security::check_task(&sddl(&loc.sid), &loc.sid).unwrap();
    assert!(security::check_task(&sddl(&loc.sid), "S-1-5-21-2").is_err());
    assert_eq!(text.matches("<UserId>S-1-5-21-1</UserId>").count(), 2);
    assert_eq!(text.matches("<Exec>").count(), 1);
    assert!(!text.contains("<Arguments"));
    for expected in [
        r"<Command>D:\A&amp;B\KeyHelper.exe</Command>",
        "<LogonType>InteractiveToken</LogonType>",
        "<RunLevel>HighestAvailable</RunLevel>",
        "<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>",
        "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>",
        "<AllowHardTerminate>false</AllowHardTerminate>",
        "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>",
        "<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>",
    ] {
        assert!(text.contains(expected), "{expected}");
    }
}

//! Only the elevated process can change the installation.
mod native;
#[cfg(test)]
mod tests;

use crate::deployment::{
    contents, digest, final_path, locked, require, scheduler::Scheduler, verify, Location,
    Snapshot, Task, VERSION,
};
use windows::core::Result;

#[derive(Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Failure {
    Authorization = 2,
    Source = 3,
    Directory = 4,
    Write = 5,
    Stop = 6,
    Register = 7,
    VerifyTask = 8,
    Start = 9,
    Rollback = 10,
}

type Outcome<T = ()> = std::result::Result<T, Failure>;

fn authorized(elevated: bool, same_desktop_user: bool) -> bool {
    elevated && same_desktop_user
}

fn verified_source(expected: &str) -> Result<Vec<u8>> {
    let source = locked(&std::env::current_exe()?)?;
    final_path(&source)?;
    let bytes = contents(&source)?;
    verify(&bytes, expected)?;
    Ok(bytes)
}

pub fn run(hash: Option<&str>) -> Outcome {
    let (elevated, same) = crate::target::desktop_user().ok_or(Failure::Authorization)?;
    if !authorized(elevated, same) {
        return Err(Failure::Authorization);
    }
    let bytes = hash
        .map(verified_source)
        .transpose()
        .map_err(|_| Failure::Source)?;
    let loc = Location::current().map_err(|_| Failure::Directory)?;
    let _guard = native::exclusive(&loc).map_err(|_| Failure::Directory)?;
    let mut system = native::Windows::new(loc).map_err(|_| Failure::VerifyTask)?;
    match bytes {
        Some(bytes) => install(&mut system, &bytes),
        None => remove(&mut system),
    }
}

trait System {
    fn inspect(&mut self) -> Outcome<Snapshot>;
    fn cleanup_temp(&mut self) -> Result<()>;
    fn create_dir(&mut self) -> Result<()>;
    fn write(&mut self, bytes: &[u8]) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    fn register(&mut self, task: &Task, update: bool) -> Result<()>;
    fn verify_registration(&mut self, task: &Task) -> Result<()>;
    fn start(&mut self) -> Result<()>;
    fn delete_task(&mut self) -> Result<()>;
    fn delete_file(&mut self) -> Result<()>;
    fn remove_dir(&mut self) -> Result<()>;
}

fn install(sys: &mut impl System, bytes: &[u8]) -> Outcome {
    let old = sys.inspect()?;
    let task = Task {
        version: VERSION,
        hash: digest(bytes).map_err(|_| Failure::Source)?,
        enabled: true,
    };
    if old.dir {
        sys.cleanup_temp().map_err(|_| Failure::Write)?;
    }
    if old.active() && old.task.as_ref() == Some(&task) {
        return sys.start().map_err(|_| Failure::Start);
    }
    if !old.dir {
        sys.create_dir().map_err(|_| Failure::Directory)?;
    }
    let mut replaced = false;
    let mut registered = false;
    let attempt = (|| {
        if old.task.is_some() {
            sys.stop().map_err(|_| Failure::Stop)?;
        }
        if old.file.as_deref() != Some(bytes) {
            sys.write(bytes).map_err(|_| Failure::Write)?;
            replaced = true;
        }
        sys.register(&task, old.task.is_some())
            .map_err(|_| Failure::Register)?;
        registered = true;
        sys.verify_registration(&task)
            .map_err(|_| Failure::VerifyTask)?;
        sys.start().map_err(|_| Failure::Start)
    })();
    if let Err(error) = attempt {
        rollback(sys, &old, registered, replaced).map_err(|_| Failure::Rollback)?;
        return Err(error);
    }
    Ok(())
}

fn rollback(sys: &mut impl System, old: &Snapshot, registered: bool, replaced: bool) -> Result<()> {
    // A registration can succeed and then fail read-back. Never restart a
    // task until its original bytes are in place.
    if registered {
        sys.stop()?;
        if old.task.is_none() {
            sys.delete_task()?;
        }
    }
    if replaced {
        if let Some(previous) = &old.file {
            sys.write(previous)?;
        } else {
            sys.delete_file()?;
        }
    }
    if let Some(previous) = &old.task {
        sys.register(previous, true)?;
        if previous.enabled
            && old
                .file
                .as_ref()
                .is_some_and(|bytes| verify(bytes, &previous.hash).is_ok())
        {
            sys.start()?;
        }
    }
    if !old.dir {
        sys.remove_dir()?;
    }
    Ok(())
}

fn remove(sys: &mut impl System) -> Outcome {
    let old = sys.inspect()?;
    if !old.present() {
        return Ok(());
    }
    if old.dir {
        sys.cleanup_temp().map_err(|_| Failure::Write)?;
    }
    if old.task.is_some() {
        sys.stop().map_err(|_| Failure::Stop)?;
        sys.delete_task().map_err(|_| Failure::Register)?;
    }
    if old.file.is_some() {
        sys.delete_file().map_err(|_| Failure::Write)?;
    }
    if old.dir {
        sys.remove_dir().map_err(|_| Failure::Directory)?;
    }
    Ok(())
}

pub fn resident() -> Result<Location> {
    let loc = Location::current()?;
    require(final_path(&locked(&std::env::current_exe()?)?)? == loc.exe)?;
    let task = Scheduler::connect()?.read(&loc)?;
    require(loc.snapshot(task)?.active())?;
    Ok(loc)
}

fn task_enabled(connection: &mut Option<Scheduler>, loc: &Location) -> Result<bool> {
    let scheduler = match connection {
        Some(scheduler) => scheduler,
        None => connection.insert(Scheduler::connect()?),
    };
    let Some(task) = scheduler.find(loc)? else {
        return Ok(false);
    };
    // SAFETY: both interfaces belong to this worker's live COM apartment.
    Ok(unsafe { task.Enabled()? }.as_bool())
}

fn keep_running(enabled: Option<bool>, failures: &mut u8) -> bool {
    match enabled {
        Some(active) => {
            *failures = 0;
            active
        }
        None => {
            *failures += 1;
            *failures < 3
        }
    }
}

pub fn ready(loc: Location) -> Result<std::fs::File> {
    use std::sync::atomic::Ordering;
    let marker = native::ready(&loc)?;
    std::thread::Builder::new().spawn(move || {
        let mut connection = None;
        let mut failures = 0;
        loop {
            let enabled = task_enabled(&mut connection, &loc).ok();
            if !keep_running(enabled, &mut failures) {
                break;
            }
            if enabled.is_none() {
                connection = None;
            }
            // Even three missed polls leave time for the pump to exit before stop's 12 s limit.
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
        STOP.store(true, Ordering::Release);
    })?;
    Ok(marker)
}

pub static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

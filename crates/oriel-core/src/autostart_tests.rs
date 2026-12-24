use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn override_root_is_confined_to_the_private_dev_subtree() {
    for root in [
        r"Software\OrielFolderDevTest\one",
        r"software\orielfolderdevtest\a\b",
    ] {
        let keys = RunKeys::test_root(root).unwrap();
        assert_eq!(keys.run, format!(r"{root}\Run"));
        assert_eq!(keys.approved, format!(r"{root}\StartupApproved\Run"));
        assert_eq!(keys.policy_hkcu, format!(r"{root}\UserPolicy"));
        assert_eq!(keys.policy_hklm.unwrap().0, HKEY_CURRENT_USER);
    }
    for root in [
        RUN,
        r"Software\OrielFolderDevTest",
        r"Software\OrielFolderDevTest\",
        r"Software\OrielFolderDevTestX\x",
        r"Software\OrielFolderDevTest\..\Run",
        r"Software/OrielFolderDevTest/a",
        "Software\\OrielFolderDevTest\\a\0b",
    ] {
        assert!(RunKeys::test_root(root).is_err());
    }
}

struct TestKey(HSTRING);

impl Drop for TestKey {
    fn drop(&mut self) {
        // SAFETY: the unique fixture is the only subtree this test deletes.
        let result = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &self.0) };
        if !std::thread::panicking() && !absent(result) {
            result.ok().expect("delete autostart fixture");
        }
    }
}

fn set_fixture_value(path: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) {
    // SAFETY: every caller passes a path inside this test's unique HKCU fixture.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            &HSTRING::from(name),
            kind.0,
            Some(data.as_ptr().cast()),
            data.len() as u32,
        )
    }
    .ok()
    .unwrap_or_else(|error| panic!("write isolated registry fixture {path}: {error}"));
}

#[test]
fn isolated_registry_state_and_run_value_round_trip() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = format!(
        r"Software\OrielFolderDevTest\m59b-{}-{unique}",
        std::process::id()
    );
    let _cleanup = TestKey(HSTRING::from(base.as_str()));
    let keys = RunKeys::test_root(&base).unwrap();
    let exe = std::env::current_exe().unwrap();
    let args =
        crate::identity::self_launch_args(Some("test59"), Some(Path::new(r"D:\isolated profile")))
            .unwrap();
    let expected = if cfg!(feature = "release") {
        assert_eq!(CURRENT.run_value_name, "OrielFolder");
        ""
    } else {
        assert_eq!(CURRENT.run_value_name, "OrielFolderDev");
        r#" --dev-scope test59 --dev-localappdata "D:\isolated profile""#
    };
    assert_eq!(args, expected);
    assert_eq!(keys.state(true).state, State::Disabled);
    keys.disable().unwrap();
    keys.enable(&exe, &args).unwrap();
    let status = keys.state(true);
    assert_eq!(status.state, State::Enabled);
    assert_eq!(
        status.command,
        Some(format!("\"{}\" --startup{expected}", exe.display()))
    );
    keys.disable().unwrap();
    assert_eq!(keys.state(true).state, State::Disabled);

    let unrelated = "OtherValue";
    set_fixture_value(&keys.run, unrelated, REG_BINARY, &[4]);
    set_fixture_value(&keys.run, CURRENT.run_value_name, REG_SZ, &[b'x', 0, 0, 0]);
    assert_eq!(keys.state(true).state, State::Enabled);
    keys.enable(&exe, &args).unwrap();
    assert_eq!(keys.state(true).command, status.command);

    set_fixture_value(&keys.approved, CURRENT.run_value_name, REG_BINARY, &[0x06]);
    assert_eq!(keys.state(true).state, State::Enabled);
    set_fixture_value(&keys.approved, CURRENT.run_value_name, REG_BINARY, &[0x03]);
    assert_eq!(keys.state(true).state, State::DisabledByUser);
    assert_eq!(
        keys.enable(&exe, &args).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(keys.state(true).command, status.command);

    let (_, machine) = keys.policy_hklm.as_ref().unwrap();
    set_fixture_value(
        &format!(r"{machine}\Run"),
        CURRENT.run_value_name,
        REG_SZ,
        &[b'x', 0, 0, 0],
    );
    assert_eq!(keys.state(true).state, State::EnabledByPolicy);
    set_fixture_value(
        &keys.policy_hkcu,
        "DisableCurrentUserRun",
        REG_DWORD,
        &1u32.to_le_bytes(),
    );
    assert_eq!(keys.state(true).state, State::DisabledByPolicy);
    assert_eq!(keys.state(false).state, State::Unavailable);

    keys.disable().unwrap();
    keys.disable().unwrap();
    assert!(keys.state(true).command.is_none());
    assert_eq!(
        read_value(HKEY_CURRENT_USER, &keys.run, unrelated, RRF_RT_REG_BINARY).unwrap(),
        Some(vec![4])
    );
}

use std::cell::{Cell, RefCell};

const NEW: &str = r"D:\new\Oriel.exe";

/// Which operation fails, and the registrations it acts on.
struct Fake {
    run: Cell<bool>,
    blocked: Option<State>,
    task: RefCell<Option<Info>>,
    fail: &'static [&'static str],
    log: RefCell<Vec<&'static str>>,
}

fn info(exe: &str, enabled: bool) -> Info {
    Info {
        exe: exe.into(),
        args: "--startup".into(),
        enabled,
    }
}

fn fake(run: bool, task: Option<Info>, fail: &'static [&'static str]) -> Fake {
    Fake {
        run: Cell::new(run),
        blocked: None,
        task: RefCell::new(task),
        fail,
        log: RefCell::default(),
    }
}

impl Fake {
    fn step(&self, name: &'static str) -> io::Result<()> {
        self.log.borrow_mut().push(name);
        if self.fail.contains(&name) {
            return Err(io::Error::other(name));
        }
        Ok(())
    }
    fn resolved(&self) -> (State, Mode) {
        let status = resolve(self.run(), self.task());
        (status.state, status.mode)
    }
    fn left(&self) -> (bool, bool) {
        (self.run.get(), self.task.borrow().is_some())
    }
}

impl Entries for Fake {
    fn run(&self) -> Status {
        let state = self.blocked.unwrap_or(if self.run.get() {
            State::Enabled
        } else {
            State::Disabled
        });
        Status {
            state,
            mode: if state.on() {
                Mode::Registry
            } else {
                Mode::Off
            },
            command: self.run.get().then(|| "run".into()),
            task_exe: None,
        }
    }
    fn set_run(&self) -> io::Result<()> {
        self.step("set_run")?;
        self.run.set(true);
        Ok(())
    }
    fn clear_run(&self) -> io::Result<()> {
        self.step("clear_run")?;
        self.run.set(false);
        Ok(())
    }
    fn task(&self) -> io::Result<Option<Info>> {
        if self.fail.contains(&"task") {
            return Err(io::Error::other("task"));
        }
        Ok(self.task.borrow().clone())
    }
    fn set_task(&self, enabled: bool) -> io::Result<()> {
        self.step("set_task")?;
        if !self.fail.contains(&"lost") {
            *self.task.borrow_mut() = Some(info(NEW, enabled));
        }
        Ok(())
    }
    fn clear_task(&self) -> io::Result<()> {
        self.step("clear_task")?;
        *self.task.borrow_mut() = None;
        Ok(())
    }
    fn exe(&self) -> &str {
        NEW
    }
    fn exists(&self, exe: &str) -> bool {
        exe.contains("exists")
    }
}

#[test]
fn the_new_method_is_added_before_the_old_one_is_removed() {
    let f = fake(true, None, &[]);
    switch(&f, Mode::Task).unwrap();
    assert_eq!(*f.log.borrow(), ["set_task", "clear_run"]);
    assert_eq!(f.resolved(), (State::Enabled, Mode::Task));
    f.log.borrow_mut().clear();
    switch(&f, Mode::Registry).unwrap();
    assert_eq!(*f.log.borrow(), ["set_run", "clear_task"]);
    assert_eq!(f.resolved(), (State::Enabled, Mode::Registry));
    switch(&f, Mode::Off).unwrap();
    assert_eq!(f.resolved(), (State::Disabled, Mode::Off));
    assert_eq!(f.left(), (false, false));
}

#[test]
fn a_failed_switch_keeps_the_method_that_worked() {
    let on = || Some(info(NEW, true));
    for (run, task, fail, mode) in [
        (true, None, &["set_task"][..], Mode::Task),
        (true, None, &["lost"], Mode::Task),
        (true, None, &["clear_run"], Mode::Task),
        (false, None, &["set_task"], Mode::Task),
        (false, on(), &["set_run"], Mode::Registry),
        (false, on(), &["clear_task"], Mode::Registry),
        (false, None, &["set_run"], Mode::Registry),
        (true, None, &["task"], Mode::Task),
    ] {
        let f = fake(run, task, fail);
        let before = f.left();
        let error = switch(&f, mode).unwrap_err();
        assert_eq!(f.left(), before, "{fail:?}");
        assert!(!error.to_string().contains("undo"), "{error}");
    }
    // An undo that also fails is reported, not hidden.
    let f = fake(true, None, &["clear_run", "clear_task"]);
    let error = switch(&f, Mode::Task).unwrap_err().to_string();
    assert_eq!(error, "clear_run; undo: clear_task");
    let f = fake(true, on(), &["clear_run", "clear_task"]);
    let error = switch(&f, Mode::Off).unwrap_err().to_string();
    assert_eq!(error, "clear_task; clear_run");
    // One failure does not stop the other removal.
    let f = fake(true, on(), &["clear_task"]);
    assert!(switch(&f, Mode::Off).is_err());
    assert_eq!(f.left(), (false, true));
}

#[test]
fn a_blocked_run_entry_is_never_bypassed_with_a_task() {
    for state in [
        State::DisabledByUser,
        State::DisabledByPolicy,
        State::EnabledByPolicy,
    ] {
        for mode in [Mode::Registry, Mode::Task] {
            let f = Fake {
                blocked: Some(state),
                ..fake(false, None, &[])
            };
            assert_eq!(blocked_by(&switch(&f, mode).unwrap_err()), Some(state));
            assert!(f.log.borrow().is_empty());
        }
        // An active task still shows, stays when the switch is refused, and can go.
        let f = Fake {
            blocked: Some(state),
            ..fake(false, Some(info(NEW, true)), &[])
        };
        assert_eq!(f.resolved(), (State::Enabled, Mode::Task));
        assert!(switch(&f, Mode::Registry).is_err());
        assert_eq!(f.left(), (false, true));
        switch(&f, Mode::Off).unwrap();
        assert_eq!(f.left(), (false, false));
    }
}

#[test]
fn a_task_turned_off_or_unreadable_is_not_reported_as_off() {
    let f = fake(false, Some(info(NEW, false)), &[]);
    assert_eq!(f.resolved(), (State::TaskDisabled, Mode::Task));
    assert!(State::TaskDisabled.changeable() && !State::TaskDisabled.on());
    let f = fake(true, Some(info(NEW, false)), &[]);
    assert_eq!(f.resolved(), (State::Enabled, Mode::Registry));
    let f = fake(false, None, &["task"]);
    assert_eq!(f.resolved().0, State::Unavailable);
    let f = fake(true, None, &["task"]);
    assert_eq!(f.resolved(), (State::Enabled, Mode::Registry));
}

#[test]
fn only_a_task_whose_program_is_gone_follows_this_one() {
    for (task, changed) in [
        (None, false),
        (Some(info(r"d:\NEW\oriel.exe", true)), false),
        (Some(info(r"D:\exists\Oriel.exe", true)), false),
        (Some(info("", true)), false),
        (Some(info(r"D:\old\Oriel.exe", true)), true),
        (Some(info(r"D:\old\Oriel.exe", false)), true),
    ] {
        let enabled = task.as_ref().map(|t| t.enabled);
        let f = fake(false, task, &[]);
        assert_eq!(repair(&f).unwrap(), changed);
        let after = f.task.borrow().clone();
        assert_eq!(after.as_ref().map(|t| t.enabled), enabled);
        if changed {
            assert_eq!(after.unwrap().exe, NEW);
        }
    }
    assert!(!task_moved(""));
    let exe = std::env::current_exe().unwrap();
    assert!(!task_moved(&exe.to_string_lossy().to_uppercase()));
    assert!(task_moved(r"D:\old\Oriel.exe"));
}

#[test]
fn old_settings_keep_waiting_in_the_tray() {
    let settings = crate::settings::Settings::default();
    assert_eq!(settings.get_bool("StartupShowWindow"), Some(false));
    assert_eq!(settings.get_string("AutostartTaskExe").as_deref(), Some(""));
    let find = crate::settings::schema::find;
    assert!(find("StartupShowWindow").unwrap().backup);
    assert!(!find("AutostartTaskExe").unwrap().backup);
}

#[test]
fn task_definition_escapes_paths_and_sets_no_limits() {
    let info = info(r"D:\a & b\<Oriel>.exe", true);
    let xml = task::definition(r"PC\me", &info, None);
    for part in [
        r"<Command>D:\a &amp; b\&lt;Oriel&gt;.exe</Command>",
        r"<WorkingDirectory>D:\a &amp; b</WorkingDirectory>",
        "<RunLevel>LeastPrivilege</RunLevel>",
    ]
    .into_iter()
    .chain(SETTINGS)
    {
        assert!(xml.contains(part), "{part}: {xml}");
    }
    assert!(!xml.contains("EndBoundary") && !xml.contains("Delay"));
    let xml = task::definition("me", &info, Some(&task::expiry(10)));
    assert!(xml.contains("<EndBoundary>20") && xml.contains("DeleteExpiredTaskAfter"));
}

const SETTINGS: [&str; 7] = [
    "<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>",
    "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>",
    "<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>",
    "<StopOnIdleEnd>false</StopOnIdleEnd>",
    "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>",
    "<Priority>4</Priority>",
    "<LogonType>InteractiveToken</LogonType>",
];

struct Remove<'a>(&'a Task);
impl Drop for Remove<'_> {
    fn drop(&mut self) {
        let _ = self.0.delete();
    }
}

/// Registers, reads back, starts and deletes one real task under a test name.
#[test]
#[ignore = "uses the real Task Scheduler service"]
fn real_task_round_trip() {
    let id = std::process::id();
    let dir = Path::new(r"D:\project\Orielfolder\oriel-tests\runs").join(format!("imp018-{id}"));
    std::fs::create_dir_all(&dir).unwrap();
    let marker = dir.join("started.txt");
    let task = test_task(&format!(r"Software\OrielFolderDevTest\imp018-{id}"));
    let _remove = Remove(&task);
    assert_eq!(task.read().unwrap(), None);
    let mut wanted = Info {
        exe: r"C:\Windows\System32\cmd.exe".into(),
        args: format!("/d /c echo started>\"{}\"", marker.display()),
        enabled: false,
    };
    task.write(&wanted).unwrap();
    assert_eq!(task.read().unwrap().as_ref(), Some(&wanted));
    wanted.enabled = true;
    task.write(&wanted).unwrap();
    assert_eq!(task.read().unwrap().as_ref(), Some(&wanted));
    let xml = task.xml_and_run().unwrap();
    println!("{xml}");
    // The service omits elements that equal their default, such as LeastPrivilege.
    for part in SETTINGS {
        assert!(xml.contains(part), "{part}: {xml}");
    }
    assert!(xml.contains("<LogonTrigger>") && !xml.contains("HighestAvailable"));
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !marker.is_file() {
        assert!(std::time::Instant::now() < until, "task did not start");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    task.delete().unwrap();
    task.delete().unwrap();
    assert_eq!(task.read().unwrap(), None);
}

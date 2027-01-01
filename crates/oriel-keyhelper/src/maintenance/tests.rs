use super::*;

#[derive(Clone, Debug, Default, PartialEq)]
struct Fake {
    dir: bool,
    temp: bool,
    file: Option<Vec<u8>>,
    task: Option<Task>,
    running: bool,
    fail: Option<&'static str>,
    fail_rollback: bool,
    calls: Vec<&'static str>,
}

impl Fake {
    fn step(&mut self, name: &'static str) -> Result<()> {
        self.calls.push(name);
        if self.fail == Some(name) {
            self.fail = self.fail_rollback.then_some("delete");
            return Err(windows::core::Error::empty());
        }
        Ok(())
    }
}

impl System for Fake {
    fn inspect(&mut self) -> Outcome<Snapshot> {
        self.step("inspect").map_err(|_| Failure::Directory)?;
        Ok(Snapshot {
            dir: self.dir,
            file: self.file.clone(),
            task: self.task.clone(),
        })
    }
    fn cleanup_temp(&mut self) -> Result<()> {
        self.step("cleanup")?;
        self.temp = false;
        Ok(())
    }
    fn create_dir(&mut self) -> Result<()> {
        self.step("mkdir")?;
        self.dir = true;
        Ok(())
    }
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        require(!self.temp)?;
        self.step("stage")?;
        self.step("replace")?;
        self.file = Some(bytes.into());
        Ok(())
    }
    fn stop(&mut self) -> Result<()> {
        self.step("disable")?;
        if let Some(task) = &mut self.task {
            task.enabled = false;
        }
        self.step("wait")?;
        self.running = false;
        Ok(())
    }
    fn register(&mut self, task: &Task, _update: bool) -> Result<()> {
        self.step("register")?;
        self.task = Some(task.clone());
        Ok(())
    }
    fn verify_registration(&mut self, task: &Task) -> Result<()> {
        assert_eq!(self.task.as_ref(), Some(task));
        self.step("verify")
    }
    fn start(&mut self) -> Result<()> {
        self.step("start")?;
        self.running = true;
        self.step("ready")
    }
    fn delete_task(&mut self) -> Result<()> {
        self.step("delete")?;
        self.task = None;
        Ok(())
    }
    fn delete_file(&mut self) -> Result<()> {
        self.step("unlink")?;
        self.file = None;
        Ok(())
    }
    fn remove_dir(&mut self) -> Result<()> {
        require(!self.temp)?;
        self.step("rmdir")?;
        self.dir = false;
        Ok(())
    }
}

fn installed() -> Fake {
    let mut system = Fake::default();
    install(&mut system, b"old").unwrap();
    system.calls.clear();
    system
}

#[test]
fn monitor_retries_transient_failures_and_stops_on_confirmation() {
    let mut failures = 0;
    for state in [None, None, Some(true), None, None] {
        assert!(keep_running(state, &mut failures));
    }
    assert!(!keep_running(None, &mut failures));
    failures = 0;
    assert!(!keep_running(Some(false), &mut failures));
}

#[test]
fn maintenance_reports_the_failed_step_or_rollback() {
    for (step, code) in [
        ("inspect", Failure::Directory),
        ("mkdir", Failure::Directory),
        ("stage", Failure::Write),
        ("register", Failure::Register),
        ("verify", Failure::VerifyTask),
        ("ready", Failure::Start),
    ] {
        let mut sys = Fake {
            fail: Some(step),
            ..Default::default()
        };
        assert_eq!(install(&mut sys, b"new"), Err(code));
    }
    let mut sys = installed();
    sys.fail = Some("wait");
    assert_eq!(install(&mut sys, b"new"), Err(Failure::Stop));
    let mut sys = Fake {
        fail: Some("verify"),
        fail_rollback: true,
        ..Default::default()
    };
    assert_eq!(install(&mut sys, b"new"), Err(Failure::Rollback));
}

#[test]
fn interrupted_install_can_be_retried_or_removed() {
    let leftover = Fake {
        dir: true,
        temp: true,
        ..Default::default()
    };
    let mut sys = leftover.clone();
    assert!(sys.inspect().unwrap().present());
    install(&mut sys, b"new").unwrap();
    assert!(!sys.temp && sys.inspect().unwrap().active());
    let mut sys = leftover;
    remove(&mut sys).unwrap();
    sys.calls.clear();
    assert_eq!(sys, Fake::default());
}

#[test]
fn unsafe_temp_stops_before_modifying_the_installation() {
    let mut sys = installed();
    sys.temp = true;
    sys.fail = Some("cleanup");
    assert!(remove(&mut sys).is_err());
    assert!(sys.temp && sys.running && sys.inspect().unwrap().active());
    sys.fail = Some("cleanup");
    assert!(install(&mut sys, b"new").is_err());
    assert!(sys.temp && sys.running && sys.inspect().unwrap().active());
}

#[test]
fn failed_install_restores_only_what_was_changed() {
    for old in [Fake::default(), installed()] {
        for step in [
            "inspect", "mkdir", "disable", "wait", "stage", "replace", "register", "verify",
            "start", "ready",
        ] {
            if (old.dir && step == "mkdir") || (!old.dir && matches!(step, "disable" | "wait")) {
                continue;
            }
            let mut sys = old.clone();
            sys.fail = Some(step);
            assert!(install(&mut sys, b"new").is_err(), "{step}");
            sys.calls.clear();
            assert_eq!(sys, old, "{step}");
        }
    }
}

#[test]
fn same_version_and_missing_task_are_reconciled() {
    let mut sys = installed();
    install(&mut sys, b"old").unwrap();
    assert!(!sys.calls.contains(&"replace"));
    sys.task = None;
    sys.running = false;
    assert!(!sys.inspect().unwrap().active());
    install(&mut sys, b"old").unwrap();
    assert!(sys.running && sys.inspect().unwrap().active());
    remove(&mut sys).unwrap();
    remove(&mut sys).unwrap();
    sys.calls.clear();
    assert_eq!(sys, Fake::default());
}

#[test]
fn failed_removal_can_retry() {
    for step in ["disable", "wait", "delete", "unlink", "rmdir"] {
        let mut sys = installed();
        sys.fail = Some(step);
        assert!(remove(&mut sys).is_err(), "{step}");
        remove(&mut sys).unwrap();
        sys.calls.clear();
        assert_eq!(sys, Fake::default());
    }
}

#[test]
fn incompatible_previous_version_is_restarted_on_failure() {
    let mut sys = installed();
    sys.task.as_mut().unwrap().version += 1;
    let original = sys.clone();
    sys.fail = Some("ready");
    assert!(install(&mut sys, b"new").is_err());
    sys.calls.clear();
    assert_eq!(sys, original);
}

#[test]
fn authorization_and_source_are_both_required() {
    assert!(!authorized(false, true));
    assert!(!authorized(true, false));
    assert!(authorized(true, true));
    assert!(verify(b"bad", &digest(b"good").unwrap()).is_err());
    assert!(verify(b"good", &digest(b"good").unwrap()).is_ok());
}

#[test]
fn update_keeps_compatible_old_bytes_only() {
    let mut state = installed().inspect().unwrap();
    assert!(state.active());
    state.task.as_mut().unwrap().version += 1;
    assert!(!state.active());
    state.task.as_mut().unwrap().version -= 1;
    state.file = Some(b"changed".to_vec());
    assert!(!state.active());
    state.file = None;
    assert!(!state.active());
}

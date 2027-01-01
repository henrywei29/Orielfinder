use super::*;
use backend::{external_command, Launcher};
use serde_json::{json, Value};
use std::path::Path;

/// Launches IDM or Mister DM with `/d <url> /p <folder> [/f <name>] /n`.
#[derive(Clone, PartialEq, Eq)]
pub struct Idm {
    program: PathBuf,
    mister_dm: bool,
}

impl Idm {
    pub fn new(program: PathBuf, mister_dm: bool) -> io::Result<Self> {
        if !selection::valid_local_exe(&program) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Self { program, mister_dm })
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn is_mister_dm(&self) -> bool {
        self.mister_dm
    }

    pub fn label(&self) -> &'static str {
        if self.mister_dm {
            "Mister DM"
        } else {
            "IDM"
        }
    }

    pub(super) fn row(&self) -> Value {
        json!({
            "kind": "idm",
            "program": self.program,
            "mdm": self.mister_dm,
        })
    }

    pub(super) fn decode(row: &Value) -> Option<Self> {
        let program: PathBuf = serde_json::from_value(row.get("program")?.clone()).ok()?;
        let mister_dm = row.get("mdm").and_then(Value::as_bool).unwrap_or(false);
        Self::new(program, mister_dm).ok()
    }
}

impl Backend for Idm {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            pause: false,
            resume: false,
            cancel: false,
            progress: false,
            confirm_completion: false,
        }
    }

    fn submit(&self, work: Work) -> io::Result<Box<dyn Running>> {
        if work.identity.is_some() || work.trial.is_some() || !selection::eligible_work(&work) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let program = self.program.clone();
        Launcher::start("download-idm", move || launch(&program, work))
    }

    fn resume(&self, work: Work) -> io::Result<Box<dyn Running>> {
        self.submit(work)
    }
}

fn launch(program: &Path, work: Work) -> Result<PathBuf, Failure> {
    let folder = work.part.parent().ok_or(Failure::Io)?;
    let expected_name = work.name.clone().or_else(|| fetch::url_leaf(&work.url));
    let pre_existing = work.snapshot_target(expected_name.as_deref());

    let mut command = external_command(program);
    command.arg("/d").arg(&work.url).arg("/p").arg(folder);
    if let Some(name) = &work.name {
        command.arg("/f").arg(name);
    }
    command.arg("/n");

    work.launch_command(
        || command.spawn().map(drop),
        true,
        expected_name,
        pre_existing,
    )
}

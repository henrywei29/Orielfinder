use super::*;
use backend::{external_command, Launcher};
use serde_json::{json, Value};
use std::path::Path;

/// Launches a user-chosen local `.exe` with one template line per process argument.
#[derive(Clone, PartialEq, Eq)]
pub struct Custom {
    program: PathBuf,
    arguments: Vec<String>,
    label: String,
}

impl Custom {
    pub fn new(program: PathBuf, template_lines: &str) -> io::Result<Self> {
        if !selection::valid_local_exe(&program) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut arguments = Vec::new();
        for line in template_lines.lines() {
            if line.chars().any(char::is_control) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            if !line.trim().is_empty() {
                arguments.push(line.to_owned());
            }
        }
        if !arguments.iter().any(|line| line.contains("{url}")) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let label = program
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .ok_or(io::ErrorKind::InvalidInput)?
            .to_owned();
        Ok(Self {
            program,
            arguments,
            label,
        })
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn arguments(&self) -> &[String] {
        &self.arguments
    }

    pub fn has_folder(&self) -> bool {
        self.arguments.iter().any(|arg| arg.contains("{folder}"))
    }

    pub fn has_name(&self) -> bool {
        self.arguments.iter().any(|arg| arg.contains("{name}"))
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub(super) fn row(&self) -> Value {
        json!({
            "kind": "custom",
            "program": self.program,
            "args": self.arguments,
        })
    }

    pub(super) fn decode(row: &Value) -> Option<Self> {
        let program: PathBuf = serde_json::from_value(row.get("program")?.clone()).ok()?;
        let args: Vec<String> = serde_json::from_value(row.get("args")?.clone()).ok()?;
        if args.is_empty() || args.iter().any(|line| line.contains(['\r', '\n'])) {
            return None;
        }
        Self::new(program, &args.join("\n")).ok()
    }
}

impl Backend for Custom {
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
        let custom = self.clone();
        Launcher::start("download-custom", move || launch(&custom, work))
    }

    fn resume(&self, work: Work) -> io::Result<Box<dyn Running>> {
        self.submit(work)
    }
}

/// Replaces `{url}`, `{folder}` and `{name}` in one pass so substituted values
/// are never scanned again for placeholders.
fn substitute_argument(template: &str, url: &str, folder: &str, name: &str) -> String {
    let mut out = String::with_capacity(template.len() + url.len());
    let mut rest = template;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("{url}") {
            out.push_str(url);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("{folder}") {
            out.push_str(folder);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("{name}") {
            out.push_str(name);
            rest = after;
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out
}

fn launch(custom: &Custom, work: Work) -> Result<PathBuf, Failure> {
    let folder = work.part.parent().ok_or(Failure::Io)?;
    let folder_str = folder.to_str().ok_or(Failure::Io)?;
    let url_leaf = fetch::url_leaf(&work.url);
    let arg_name = work
        .name
        .clone()
        .or_else(|| url_leaf.clone())
        .unwrap_or_else(|| "download".to_owned());
    let knows_folder = custom.has_folder();
    let expected_name = if !knows_folder {
        None
    } else if custom.has_name() {
        Some(arg_name.clone())
    } else {
        url_leaf
    };
    let pre_existing = if knows_folder {
        work.snapshot_target(expected_name.as_deref())
    } else {
        None
    };

    let mut command = external_command(&custom.program);
    for line in &custom.arguments {
        command.arg(substitute_argument(line, &work.url, folder_str, &arg_name));
    }

    work.launch_command(
        || command.spawn().map(drop),
        knows_folder,
        expected_name,
        pre_existing,
    )
}

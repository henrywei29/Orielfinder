//! M9.10 owns WM_APP+92 (WM_BACKUP_DONE). Every payload stays in the hub inbox.
//! Only explicit backup actions start work. No startup I/O, timer or worker join.
use super::*;
use oriel_core::{
    catalogue::Key as TextKey,
    config_backup as core,
    json::{json, Value},
    settings::{ImportAttempt, ImportPreview, SettingsStore},
};
use std::{path::PathBuf, sync::Mutex, time::Instant};
mod dialogs;
#[cfg(not(feature = "release"))]
mod hooks;
mod jobs;

pub(super) const WM_BACKUP_DONE: u32 = WM_APP + 92;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Op {
    Export,
    Import,
    Preview,
}
impl Op {
    fn name(self) -> &'static str {
        match self {
            Self::Export => "export",
            Self::Import => "import",
            Self::Preview => "preview",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reason {
    TooLarge,
    Json,
    Format,
    Version,
    Value,
    Workspace,
    Write,
    Safety,
    Dialog,
    HookPath,
}
impl Reason {
    fn kind(self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::Json => "json",
            Self::Format => "format",
            Self::Version => "version",
            Self::Value => "invalid_value",
            Self::Workspace => "workspace",
            Self::Write => "write_failed",
            Self::Safety => "safety_failed",
            Self::Dialog => "dialog_failed",
            Self::HookPath => "hook_path",
        }
    }
    fn text(self) -> TextKey {
        match self {
            Self::TooLarge => TextKey::Backup_TooLarge,
            Self::Json => TextKey::Backup_NotJson,
            Self::Format => TextKey::Backup_WrongFormat,
            Self::Version => TextKey::Backup_WrongVersion,
            Self::Value => TextKey::Backup_InvalidValue,
            Self::Workspace => TextKey::Backup_InvalidWorkspace,
            Self::Write | Self::HookPath => TextKey::Backup_WriteFailed,
            Self::Safety => TextKey::Backup_SafetyFailed,
            Self::Dialog => TextKey::Backup_DialogFailed,
        }
    }
}
impl From<core::InvalidReason> for Reason {
    fn from(reason: core::InvalidReason) -> Self {
        use core::InvalidReason::*;
        match reason {
            TooLarge => Self::TooLarge,
            Encoding | Json => Self::Json,
            Envelope | Format => Self::Format,
            Version => Self::Version,
            Workspace | Tab => Self::Workspace,
            _ => Self::Value,
        }
    }
}
#[derive(Clone)]
pub(super) struct Summary {
    op: Op,
    result: &'static str,
    reason: Option<Reason>,
    path: PathBuf,
    safety: Option<PathBuf>,
    prefs: usize,
    workspaces: usize,
    added: usize,
    updated: usize,
    ignored: Vec<String>,
    adjusted: Vec<String>,
    generation: Option<u64>,
}
impl Summary {
    fn new(op: Op) -> Self {
        Self {
            op,
            result: "ok",
            reason: None,
            path: PathBuf::new(),
            safety: None,
            prefs: 0,
            workspaces: 0,
            added: 0,
            updated: 0,
            ignored: vec![],
            adjusted: vec![],
            generation: None,
        }
    }

    fn set_import_counts(&mut self, diff: &ImportPreview) {
        self.prefs = diff.keys.len();
        self.added = diff.added();
        self.updated = diff.updated();
        self.workspaces = self.added + self.updated;
    }

    #[cfg(not(feature = "release"))]
    fn value(&self) -> Value {
        json!({"op":self.op.name(),"result":self.result,"kind":self.reason.map(Reason::kind),
        "path":self.path,"safety":self.safety,"prefs":self.prefs,"workspaces":self.workspaces,
        "added":self.added,"updated":self.updated,
        "ignored":self.ignored,"adjusted":self.adjusted,"generation":self.generation})
    }
    fn text(&self) -> String {
        self.text_for(language::strings())
    }
    fn text_for(&self, s: &crate::strings::Strings) -> String {
        if let Some(reason) = self.reason {
            return oriel_core::catalogue::format_pattern(
                s.t(TextKey::Backup_Failed),
                &[&s.t(reason.text())],
            );
        }
        match self.op {
            Op::Export => oriel_core::catalogue::format_pattern(
                s.t(TextKey::Backup_Exported),
                &[&self.path.display()],
            ),
            Op::Import => oriel_core::catalogue::format_pattern(
                s.t(TextKey::Backup_Imported),
                &[
                    &self.prefs,
                    &self.added,
                    &self.updated,
                    &self
                        .safety
                        .as_deref()
                        .unwrap_or_else(|| std::path::Path::new(""))
                        .display(),
                ],
            ),
            Op::Preview => s.t(TextKey::Backup_Ready).into(),
        }
    }
}
#[derive(Default)]
struct Model {
    next: u64,
    current: Option<u64>,
    last: Option<Summary>,
}
impl Model {
    fn begin(&mut self) -> Option<u64> {
        if self.current.is_some() {
            return None;
        }
        self.next += 1;
        self.current = Some(self.next);
        Some(self.next)
    }
    fn release(&mut self, id: u64) {
        if self.current == Some(id) {
            self.current = None;
        }
    }
}
static MODEL: Mutex<Model> = Mutex::new(Model {
    next: 0,
    current: None,
    last: None,
});
fn model() -> std::sync::MutexGuard<'static, Model> {
    MODEL.lock().unwrap_or_else(|e| e.into_inner())
}
struct Lease(u64);
impl Drop for Lease {
    fn drop(&mut self) {
        model().release(self.0);
    }
}
#[derive(Clone)]
struct Info {
    no: registry::WindowNo,
    summary: Summary,
    started: Instant,
    bytes: u64,
    parse_ms: f64,
    safety_ms: f64,
    apply_ms: f64,
    ui_ms: f64,
    #[cfg(not(feature = "release"))]
    hooked: bool,
    auto_confirm: bool,
}
pub(super) struct Job {
    _lease: Lease,
    info: Info,
    store: SettingsStore,
}
impl Job {
    fn begin(no: registry::WindowNo, store: SettingsStore, op: Op, hooked: bool) -> Option<Self> {
        let id = model().begin()?;
        Some(Self {
            _lease: Lease(id),
            store,
            info: Info {
                no,
                summary: Summary::new(op),
                started: Instant::now(),
                bytes: 0,
                parse_ms: 0.,
                safety_ms: 0.,
                apply_ms: 0.,
                ui_ms: 0.,
                #[cfg(not(feature = "release"))]
                hooked,
                auto_confirm: hooked,
            },
        })
    }
}
pub(super) struct PendingImport {
    plan: core::ImportPlan,
    preview: ImportPreview,
}

pub(super) enum Update {
    Pick(Job),
    ExportReady {
        job: Job,
        snapshot: core::ExportSnapshot,
    },
    ImportReady {
        job: Job,
        pending: PendingImport,
    },
    SafetyReady {
        job: Job,
        snapshot: core::ExportSnapshot,
        pending: PendingImport,
    },
    Done(Summary),
    Toast(Summary),
}

#[cfg(not(feature = "release"))]
pub(super) fn state() -> Value {
    let m = model();
    json!({"busy":m.current.is_some(),"last":m.last.as_ref().map(Summary::value)})
}
pub(super) fn decorate(controls: &mut [crate::controls::Control]) {
    let m = model();
    let busy = m.current.is_some();
    for c in controls {
        if matches!(
            c.id.as_str(),
            "general.backupExport" | "general.backupImport"
        ) {
            c.enabled = !busy;
        }
        if c.id == "general.backupStatus" {
            c.name = if busy {
                language::strings().t(TextKey::Backup_Working).into()
            } else {
                m.last.as_ref().map_or_else(
                    || language::strings().t(TextKey::Backup_Ready).into(),
                    Summary::text,
                )
            };
            c.tooltip = c.name.clone();
            if let crate::controls::Kind::Info { warning, .. } = &mut c.kind {
                *warning = m.last.as_ref().is_some_and(|s| s.reason.is_some());
            }
        }
    }
}
pub(super) fn pick(no: registry::WindowNo, store: SettingsStore, op: Op) {
    if let Some(job) = Job::begin(no, store, op, false) {
        hub::backup_message(no, Update::Pick(job));
    }
}
fn refresh_tool() {
    settings_window::with(|s| s.decorate_pages());
}
fn elapsed(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}

fn after_confirmation(
    mut job: Job,
    pending: PendingImport,
    confirmed: windows::core::Result<bool>,
) {
    match confirmed {
        Ok(true) => {
            job.info.started = Instant::now();
            jobs::prepare_safety(job, pending);
        }
        Ok(false) => {
            drop(job);
            refresh_tool();
        }
        Err(_) => jobs::failed(job, "failed", Reason::Dialog),
    }
}

/// Runs on the target UI thread, with neither App nor settings TLS borrowed.
pub(super) fn receive(hwnd: HWND, no: registry::WindowNo) {
    for update in hub::take_backup_messages(no) {
        match update {
            Update::Pick(mut job) => {
                match dialogs::pick(hwnd, job.info.summary.op) {
                    Ok(Some(path)) => {
                        job.info.started = Instant::now();
                        job.info.summary.path = path;
                        jobs::prepare(job);
                    }
                    Ok(None) => drop(job),
                    Err(_) => jobs::failed(job, "failed", Reason::Dialog),
                }
                refresh_tool();
            }
            Update::ExportReady { mut job, snapshot } => {
                let start = Instant::now();
                let doc = snapshot.into_document();
                job.info.ui_ms += elapsed(start);
                job.info.summary.prefs = doc["preferences"].as_object().map_or(0, |p| p.len());
                job.info.summary.workspaces = doc["workspaces"].as_array().map_or(0, |w| w.len());
                jobs::export(job, doc);
            }
            Update::ImportReady { job, pending } => {
                if job.info.summary.op == Op::Preview {
                    jobs::complete(job);
                    continue;
                }
                let confirmed = if job.info.auto_confirm {
                    Ok(true)
                } else {
                    dialogs::confirm(hwnd, &pending)
                };
                after_confirmation(job, pending, confirmed);
            }
            Update::SafetyReady {
                mut job,
                snapshot,
                pending,
            } => {
                let start = Instant::now();
                let safety = snapshot.into_document();
                job.info.ui_ms += elapsed(start);
                jobs::apply(job, safety, pending);
            }
            Update::Done(summary) => {
                let start = Instant::now();
                refresh_tool();
                if summary.op != Op::Preview && summary.reason != Some(Reason::HookPath) {
                    if let Some((owner, _)) = hub::settings_owner() {
                        hub::backup_message(owner, Update::Toast(summary.clone()));
                    }
                }
                hub::hub_event(
                    "config_backup_ui",
                    &[
                        ("op", summary.op.name()),
                        ("ms", &format!("{:.3}", elapsed(start))),
                    ],
                );
            }
            Update::Toast(summary) => {
                with_app(|a| {
                    a.with_pane(|p, ctx| {
                        p.toast(
                            ctx,
                            summary.text(),
                            if summary.reason.is_some() {
                                crate::pane::toast::ToastKind::Error
                            } else {
                                crate::pane::toast::ToastKind::Info
                            },
                            None,
                        )
                    })
                });
            }
        }
    }
}
#[cfg(not(feature = "release"))]
pub(super) fn test_hook(a: &mut App, op: &str) -> bool {
    hooks::run(a, op)
}

#[cfg(test)]
mod tests;

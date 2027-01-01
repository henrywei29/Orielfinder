use super::*;
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

fn spawn(job: Job, work: impl FnOnce(Job) + Send + 'static) {
    let fallback = job.info.clone();
    if std::thread::Builder::new()
        .name("oriel-config-backup".into())
        .spawn(move || work(job))
        .is_err()
    {
        let mut info = fallback;
        info.summary.result = "failed";
        info.summary.reason = Some(Reason::Write);
        finish(info);
    }
}
pub(super) fn failed(mut job: Job, result: &'static str, reason: Reason) {
    job.info.summary.result = result;
    job.info.summary.reason = Some(reason);
    complete(job);
}
pub(super) fn complete(job: Job) {
    let info = job.info.clone();
    drop(job);
    finish(info);
}
fn finish(info: Info) {
    let summary = info.summary;
    {
        let mut m = model();
        m.last = Some(summary.clone());
    }
    hub::settings_message(settings_window::Message::BackupRefresh);
    let fields = vec![
        ("ms".to_string(), format!("{:.3}", elapsed(info.started))),
        ("bytes".into(), info.bytes.to_string()),
        ("prefs".into(), summary.prefs.to_string()),
        ("workspaces".into(), summary.workspaces.to_string()),
        (
            "ignored".into(),
            if summary.op == Op::Preview {
                json!(summary.ignored).to_string()
            } else {
                summary.ignored.len().to_string()
            },
        ),
        ("adjusted".into(), json!(summary.adjusted).to_string()),
        ("result".into(), summary.result.into()),
        (
            "kind".into(),
            summary.reason.map_or("", Reason::kind).into(),
        ),
        ("parse_ms".into(), format!("{:.3}", info.parse_ms)),
        ("safety_ms".into(), format!("{:.3}", info.safety_ms)),
        ("apply_ms".into(), format!("{:.3}", info.apply_ms)),
        ("ui_ms".into(), format!("{:.3}", info.ui_ms)),
        (
            "generation".into(),
            summary.generation.unwrap_or(0).to_string(),
        ),
    ];
    let refs: Vec<_> = fields
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    hub::hub_event(
        match summary.op {
            Op::Export => "config_export",
            Op::Import => "config_import",
            Op::Preview => "backup_preview",
        },
        &refs,
    );
    if let Some(reason) = summary.reason {
        hub::backup_error(reason.kind());
    }
    // A terminal result may go to a surviving main window if the tool closed.
    if !hub::backup_message(info.no, Update::Done(summary.clone())) {
        if let Some((owner, _)) = hub::settings_owner() {
            hub::backup_message(owner, Update::Done(summary));
        }
    }
}
pub(super) fn prepare(job: Job) {
    spawn(job, |mut job| {
        #[cfg(not(feature = "release"))]
        if job.info.hooked {
            match super::hooks::guard(&job.info.summary.path) {
                Ok(path) => job.info.summary.path = path,
                Err(_) => {
                    hub::hub_event("backup_hook_rejected", &[("kind", "path")]);
                    failed(job, "failed", Reason::HookPath);
                    return;
                }
            }
        }
        match job.info.summary.op {
            Op::Export => {
                let workspaces = match job.store.named_workspaces().snapshot_for_backup() {
                    Ok(v) => v,
                    Err(_) => {
                        failed(job, "failed", Reason::Write);
                        return;
                    }
                };
                // Settings are in-memory only. Workspace disk reads never enter the UI thread.
                let settings = job.store.snapshot();
                let snapshot = core::ExportSnapshot::prepare(&settings, &workspaces);
                let no = job.info.no;
                hub::backup_message(no, Update::ExportReady { job, snapshot });
            }
            Op::Import | Op::Preview => {
                let start = Instant::now();
                let result = read_plan(&job.info.summary.path);
                job.info.parse_ms = elapsed(start);
                match result {
                    Ok((bytes, plan)) => {
                        job.info.bytes = bytes;
                        job.info.summary.ignored = plan.ignored.clone();
                        job.info.summary.adjusted =
                            plan.adjusted.iter().map(|a| a.key.clone()).collect();
                        match job.store.preview_import(&plan) {
                            Ok(preview) => review(job, PendingImport { plan, preview }),
                            Err(_) => failed(job, "failed", Reason::Workspace),
                        }
                    }
                    Err((reason, bytes)) => {
                        job.info.bytes = bytes;
                        failed(
                            job,
                            if reason == Reason::Write {
                                "failed"
                            } else {
                                "invalid"
                            },
                            reason,
                        );
                    }
                }
            }
        }
    });
}
fn read_plan(path: &Path) -> std::result::Result<(u64, core::ImportPlan), (Reason, u64)> {
    let mut file = fs::File::open(path).map_err(|_| (Reason::Write, 0))?;
    let size = file.metadata().map_err(|_| (Reason::Write, 0))?.len();
    if size > core::MAX_DOCUMENT_BYTES as u64 {
        return Err((Reason::TooLarge, size));
    }
    // Bound the actual read too: a file may grow after metadata was queried.
    let mut bytes = Vec::with_capacity(size as usize);
    Read::by_ref(&mut file)
        .take((core::MAX_DOCUMENT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| (Reason::Write, size))?;
    let size = bytes.len() as u64;
    core::parse(&bytes)
        .map(|plan| (size, plan))
        .map_err(|reason| (reason.into(), size))
}
pub(super) fn export(job: Job, doc: Value) {
    spawn(job, move |mut job| {
        match core::write_document(&job.info.summary.path, &doc) {
            Ok(bytes) => {
                job.info.bytes = bytes;
                complete(job);
            }
            Err(_) => failed(job, "failed", Reason::Write),
        }
    });
}
fn review(mut job: Job, pending: PendingImport) {
    job.info.summary.set_import_counts(&pending.preview);
    let no = job.info.no;
    hub::backup_message(no, Update::ImportReady { job, pending });
}

pub(super) fn prepare_safety(job: Job, pending: PendingImport) {
    spawn(job, move |mut job| {
        let start = Instant::now();
        // Avoid creating a safety file for a stale dialog. The transaction still
        // checks again under lock in case another window edits during the copy.
        match job.store.preview_import(&pending.plan) {
            Ok(preview) if preview != pending.preview => {
                review(job, PendingImport { preview, ..pending });
                return;
            }
            Err(_) => {
                failed(job, "failed", Reason::Safety);
                return;
            }
            _ => {}
        }
        let workspaces = match job.store.named_workspaces().snapshot_for_backup() {
            Ok(v) => v,
            Err(_) => {
                failed(job, "failed", Reason::Safety);
                return;
            }
        };
        let settings = job.store.snapshot();
        let snapshot = core::ExportSnapshot::prepare(&settings, &workspaces);
        job.info.safety_ms = elapsed(start);
        let no = job.info.no;
        hub::backup_message(
            no,
            Update::SafetyReady {
                job,
                snapshot,
                pending,
            },
        );
    });
}
pub(super) fn apply(job: Job, safety: Value, pending: PendingImport) {
    spawn(job, move |job| apply_now(job, &safety, pending));
}

pub(super) fn apply_now(mut job: Job, safety: &Value, pending: PendingImport) {
    let start = Instant::now();
    let result = (|| -> io::Result<PathBuf> {
        #[cfg(not(feature = "release"))]
        if std::env::var("ORIEL_CONFIG_BACKUP_FAIL").is_ok_and(|s| s == "safety") {
            return Err(io::Error::other("simulated safety failure"));
        }
        let path = core::safety_copy_path(&job.info.summary.path)?;
        core::write_document(&path, safety)?;
        Ok(path)
    })();
    job.info.safety_ms += elapsed(start);
    let path = match result {
        Ok(path) => path,
        Err(_) => {
            failed(job, "failed", Reason::Safety);
            return;
        }
    };
    job.info.summary.safety = Some(path);
    let start = Instant::now();
    let result = job.store.import_confirmed(&pending.plan, &pending.preview);
    job.info.apply_ms = elapsed(start);
    match result {
        Ok(ImportAttempt::Reconfirm(preview)) => {
            if let Some(stale) = job.info.summary.safety.take() {
                let _ = fs::remove_file(stale);
            }
            review(job, PendingImport { preview, ..pending });
        }
        Ok(ImportAttempt::Applied(outcome)) => {
            job.info.summary.set_import_counts(&outcome.diff);
            job.info.summary.generation = outcome.change.map(|c| c.generation);
            complete(job);
        }
        Err(_) => failed(job, "failed", Reason::Write),
    }
}

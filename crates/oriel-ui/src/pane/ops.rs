//! File-operation runtime of a pane (M4.2): the lazy per-window `JobManager`, the
//! Shell backend, conflict dialogs, the progress panel, toasts, undo / redo and
//! the refresh of affected folders. `WM_APP+30` = job events; timer 19 drives the
//! toast / panel animation and auto-removal only while something is shown.
use super::{
    dialog::{self, ConflictDialog},
    progress::{self, Panel},
    toast::{Toast, ToastKind},
    *,
};
use crate::strings::OpKind;
use oriel_core::catalogue::{current, Key};
use oriel_ops::{
    history::{History, Op},
    jobs::{DeleteResult, JobSpec, Options, Outcome, RestoreResult, ShellOps, NOT_RECYCLABLE},
    manager::{Event, JobId, JobManager, Status},
    planner::Conflict,
};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

#[cfg(not(feature = "release"))]
pub(crate) fn archive_test_path(path: &Path) -> bool {
    oriel_core::test_root::is_test_path(path)
        && path
            .canonicalize()
            .is_ok_and(|p| oriel_core::test_root::is_test_path(&p))
}

fn tag_moves(record: &oriel_ops::jobs::Record) -> Vec<(PathBuf, PathBuf)> {
    use oriel_ops::jobs::Change;
    let mut paths = Vec::new();
    if matches!(
        &*record.spec,
        JobSpec::Move { .. } | JobSpec::Rename { .. } | JobSpec::BatchRename { .. }
    ) {
        for step in &record.changes {
            match step {
                Change::Moved { from, to } => paths.push((from.clone(), to.clone())),
                Change::Rename(r) => paths.push((r.old_path.clone(), r.new_path.clone())),
                Change::BatchRename(rows) => paths.extend(
                    rows.iter()
                        .map(|r| (r.old_path.clone(), r.new_path.clone())),
                ),
                _ => {}
            }
        }
    }
    paths
}
pub(crate) const WM_OPS: u32 = WM_APP + 30;
pub(crate) const TIMER_FEEDBACK: usize = 19;
#[cfg(not(feature = "release"))]
pub(crate) const TIMER_TEST_OPS: usize = 20;

/// What a running job is, for the UI's bookkeeping when it finishes.
#[derive(Clone, Debug)]
enum Purpose {
    Run,
    Undo(Op),
    Redo(Op),
}
/// The head stays in the batch until it finishes. Never part of a JobSpec,
/// operation log or session snapshot.
#[derive(Default)]
pub(crate) struct ExtractBatch {
    pub jobs: VecDeque<JobSpec>,
    pub passwords: Vec<oriel_fs::remote::Secret>,
    pub owner: Option<crate::workspace::PaneId>,
    pub retry: bool,
    pub(crate) abandoned: bool,
}
impl ExtractBatch {
    pub fn source(&self) -> Option<&Path> {
        match self.jobs.front()? {
            JobSpec::Extract { source, .. } => Some(source),
            JobSpec::Copy { sources, .. } => sources
                .iter()
                .find(|p| oriel_core::location::archive_location(p).is_some())
                .map(PathBuf::as_path),
            _ => None,
        }
    }
    fn needs_page(&self, outcome: &Outcome) -> bool {
        !outcome.cancelled
            && self.source().is_some()
            && outcome
                .errors
                .iter()
                .any(|e| e.kind == oriel_ops::jobs::ErrorKind::ArchivePasswordRequired)
    }
}

pub(crate) struct Info {
    purpose: Purpose,
    verify_after_copy: bool,
    description: String,
    /// Folders to refresh afterwards (destination, sources' parents; captured at
    /// start — prd decision 12), plus parents of the affected paths at the end.
    folders: Vec<PathBuf>,
    native_extract: bool,
    remote: bool,
    extract: Option<ExtractBatch>,
    _transfer: Option<crate::window::Transfer>,
}

/// `(dialog serial, fold_key of every name in the folder)` from the name reader.
pub(crate) type FolderNames = (u64, std::collections::HashSet<String>);
pub(crate) struct Ops {
    manager: Option<JobManager>,
    pub(crate) window: Arc<AtomicIsize>,
    posted: Arc<AtomicBool>,
    pub history: History,
    pub(crate) locked: VecDeque<ExtractBatch>,
    jobs: HashMap<JobId, Info>,
    pub(crate) shelf_jobs: std::collections::HashSet<JobId>,
    pub(crate) shelf_done: Vec<(JobId, Vec<(PathBuf, PathBuf)>)>,
    pub toast: Toast,
    pub panel: Panel,
    pub dialog: Option<ConflictDialog>,
    /// Batch-rename dialog (M4.4); conflict questions queue while it is open.
    pub batch: Option<super::batch::BatchDialog>,
    pub(crate) batch_serial: u64,
    pub(crate) batch_names: (
        std::sync::mpsc::Sender<FolderNames>,
        std::sync::mpsc::Receiver<FolderNames>,
    ),
    queue: VecDeque<(JobId, Conflict, usize, usize)>,
    removals: Vec<(JobId, Instant)>,
    timer: bool,
    phase_start: Option<Instant>,
    /// Whole client area (DIP): the dialog backdrop.
    pub client: [f32; 4],
}
impl Ops {
    #[cfg(not(feature = "release"))]
    pub(crate) fn show_progress_demo(&mut self, strings: &crate::strings::Strings) -> bool {
        if self.panel.rows.iter().any(progress::Row::is_emptying_bin)
            || self
                .manager
                .as_ref()
                .is_some_and(|m| m.snapshots().iter().any(|s| s.visible))
        {
            return false;
        }
        self.panel.show_demo(strings);
        true
    }
    pub fn new(window: Arc<AtomicIsize>, settings: &oriel_core::settings::Settings) -> Self {
        Self {
            manager: None,
            window,
            posted: Arc::default(),
            history: History::with_depth(settings.undo_history_size()),
            jobs: HashMap::new(),
            locked: Default::default(),
            shelf_jobs: Default::default(),
            shelf_done: vec![],
            toast: Toast::default(),
            panel: Panel::default(),
            dialog: None,
            batch: None,
            batch_serial: 0,
            batch_names: std::sync::mpsc::channel(),
            queue: VecDeque::new(),
            removals: vec![],
            timer: false,
            phase_start: None,
            client: [0.0; 4],
        }
    }
    pub(super) fn manager(&mut self) -> &mut JobManager {
        let (window, posted) = (self.window.clone(), self.posted.clone());
        self.manager.get_or_insert_with(|| {
            JobManager::new(Arc::new(ShellBackend), move || {
                // Coalesced payload-free wake (threading spec): one post per burst.
                if !posted.swap(true, Ordering::AcqRel) {
                    let raw = window.load(Ordering::Acquire);
                    if raw != 0 {
                        let _ = platform::post(HWND(raw as *mut _), WM_OPS);
                    }
                }
            })
        })
    }
    /// Closing the window drops what was started from its password page. An
    /// ordinary queue goes on when the window only hides in the tray.
    pub(crate) fn cancel_extract_queue(&mut self) {
        self.locked.retain(|batch| batch.owner.is_none());
        for job in self.jobs.values_mut() {
            if let Some(batch) = job.extract.as_mut().filter(|b| b.owner.is_some()) {
                batch.jobs.truncate(1);
                batch.passwords.clear();
                batch.abandoned = true;
            }
        }
    }
    pub fn busy_undo(&self) -> bool {
        self.jobs
            .values()
            .any(|i| matches!(i.purpose, Purpose::Undo(_) | Purpose::Redo(_)))
    }
    pub fn shutdown(&mut self) {
        // Cancel running jobs (CopyFileEx removes a partial file); never join.
        if let Some(m) = &mut self.manager {
            let _ = m.shutdown(Duration::from_millis(30));
        }
    }
}

/// `ShellOps` on top of `oriel_shell::fileops` (plain data in, plain data out).
pub(crate) struct ShellBackend;
fn shell_delete(
    total: usize,
    progress: &mut dyn FnMut(oriel_ops::progress::Progress),
    run: impl FnOnce(
        &mut dyn FnMut(oriel_shell::fileops::Progress),
    ) -> Vec<oriel_shell::fileops::DeleteResult>,
) -> Vec<DeleteResult> {
    use oriel_shell::fileops::DeleteResult as S;
    run(&mut |p| {
        progress(oriel_ops::progress::Progress {
            current_file: p.current_file,
            percent: p.percent,
            total_files: total,
            ..Default::default()
        })
    })
    .into_iter()
    .map(|r| match r {
        S::Deleted { bin_id } => DeleteResult::Deleted { bin_id },
        S::NotRecyclable => DeleteResult::NotRecyclable,
        S::Missing => DeleteResult::Missing,
        S::Failed { code, message } => DeleteResult::Failed { code, message },
    })
    .collect()
}
impl ShellOps for ShellBackend {
    fn copy_sources(
        &self,
        paths: Vec<PathBuf>,
        control: &oriel_ops::jobs::Control,
    ) -> Result<Vec<PathBuf>, oriel_ops::jobs::OpError> {
        use oriel_fs::archive::staging;
        if !staging::contains_archive(&paths) {
            return Ok(paths);
        }
        let staged =
            staging::materialize_entries(&paths, || !control.checkpoint()).map_err(|e| {
                if matches!(
                    e,
                    staging::Error::ArchiveEncrypted | staging::Error::WrongPassword
                ) {
                    let mut error = oriel_ops::jobs::OpError::new(
                        1,
                        "",
                        current(Key::Op_ArchivePasswordRequired),
                    );
                    error.kind = oriel_ops::jobs::ErrorKind::ArchivePasswordRequired;
                    return error;
                }
                oriel_ops::jobs::OpError::new(
                    if control.cancelled() { 1235 } else { 1 },
                    "",
                    match e {
                        staging::Error::Folder(oriel_fs::ErrorKind::ArchiveMissingVolume) => {
                            current(Key::Op_ArchiveMissingVolume).to_owned()
                        }
                        _ => format!("{e:?}"),
                    },
                )
            })?;
        if staged.is_empty() {
            return Err(oriel_ops::jobs::OpError::new(
                2,
                "",
                current(Key::Text_ops_1),
            ));
        }
        Ok(staged)
    }
    fn delete(
        &self,
        paths: &[PathBuf],
        recycle: bool,
        progress: &mut dyn FnMut(oriel_ops::progress::Progress),
        cancel: &dyn Fn() -> bool,
    ) -> Vec<DeleteResult> {
        shell_delete(paths.len(), progress, |p| {
            oriel_shell::fileops::delete(paths, recycle, p, cancel)
        })
    }
    fn recycle_only(
        &self,
        paths: &[PathBuf],
        progress: &mut dyn FnMut(oriel_ops::progress::Progress),
        cancel: &dyn Fn() -> bool,
    ) -> Vec<DeleteResult> {
        shell_delete(paths.len(), progress, |p| {
            oriel_shell::fileops::recycle_only(paths, p, cancel)
        })
    }
    fn restore(&self, ids: &[Vec<u8>]) -> Vec<RestoreResult> {
        oriel_shell::fileops::restore(ids)
            .into_iter()
            .map(|r| RestoreResult {
                id: r.id.as_bytes().to_vec(),
                result: match r.result {
                    Ok(Some(path)) => Ok(path),
                    Ok(None) => Err(oriel_ops::jobs::OpError::new(1, "", "restore not verified")),
                    Err(e) => Err(oriel_ops::jobs::OpError::new(1, "", format!("{e:?}"))),
                },
            })
            .collect()
    }
    fn create_shortcut(
        &self,
        target: &Path,
        lnk: &Path,
        working_dir: &Path,
    ) -> Result<(), oriel_ops::jobs::OpError> {
        oriel_shell::fileops::create_shortcut(target, lnk, working_dir).map_err(|e| {
            let code = e.code().0 as u32;
            oriel_ops::jobs::OpError::new(
                if code & 0xffff_0000 == 0x8007_0000 {
                    // non-colour: HRESULT facility and Win32 error extraction masks
                    code & 0xffff
                } else {
                    code
                },
                lnk,
                e.message(),
            )
        })
    }
    fn can_recycle(&self, path: &Path) -> bool {
        oriel_shell::fileops::can_recycle(path)
    }
    fn paste_virtual(
        &self,
        dest: &Path,
        progress: &mut dyn FnMut(oriel_ops::progress::Progress),
        cancel: &dyn Fn() -> bool,
    ) -> Result<(Vec<PathBuf>, Vec<oriel_ops::jobs::OpError>), oriel_ops::jobs::OpError> {
        let (created, failed) = oriel_shell::clipboard::paste_virtual(
            dest,
            &mut |file, bytes| {
                progress(oriel_ops::progress::Progress {
                    current_file: file.to_path_buf(),
                    processed_bytes: bytes,
                    ..Default::default()
                })
            },
            cancel,
        )
        .map_err(|e| oriel_ops::jobs::OpError::new(1, dest, e))?;
        Ok((
            created,
            failed
                .into_iter()
                .map(|(p, e)| oriel_ops::jobs::OpError::new(1, p, e))
                .collect(),
        ))
    }
}

/// Description of a job spec for the panel, toasts and undo texts.
pub(crate) fn describe(spec: &JobSpec, strings: &crate::strings::Strings) -> String {
    let name_of = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let (kind, items): (OpKind, Vec<PathBuf>) = match spec {
        JobSpec::Compress { .. } => return strings.t(Key::Ui_ops_describe_1).into(),
        JobSpec::Extract { source, .. } => {
            return format!("{} {}", strings.t(Key::Ui_ops_describe_2), name_of(source))
        }
        JobSpec::Copy { sources, .. } => (OpKind::Copy, sources.clone()),
        JobSpec::Move { sources, .. } => (OpKind::Move, sources.clone()),
        JobSpec::Delete { paths, recycle } => (
            if *recycle {
                OpKind::Recycle
            } else {
                OpKind::DeletePermanent
            },
            paths.clone(),
        ),
        // "新建文件夹" alone (the default name would repeat the verb).
        JobSpec::NewFolder { .. } => (OpKind::NewFolder, vec![]),
        JobSpec::NewFile {
            display_name, ext, ..
        } => (
            OpKind::NewFile,
            vec![PathBuf::from(format!("{display_name}{ext}"))],
        ),
        JobSpec::Duplicate { paths, .. } => (OpKind::Duplicate, paths.clone()),
        JobSpec::Shortcut { targets, .. } => (OpKind::Shortcut, targets.clone()),
        JobSpec::BatchRename { .. } => (OpKind::BatchRename, spec.sources()),
        JobSpec::Rename { source, new_name } => {
            return strings.op_description(
                OpKind::Rename,
                1,
                &format!("{} → {new_name}", name_of(source)),
            )
        }
        JobSpec::Undo(r) | JobSpec::Redo(r) => return describe(&r.spec, strings),
        JobSpec::PasteVirtual { .. } => return strings.op_description(OpKind::Copy, 0, ""),
    };
    strings.op_description(
        kind,
        items.len(),
        &items.first().map(|p| name_of(p)).unwrap_or_default(),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Finish {
    AwaitConfirmation,
    /// User cancel: neutral toast, never red (06 §后台操作管理器).
    Cancelled,
    /// Something succeeded, something failed: summary of the failures (fixes 91 §06 #4).
    Partial,
    Failed,
    Done,
}
fn classify(outcome: &Outcome) -> Finish {
    if outcome.cancelled {
        Finish::Cancelled
    } else if !outcome.errors.is_empty() && outcome.errors.iter().all(|e| e.code == NOT_RECYCLABLE)
    {
        if outcome.success {
            Finish::Done
        } else {
            Finish::AwaitConfirmation
        }
    } else if !outcome.success {
        Finish::Failed
    } else if !outcome.errors.is_empty() {
        Finish::Partial
    } else {
        Finish::Done
    }
}
/// Folders a spec touches, captured when it starts.
fn folders_of(spec: &JobSpec) -> Vec<PathBuf> {
    let mut out = vec![];
    let parent = |p: &PathBuf| oriel_ops::remote::parent(p);
    match spec {
        JobSpec::Compress { .. } | JobSpec::Extract { .. } => out.extend(spec.destination()),
        JobSpec::Copy { dest, .. } | JobSpec::Shortcut { dest, .. } => out.push(dest.clone()),
        JobSpec::Move { sources, dest } => {
            out.push(dest.clone());
            out.extend(sources.iter().filter_map(parent));
        }
        JobSpec::Delete { paths, .. } | JobSpec::Duplicate { paths, .. } => {
            out.extend(paths.iter().filter_map(parent))
        }
        JobSpec::NewFolder { parent, .. } | JobSpec::NewFile { parent, .. } => {
            out.push(parent.clone())
        }
        JobSpec::Rename { source, .. } => out.extend(parent(source)),
        JobSpec::BatchRename { .. } => out.extend(spec.destination()),
        JobSpec::PasteVirtual { dest } => out.push(dest.clone()),
        JobSpec::Undo(r) | JobSpec::Redo(r) => out = folders_of(&r.spec),
    }
    out
}
fn same_path(a: &Path, b: &Path) -> bool {
    a.as_os_str()
        .to_string_lossy()
        .trim_end_matches('\\')
        .eq_ignore_ascii_case(b.as_os_str().to_string_lossy().trim_end_matches('\\'))
}
fn panel_speed(status: Status, verifying: bool, speed_bps: f64) -> String {
    if status == Status::Running && verifying {
        current(Key::Op_Verifying).to_string()
    } else if status == Status::Running {
        crate::strings::speed(speed_bps)
    } else {
        String::new()
    }
}
fn finish_redo_history(
    history: &mut History,
    op: &Op,
    outcome: &Outcome,
    verify_after_copy: bool,
) -> bool {
    // A cross-volume move also checks for source changes with verification off.
    let verification_failed = verify_after_copy
        && outcome.errors.iter().any(|e| {
            use oriel_ops::jobs::ErrorKind;
            matches!(
                e.kind,
                ErrorKind::ContentMismatch
                    | ErrorKind::VerificationRead
                    | ErrorKind::VerificationFlush
                    | ErrorKind::Modified
            )
        });
    let done = outcome
        .record
        .clone()
        .and_then(Op::from_record)
        .filter(|_| (outcome.success || verification_failed) && !outcome.cancelled);
    let ok = done.is_some() && !verification_failed;
    history.finish_redo(op, done);
    ok
}

impl Pane<'_> {
    fn ops_strings(&self) -> &'static crate::strings::Strings {
        self.s.model.strings
    }
    /// Starts a job (prd decision 12: `spec` already carries the captured target).
    pub(crate) fn start_job(&mut self, ctx: &mut PaneContext<'_>, spec: JobSpec) -> Option<JobId> {
        self.start_job_as(ctx, spec, Purpose::Run)
    }
    pub(crate) fn compress_paths(&mut self, ctx: &mut PaneContext<'_>, sources: Vec<PathBuf>) {
        if !sources.is_empty() && sources.iter().all(|p| oriel_fs::archive::local_item(p)) {
            self.start_job(ctx, JobSpec::Compress { sources });
        }
    }
    pub(crate) fn archive_command(
        &mut self,
        ctx: &mut PaneContext<'_>,
        cmd: &crate::command::Command,
    ) {
        let Some(t) = self.toolbar_target() else {
            return;
        };
        if *cmd == crate::command::Command::CompressToZip {
            self.compress_paths(ctx, t.paths())
        } else if t.all_archives() {
            self.extract_paths(
                ctx,
                t.paths(),
                *cmd == crate::command::Command::ExtractToFolder,
                None,
            )
        }
    }
    pub(crate) fn extract_paths(
        &mut self,
        ctx: &mut PaneContext<'_>,
        paths: Vec<PathBuf>,
        pick: bool,
        parent: Option<PathBuf>,
    ) {
        if paths.is_empty()
            || !paths
                .iter()
                .all(|p| oriel_fs::archive::local_archive(p, false))
        {
            return;
        }
        let parent = if pick {
            match oriel_shell::fileops::pick_folder(ctx.hwnd) {
                Ok(Some(p)) => Some(p),
                Ok(None) => return,
                Err(e) => {
                    self.toast(ctx, e.to_string(), ToastKind::Error, None);
                    return;
                }
            }
        } else {
            parent
        };
        if parent
            .as_ref()
            .is_some_and(|p| !oriel_fs::archive::local_item(p))
        {
            return;
        }
        let code_page = oriel_fs::archive::code_page();
        self.next_extract(
            ctx,
            ExtractBatch {
                jobs: paths
                    .into_iter()
                    .map(|source| JobSpec::Extract {
                        source,
                        parent: parent.clone(),
                        code_page,
                    })
                    .collect(),
                ..Default::default()
            },
        );
    }
    pub(crate) fn next_extract(&mut self, ctx: &mut PaneContext<'_>, batch: ExtractBatch) {
        if let Some(spec) = batch.jobs.front().cloned() {
            if let Some(info) = self
                .start_job(ctx, spec)
                .and_then(|id| self.w.ops.jobs.get_mut(&id))
            {
                info.extract = Some(batch);
            }
        }
    }
    fn start_job_as(
        &mut self,
        ctx: &mut PaneContext<'_>,
        spec: JobSpec,
        purpose: Purpose,
    ) -> Option<JobId> {
        let strings = self.ops_strings();
        let source_spec = match &spec {
            JobSpec::Undo(record) | JobSpec::Redo(record) => record.spec.as_ref(),
            other => other,
        };
        if let Some(reason) = spec
            .destination()
            .into_iter()
            .chain(spec.sources().into_iter().filter(|p| {
                !matches!(source_spec, JobSpec::Copy { .. })
                    || oriel_core::location::archive_location(p).is_none()
            }))
            .find_map(|path| oriel_fs::route::write_gate(&path).err())
        {
            self.toast(
                ctx,
                self.s.model.strings.write_refusal(reason),
                ToastKind::Error,
                None,
            );
            return None;
        }
        let base = describe(&spec, strings);
        let description = match &purpose {
            Purpose::Run => base.clone(),
            Purpose::Undo(_) => strings.undoing(&base),
            Purpose::Redo(_) => strings.redoing(&base),
        };
        let options = Options {
            skip_office_temporary: ctx
                .settings
                .bool_value("SkipOfficeTemporaryFilesDuringCopy")
                .unwrap_or(true),
            verify_after_copy: ctx.settings.bool_value("VerifyAfterCopy").unwrap_or(false),
            force_cross_volume: false,
        };
        let folders = folders_of(&spec);
        let texts = strings.op_texts(description.clone());
        let native_extract = matches!(&spec, JobSpec::Extract { .. }) && !spec.pausable();
        let remote = oriel_ops::remote::applies(&spec);
        let extract = match &spec {
            JobSpec::Copy { sources, .. }
                if oriel_fs::archive::staging::contains_archive(sources) =>
            {
                Some(ExtractBatch {
                    jobs: VecDeque::from([spec.clone()]),
                    ..Default::default()
                })
            }
            _ => None,
        };
        let transfer = crate::window::Transfer::track(source_spec);
        let verify_after_copy = options.verify_after_copy;
        match self.w.ops.manager().start(spec, options, texts) {
            Ok(id) => {
                record(ctx.diag, "op_started", &[("job", &id.to_string())]);
                self.w.ops.jobs.insert(
                    id,
                    Info {
                        purpose,
                        verify_after_copy,
                        description: base,
                        folders,
                        native_extract,
                        remote,
                        extract,
                        _transfer: transfer,
                    },
                );
                if remote {
                    record(ctx.diag, "remote_job_start", &[("job", &id.to_string())]);
                    self.sync_panel();
                    record(
                        ctx.diag,
                        "remote_progress_panel_shown",
                        &[("job", &id.to_string())],
                    );
                    ctx.changed(true);
                }
                Some(id)
            }
            Err(e) => {
                error(ctx.diag, &format!("job start: {}", e.message));
                self.toast(
                    ctx,
                    strings.toast_failed(&description, &e.message),
                    ToastKind::Error,
                    None,
                );
                None
            }
        }
    }
    pub(crate) fn toast(
        &mut self,
        ctx: &mut PaneContext<'_>,
        text: impl Into<String>,
        kind: ToastKind,
        duration: Option<Duration>,
    ) {
        self.w.ops.toast.show(
            text,
            kind,
            duration.unwrap_or(kind.default_duration()),
            Instant::now(),
        );
        self.schedule_feedback(ctx);
        ctx.changed(true);
    }
    pub(crate) fn undo(&mut self, ctx: &mut PaneContext<'_>) {
        if self.w.ops.busy_undo() {
            return;
        }
        let strings = self.ops_strings();
        let Some(op) = self.w.ops.history.peek_undo().cloned() else {
            self.toast(ctx, strings.nothing_to_undo(), ToastKind::Info, None);
            return;
        };
        match op.record() {
            Some(record) => {
                self.start_job_as(ctx, JobSpec::Undo(Box::new(record)), Purpose::Undo(op));
            }
            None => self.toast(ctx, strings.nothing_to_undo(), ToastKind::Info, None),
        }
    }
    pub(crate) fn redo(&mut self, ctx: &mut PaneContext<'_>) {
        if self.w.ops.busy_undo() {
            return;
        }
        let strings = self.ops_strings();
        let Some(op) = self.w.ops.history.peek_redo().cloned() else {
            self.toast(ctx, strings.nothing_to_redo(), ToastKind::Info, None);
            return;
        };
        match op.record() {
            Some(record) => {
                self.start_job_as(ctx, JobSpec::Redo(Box::new(record)), Purpose::Redo(op));
            }
            None => self.toast(ctx, strings.nothing_to_redo(), ToastKind::Info, None),
        }
    }
    /// `WM_OPS`: drain the manager's events on the UI thread.
    pub(crate) fn poll_ops(&mut self, ctx: &mut PaneContext<'_>) {
        self.w.ops.posted.store(false, Ordering::Release);
        let events = match &self.w.ops.manager {
            Some(manager) => manager.take_events(),
            None => return,
        };
        for event in events {
            match event {
                Event::ClipboardStaged { job } => self.schedule_removal(job, 0, 0.0),
                Event::Planned { .. } | Event::Progress { .. } => {}
                Event::Conflict {
                    job,
                    conflict,
                    number,
                    total,
                } => {
                    if self.w.ops.dialog.is_none() && self.w.ops.batch.is_none() {
                        self.open_conflict(ctx, job, conflict, number, total);
                    } else {
                        self.w.ops.queue.push_back((job, conflict, number, total));
                    }
                }
                Event::Finished { job, outcome } => {
                    self.w.bin_changed = true;
                    self.job_finished(ctx, job, outcome);
                }
                Event::Failed { job, error } => {
                    self.w.bin_changed = true;
                    let strings = self.ops_strings();
                    let mut info = self.w.ops.jobs.remove(&job);
                    if error.kind == oriel_ops::jobs::ErrorKind::ArchivePasswordRequired {
                        if let Some(batch) = info.as_mut().and_then(|i| i.extract.take()) {
                            self.queue_password(ctx, job, batch);
                            continue;
                        }
                    }
                    if info.as_ref().is_some_and(|i| i.remote) {
                        record(
                            ctx.diag,
                            "remote_job_error",
                            &[("job", &job.to_string()), ("code", &error.code.to_string())],
                        );
                    }
                    let description = info.map(|i| i.description).unwrap_or_default();
                    let text = if error.kind == oriel_ops::jobs::ErrorKind::Cancelled {
                        self.toast(ctx, strings.toast_cancelled(), ToastKind::Info, None);
                        continue;
                    } else if error.message.contains("self or descendant") {
                        strings.op_texts(String::new()).self_target
                    } else {
                        strings.toast_failed(&description, &error.message)
                    };
                    self.toast(ctx, text, ToastKind::Error, None);
                    self.schedule_removal(job, 0, 0.0);
                }
            }
        }
        self.sync_panel();
        self.schedule_feedback(ctx);
        ctx.changed(true);
    }
    fn open_conflict(
        &mut self,
        ctx: &mut PaneContext<'_>,
        job: JobId,
        conflict: Conflict,
        number: usize,
        total: usize,
    ) {
        let mut d = ConflictDialog::new(job, conflict, number, total);
        d.area = self.w.ops.client;
        self.w.ops.dialog = Some(d);
        self.finish_marquee(ctx);
        self.hide_tooltip(ctx);
        record(
            ctx.diag,
            "op_conflict",
            &[("job", &job.to_string()), ("number", &number.to_string())],
        );
    }
    fn dialog_outcome(&mut self, ctx: &mut PaneContext<'_>, outcome: dialog::Outcome) {
        crate::window::uia::dialogs_changed();
        self.w.ops.dialog = None;
        if let Some(manager) = &self.w.ops.manager {
            match outcome {
                dialog::Outcome::Answer(job, answer) => {
                    manager.answer(job, answer);
                }
                dialog::Outcome::Cancel(job) => {
                    manager.cancel(job);
                    // Later questions of the same job are moot.
                    self.w.ops.queue.retain(|(j, ..)| *j != job);
                }
            }
        }
        self.next_conflict(ctx);
        ctx.changed(true);
    }
    /// Opens the next queued conflict question (after a dialog closed).
    pub(crate) fn next_conflict(&mut self, ctx: &mut PaneContext<'_>) {
        if self.w.ops.dialog.is_some() || self.w.ops.batch.is_some() {
            return;
        }
        if let Some((job, conflict, number, total)) = self.w.ops.queue.pop_front() {
            self.open_conflict(ctx, job, conflict, number, total);
        }
    }
    fn queue_password(&mut self, ctx: &PaneContext<'_>, job: JobId, batch: ExtractBatch) {
        self.w.ops.manager().remove(job);
        if !batch.abandoned {
            self.w.ops.locked.push_back(batch);
            let _ = platform::post(ctx.hwnd, crate::window::WM_ARCHIVE_BATCH);
        }
    }
    fn job_finished(&mut self, ctx: &mut PaneContext<'_>, job: JobId, outcome: Outcome) {
        let strings = self.ops_strings();
        let Some(mut info) = self.w.ops.jobs.remove(&job) else {
            return;
        };
        if let Some(mut batch) = info.extract.take() {
            if batch.needs_page(&outcome) {
                self.queue_password(ctx, job, batch);
                return;
            }
            if !outcome.cancelled {
                if let (Some(pane), Some(path)) = (
                    batch.owner,
                    outcome.affected_paths.first().filter(|_| outcome.success),
                ) {
                    if let Some(folder) = path.parent() {
                        self.w
                            .outbox
                            .push(crate::workspace::route::PaneTask::Select(
                                super::edit_ops::PendingSelect {
                                    pane,
                                    folder: folder.to_owned(),
                                    want: super::edit_ops::Want::Path {
                                        path: path.clone(),
                                        rename: false,
                                    },
                                    generation: 0,
                                    deadline: Instant::now() + Duration::from_secs(2),
                                },
                            ));
                    }
                }
                batch.jobs.pop_front();
                batch.retry = false;
                self.next_extract(ctx, batch);
            }
        }
        if info.remote {
            record(
                ctx.diag,
                if outcome.success || outcome.cancelled {
                    "remote_job_done"
                } else {
                    "remote_job_error"
                },
                &[
                    ("job", &job.to_string()),
                    ("success", &outcome.success.to_string()),
                    ("cancelled", &outcome.cancelled.to_string()),
                ],
            );
        }
        record(
            ctx.diag,
            "op_finished",
            &[
                ("job", &job.to_string()),
                ("success", &outcome.success.to_string()),
                ("cancelled", &outcome.cancelled.to_string()),
                ("errors", &outcome.errors.len().to_string()),
            ],
        );
        #[cfg(not(feature = "release"))]
        if self.w.test_hook.is_some() {
            record(
                ctx.diag,
                "job_finished",
                &[
                    ("job", &job.to_string()),
                    ("cancelled", &outcome.cancelled.to_string()),
                    ("success", &outcome.success.to_string()),
                    ("errors", &outcome.errors.len().to_string()),
                ],
            );
        }
        let pairs = match &info.purpose {
            Purpose::Undo(_) if outcome.cancelled && outcome.affected_paths.is_empty() => vec![],
            Purpose::Undo(op @ (Op::Move(_) | Op::Rename(_) | Op::BatchRename(_))) => {
                let pending: std::collections::HashSet<_> = outcome
                    .undo_remaining
                    .as_ref()
                    .map(tag_moves)
                    .unwrap_or_default()
                    .into_iter()
                    .collect();
                op.record()
                    .as_ref()
                    .map(tag_moves)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|p| !pending.contains(p))
                    .map(|(a, b)| (b, a))
                    .collect()
            }
            _ => outcome.record.as_ref().map(tag_moves).unwrap_or_default(),
        };
        if self.w.ops.shelf_jobs.remove(&job) {
            self.w.ops.shelf_done.push((job, pairs.clone()));
        }
        if !pairs.is_empty() {
            crate::window::folder_icons::relocate_paths(pairs.clone());
            crate::window::tags::relocate_paths(pairs);
        } else if !outcome.affected_paths.is_empty() {
            crate::window::tags::files_changed();
        }
        self.rename_log().append(outcome.log.clone());
        let summary = outcome.error_summary.clone().unwrap_or_default();
        match &info.purpose {
            Purpose::Run => {
                let undoable = outcome.success
                    && !outcome.cancelled
                    && outcome
                        .record
                        .as_ref()
                        .and_then(|r| Op::from_record(r.clone()))
                        .is_some();
                if let Some(op) = outcome.record.clone().and_then(Op::from_record) {
                    self.w.ops.history.push(op);
                }
                match classify(&outcome) {
                    Finish::AwaitConfirmation => {}
                    Finish::Cancelled => self.toast(
                        ctx,
                        strings.toast_cancelled().to_string(),
                        ToastKind::Info,
                        None,
                    ),
                    Finish::Partial => self.toast(
                        ctx,
                        strings.toast_partial(&info.description, &summary),
                        ToastKind::Error,
                        None,
                    ),
                    Finish::Failed => self.toast(
                        ctx,
                        strings.toast_failed(&info.description, &summary),
                        ToastKind::Error,
                        None,
                    ),
                    Finish::Done => self.toast(
                        ctx,
                        strings.toast_completed(&info.description, undoable),
                        ToastKind::Success,
                        None,
                    ),
                }
            }
            Purpose::Undo(op) => {
                let remaining = outcome.undo_remaining.clone().and_then(Op::from_record);
                let complete =
                    remaining.is_none() && !outcome.cancelled && outcome.errors.is_empty();
                if complete {
                    self.w.ops.history.finish_undo(op, None);
                    self.toast(
                        ctx,
                        strings.toast_undone(&info.description),
                        ToastKind::Success,
                        None,
                    );
                } else {
                    // Partial / failed undo stays on the undo stack (only what is left).
                    let left = remaining.unwrap_or_else(|| op.clone());
                    self.w.ops.history.finish_undo(op, Some(left));
                    self.toast(
                        ctx,
                        strings.toast_failed(&strings.undoing(&info.description), &summary),
                        ToastKind::Error,
                        None,
                    );
                }
            }
            Purpose::Redo(op) => {
                let ok = finish_redo_history(
                    &mut self.w.ops.history,
                    op,
                    &outcome,
                    info.verify_after_copy,
                );
                if ok {
                    self.toast(
                        ctx,
                        strings.toast_redone(&info.description),
                        ToastKind::Success,
                        None,
                    );
                } else {
                    self.toast(
                        ctx,
                        strings.toast_failed(&strings.redoing(&info.description), &summary),
                        ToastKind::Error,
                        None,
                    );
                }
            }
        }
        self.job_follow_up(ctx, job, &outcome);
        let mut folders = info.folders;
        folders.extend(
            outcome
                .affected_paths
                .iter()
                .filter_map(|p| oriel_ops::remote::parent(p)),
        );
        if !outcome.affected_paths.is_empty() {
            self.w
                .outbox
                .push(crate::workspace::route::PaneTask::Changed(
                    outcome.affected_paths.clone(),
                ));
        }
        // Every pane of the window showing a touched folder refreshes (routed).
        self.w
            .outbox
            .push(crate::workspace::route::PaneTask::Refresh(folders));
        let snapshot = self
            .w
            .ops
            .manager
            .as_ref()
            .and_then(|m| m.snapshots().into_iter().find(|s| s.id == job));
        let (files, percent) =
            snapshot.map_or((0, 100.0), |s| (s.progress.total_files, s.progress.percent));
        self.schedule_removal(
            job,
            files,
            if outcome.success {
                100.0f64.max(percent)
            } else {
                percent
            },
        );
    }
    fn schedule_removal(&mut self, job: JobId, files: usize, percent: f64) {
        let delay = oriel_ops::jobs::auto_remove_delay(files, percent);
        self.w.ops.removals.push((job, Instant::now() + delay));
    }
    /// Refresh the folders an operation touched right away (the watcher would do
    /// it after its debounce): current folder, open Miller columns, expanded tree.
    pub(crate) fn refresh_folders(&mut self, ctx: &mut PaneContext<'_>, folders: &[PathBuf]) {
        crate::window::git::invalidate(folders);
        if self.category().is_some() {
            self.refresh_category(ctx);
            return;
        }
        if self.s.search.active() {
            if folders.iter().any(|p| self.s.search.scope.contains(p)) {
                crate::window::index::folders_changed(folders);
                self.restart_search(ctx);
            }
            return;
        }
        if self.s.location != special::Location::Folder {
            if self.s.location == special::Location::RecycleBin {
                self.reload_bin(ctx);
            }
            return;
        }
        let current = self.s.navigation.current.clone();
        if folders.iter().any(|f| same_path(f, &current)) {
            if self.s.navigation.loading.is_some() {
                self.s.watch.pending = true;
            } else {
                self.request_refresh(ctx, false);
            }
        }
        let extra: Vec<PathBuf> = self.s.watch.extra.keys().cloned().collect();
        for path in extra {
            if !folders.iter().any(|f| same_path(f, &path)) {
                continue;
            }
            if self.in_miller() {
                self.s.views.miller.refresh_column(&path);
                self.s.miller.work.invalidate_counts();
            } else if self.s.model.tree.is_expanded(&path) {
                self.reload_tree_folder(ctx, path);
            }
        }
        // Miller: the column listing a touched folder shows its item count, which
        // must be recounted too (e.g. a drop into the deepest column's folder).
        if self.in_miller() {
            let mut recount = false;
            for folder in folders {
                if let Some(parent) = folder.parent() {
                    recount |= self.s.views.miller.recount_column(parent);
                }
            }
            if recount {
                self.s.miller.work.invalidate_counts();
            }
            // A deleted / moved folder that was open as a column: drop it and the
            // columns after it (06 "Miller 清理后续列").
            self.prune_vanished_miller_columns(ctx, folders);
        }
        ctx.changed(true);
    }
    /// Panel rows from the manager's snapshots (visible jobs only).
    pub(crate) fn sync_panel(&mut self) {
        #[cfg(not(feature = "release"))]
        if self.w.ops.panel.demo && self.w.emptying.is_none() {
            if self
                .w
                .ops
                .manager
                .as_ref()
                .is_none_or(|m| m.snapshots().iter().all(|s| !s.visible))
            {
                return;
            }
            self.w.ops.panel.demo = false;
        }
        crate::window::uia::progress_changed();
        let strings = self.s.model.strings;
        let rows: Vec<progress::Row> = self
            .w
            .ops
            .manager
            .iter()
            .flat_map(JobManager::snapshots)
            .filter(|s| s.visible)
            .map(|s| {
                let p = &s.progress;
                progress::Row {
                    id: s.id,
                    description: s.description.clone(),
                    status: s.status,
                    percent: p.percent,
                    current: p
                        .current_file
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    index: p.index,
                    total: p.total_files,
                    speed: panel_speed(s.status, p.verifying, p.speed_bps),
                    remaining: if s.status == Status::Running {
                        p.remaining
                            .map(|r| strings.remaining(r.as_secs_f64()))
                            .unwrap_or_default()
                    } else {
                        String::new()
                    },
                    show_pause: s.pausable
                        || self.w.ops.jobs.get(&s.id).is_some_and(|i| i.native_extract),
                    pausable: s.pausable,
                    indeterminate: s.indeterminate,
                }
            })
            .collect();
        self.w
            .ops
            .panel
            .set_jobs(rows, self.w.emptying.is_some(), strings);
    }
    pub(crate) fn schedule_feedback(&mut self, ctx: &mut PaneContext<'_>) {
        let now = Instant::now();
        let mut next = self.w.ops.toast.tick(now);
        if self.w.ops.panel.animating() {
            self.w.ops.phase_start.get_or_insert(now);
            next = Some(next.map_or(16, |n| n.min(16)));
        } else {
            self.w.ops.phase_start = None;
        }
        if let Some(due) = self.w.ops.removals.iter().map(|(_, t)| *t).min() {
            let ms = (due.saturating_duration_since(now).as_millis() as u32).max(1);
            next = Some(next.map_or(ms, |n| n.min(ms)));
        }
        match next {
            Some(ms) => {
                platform::set_timer(ctx.hwnd, TIMER_FEEDBACK, ms.max(10));
                self.w.ops.timer = true;
            }
            None if self.w.ops.timer => {
                platform::kill_timer(ctx.hwnd, TIMER_FEEDBACK);
                self.w.ops.timer = false;
            }
            None => {}
        }
    }
    /// Timer 19: toast animation / deadline, indeterminate bars, row removal.
    pub(crate) fn feedback_tick(&mut self, ctx: &mut PaneContext<'_>) {
        let now = Instant::now();
        let due: Vec<JobId> = self
            .w
            .ops
            .removals
            .iter()
            .filter(|(_, t)| *t <= now)
            .map(|(j, _)| *j)
            .collect();
        if !due.is_empty() {
            self.w.ops.removals.retain(|(_, t)| *t > now);
            if let Some(m) = &self.w.ops.manager {
                for job in due {
                    m.remove(job);
                }
            }
            self.sync_panel();
        }
        self.schedule_feedback(ctx);
        ctx.changed(true);
    }
    pub(crate) fn prepare_overlays(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(text) = ctx.text.as_ref() else {
            return;
        };
        let strings = self.s.model.strings;
        let mut result = self.w.ops.toast.prepare(text);
        if result.is_ok() && self.w.ops.panel.visible() {
            result = self.w.ops.panel.prepare(text, strings);
        }
        if result.is_ok() {
            if let Some(d) = &mut self.w.ops.dialog {
                result = d.prepare(text, strings);
            }
        }
        if result.is_ok() {
            if let Some(b) = &mut self.w.ops.batch {
                result = b.prepare(text, strings);
            }
        }
        if self.w.ops.phase_start.is_some() != self.w.ops.panel.animating() {
            self.schedule_feedback(ctx);
        }
        if let Err(e) = result {
            error(ctx.diag, &format!("feedback text layout: {e}"));
        }
    }
    pub(crate) fn layout_overlays(&mut self, content: [f32; 4], client: [f32; 4]) {
        self.w.ops.toast.area = content;
        self.w.ops.panel.area = content;
        self.w.ops.panel.clamp_scroll();
        self.w.ops.client = client;
        if let Some(d) = &mut self.w.ops.dialog {
            d.area = client;
        }
        if let Some(b) = &mut self.w.ops.batch {
            b.area = client;
        }
    }
    pub(crate) fn draw_overlays(&self, frame: &Frame<'_>) {
        let phase = self
            .w
            .ops
            .phase_start
            .map_or(0.0, |t| (t.elapsed().as_secs_f32() / 1.4).fract());
        self.w.ops.panel.draw(frame, phase);
        self.w.ops.toast.draw(frame, Instant::now());
        if let Some(d) = &self.w.ops.dialog {
            d.draw(frame, self.w.ops.client);
        }
        if let Some(b) = &self.w.ops.batch {
            b.draw(frame, self.w.ops.client);
        }
    }
    /// Pointer / key routing while overlays are up. `Some(capture)` = consumed.
    pub(crate) fn overlay_pointer_down(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: POINT,
    ) -> Option<bool> {
        let scale = ctx.g.dpi().max(96.0) / 96.0;
        let (x, y) = (point.x as f32 / scale, point.y as f32 / scale);
        if let Some(b) = &mut self.w.ops.batch {
            b.pressed = b.hit(x, y).filter(|c| *c != super::batch::Control::List);
            b.keyboard = false;
            ctx.changed(true);
            return Some(true);
        }
        if let Some(d) = &mut self.w.ops.dialog {
            d.pressed = d.hit(x, y);
            d.keyboard = false;
            ctx.changed(true);
            return Some(true);
        }
        self.w.ops.panel.press_with_pointer(x, y, point)?;
        self.hide_tooltip(ctx);
        ctx.changed(true);
        Some(true)
    }
    pub(crate) fn overlay_pointer_up(&mut self, ctx: &mut PaneContext<'_>, point: POINT) -> bool {
        let scale = ctx.g.dpi().max(96.0) / 96.0;
        let (x, y) = (point.x as f32 / scale, point.y as f32 / scale);
        if let Some(b) = &mut self.w.ops.batch {
            let pressed = b.pressed.take();
            let outcome = pressed
                .filter(|c| b.hit(x, y) == Some(*c))
                .and_then(|c| b.activate(c, true));
            let focus = b.focus_request;
            match outcome {
                Some(o) => self.batch_outcome(ctx, o),
                None if focus => self.batch_sync(ctx),
                None => {}
            }
            ctx.changed(true);
            return true;
        }
        if let Some(d) = &mut self.w.ops.dialog {
            let pressed = d.pressed.take();
            if let Some(c) = pressed.filter(|c| d.hit(x, y) == Some(*c)) {
                if let Some(outcome) = d.activate(c) {
                    self.dialog_outcome(ctx, outcome);
                }
            }
            ctx.changed(true);
            return true;
        }
        if self.w.ops.panel.pressed.is_none() {
            return false;
        }
        if let Some(pressed) = self.w.ops.panel.release(x, y) {
            self.progress_action(ctx, pressed);
        }
        ctx.changed(true);
        true
    }
    pub(crate) fn progress_action(&mut self, ctx: &mut PaneContext<'_>, hit: progress::Hit) {
        #[cfg(not(feature = "release"))]
        if self.w.ops.panel.demo_action(hit) {
            ctx.changed(true);
            return;
        }
        match hit {
            progress::Hit::Download(id, slot, action) => {
                crate::window::downloads::control(id, slot, action)
            }
            progress::Hit::Folder(id, slot) => {
                if let Some(path) = self.w.ops.panel.download_path(id, Some(slot)) {
                    self.navigate_address_folder(ctx, path);
                }
            }
            progress::Hit::File(id) => {
                if let Some(path) = self.w.ops.panel.download_path(id, None) {
                    self.open_file(
                        ctx,
                        path.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                        path,
                    );
                }
            }
            progress::Hit::AddDownload => self.download_link(ctx, String::new()),
            progress::Hit::ToggleQueue => self.w.ops.panel.toggle_queue(),
            progress::Hit::Transfer(id, action) => {
                use crate::window::downloads::{self, direct::Action};
                if let Some(folder) = self.w.ops.panel.transfer_folder(id) {
                    if action == Action::Folder {
                        self.navigate_address_folder(ctx, folder);
                    } else {
                        downloads::transfer(ctx.hwnd, id, action, folder);
                    }
                }
            }
            progress::Hit::CloseDownloads => self.w.ops.panel.close_downloads(),
            progress::Hit::Mark(..) | progress::Hit::Card | progress::Hit::TransferFile(_) => {
                return
            }
            _ => {
                if let Some(m) = &self.w.ops.manager {
                    match hit {
                        progress::Hit::CancelAll => m.cancel_all(),
                        progress::Hit::Cancel(job) => m.cancel(job),
                        progress::Hit::Pause(job) => {
                            if m.snapshots()
                                .iter()
                                .any(|s| s.id == job && s.status == Status::Paused)
                            {
                                m.resume(job)
                            } else {
                                m.pause(job)
                            }
                        }
                        _ => {}
                    }
                    self.sync_panel();
                }
            }
        }
        crate::window::uia::progress_changed();
        ctx.changed(true);
    }
    /// Hover over the panel / dialog; true when the pointer is over an overlay.
    pub(crate) fn overlay_move(&mut self, ctx: &mut PaneContext<'_>, point: POINT) -> bool {
        let scale = ctx.g.dpi().max(96.0) / 96.0;
        let (x, y) = (point.x as f32 / scale, point.y as f32 / scale);
        if let Some(b) = &mut self.w.ops.batch {
            let hover = b.hit(x, y).filter(|c| *c != super::batch::Control::List);
            if hover != b.hover {
                b.hover = hover;
                ctx.changed(true);
            }
            return true;
        }
        if let Some(d) = &mut self.w.ops.dialog {
            let hover = d.hit(x, y);
            if hover != d.hover {
                d.hover = hover;
                ctx.changed(true);
            }
            return true;
        }
        if let Some(path) = self.w.ops.panel.download_drag_move(point) {
            self.w.drag.start = Some(super::drag::DragStart::Download(path));
            self.hide_tooltip(ctx);
            ctx.changed(true);
            return true;
        }
        let hit = self.w.ops.panel.hit(x, y);
        if self.w.ops.panel.point_at(hit) {
            self.hide_tooltip(ctx);
            if self.w.ops.panel.has_tip(self.s.model.strings) {
                platform::set_timer(
                    ctx.hwnd,
                    super::TIMER_TOOLTIP,
                    crate::window::tooltip::DELAY_MS,
                );
            }
            ctx.changed(true);
        }
        hit.is_some()
    }
    pub(crate) fn overlay_wheel(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: Option<POINT>,
        delta: i16,
    ) -> bool {
        let scale = ctx.g.dpi().max(96.0) / 96.0;
        if let Some(b) = &mut self.w.ops.batch {
            // The preview list scrolls wherever the wheel turns inside the dialog.
            let _ = point;
            b.wheel(delta as f32 / 120.0 * 3.0 * 24.0);
            ctx.changed(true);
            return true;
        }
        if self.w.ops.dialog.is_some() {
            return true;
        }
        let over = point.is_some_and(|p| {
            self.w
                .ops
                .panel
                .hit(p.x as f32 / scale, p.y as f32 / scale)
                .is_some()
        });
        if over {
            self.w.ops.panel.wheel(delta as f32 / 120.0 * 48.0);
            ctx.changed(true);
        }
        over
    }
    /// Keys while the conflict dialog is open: everything stays inside it.
    pub(crate) fn overlay_key(&mut self, ctx: &mut PaneContext<'_>, chord: KeyChord) -> bool {
        if self.w.ops.batch.is_some() {
            if let Some(key) = super::batch_ops::batch_key_of(chord) {
                self.batch_key(ctx, key);
            }
            ctx.changed(true);
            return true;
        }
        let Some(d) = &mut self.w.ops.dialog else {
            return false;
        };
        let key = match chord.vk {
            9 => Some(dialog::Key::Tab { back: chord.shift }),
            38 => Some(dialog::Key::Up),
            40 => Some(dialog::Key::Down),
            32 => Some(dialog::Key::Space),
            13 => Some(dialog::Key::Enter),
            27 => Some(dialog::Key::Esc),
            _ => None,
        };
        if let Some(outcome) = key.and_then(|k| d.key(k)) {
            self.dialog_outcome(ctx, outcome);
        }
        ctx.changed(true);
        true
    }
    pub(crate) fn overlay_modal(&self) -> bool {
        self.w.ops.dialog.is_some() || self.w.ops.batch.is_some()
    }
    pub(crate) fn accessible_conflict_action(
        &mut self,
        ctx: &mut PaneContext<'_>,
        control: dialog::Control,
    ) {
        if let Some(outcome) = self.w.ops.dialog.as_mut().and_then(|d| d.activate(control)) {
            self.dialog_outcome(ctx, outcome);
        }
        ctx.changed(true);
    }
}

#[cfg(not(feature = "release"))]
pub(super) fn take_test_op(ops: &mut Vec<String>) -> Option<String> {
    if ops.is_empty() {
        return None;
    }
    let mut step = ops.remove(0);
    if step.starts_with("key:") || step.starts_with("settings:key:") {
        while step.rsplit([':', '+']).next().is_some_and(|part| {
            ["ctrl", "control", "shift", "alt"]
                .iter()
                .any(|modifier| part.eq_ignore_ascii_case(modifier))
        }) && ops.first().is_some_and(|next| !next.contains(':'))
        {
            step.push('+');
            step.push_str(&ops.remove(0));
        }
    }
    // The CLI splits the ops list on '+', which also occurs inside this chord.
    if step == "multi:edit-chord:ctrl"
        && ops
            .first()
            .is_some_and(|key| matches!(key.as_str(), "a" | "c" | "v" | "x" | "z"))
    {
        step.push('+');
        step.push_str(&ops.remove(0));
    }
    Some(step)
}

#[cfg(not(feature = "release"))]
impl Pane<'_> {
    pub(crate) fn take_test_op(&mut self) -> Option<String> {
        self.w
            .test_hook
            .as_mut()
            .and_then(|h| take_test_op(&mut h.ops))
    }
    /// Dev smoke hook `ops=<step>+<step>…` (one step every 1.5 s, after startup):
    /// `copy:SRC,SRC>DEST`, `move:…`, `recycle:SRC,…`, `delete:SRC,…` (permanent),
    /// `newfolder:PARENT`, `undo`, `redo`, `answer:<replace|keep|skip>[!all]`,
    /// With `--scroll-bench` the first step is due at warmup, then the same
    /// 1.5 s cadence applies while the benchmark runs.
    /// `pdf:<step>`, `pdfhost:<step>`, `office:<step>`, `officehost:<step>`,
    /// `cancel` (the open dialog), `pauseall` / `cancelall` (every running job), `select:NAME,NAME`, `cmd:<delete|delete!|newfolder|duplicate|selectnone|invert|copy|cut|paste|escape>`. Every path must lie under oriel-tests — anything
    /// else is ignored, so a typo can never touch user data.
    pub(crate) fn test_ops_tick(&mut self, ctx: &mut PaneContext<'_>) {
        let step = self.take_test_op();
        let Some(step) = step else {
            platform::kill_timer(ctx.hwnd, TIMER_TEST_OPS);
            return;
        };
        if self.w.bench.is_some() {
            platform::set_timer(ctx.hwnd, TIMER_TEST_OPS, 1500);
        }
        if step.starts_with("archive:") {
            crate::window::password::test_step(step);
            return;
        }
        if step == "zip:props" {
            if let Some(loc) = self.toolbar_target().and_then(|t| {
                t.items
                    .first()
                    .and_then(|i| oriel_core::location::archive_location(&i.path))
            }) {
                if archive_test_path(Path::new(loc.uri_prefix())) {
                    self.read_archive_properties(ctx, loc, false);
                }
            }
            return;
        }
        if step == "zip:state" || step == "zip:cache" {
            let (archives, entries) = oriel_fs::archive::cache_stats();
            if step == "zip:cache" {
                record(
                    ctx.diag,
                    "zip_cache",
                    &[
                        ("archives", &archives.to_string()),
                        ("entries", &entries.to_string()),
                    ],
                );
            } else {
                let path = self
                    .s
                    .location
                    .address()
                    .map(std::path::Path::new)
                    .unwrap_or(&self.s.navigation.current);
                record(
                    ctx.diag,
                    "zip_state",
                    &[
                        ("location", &path.to_string_lossy()),
                        ("codepage", &oriel_fs::archive::code_page().to_string()),
                        ("archives_cached", &archives.to_string()),
                        ("entries_cached", &entries.to_string()),
                        ("entries", &self.s.model.indices.len().to_string()),
                        (
                            "error",
                            &self
                                .s
                                .model
                                .panel
                                .error
                                .map(|e| format!("{e:?}"))
                                .unwrap_or_default(),
                        ),
                        ("toast", self.w.ops.toast.text().map_or("", |t| t.0)),
                    ],
                );
            }
            return;
        }
        if let Some(spec) = step.strip_prefix("vfs:") {
            self.test_vfs(ctx, spec);
            return;
        }
        if window_test_step(&step) {
            // Unvalidated hook input may contain a misplaced secret; never log it.
            self.w
                .tab_requests
                .push(crate::window::tabs::TabRequest::Test(step));
            return;
        }
        record(ctx.diag, "test_ops_step", &[("step", &step)]);
        let safe = |p: &str| oriel_core::test_root::is_test_path(Path::new(p));
        let paths = |s: &str| -> Option<Vec<PathBuf>> {
            let v: Vec<PathBuf> = s
                .split(',')
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .collect();
            (!v.is_empty() && v.iter().all(|p| safe(&p.to_string_lossy()))).then_some(v)
        };
        let (verb, rest) = step.split_once(':').unwrap_or((step.as_str(), ""));
        if matches!(
            verb,
            "zip"
                | "git"
                | "cloud"
                | "side"
                | "shelf"
                | "progress"
                | "tags"
                | "fav"
                | "index"
                | "search"
                | "palette"
                | "bar"
                | "preview"
                | "pdf"
                | "pdfhost"
                | "office"
                | "officehost"
                | "ql"
                | "logwin"
                | "split"
                | "multi"
                | "checkbox"
                | "session"
                | "recent"
                | "ws"
                | "tray"
                | "jump"
                | "autostart"
                | "dfm"
                | "theme"
                | "key"
                | "focus"
                | "edit"
                | "help"
                | "bindings"
        ) {
            self.w
                .tab_requests
                .push(crate::window::tabs::TabRequest::Test(step));
            return;
        }
        if verb == "tab" {
            self.w
                .tab_requests
                .push(crate::window::tabs::TabRequest::Test(rest.to_owned()));
            return;
        }
        if verb == "ops" && rest == "state" {
            if let Some(manager) = &self.w.ops.manager {
                for row in manager.snapshots() {
                    record(
                        ctx.diag,
                        "progress_state",
                        &[
                            ("job", &row.id.to_string()),
                            ("pausable", &row.pausable.to_string()),
                            ("status", &format!("{:?}", row.status)),
                        ],
                    );
                }
            }
            return;
        }
        if verb == "extractto" || (verb == "cmd" && matches!(rest, "compress" | "extracthere")) {
            if let Some(t) = self
                .toolbar_target()
                .filter(|t| t.items.iter().all(|i| archive_test_path(&i.path)))
            {
                if verb == "extractto" && archive_test_path(Path::new(rest)) && t.all_archives() {
                    self.extract_paths(ctx, t.paths(), false, Some(rest.into()));
                } else if verb == "cmd" && rest == "compress" {
                    self.compress_paths(ctx, t.paths());
                } else if verb == "cmd" && t.all_archives() {
                    self.extract_paths(ctx, t.paths(), false, None);
                }
            }
            return;
        }
        let spec = match verb {
            "copy" | "move" => rest.split_once('>').and_then(|(s, d)| {
                let sources = paths(s)?;
                safe(d).then(|| {
                    let dest = PathBuf::from(d.trim());
                    if verb == "copy" {
                        JobSpec::Copy { sources, dest }
                    } else {
                        JobSpec::Move { sources, dest }
                    }
                })
            }),
            "recycle" | "delete" => paths(rest).map(|paths| JobSpec::Delete {
                paths,
                recycle: verb == "recycle",
            }),
            "newfolder" => safe(rest).then(|| JobSpec::NewFolder {
                parent: rest.trim().into(),
                base_name: { self.s.model.strings.t(Key::NewFolder).into() },
            }),
            "select" => {
                // Select items of the focused folder / column by name (comma separated).
                let names: Vec<String> = rest.split(',').map(|n| n.trim().to_lowercase()).collect();
                ctx.ui
                    .input
                    .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
                let m = self.interaction_model_mut();
                let ids: Vec<u32> = m
                    .indices
                    .iter()
                    .copied()
                    .filter(|&id| {
                        m.entry(id).is_some_and(|e| {
                            names.contains(&String::from_utf16_lossy(e.name()).to_lowercase())
                        })
                    })
                    .collect();
                let indices = m.indices.clone();
                for (i, id) in ids.iter().enumerate() {
                    m.selection.click(&indices, *id, i > 0, false);
                }
                None
            }
            "cmd" => {
                // Edit commands through the normal dispatch (no clipboard writes here
                // unless the step asks for them explicitly).
                ctx.ui
                    .input
                    .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
                let command = match rest {
                    "delete" => Some(crate::command::Command::Delete),
                    "delete!" => Some(crate::command::Command::DeletePermanent),
                    "newfolder" => Some(crate::command::Command::NewFolder),
                    "duplicate" => Some(crate::command::Command::Duplicate),
                    "selectnone" => Some(crate::command::Command::SelectNone),
                    "invert" => Some(crate::command::Command::InvertSelection),
                    "copy" => Some(crate::command::Command::Copy),
                    "cut" => Some(crate::command::Command::Cut),
                    "paste" => Some(crate::command::Command::Paste),
                    "pasteshortcut" => Some(crate::command::Command::PasteShortcut),
                    "newfile" | "batchrename" => {
                        if let Some(t) = self
                            .toolbar_target()
                            .filter(|t| oriel_fs::route::write_gate(&t.folder).is_err())
                        {
                            if rest == "newfile" {
                                self.new_shell_file(ctx, &t.folder, 0)
                            } else {
                                self.open_batch_rename(ctx, t)
                            }
                        }
                        None
                    }
                    // The compression backend arrives in M8.4. Exercise its admission policy only.
                    "compress" => {
                        self.refuse_write(ctx, None);
                        None
                    }
                    "rename" => Some(crate::command::Command::Rename),
                    "escape" => {
                        self.clear_cut(ctx);
                        None
                    }
                    _ => None,
                };
                if let Some(c) = command {
                    self.execute(ctx, &c, false);
                }
                None
            }
            "menu" | "menupick" | "shellpick" | "menuclose" | "close" => {
                self.test_menu_step(ctx, verb, rest);
                None
            }
            "dnd" => {
                self.test_dnd_step(ctx, rest);
                None
            }
            "batchtab" | "batchset" | "batchspin" | "batchok" | "batchcancel" => {
                self.test_batch_step(ctx, verb, rest);
                None
            }
            "pauseall" => {
                if let Some(m) = &self.w.ops.manager {
                    for snapshot in m.snapshots() {
                        m.pause(snapshot.id);
                    }
                }
                self.sync_panel();
                None
            }
            "cancelall" => {
                if let Some(m) = &self.w.ops.manager {
                    m.cancel_all();
                }
                None
            }
            "undo" => {
                self.undo(ctx);
                None
            }
            "redo" => {
                self.redo(ctx);
                None
            }
            "answer" | "cancel" => {
                let all = rest.ends_with("!all");
                let resolution = match rest.trim_end_matches("!all") {
                    "replace" => oriel_ops::planner::Resolution::Replace,
                    "skip" => oriel_ops::planner::Resolution::Skip,
                    _ => oriel_ops::planner::Resolution::KeepBoth,
                };
                if let Some(d) = &mut self.w.ops.dialog {
                    d.choice = resolution;
                    d.apply_all = all;
                    let outcome = if verb == "cancel" {
                        d.activate(dialog::Control::Cancel)
                    } else {
                        d.activate(dialog::Control::Ok)
                    };
                    if let Some(o) = outcome {
                        self.dialog_outcome(ctx, o);
                    }
                }
                None
            }
            _ => None,
        };
        if let Some(spec) = spec {
            self.start_job(ctx, spec);
        }
        ctx.changed(true);
    }
}

#[cfg(not(feature = "release"))]
fn window_test_step(step: &str) -> bool {
    step.starts_with("remote:")
        || step.starts_with("network:")
        || step.starts_with("settings:")
        || step.starts_with("crash:")
        || step.starts_with("stall:")
        || step.starts_with("backup:")
        || step.starts_with("onboarding:")
        || step.starts_with("nav:")
        || step.starts_with("addr:")
        || step.starts_with("crumb:")
        || step.starts_with("group:")
        || step.starts_with("lang:")
        || step.starts_with("sys:")
        || step.starts_with("anim:")
        || step.starts_with("uia:")
        || step.starts_with("focus:region:")
        || step.starts_with("toast:test:")
        || step.starts_with("accent:")
        || step.starts_with("theme:accent:")
        || step.starts_with("font:")
        || step.starts_with("scale:")
        || step.starts_with("density:")
        || step.starts_with("listwidth:")
        || step.starts_with("iconpack:")
        || step.starts_with("producticon:")
        || step == "appearance:state"
}

#[cfg(test)]
mod tests {
    #[cfg(not(feature = "release"))]
    #[test]
    fn archive_hook_checks_both_spelling_and_resolved_location() {
        let dir = oriel_core::test_root::TestDir::new("tmp", "archive-hook");
        assert!(super::archive_test_path(dir.path()));
        assert!(!super::archive_test_path(&dir.path().join("..")));
        assert!(!super::archive_test_path(Path::new(env!(
            "CARGO_MANIFEST_DIR"
        ))));
    }

    #[cfg(not(feature = "release"))]
    #[test]
    fn uia_hook_routes_to_window_test_dispatch() {
        assert!(super::window_test_step("anim:state"));
        assert!(super::window_test_step("uia:state"));
        assert!(super::window_test_step("focus:region:next"));
        assert!(!super::window_test_step("select:sample.txt"));
    }
    use super::*;
    use crate::strings::ZH;
    use oriel_ops::{action_log::LogEntry, jobs::OpError};

    #[test]
    fn imp007_delete_confirmation_and_fallback() {
        #[derive(Default)]
        struct Fake(std::sync::Mutex<Vec<(Vec<PathBuf>, bool)>>);
        impl ShellOps for Fake {
            fn delete(
                &self,
                paths: &[PathBuf],
                recycle: bool,
                _: &mut dyn FnMut(oriel_ops::progress::Progress),
                _: &dyn Fn() -> bool,
            ) -> Vec<DeleteResult> {
                self.0.lock().unwrap().push((paths.to_vec(), recycle));
                vec![DeleteResult::NotRecyclable; paths.len()]
            }
            fn restore(&self, _: &[Vec<u8>]) -> Vec<RestoreResult> {
                unreachable!()
            }
            fn create_shortcut(&self, _: &Path, _: &Path, _: &Path) -> Result<(), OpError> {
                unreachable!()
            }
            fn can_recycle(&self, _: &Path) -> bool {
                true
            }
        }
        crate::window::marquee_tests::with_pane(|owned, ctx| {
            let dir = oriel_core::test_root::TestDir::new("imp-007", "pane");
            let fake = Arc::new(Fake::default());
            let mut pane = owned.as_pane();
            pane.w.ops.manager = Some(JobManager::new(fake.clone(), || {}));
            pane.s.model.root = dir.path().into();
            pane.s.navigation.current = dir.path().into();
            let m = &mut pane.s.model;
            let id = m.indices[1];
            m.selection.click(&m.indices, id, false, false);
            let path = m.path_of(id).unwrap();
            std::fs::write(&path, b"keep").unwrap();
            ctx.ui.input.focused = Some(ctx.ui.content);
            ctx.settings.set_bool("ConfirmDelete", false);
            pane.delete_selection(ctx, true);
            let c = pane.w.edit.confirm.as_ref().unwrap();
            assert!(c.permanent && !c.texts[2].is_empty());
            pane.delete_confirmed(ctx, c.serial, false);
            assert!(pane.w.ops.jobs.is_empty());

            for confirm in [false, true] {
                ctx.settings.set_bool("ConfirmDelete", confirm);
                pane.delete_selection(ctx, false);
                if confirm {
                    let c = pane.w.edit.confirm.as_ref().unwrap();
                    assert!(!c.permanent);
                    pane.delete_confirmed(ctx, c.serial, true);
                }
                assert!(pane.w.edit.confirm.is_none());
                assert_eq!(pane.w.ops.jobs.len(), 1);
                let deadline = Instant::now() + Duration::from_secs(5);
                while !pane.w.ops.jobs.is_empty() {
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(5));
                    pane.poll_ops(ctx);
                }
                let c = pane.w.edit.confirm.as_ref().unwrap();
                assert!(
                    c.permanent && c.texts[1].contains("Recycle Bin") && !c.texts[2].is_empty()
                );
                assert_eq!(c.target.paths(), std::slice::from_ref(&path));
                assert!(pane.w.ops.toast.text().is_none());
                pane.delete_confirmed(ctx, c.serial, confirm);
                if !confirm {
                    assert!(pane.w.ops.jobs.is_empty());
                    assert_eq!(std::fs::read(&path).unwrap(), b"keep");
                }
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            while fake.0.lock().unwrap().len() < 3 {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(
                *fake.0.lock().unwrap(),
                [
                    (vec![path.clone()], true),
                    (vec![path.clone()], true),
                    (vec![path], false)
                ]
            );
        });
    }

    #[cfg(not(feature = "release"))]
    #[test]
    fn edit_chords_survive_cli_op_separators() {
        let cli = oriel_core::cli::Cli::parse([
            "--test-hook".into(),
            "ops=multi:edit-select:0:-1+multi:edit-chord:ctrl+v+multi:edit-chord:ctrl+c+multi:state"
                .into(),
        ])
        .unwrap();
        let mut ops = cli.test_hook.unwrap().ops;
        for expected in [
            "multi:edit-select:0:-1",
            "multi:edit-chord:ctrl+v",
            "multi:edit-chord:ctrl+c",
            "multi:state",
        ] {
            assert_eq!(take_test_op(&mut ops).as_deref(), Some(expected));
        }
        assert_eq!(take_test_op(&mut ops), None);
    }

    #[cfg(not(feature = "release"))]
    #[test]
    fn shortcut_hook_keeps_modifiers_and_ops_separate() {
        let cli = oriel_core::cli::Cli::parse([
            "--test-hook".into(),
            "ops=focus:address+key:Ctrl+Shift+=+key:Shift+/+key:F1+key:Ctrl+;+edit:state+help:state+bindings:state".into(),
        ]).unwrap();
        let mut ops = cli.test_hook.unwrap().ops;
        for expected in [
            "focus:address",
            "key:Ctrl+Shift+=",
            "key:Shift+/",
            "key:F1",
            "key:Ctrl+;",
            "edit:state",
            "help:state",
            "bindings:state",
        ] {
            assert_eq!(take_test_op(&mut ops).as_deref(), Some(expected));
        }
        assert!(ops.is_empty());
    }

    #[test]
    fn settings_keyboard_hook_preserves_shift_tab_and_alt_down() {
        let mut ops = vec![
            "settings:key:Shift".into(),
            "Tab".into(),
            "settings:key:Alt".into(),
            "Down".into(),
            "settings:ui-state".into(),
        ];
        assert_eq!(
            take_test_op(&mut ops).as_deref(),
            Some("settings:key:Shift+Tab")
        );
        assert_eq!(
            take_test_op(&mut ops).as_deref(),
            Some("settings:key:Alt+Down")
        );
        assert_eq!(take_test_op(&mut ops).as_deref(), Some("settings:ui-state"));
    }

    fn outcome(success: bool, cancelled: bool, errors: usize) -> Outcome {
        Outcome {
            success,
            affected_paths: vec![],
            errors: (0..errors)
                .map(|_| OpError::new(5, "x", "denied"))
                .collect(),
            error_summary: None,
            cancelled,
            record: None,
            undo_remaining: None,
            log: LogEntry {
                timestamp: oriel_ops::action_log::Timestamp::now(),
                operation: "Copy".into(),
                sources: vec![],
                destination: None,
                success,
                error: None,
                description: String::new(),
                item_count: 0,
            },
        }
    }
    #[test]
    fn archive_password_close_abandons_remaining_jobs() {
        let mut ops = Ops::new(Arc::default(), &oriel_core::settings::Settings::default());
        let batch = |owner: Option<u32>| {
            let mut batch = ExtractBatch {
                owner: owner.map(crate::workspace::PaneId),
                ..Default::default()
            };
            for name in ["a.zip", "b.zip"] {
                batch.jobs.push_back(JobSpec::Extract {
                    source: name.into(),
                    parent: None,
                    code_page: 0,
                });
            }
            batch.passwords.push(Default::default());
            batch
        };
        for (job, owner) in [(1, Some(7)), (2, None)] {
            ops.jobs.insert(
                job,
                Info {
                    purpose: Purpose::Run,
                    verify_after_copy: false,
                    description: String::new(),
                    folders: vec![],
                    native_extract: false,
                    remote: false,
                    extract: Some(batch(owner)),
                    _transfer: None,
                },
            );
            ops.locked.push_back(batch(owner));
        }
        ops.cancel_extract_queue();
        let stopped = ops.jobs[&1].extract.as_ref().unwrap();
        assert!(stopped.abandoned);
        assert_eq!(stopped.jobs.len(), 1);
        assert!(stopped.passwords.is_empty());
        let plain = ops.jobs[&2].extract.as_ref().unwrap();
        assert!(!plain.abandoned);
        assert_eq!(plain.jobs.len(), 2);
        assert_eq!(ops.locked.len(), 1);
        assert!(ops.locked[0].owner.is_none());
    }
    #[test]
    fn archive_password_routing_preserves_destination_and_queue() {
        let mut batch = ExtractBatch::default();
        for name in ["first.zip", "second.rar"] {
            batch.jobs.push_back(JobSpec::Extract {
                source: name.into(),
                parent: Some("output".into()),
                code_page: 936,
            });
        }
        let mut o = outcome(false, false, 1);
        assert!(!batch.needs_page(&o));
        o.errors[0].kind = oriel_ops::jobs::ErrorKind::ArchivePasswordRequired;
        assert!(batch.needs_page(&o));
        assert_eq!(batch.jobs.len(), 2);
        assert_eq!(
            batch.jobs[0].destination().as_deref(),
            Some(Path::new("output"))
        );
        assert!(batch.owner.is_none());
        o.cancelled = true;
        assert!(!batch.needs_page(&o));
        assert!(!batch.needs_page(&outcome(true, false, 0)));
    }
    #[test]
    fn imp007_refusal_does_not_hide_other_failures() {
        let mut o = outcome(false, false, 0);
        o.errors
            .push(OpError::new(oriel_ops::jobs::NOT_RECYCLABLE, "keep", ""));
        assert_eq!(classify(&o), Finish::AwaitConfirmation);
        o.success = true;
        assert_eq!(classify(&o), Finish::Done);
        o.errors.push(OpError::new(5, "x", "denied"));
        assert_eq!(classify(&o), Finish::Partial);
        o.success = false;
        assert_eq!(classify(&o), Finish::Failed);
    }
    #[test]
    fn finished_jobs_map_to_neutral_partial_failed_and_done() {
        assert_eq!(classify(&outcome(false, true, 0)), Finish::Cancelled);
        assert_eq!(
            classify(&outcome(true, true, 0)),
            Finish::Cancelled,
            "a cancel is never red"
        );
        assert_eq!(classify(&outcome(true, false, 2)), Finish::Partial);
        assert_eq!(classify(&outcome(false, false, 1)), Finish::Failed);
        assert_eq!(classify(&outcome(true, false, 0)), Finish::Done);
    }
    #[test]
    fn descriptions_and_refresh_folders_per_spec() {
        let copy = JobSpec::Copy {
            sources: vec![PathBuf::from(r"D:\s\a.txt"), PathBuf::from(r"D:\s\b.txt")],
            dest: PathBuf::from(r"D:\d"),
        };
        assert_eq!(describe(&copy, &ZH), "复制 2 个项目");
        assert_eq!(folders_of(&copy), vec![PathBuf::from(r"D:\d")]);
        let moved = JobSpec::Move {
            sources: vec![PathBuf::from(r"D:\s\a.txt")],
            dest: PathBuf::from(r"D:\d"),
        };
        assert_eq!(describe(&moved, &ZH), "移动 a.txt");
        assert_eq!(
            folders_of(&moved),
            vec![PathBuf::from(r"D:\d"), PathBuf::from(r"D:\s")]
        );
        let undo = JobSpec::Undo(Box::new(oriel_ops::jobs::Record {
            spec: Box::new(moved),
            changes: vec![],
            answers: vec![],
        }));
        assert_eq!(
            describe(&undo, &ZH),
            "移动 a.txt",
            "undo texts wrap the original"
        );
        assert_eq!(
            folders_of(&undo),
            vec![PathBuf::from(r"D:\d"), PathBuf::from(r"D:\s")]
        );
        let delete = JobSpec::Delete {
            paths: vec![PathBuf::from(r"D:\s\a.txt")],
            recycle: false,
        };
        assert_eq!(describe(&delete, &ZH), "永久删除 a.txt");
        assert!(same_path(Path::new(r"D:\S\"), Path::new(r"d:\s")));
    }
    #[test]
    fn unverified_redo_with_retained_moves_keeps_partial_success() {
        let from = PathBuf::from(r"D:\s\a");
        let dest = PathBuf::from(r"E:\d");
        let retained = oriel_ops::jobs::Record {
            spec: Box::new(JobSpec::Move {
                sources: vec![from.clone(), PathBuf::from(r"D:\s\b")],
                dest: dest.clone(),
            }),
            changes: vec![oriel_ops::jobs::Change::Moved {
                from,
                to: dest.join("a"),
            }],
            answers: vec![],
        };
        let mut original = retained.clone();
        original.changes.push(oriel_ops::jobs::Change::Moved {
            from: PathBuf::from(r"D:\s\b"),
            to: dest.join("b"),
        });
        let op = Op::from_record(original).unwrap();
        let mut history = History::default();
        history.push(op.clone());
        history.finish_undo(&op, None);
        let mut partial = outcome(true, false, 0);
        let mut changed = OpError::new(1, r"D:\s\b", "modified");
        changed.kind = oriel_ops::jobs::ErrorKind::Modified;
        partial.errors.push(changed);
        partial
            .errors
            .push(OpError::new(5, r"D:\s\a", "restore failed"));
        partial.record = Some(retained.clone());
        assert!(finish_redo_history(&mut history, &op, &partial, false));
        assert_eq!(history.peek_undo(), Some(&Op::Move(retained)));
        assert!(history.peek_redo().is_none());
    }

    #[test]
    fn verifying_panel_status_and_redo_undo_record() {
        assert_eq!(
            panel_speed(Status::Running, true, 1_048_576.0),
            current(Key::Op_Verifying)
        );
        assert_ne!(
            panel_speed(Status::Running, false, 1_048_576.0),
            current(Key::Op_Verifying)
        );
        assert_eq!(panel_speed(Status::Paused, true, 1_048_576.0), "");

        let record = oriel_ops::jobs::Record {
            spec: Box::new(JobSpec::Copy {
                sources: vec![PathBuf::from(r"D:\s\a.txt")],
                dest: PathBuf::from(r"D:\d"),
            }),
            changes: vec![oriel_ops::jobs::Change::Created {
                path: PathBuf::from(r"D:\d\a.txt"),
                stamp: oriel_ops::jobs::Stamp {
                    size: 4,
                    modified: std::time::SystemTime::UNIX_EPOCH,
                    is_dir: false,
                },
                empty_only: false,
            }],
            answers: vec![],
        };
        let op = Op::from_record(record.clone()).unwrap();

        let mut history = History::default();
        history.push(op.clone());
        history.finish_undo(&op, None);
        assert_eq!(history.peek_redo(), Some(&op));

        let mut denied = outcome(false, false, 1);
        denied.record = Some(record.clone());
        assert!(!finish_redo_history(&mut history, &op, &denied, true));
        assert!(history.is_empty());
        assert_eq!(history.peek_redo(), Some(&op));

        let mut mismatch = outcome(false, false, 0);
        let mut err = OpError::new(23, r"D:\d\a.txt", "mismatch");
        err.kind = oriel_ops::jobs::ErrorKind::ContentMismatch;
        mismatch.errors.push(err);
        mismatch.record = Some(record);
        assert!(!finish_redo_history(&mut history, &op, &mismatch, true));
        assert_eq!(history.peek_undo(), Some(&op));
        assert!(history.peek_redo().is_none());
    }
}

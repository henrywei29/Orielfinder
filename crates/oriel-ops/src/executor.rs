//! Worker-only execution. No retries and no implicit overwrite.
pub(crate) mod archive;
mod verify;
use crate::{
    action_log::{LogEntry, Timestamp},
    jobs::*,
    naming::{unique_name, NameStyle},
    native,
    planner::{Answer, Plan},
    progress::{Progress, ProgressMeter, Sample},
};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
#[allow(clippy::too_many_arguments)] // Explicit worker dependencies; no global job/backend state.
pub fn execute(
    p: Plan,
    answers: &[Answer],
    options: &Options,
    texts: &Texts,
    shell: &dyn ShellOps,
    control: &Control,
    progress: &mut (dyn FnMut(Progress) + Send),
) -> Outcome {
    if crate::remote::applies(&p.spec) {
        return crate::remote::execute(p, answers, texts, shell, control, progress);
    }
    let spec = p.spec.clone();
    let mut undo_remaining = match &spec {
        JobSpec::Undo(r) => Some(*r.clone()),
        _ => None,
    };
    let mut work = Work {
        spec: spec.clone(),
        options,
        texts,
        shell,
        control,
        progress,
        meter: ProgressMeter::new(p.total_bytes, p.total_files),
        start: Instant::now(),
        paused_at_start: control.paused_time(),
        bytes: 0,
        verifying: false,
        verification_started: false,
        unverified: 0,
        index: 0,
        current: PathBuf::new(),
        affected: vec![],
        changes: vec![],
        // Delete's backend returns missing/failed rows for every input; carrying
        // metadata failures too would count the same path twice.
        errors: if matches!(spec, JobSpec::Delete { .. }) {
            vec![]
        } else {
            p.errors.clone()
        },
    };
    if control.checkpoint() {
        match &spec {
            JobSpec::Rename { source, new_name } => match crate::rename::rename(source, new_name) {
                Ok(crate::rename::RenameOutcome::Renamed(r)) => {
                    work.affected
                        .extend([r.old_path.clone(), r.new_path.clone()]);
                    work.changes.push(Change::Rename(r));
                }
                Ok(crate::rename::RenameOutcome::Unchanged) => {}
                Err(e) => work.errors.push(OpError::new(
                    e.code().unwrap_or(1),
                    source,
                    format!("{e:?}"),
                )),
            },
            JobSpec::Undo(r) => {
                undo_remaining = work.undo(r);
            }
            JobSpec::Compress { sources } => work.compress(sources, &p),
            JobSpec::Extract {
                source,
                parent,
                code_page,
            } => work.extract(source, parent.as_deref(), *code_page),
            JobSpec::BatchRename { items } => work.batch_rename(items),
            JobSpec::Redo(r) => {
                let mut original = p;
                original.spec = *r.spec.clone();
                let mut out = execute(
                    original,
                    answers,
                    options,
                    texts,
                    shell,
                    control,
                    work.progress,
                );
                out.log.operation = "Redo".into();
                return out;
            }
            JobSpec::Delete { paths, recycle } => {
                if *recycle {
                    let results = shell.recycle_only(paths, work.progress, &|| control.cancelled());
                    work.deleted(paths, results, false);
                } else {
                    work.delete(paths, false, false);
                }
            }
            JobSpec::NewFolder { parent, base_name } => {
                let r = (|| {
                    let name = crate::name::validate(base_name)
                        .map_err(|e| OpError::new(123, parent, format!("{e:?}")))?;
                    let path = parent.join(unique_name(
                        name.as_ref(),
                        true,
                        NameStyle::NewFolder,
                        |n| parent.join(n).exists(),
                    ));
                    fs::create_dir(&path).map_err(|e| OpError::io(e, &path))?;
                    work.created(&path, true)?;
                    Ok(())
                })();
                if let Err(e) = r {
                    work.errors.push(e);
                }
            }
            JobSpec::NewFile {
                parent,
                template,
                display_name,
                ext,
            } => {
                if let Err(e) = work.new_file(parent, template, display_name, ext) {
                    work.errors.push(e);
                }
            }
            JobSpec::PasteVirtual { dest } => {
                match shell.paste_virtual(dest, work.progress, &|| control.cancelled()) {
                    Ok((created, failed)) => {
                        for path in created {
                            if let Err(e) = work.created(&path, false) {
                                work.errors.push(e);
                            }
                        }
                        work.errors.extend(failed);
                    }
                    Err(e) => work.errors.push(e),
                }
            }
            JobSpec::Shortcut { .. } => {
                for item in &p.items {
                    if !control.checkpoint() {
                        break;
                    }
                    let result = shell
                        .create_shortcut(
                            &item.source,
                            &item.target,
                            item.source.parent().unwrap_or(Path::new("")),
                        )
                        .and_then(|_| work.created(&item.target, false));
                    if let Err(e) = result {
                        work.errors.push(e);
                    }
                }
            }
            _ => work.transfer(&p, answers),
        }
    }
    work.emit(
        (!control.cancelled() && work.unverified == 0).then_some(100.0),
        true,
    );
    let cancelled = control.cancelled();
    if cancelled && matches!(spec, JobSpec::Compress { .. } | JobSpec::Extract { .. }) {
        for change in std::mem::take(&mut work.changes) {
            match change {
                Change::Extracted { root, entries } => work.cleanup(&root, &entries),
                Change::Created { path, stamp, .. } => {
                    if let Err(e) = archive::remove_created(&path, Some(&stamp)) {
                        work.errors.push(OpError::io(e, &path))
                    }
                }
                _ => (),
            }
        }
        work.affected.clear();
    }
    let success = work.succeeded(cancelled);
    let partial_failure = if matches!(spec, JobSpec::Compress { .. } | JobSpec::Extract { .. })
        && !work.errors.is_empty()
    {
        format!("{} ({})", texts.partial_failure, work.errors.len())
    } else {
        texts.partial_failure.clone()
    };
    let error_summary = summarize(&work.errors, success, &partial_failure);
    let created_count = work
        .changes
        .iter()
        .filter(|c| matches!(c, Change::Created { .. }))
        .count();
    let item_count = match &spec {
        JobSpec::Rename { .. } => usize::from(!work.affected.is_empty()),
        JobSpec::BatchRename { .. } => work.affected.len() / 2,
        JobSpec::Copy { sources, .. }
        | JobSpec::Move { sources, .. }
        | JobSpec::Duplicate { paths: sources, .. } => sources
            .len()
            .min(work.completed_transfers(success, created_count)),
        JobSpec::Extract { .. } => work
            .changes
            .iter()
            .map(|c| match c {
                Change::Extracted { entries, .. } => entries.len().saturating_sub(1),
                _ => 0,
            })
            .sum(),
        JobSpec::NewFolder { .. } | JobSpec::NewFile { .. } | JobSpec::Shortcut { .. } => {
            created_count
        }
        _ => work.affected.len(),
    };
    let record = if matches!(spec, JobSpec::Undo(_)) {
        None
    } else {
        (!work.changes.is_empty()).then(|| Record {
            // Redo must not re-submit items retained by the user.
            spec: Box::new(
                if matches!(spec, JobSpec::Delete { recycle: true, .. })
                    && work.errors.iter().any(|e| e.code == NOT_RECYCLABLE)
                {
                    JobSpec::Delete {
                        paths: work.affected.clone(),
                        recycle: true,
                    }
                } else {
                    spec.clone()
                },
            ),
            changes: work.changes,
            answers: answers.to_vec(),
        })
    };
    let log = LogEntry {
        timestamp: Timestamp::now(),
        operation: spec.operation().into(),
        sources: spec
            .sources()
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        destination: spec.destination().map(|p| p.to_string_lossy().into_owned()),
        success,
        error: error_summary.clone(),
        description: if matches!(spec, JobSpec::Compress { .. }) && !work.affected.is_empty() {
            format!(
                "{} {}",
                texts.description,
                work.affected[0]
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
            )
        } else {
            texts.description.clone()
        },
        item_count: item_count.min(u32::MAX as usize) as u32,
    };
    Outcome {
        success,
        affected_paths: work.affected,
        errors: work.errors,
        error_summary,
        cancelled,
        record,
        undo_remaining,
        log,
    }
}
struct Work<'a> {
    spec: JobSpec,
    options: &'a Options,
    texts: &'a Texts,
    shell: &'a dyn ShellOps,
    control: &'a Control,
    progress: &'a mut (dyn FnMut(Progress) + Send),
    meter: ProgressMeter,
    start: Instant,
    paused_at_start: Duration,
    bytes: u64,
    verifying: bool,
    verification_started: bool,
    unverified: usize,
    index: usize,
    current: PathBuf,
    affected: Vec<PathBuf>,
    changes: Vec<Change>,
    errors: Vec<OpError>,
}
impl Work<'_> {
    fn succeeded(&self, cancelled: bool) -> bool {
        if self.unverified == 0 {
            return !self.affected.is_empty() || (!cancelled && self.errors.is_empty());
        }
        // Failed verification leaves undoable copies. Only real moves or
        // successfully copied files count as partial success.
        if matches!(self.spec, JobSpec::Move { .. }) {
            return self.changes.iter().any(|change| {
                matches!(
                    change,
                    Change::Moved { .. } | Change::RemovedDirectory { .. }
                )
            });
        }
        self.changes
            .iter()
            .filter(|change| matches!(change, Change::Created { stamp, .. } if !stamp.is_dir))
            .count()
            > self.unverified
    }

    fn completed_transfers(&self, success: bool, created_count: usize) -> usize {
        if !success {
            return 0;
        }
        if !matches!(self.spec, JobSpec::Move { .. }) {
            return created_count.saturating_sub(self.unverified);
        }
        self.changes
            .iter()
            .filter(|change| {
                matches!(
                    change,
                    Change::Moved { .. }
                        | Change::RemovedDirectory { .. }
                        | Change::Created {
                            empty_only: true,
                            ..
                        }
                )
            })
            .count()
    }

    fn emit(&mut self, explicit: Option<f64>, final_event: bool) {
        let first_check = self.verifying && !self.verification_started;
        self.verification_started |= self.verifying;
        if let Some(mut p) = self.meter.update(
            Sample {
                now: self.start.elapsed(),
                paused: self
                    .control
                    .paused_time()
                    .saturating_sub(self.paused_at_start),
                bytes: self.bytes,
                current_file: self.current.clone(),
                index: self.index,
                explicit_percent: explicit,
            },
            final_event || first_check,
        ) {
            p.verifying = self.verifying;
            if self.options.verify_after_copy && explicit.is_none() {
                p.percent = p.percent.min(99.0);
            }
            if first_check {
                p.remaining = None;
            }
            (self.progress)(p);
        }
    }
    fn created(&mut self, path: &Path, empty_only: bool) -> Result<(), OpError> {
        self.changes.push(Change::Created {
            path: path.into(),
            stamp: Stamp::read(path)?,
            empty_only,
        });
        self.affected.push(path.into());
        Ok(())
    }
    fn delete(&mut self, paths: &[PathBuf], recycle: bool, replaced: bool) -> Vec<bool> {
        let results = self
            .shell
            .delete(paths, recycle, self.progress, &|| self.control.cancelled());
        self.deleted(paths, results, replaced)
    }
    fn deleted(
        &mut self,
        paths: &[PathBuf],
        results: Vec<DeleteResult>,
        replaced: bool,
    ) -> Vec<bool> {
        paths
            .iter()
            .enumerate()
            .map(|(i, path)| match results.get(i) {
                Some(DeleteResult::Deleted { bin_id }) if !path.exists() => {
                    self.affected.push(path.clone());
                    if let Some(id) = bin_id {
                        self.changes.push(if replaced {
                            Change::Replaced {
                                path: path.clone(),
                                id: id.clone(),
                            }
                        } else {
                            Change::Recycled {
                                path: path.clone(),
                                id: id.clone(),
                            }
                        });
                    }
                    true
                }
                Some(DeleteResult::NotRecyclable) => {
                    // Check on the worker, never on the UI thread (may be UNC).
                    if path.exists() {
                        self.errors.push(OpError::new(NOT_RECYCLABLE, path, ""));
                    }
                    false
                }
                Some(DeleteResult::Missing) => {
                    self.errors.push(OpError::new(2, path, "missing"));
                    false
                }
                Some(DeleteResult::Failed { code, message }) => {
                    self.errors.push(OpError::new(*code, path, message));
                    false
                }
                _ => {
                    self.errors
                        .push(OpError::new(1, path, "delete not verified"));
                    false
                }
            })
            .collect()
    }
    fn new_file(
        &mut self,
        parent: &Path,
        template: &NewFileTemplate,
        display: &str,
        ext: &str,
    ) -> Result<(), OpError> {
        let name = crate::name::validate(&format!("{display}{ext}"))
            .map_err(|e| OpError::new(123, parent, format!("{e:?}")))?;
        let path = parent.join(unique_name(
            name.as_ref(),
            false,
            NameStyle::ShellNew,
            |n| parent.join(n).exists(),
        ));
        match template {
            NewFileTemplate::Command(cmd) => {
                run_command(cmd, &path)?;
            }
            NewFileTemplate::Copy(source) if source.exists() => {
                native::copy(source, &path, self.control, &mut |_| {})?
            }
            _ => {
                let mut file = fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&path)
                    .map_err(|e| OpError::io(e, &path))?;
                if let NewFileTemplate::Data(data) = template {
                    if let Err(e) = file.write_all(data) {
                        drop(file);
                        let _ = native::remove_owned(&path);
                        return Err(OpError::io(e, &path));
                    }
                }
            }
        }
        self.created(&path, false)
    }
    fn copy_one(
        &mut self,
        item: &crate::planner::Item,
        target: &Path,
        verify: bool,
        moving: bool,
        buffers: &mut verify::Buffers,
        made: &mut Vec<(PathBuf, bool)>,
    ) -> Result<Option<Stamp>, OpError> {
        self.index += 1;
        let before = self.bytes;
        self.emit(None, false);
        let source = &item.source;
        let stamp = if verify {
            verify::prepare(source, target)?
        } else {
            None
        };
        let checking = stamp.is_some();
        let move_stamp = if moving {
            Some(match &stamp {
                Some(s) => s.clone(),
                None => Stamp::read(source)?,
            })
        } else {
            None
        };
        let size = item.stamp.size;
        let control = self.control;
        let flushed = native::copy_file(
            source,
            target,
            control,
            &mut |bytes| {
                let done = if checking { bytes.min(size) / 2 } else { bytes };
                self.bytes = before.saturating_add(done);
                self.emit(None, false);
            },
            checking,
        )
        .inspect_err(|_| self.bytes = before)?;
        if let Some(stamp) = stamp {
            // Account for both passes without doubling the displayed file size.
            self.verifying = true;
            self.bytes = before.saturating_add(size / 2);
            self.emit(None, false);
            let result = buffers.check(source, target, &stamp, flushed, control, |bytes| {
                self.bytes = before.saturating_add(size / 2 + bytes.min(size) / 2);
                self.emit(None, false);
            });
            self.verifying = false;
            if let Err(error) = result {
                if error.kind == ErrorKind::Cancelled {
                    self.bytes = before;
                    if let Err(remove_err) = native::remove_owned(target) {
                        self.errors.push(remove_err);
                    }
                } else {
                    made.push((target.into(), false));
                    self.unverified += 1;
                }
                return Err(error);
            }
        }
        made.push((target.into(), false));
        self.bytes = before.saturating_add(size);
        Ok(move_stamp)
    }
    fn transfer(&mut self, p: &Plan, answers: &[Answer]) {
        let mut resolved = match p.resolve(answers) {
            Ok(r) => r,
            Err(e) => {
                self.errors.push(e);
                return;
            }
        };
        let replacements: Vec<_> = resolved
            .iter()
            .filter(|r| !r.skip && r.replace)
            .map(|r| r.target.clone())
            .collect();
        if !self.control.checkpoint() {
            return;
        }
        if !replacements.is_empty() {
            let results = self.delete(&replacements, true, true);
            for (path, ok) in replacements.iter().zip(results) {
                if !ok {
                    for r in &mut resolved {
                        if r.target.starts_with(path) {
                            r.skip = true;
                        }
                    }
                }
            }
        }
        let moving = matches!(self.spec, JobSpec::Move { .. });
        let mut buffers = verify::Buffers::default();
        let archive_sources = match &self.spec {
            JobSpec::Copy { sources, .. }
                if self.options.verify_after_copy
                    && oriel_fs::archive::staging::contains_archive(sources) =>
            {
                Some(
                    sources
                        .iter()
                        .filter(|p| oriel_core::location::archive_location(p).is_none())
                        .cloned()
                        .collect::<HashSet<_>>(),
                )
            }
            _ => None,
        };
        for (root_index, root) in p
            .items
            .iter()
            .enumerate()
            .filter(|(_, i)| i.parent.is_none())
        {
            if !self.control.checkpoint() {
                break;
            }
            if resolved[root_index].skip {
                continue;
            }
            let target = &resolved[root_index].target;
            let same = if moving && !self.options.force_cross_volume {
                match native::same_volume(&root.source, target.parent().unwrap_or(Path::new(""))) {
                    Ok(v) => v,
                    Err(e) => {
                        self.errors.push(e);
                        continue;
                    }
                }
            } else {
                false
            };
            if moving && same && !target.exists() {
                match native::move_item(&root.source, target) {
                    Ok(()) => {
                        self.changes.push(Change::Moved {
                            from: root.source.clone(),
                            to: target.clone(),
                        });
                        self.affected.extend([root.source.clone(), target.clone()]);
                        let children = p
                            .items
                            .iter()
                            .filter(|i| i.root == root_index && !i.stamp.is_dir);
                        self.bytes += children.clone().map(|i| i.stamp.size).sum::<u64>();
                        self.index += children.count();
                        self.current = root.source.clone();
                        self.emit(None, false);
                    }
                    Err(e) => self.errors.push(e),
                }
                continue;
            }
            if moving && same {
                self.move_merge(p, &resolved, root_index);
                continue;
            }
            let target_existed = target.exists();
            // Archive entries were materialized to temporary local paths by the planner.
            let verify_root = self.options.verify_after_copy
                && archive_sources
                    .as_ref()
                    .is_none_or(|sources| sources.contains(&root.source));
            let mut keep_copies = false;
            let mut made: Vec<(PathBuf, bool)> = vec![];
            let mut copied = vec![];
            // Cross-volume move: each source file's stamp read through a handle right
            // before it is copied; the source is removed only if it still matches.
            let mut copied_stamps = std::collections::HashMap::new();
            let mut retained = vec![];
            let mut failed = false;
            // A copy skips what fails (Explorer "skip") and keeps the rest; a move
            // stops at the first failure so no source is ever removed for it.
            let mut blocked: Vec<&Path> = vec![];
            for (index, item) in p
                .items
                .iter()
                .enumerate()
                .filter(|(_, i)| i.root == root_index)
            {
                let r = &resolved[index];
                if r.skip || blocked.iter().any(|b| item.source.starts_with(b)) {
                    continue;
                }
                if !self.control.checkpoint() {
                    failed = true;
                    break;
                }
                self.current = item.source.clone();
                let result = if item.stamp.is_dir {
                    if r.target.exists() {
                        if r.target.is_dir() {
                            Ok(())
                        } else {
                            Err(OpError::new(183, &r.target, "exists"))
                        }
                    } else {
                        native::create_dir_like(&item.source, &r.target)
                            .map(|_| made.push((r.target.clone(), true)))
                    }
                } else {
                    let prior_failures = self.unverified;
                    let result = self.copy_one(
                        item,
                        &r.target,
                        verify_root,
                        moving,
                        &mut buffers,
                        &mut made,
                    );
                    keep_copies |= self.unverified != prior_failures;
                    result.map(|stamp| {
                        if let Some(stamp) = stamp {
                            copied_stamps.insert(item.source.clone(), stamp);
                        }
                        copied.push((item.source.clone(), r.target.clone()));
                    })
                };
                if let Err(e) = result {
                    self.errors.push(e);
                    if moving {
                        failed = true;
                        break;
                    }
                    if item.stamp.is_dir {
                        blocked.push(&item.source);
                    }
                }
            }
            if self.control.cancelled() {
                failed = true;
            }
            if moving && !failed {
                // Copy every selected file before any source removal. On removal
                // failure restore any removed source files from the completed copy.
                let mut removed = vec![];
                for (src, dst) in &copied {
                    if !self.control.checkpoint() {
                        failed = true;
                        break;
                    }
                    if Stamp::read(src).ok().as_ref() != copied_stamps.get(src) {
                        if verify_root {
                            self.errors.push(verify::changed(src));
                            keep_copies = true;
                            self.unverified += 1;
                            failed = true;
                            break;
                        }
                        let mut e = OpError::new(1, src, &self.texts.modified);
                        e.kind = ErrorKind::Modified;
                        self.errors.push(e);
                        failed = true;
                        break;
                    }
                    match native::remove_source(src, false) {
                        Ok(()) => removed.push((src.clone(), dst.clone())),
                        Err(e) => {
                            self.errors.push(OpError::io(e, src));
                            failed = true;
                            break;
                        }
                    }
                }
                failed |= self.control.cancelled();
                if failed {
                    for (src, dst) in removed {
                        if let Err(e) = native::copy(&dst, &src, &Control::default(), &mut |_| {}) {
                            self.errors.push(e);
                            // This destination may now be the last complete copy.
                            // Keep it and its containing directories for recovery.
                            retained.push((src, dst));
                        }
                    }
                } else {
                    let mut removed_dirs = vec![];
                    for (_, item) in p.items.iter().enumerate().rev().filter(|(index, i)| {
                        i.root == root_index && i.stamp.is_dir && !resolved[*index].skip
                    }) {
                        match native::remove_source(&item.source, true) {
                            Ok(()) => removed_dirs.push(item.source.clone()),
                            Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => {}
                            Err(e) => self.errors.push(OpError::io(e, &item.source)),
                        }
                    }
                    // Per-file records allow undo of a merge without moving the
                    // destination's pre-existing children back into the source.
                    if !root.source.exists() && !target_existed {
                        self.changes.push(Change::Moved {
                            from: root.source.clone(),
                            to: target.clone(),
                        });
                    } else {
                        self.changes.extend(
                            removed_dirs
                                .into_iter()
                                .map(|path| Change::RemovedDirectory { path }),
                        );
                        // Only newly made directories belong to the move. Put
                        // them before file moves so undo moves leaves back first.
                        for (path, is_dir) in &made {
                            if *is_dir {
                                if let Err(e) = self.created(path, true) {
                                    self.errors.push(e);
                                }
                            }
                        }
                        for (from, to) in &copied {
                            self.changes.push(Change::Moved {
                                from: from.clone(),
                                to: to.clone(),
                            });
                        }
                    }
                    self.affected.extend([root.source.clone(), target.clone()]);
                }
            }
            // A verification failure leaves both sides intact. Register the
            // new files as copies, never as moves over the retained originals.
            if failed && !keep_copies {
                for (path, _) in made.iter().rev() {
                    if retained.iter().any(|(_, dst)| dst.starts_with(path)) {
                        continue;
                    }
                    if let Err(e) = native::remove_owned(path) {
                        self.errors.push(e);
                    }
                }
                for (path, is_dir) in &made {
                    if *is_dir && retained.iter().any(|(_, dst)| dst.starts_with(path)) {
                        if let Err(e) = self.created(path, true) {
                            self.errors.push(e);
                        }
                    }
                }
            } else if !moving || keep_copies {
                for (path, is_dir) in made {
                    if retained.iter().any(|(_, dst)| *dst == path) {
                        continue;
                    }
                    if let Err(e) = self.created(&path, false) {
                        self.errors.push(e);
                    }
                    if is_dir {
                        self.current = path;
                    }
                }
            }
            for (from, to) in retained {
                self.affected.extend([from.clone(), to.clone()]);
                self.changes.push(Change::Moved { from, to });
            }
            self.emit(None, false);
        }
    }
    fn move_merge(&mut self, p: &Plan, resolved: &[crate::planner::ResolvedItem], root: usize) {
        let mut dirs = vec![];
        let mut moves = vec![];
        let mut blocked = vec![];
        for (i, item) in p
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.root == root)
        {
            let r = &resolved[i];
            if r.skip
                || blocked
                    .iter()
                    .any(|path: &PathBuf| item.source.starts_with(path))
            {
                continue;
            }
            if !self.control.checkpoint() {
                break;
            }
            self.current = item.source.clone();
            if item.stamp.is_dir {
                if !r.target.exists() {
                    match native::create_dir_like(&item.source, &r.target) {
                        Ok(()) => dirs.push(r.target.clone()),
                        Err(e) => {
                            self.errors.push(e);
                            blocked.push(item.source.clone());
                        }
                    }
                }
            } else {
                self.index += 1;
                match native::move_item(&item.source, &r.target) {
                    Ok(()) => {
                        self.bytes = self.bytes.saturating_add(item.stamp.size);
                        self.affected
                            .extend([item.source.clone(), r.target.clone()]);
                        moves.push(Change::Moved {
                            from: item.source.clone(),
                            to: r.target.clone(),
                        });
                    }
                    Err(e) => self.errors.push(e),
                }
                self.emit(None, false);
            }
        }
        for (_, item) in p.items.iter().enumerate().rev().filter(|(index, item)| {
            item.root == root && item.stamp.is_dir && !resolved[*index].skip
        }) {
            if !self.control.cancelled()
                && !blocked.iter().any(|path| item.source.starts_with(path))
                && fs::read_dir(&item.source).is_ok_and(|mut d| d.next().is_none())
            {
                match native::remove_source(&item.source, true) {
                    Ok(()) => self.changes.push(Change::RemovedDirectory {
                        path: item.source.clone(),
                    }),
                    Err(e) => self.errors.push(OpError::io(e, &item.source)),
                }
            }
        }
        for path in dirs {
            if let Err(e) = self.created(&path, true) {
                self.errors.push(e);
            }
        }
        self.changes.extend(moves);
    }
    /// Batch rename (M4.4): names validated again here; two-phase run with i / n
    /// progress; the record holds exactly the items that ended renamed.
    fn batch_rename(&mut self, items: &[BatchItem]) {
        let mut pairs = vec![];
        for item in items {
            match crate::name::validate(&item.new_name) {
                Ok(name) => match item.source.parent() {
                    Some(parent) => pairs.push((item.source.clone(), parent.join(name))),
                    None => self
                        .errors
                        .push(OpError::new(87, &item.source, "missing parent")),
                },
                Err(e) => self.errors.push(OpError::new(
                    123,
                    &item.source,
                    format!("{:?}", crate::rename::RenameError::Invalid(e)),
                )),
            }
        }
        let control = self.control;
        let start = self.start;
        let paused_at_start = self.paused_at_start;
        let mut last = PathBuf::new();
        let result = {
            let progress = &mut *self.progress;
            let meter = &mut self.meter;
            crate::batch_rename::run(
                &pairs,
                false,
                &|| !control.checkpoint(),
                &mut |done, total, current| {
                    last = current.to_owned();
                    if let Some(p) = meter.update(
                        Sample {
                            now: start.elapsed(),
                            paused: control.paused_time().saturating_sub(paused_at_start),
                            bytes: 0,
                            current_file: current.to_owned(),
                            index: done / 2 + 1,
                            explicit_percent: Some(done as f64 * 100.0 / total.max(1) as f64),
                        },
                        false,
                    ) {
                        progress(p);
                    }
                },
            )
        };
        self.index = pairs.len();
        self.current = last;
        for r in &result.done {
            self.affected
                .extend([r.old_path.clone(), r.new_path.clone()]);
        }
        self.errors.extend(result.errors);
        if !result.done.is_empty() {
            self.changes.push(Change::BatchRename(result.done));
        }
    }
    fn undo(&mut self, record: &Record) -> Option<Record> {
        let mut remaining = record.changes.iter().cloned().map(Some).collect::<Vec<_>>();
        let mut restores = vec![];
        let mut created = vec![];
        for (index, change) in record.changes.iter().enumerate().rev() {
            if !self.control.checkpoint() {
                continue;
            }
            match change {
                Change::Recycled { path, id } | Change::Replaced { path, id } => {
                    restores.push((index, path.clone(), id.clone()))
                }
                Change::Created { path, stamp, .. }
                    if matches!(
                        *record.spec,
                        JobSpec::Extract { .. } | JobSpec::Compress { .. }
                    ) =>
                {
                    match archive::remove_created(path, Some(stamp)) {
                        Ok(()) => {
                            self.affected.push(path.clone());
                            remaining[index] = None;
                        }
                        Err(e) => self.errors.push(OpError::io(e, path)),
                    }
                }
                Change::Created { .. } => created.push(index),
                _ => remaining[index] = self.undo_change(change),
            }
        }
        // Created items leave in one Recycle Bin batch, before replaced originals
        // come back to the same paths.
        if !created.is_empty() && !self.control.cancelled() {
            self.undo_created(record, &created, &mut remaining);
        }
        if !restores.is_empty() && !self.control.cancelled() {
            let ids = restores
                .iter()
                .map(|(_, _, id)| id.clone())
                .collect::<Vec<_>>();
            let results = self.shell.restore(&ids);
            for (index, path, id) in restores {
                match results.iter().find(|r| r.id == id) {
                    Some(RestoreResult { result: Ok(p), .. }) if p.exists() => {
                        self.affected.push(p.clone());
                        remaining[index] = None;
                    }
                    Some(RestoreResult { result: Err(e), .. }) => self.errors.push(e.clone()),
                    _ => self
                        .errors
                        .push(OpError::new(1, path, "restore not verified")),
                }
            }
        }
        let changes = remaining.into_iter().flatten().collect::<Vec<_>>();
        (!changes.is_empty()).then(|| Record {
            spec: record.spec.clone(),
            changes,
            answers: record.answers.clone(),
        })
    }
    /// Undo of created items: files must be unchanged (size + mtime); a created
    /// folder leaves as a whole only when everything inside it is a verified item
    /// of this record (else it stays, reported as not empty, and its verified
    /// files leave one by one). One Recycle Bin call for all of them: never
    /// permanent, never one Shell operation per file.
    fn undo_created(
        &mut self,
        record: &Record,
        indices: &[usize],
        remaining: &mut [Option<Change>],
    ) {
        let mut verified: Vec<(usize, PathBuf, bool)> = vec![];
        for &index in indices {
            let Change::Created {
                path,
                stamp,
                empty_only,
            } = &record.changes[index]
            else {
                continue;
            };
            match Stamp::read(path) {
                Err(e) => self.errors.push(e),
                Ok(current) if current.is_dir => verified.push((index, path.clone(), true)),
                Ok(current) if *empty_only || current != *stamp => {
                    let mut e = OpError::new(1, path, &self.texts.modified);
                    e.kind = ErrorKind::Modified;
                    self.errors.push(e);
                }
                Ok(_) => verified.push((index, path.clone(), false)),
            }
        }
        let known: HashSet<String> = verified
            .iter()
            .map(|(_, p, _)| crate::planner::path_key(p))
            .collect();
        let whole: Vec<&PathBuf> = verified
            .iter()
            .filter(|(_, p, is_dir)| *is_dir && only_known(p, &known))
            .map(|(_, p, _)| p)
            .collect();
        let under_whole = |p: &Path| whole.iter().any(|w| p != w.as_path() && p.starts_with(w));
        let mut roots = vec![];
        for (_, path, is_dir) in &verified {
            if under_whole(path) {
                continue;
            }
            if *is_dir && !whole.contains(&path) {
                self.errors
                    .push(OpError::new(145, path, &self.texts.nonempty));
                continue;
            }
            roots.push(path.clone());
        }
        if roots.is_empty() {
            return;
        }
        let deleted = self.delete(&roots, true, false);
        for (root, ok) in roots.iter().zip(deleted) {
            if !ok {
                continue;
            }
            for (index, path, _) in &verified {
                if path.starts_with(root) {
                    remaining[*index] = None;
                }
            }
        }
    }
    fn undo_change(&mut self, change: &Change) -> Option<Change> {
        let before = self.errors.len();
        match change {
            Change::Extracted { root, entries } => return self.undo_extracted(root, entries),
            Change::RemovedDirectory { path } => match fs::create_dir_all(path) {
                Ok(()) => self.affected.push(path.clone()),
                Err(e) => self.errors.push(OpError::io(e, path)),
            },
            Change::Moved { from, to } => {
                if let Some(parent) = from.parent() {
                    if let Err(e) = fs::create_dir_all(parent) {
                        self.errors.push(OpError::io(e, parent));
                        return Some(change.clone());
                    }
                }
                match Plan::exact_move(to, from, self.options, self.shell, self.control) {
                    Ok(p) => {
                        let out = execute(
                            p,
                            &[],
                            self.options,
                            self.texts,
                            self.shell,
                            self.control,
                            self.progress,
                        );
                        if out.cancelled && !from.exists() {
                            self.errors.push(OpError::new(1235, from, ""));
                        }
                        self.errors.extend(out.errors);
                        self.affected.extend(out.affected_paths);
                    }
                    Err(e) => self.errors.push(e),
                }
            }
            Change::Rename(r) => match r.undo() {
                Ok(r) => self.affected.extend([r.old_path, r.new_path]),
                Err(e) => self.errors.push(OpError::new(
                    e.code().unwrap_or(1),
                    &r.new_path,
                    format!("{e:?}"),
                )),
            },
            Change::BatchRename(rows) => {
                // Reverse two-phase: swaps and chains undo as safely as they ran.
                let back: Vec<(PathBuf, PathBuf)> = rows
                    .iter()
                    .map(|r| (r.new_path.clone(), r.old_path.clone()))
                    .collect();
                let control = self.control;
                let result = crate::batch_rename::run(
                    &back,
                    true,
                    &|| !control.checkpoint(),
                    &mut |_, _, _| {},
                );
                for r in &result.done {
                    self.affected
                        .extend([r.old_path.clone(), r.new_path.clone()]);
                }
                if result.cancelled {
                    if let Some(first) = rows.first() {
                        self.errors
                            .push(OpError::new(1235, &first.new_path, "cancelled"));
                    }
                }
                self.errors.extend(result.errors);
                let pending: Vec<_> = rows
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !result.done_index.contains(i))
                    .map(|(_, r)| r.clone())
                    .collect();
                return (!pending.is_empty()).then_some(Change::BatchRename(pending));
            }
            Change::Created { .. } | Change::Recycled { .. } | Change::Replaced { .. } => {
                return Some(change.clone())
            }
        }
        (self.errors.len() > before).then(|| change.clone())
    }
}
/// True when everything below `dir` (recursively) is one of the `known` paths.
fn only_known(dir: &Path, known: &HashSet<String>) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| {
        entries.into_iter().all(|e| {
            e.is_ok_and(|e| {
                let p = e.path();
                known.contains(&crate::planner::path_key(&p))
                    && (!e.file_type().is_ok_and(|t| t.is_dir()) || only_known(&p, known))
            })
        })
    })
}
pub fn command_line(command: &str, path: &Path) -> String {
    let quoted = format!("\"{}\"", path.display());
    command.replace("\"%1\"", &quoted).replace("%1", &quoted)
}
fn run_command(command: &str, path: &Path) -> Result<(), OpError> {
    if path.exists() {
        return Err(OpError::new(183, path, "exists"));
    }
    let result = std::process::Command::new("cmd.exe")
        .args(["/d", "/s", "/c", &command_line(command, path)])
        .creation_flags(0x08000000)
        .status()
        .map_err(|e| OpError::io(e, path))?;
    if !result.success() || !path.is_file() {
        return Err(OpError::new(
            result.code().unwrap_or(1) as u32,
            path,
            "command did not create file",
        ));
    }
    Ok(())
}

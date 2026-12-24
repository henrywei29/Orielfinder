//! M8.6 worker-only operations. A job borrows the connection's in-memory auth,
//! but owns its transport sessions; browsing never queues behind file payloads.
use crate::{
    action_log::{LogEntry, Timestamp},
    jobs::*,
    naming::{unique_name, NameStyle},
    planner::{Answer, Conflict, Item, Plan, Resolution, ResolvedItem},
    progress::{Progress, ProgressMeter, Sample},
};
use oriel_core::catalogue::{format_current, Key};
use oriel_core::location::VirtualLocation;
use oriel_fs::{
    remote::{RemoteError, Session, Table},
    CancellationToken,
};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Instant, UNIX_EPOCH},
};

pub fn is_remote(path: &Path) -> bool {
    VirtualLocation::from_path(path).is_some_and(|l| l.remote_path().is_some())
}
pub fn applies(spec: &JobSpec) -> bool {
    spec.sources()
        .iter()
        .chain(spec.destination().iter())
        .any(|p| is_remote(p))
}
pub fn parent(path: &Path) -> Option<PathBuf> {
    match VirtualLocation::from_path(path) {
        Some(l) => l.parent().map(Into::into),
        None => path.parent().map(Path::to_owned),
    }
}
pub fn file_name(path: &Path) -> String {
    match VirtualLocation::from_path(path) {
        Some(l) => l.inner().rsplit('/').next().unwrap_or("").into(),
        None => path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    }
}
pub fn child(path: &Path, name: &str) -> Result<PathBuf, OpError> {
    if name.is_empty()
        || name.contains(['/', '\\'])
        || matches!(name, "." | "..")
        || name.chars().any(char::is_control)
    {
        return Err(OpError::new(123, path, "invalid child name"));
    }
    match VirtualLocation::from_path(path) {
        Some(l) => l
            .child_path(name)
            .ok_or_else(|| OpError::new(123, path, "invalid child name")),
        None => {
            crate::name::validate(name)
                .map_err(|_| OpError::new(123, path, "invalid Windows filename"))?;
            Ok(path.join(name))
        }
    }
}
fn key(path: &Path) -> String {
    VirtualLocation::from_path(path)
        .map_or_else(|| crate::planner::path_key(path), |l| l.identity())
}
fn remote_error(error: RemoteError, path: &Path) -> OpError {
    let code = match error {
        RemoteError::Cancelled => 1235,
        RemoteError::AccessDenied => 5,
        RemoteError::NoSuchFile => 2,
        RemoteError::InvalidInput => 87,
        _ => 1,
    };
    OpError::new(code, path, error.text())
}
fn gate(path: &Path) -> Result<(), OpError> {
    oriel_fs::route::write_gate(path)
        .map_err(|_| OpError::new(50, path, "location is read-only or disconnected"))
}
fn stamp(entry: &oriel_fs::Entry) -> Stamp {
    Stamp {
        size: entry.size,
        is_dir: entry.is_dir(),
        modified: UNIX_EPOCH
            + std::time::Duration::from_nanos(
                entry
                    .modified
                    .saturating_sub(116_444_736_000_000_000)
                    .saturating_mul(100),
            ),
    }
}
struct Io {
    table: Arc<Table>,
    cancel: CancellationToken,
    meta: BTreeMap<String, Box<dyn Session>>,
    streams: BTreeMap<(String, bool), Box<dyn Session>>,
}
impl Io {
    fn new(shell: &dyn ShellOps, control: &Control) -> Result<Self, OpError> {
        Ok(Self {
            table: shell
                .remote_connections()
                .ok_or_else(|| OpError::new(50, "", "remote connection unavailable"))?,
            cancel: control.token().clone(),
            meta: BTreeMap::new(),
            streams: BTreeMap::new(),
        })
    }
    fn session(&mut self, location: &VirtualLocation) -> Result<&mut Box<dyn Session>, OpError> {
        let prefix = location.uri_prefix().to_owned();
        if !self.meta.contains_key(&prefix) {
            let path = PathBuf::from(location.identity());
            let connection = self
                .table
                .get(&location.identity())
                .ok_or_else(|| remote_error(RemoteError::ConnectionNotFound, &path))?;
            let session = connection
                .transfer_session(&self.cancel)
                .map_err(|e| remote_error(e, &path))?;
            self.meta.insert(prefix.clone(), session);
        }
        Ok(self.meta.get_mut(&prefix).expect("inserted session"))
    }
    fn stat(&mut self, path: &Path) -> Result<Option<Stamp>, OpError> {
        if let Some(l) = VirtualLocation::from_path(path) {
            let remote = l
                .remote_path()
                .ok_or_else(|| OpError::new(50, path, "unsupported source"))?;
            let cancel = self.cancel.clone();
            return self
                .session(&l)?
                .stat(&remote, &cancel)
                .map(|e| e.as_ref().map(stamp))
                .map_err(|e| remote_error(e, path));
        }
        match fs::symlink_metadata(path) {
            Ok(m) => {
                use std::os::windows::fs::MetadataExt;
                if m.file_attributes() & 0x400 != 0 {
                    return Err(OpError::new(87, path, "reparse traversal refused"));
                }
                Stamp::from_metadata(&m, path).map(Some)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(OpError::io(e, path)),
        }
    }
    fn children(&mut self, path: &Path) -> Result<Vec<(PathBuf, Stamp)>, OpError> {
        if let Some(l) = VirtualLocation::from_path(path) {
            let remote = l
                .remote_path()
                .ok_or_else(|| OpError::new(50, path, "unsupported source"))?;
            let cancel = self.cancel.clone();
            return self
                .session(&l)?
                .list(&remote, &cancel)
                .map_err(|e| remote_error(e, path))?
                .into_iter()
                .map(|e| {
                    if e.is_reparse_point() {
                        return Err(OpError::new(87, path, "reparse traversal refused"));
                    }
                    Ok((child(path, &e.name_string())?, stamp(&e)))
                })
                .collect();
        }
        fs::read_dir(path)
            .map_err(|e| OpError::io(e, path))?
            .map(|e| {
                let e = e.map_err(|e| OpError::io(e, path))?;
                let p = e.path();
                let s = self
                    .stat(&p)?
                    .ok_or_else(|| OpError::new(2, &p, "source disappeared"))?;
                Ok((p, s))
            })
            .collect()
    }
    fn mkdir(&mut self, path: &Path) -> Result<(), OpError> {
        gate(path)?;
        if let Some(l) = VirtualLocation::from_path(path) {
            let cancel = self.cancel.clone();
            return self
                .session(&l)?
                .mkdir(
                    &l.remote_path()
                        .ok_or_else(|| OpError::new(50, path, "unsupported destination"))?,
                    &cancel,
                )
                .map_err(|e| remote_error(e, path));
        }
        fs::create_dir(path).map_err(|e| OpError::io(e, path))
    }
    fn remove(&mut self, path: &Path, dir: bool) -> Result<(), OpError> {
        gate(path)?;
        if let Some(l) = VirtualLocation::from_path(path) {
            let cancel = self.cancel.clone();
            let remote = l
                .remote_path()
                .ok_or_else(|| OpError::new(50, path, "unsupported destination"))?;
            return if dir {
                self.session(&l)?.remove_dir(&remote, &cancel)
            } else {
                self.session(&l)?.remove_file(&remote, &cancel)
            }
            .map_err(|e| remote_error(e, path));
        }
        if dir {
            fs::remove_dir(path)
        } else {
            fs::remove_file(path)
        }
        .map_err(|e| OpError::io(e, path))
    }
    fn remove_tree(&mut self, path: &Path, s: &Stamp) -> Result<(), OpError> {
        if s.is_dir {
            for (p, s) in self.children(path)? {
                self.remove_tree(&p, &s)?;
            }
        }
        self.remove(path, s.is_dir)
    }
    fn rename(&mut self, source: &Path, target: &Path) -> Result<(), OpError> {
        gate(source)?;
        gate(target)?;
        let a = VirtualLocation::from_path(source)
            .ok_or_else(|| OpError::new(87, source, "remote rename required"))?;
        let b = VirtualLocation::from_path(target)
            .ok_or_else(|| OpError::new(87, target, "remote rename required"))?;
        let cancel = self.cancel.clone();
        self.session(&a)?
            .rename(
                &a.remote_path()
                    .ok_or_else(|| OpError::new(87, source, "invalid remote path"))?,
                &b.remote_path()
                    .ok_or_else(|| OpError::new(87, target, "invalid remote path"))?,
                &cancel,
            )
            .map_err(|e| remote_error(e, source))
    }
    fn same_connection(&self, a: &Path, b: &Path) -> bool {
        self.table
            .get(&a.to_string_lossy())
            .zip(self.table.get(&b.to_string_lossy()))
            .is_some_and(|(a, b)| Arc::ptr_eq(&a, &b))
    }
    fn open(&mut self, path: &Path, write: bool) -> Result<Stream, OpError> {
        if write {
            gate(path)?;
        }
        if let Some(l) = VirtualLocation::from_path(path) {
            let remote = l
                .remote_path()
                .ok_or_else(|| OpError::new(50, path, "unsupported stream"))?;
            let key = (l.uri_prefix().to_owned(), write);
            let mut session = match self.streams.remove(&key) {
                Some(s) => s,
                None => self
                    .table
                    .get(&l.identity())
                    .ok_or_else(|| remote_error(RemoteError::ConnectionNotFound, path))?
                    .transfer_session(&self.cancel)
                    .map_err(|e| remote_error(e, path))?,
            };
            if write {
                session.open_write(&remote, &self.cancel)
            } else {
                session.open_read(&remote, &self.cancel)
            }
            .map_err(|e| remote_error(e, path))?;
            return Ok(Stream::Remote { session, key });
        }
        let file = if write {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
        } else {
            fs::File::open(path)
        }
        .map_err(|e| OpError::io(e, path))?;
        Ok(Stream::Local(file))
    }
    fn finish(&mut self, stream: Stream, path: &Path) -> Result<(), OpError> {
        if let Stream::Remote { mut session, key } = stream {
            session
                .finish_file(&self.cancel)
                .map_err(|e| remote_error(e, path))?;
            self.streams.insert(key, session);
        }
        Ok(())
    }
    fn replace_existing(
        &mut self,
        path: &Path,
        stamp: &Stamp,
        shell: &dyn ShellOps,
        control: &Control,
    ) -> Result<(), OpError> {
        if !is_remote(path) && shell.can_recycle(path) {
            let rows = shell.delete(&[path.to_owned()], true, &mut |_| {}, &|| {
                control.cancelled()
            });
            if !matches!(rows.as_slice(), [DeleteResult::Deleted { .. }]) {
                return Err(OpError::new(5, path, "cannot replace target"));
            }
            Ok(())
        } else {
            self.remove_tree(path, stamp)
        }
    }
    fn copy(
        &mut self,
        from: &Path,
        target: &ResolvedItem,
        shell: &dyn ShellOps,
        size: u64,
        control: &Control,
        emit: &mut dyn FnMut(u64),
    ) -> Result<(), OpError> {
        let dest = &target.target;
        let dir = parent(dest).ok_or_else(|| OpError::new(87, dest, "missing parent"))?;
        let id = windows::core::GUID::new()
            .map_err(|_| OpError::new(1, dest, "cannot generate temporary name"))?;
        let suffix = format!(
            "{}{:016x}",
            oriel_fs::remote::PART_MARKER,
            u64::from_le_bytes(id.data4)
        );
        let remote = is_remote(dest);
        let mut name = file_name(dest);
        let limit = 255 - suffix.len();
        while if remote {
            name.len() > limit
        } else {
            name.encode_utf16().count() > limit
        } {
            name.pop();
        }
        let part = child(&dir, &format!("{name}{suffix}"))?;
        let to = part.as_path();
        let mut reader = self.open(from, false)?;
        if self.stat(to)?.is_some() {
            return Err(OpError::new(183, to, "temporary name already exists"));
        }
        let pending = self
            .table
            .register_part(to)
            .map_err(|e| OpError::io(e, to))?;
        let writer = self.open(to, true);
        // CREATE_NEW failed: no local file is ours to remove.
        if writer.is_err() && !remote {
            pending.completed().map_err(|e| OpError::io(e, to))?;
            return writer.map(|_| ());
        }
        let result = (|| {
            let mut writer = writer?;
            let result = (|| {
                let mut buffer = [0u8; 64 * 1024];
                let mut copied = 0;
                loop {
                    if !control.checkpoint() {
                        return Err(OpError::new(1235, to, "cancelled"));
                    }
                    let n = match &mut reader {
                        Stream::Local(f) => f.read(&mut buffer).map_err(|e| OpError::io(e, from)),
                        Stream::Remote { session, .. } => session
                            .read_chunk(&mut buffer, &self.cancel)
                            .map_err(|e| remote_error(e, from)),
                    }?;
                    if n == 0 {
                        break;
                    }
                    match &mut writer {
                        Stream::Local(f) => {
                            f.write_all(&buffer[..n]).map_err(|e| OpError::io(e, to))
                        }
                        Stream::Remote { session, .. } => session
                            .write_chunk(&buffer[..n], &self.cancel)
                            .map_err(|e| remote_error(e, to)),
                    }?;
                    copied += n as u64;
                    emit(n as u64);
                }
                if copied != size {
                    return Err(OpError::new(1, from, "source size changed during transfer"));
                }
                Ok(())
            })();
            // Abort streams on the worker, before deleting their partial target. No UI owns them.
            if result.is_err() {
                reader.abort();
                writer.abort();
            }
            result
                .and_then(|()| self.finish(reader, from))
                .and_then(|()| self.finish(writer, to))?;

            if !control.checkpoint() {
                return Err(OpError::new(1235, dest, "cancelled"));
            }
            let recycle = !remote && target.replace && shell.can_recycle(dest);
            if remote || target.replace {
                if let Some(current) = self.stat(dest)? {
                    if !target.replace || current.is_dir {
                        return Err(OpError::new(
                            183,
                            dest,
                            "destination appeared during transfer",
                        ));
                    }
                    if remote || recycle {
                        self.replace_existing(dest, &current, shell, control)?;
                    }
                }
            }
            if remote {
                self.rename(to, dest)
            } else {
                gate(dest)?;
                oriel_fs::remote::publish_download(to, dest, target.replace && !recycle)
                    .map_err(|e| OpError::io(e, dest))
            }
        })();
        if let Err(mut error) = result {
            let cancelled = std::mem::take(&mut self.cancel);
            let cleanup = if let Some(location) = VirtualLocation::from_path(to) {
                let cancel = self.cancel.clone();
                gate(to)
                    .and_then(|()| self.session(&location))
                    .and_then(|session| {
                        let path = location
                            .remote_path()
                            .ok_or_else(|| OpError::new(50, to, "unsupported destination"))?;
                        session
                            .remove_partial(&path, &cancel)
                            .map_err(|e| remote_error(e, to))
                    })
            } else {
                self.remove(to, false)
            };
            self.cancel = cancelled;
            if cleanup.as_ref().err().is_none_or(|e| e.code == 2) {
                if let Err(e) = pending.completed() {
                    error
                        .message
                        .push_str(&format!("; journal cleanup failed: {e}"));
                }
            } else if let Err(cleanup) = cleanup {
                error.message.push_str(&format!(
                    "; partial target cleanup failed: {}",
                    cleanup.message
                ));
            }
            return Err(error);
        }
        pending.completed().map_err(|e| OpError::io(e, to))
    }
}
enum Stream {
    Local(fs::File),
    Remote {
        session: Box<dyn Session>,
        key: (String, bool),
    },
}
impl Stream {
    fn abort(&mut self) {
        if let Self::Remote { session, .. } = self {
            session.cancel();
        }
    }
}

pub(crate) fn plan(
    spec: JobSpec,
    options: &Options,
    shell: &dyn ShellOps,
    control: &Control,
) -> Result<Plan, OpError> {
    if !matches!(
        spec,
        JobSpec::Copy { .. }
            | JobSpec::Move { .. }
            | JobSpec::Delete { .. }
            | JobSpec::Rename { .. }
            | JobSpec::NewFolder { .. }
    ) {
        return Err(OpError::new(
            50,
            "",
            "operation is unavailable for remote paths",
        ));
    }
    let mut io = Io::new(shell, control)?;
    let mut plan = Plan {
        remote_rename_roots: vec![],
        top_level_count: spec.sources().len(),
        spec: spec.clone(),
        items: vec![],
        conflicts: vec![],
        total_bytes: 0,
        total_files: 0,
        has_folder: false,
        errors: vec![],
    };
    if let Some(dest) = spec.destination() {
        gate(&dest)?;
    }
    if !matches!(spec, JobSpec::Copy { .. }) {
        for path in spec.sources() {
            gate(&path)?;
        }
    }
    if matches!(spec, JobSpec::Rename { .. } | JobSpec::NewFolder { .. }) {
        return Ok(plan);
    }
    if let Some(dest) = spec.destination() {
        if !io.stat(&dest)?.is_some_and(|s| s.is_dir) {
            return Err(OpError::new(3, dest, "destination is not a directory"));
        }
    }
    let sources = if matches!(spec, JobSpec::Copy { .. }) {
        shell.copy_sources(spec.sources(), control)?
    } else {
        spec.sources()
    };
    for source in sources {
        let s = io
            .stat(&source)?
            .ok_or_else(|| OpError::new(2, &source, "source not found"))?;
        let target = match spec.destination() {
            Some(dest) => child(&dest, &file_name(&source))?,
            None => source.clone(),
        };
        if matches!(spec, JobSpec::Copy { .. } | JobSpec::Move { .. })
            && (key(&target) == key(&source)
                || s.is_dir
                    && key(&target)
                        .starts_with(&format!("{}/", key(&source).trim_end_matches('/'))))
        {
            return Err(OpError::new(87, source, "self or descendant target"));
        }
        let root = plan.items.len();
        let rename = matches!(spec, JobSpec::Move { .. }) && io.same_connection(&source, &target);
        if walk(
            &mut plan, &mut io, source, target, s, None, root, true, options, control, shell,
        )? && rename
        {
            plan.remote_rename_roots.push(root);
        }
    }
    Ok(plan)
}
#[allow(clippy::too_many_arguments)]
fn walk(
    plan: &mut Plan,
    io: &mut Io,
    source: PathBuf,
    target: PathBuf,
    s: Stamp,
    parent: Option<usize>,
    root: usize,
    target_may_exist: bool,
    options: &Options,
    control: &Control,
    shell: &dyn ShellOps,
) -> Result<bool, OpError> {
    if !control.checkpoint() {
        return Err(OpError::new(1235, source, "cancelled"));
    }
    if options.skip_office_temporary
        && !s.is_dir
        && file_name(&source).starts_with("~$")
        && !matches!(plan.spec, JobSpec::Delete { .. })
    {
        return Ok(false);
    }
    let index = plan.items.len();
    let existing = if target_may_exist && !matches!(plan.spec, JobSpec::Delete { .. }) {
        io.stat(&target)?
    } else {
        None
    };
    let conflict = existing.as_ref().map(|t| {
        let id = plan.conflicts.len();
        plan.conflicts.push(Conflict {
            node: index,
            source: source.clone(),
            target: target.clone(),
            source_stamp: s.clone(),
            target_stamp: t.clone(),
            can_merge: s.is_dir && t.is_dir,
            permanent: is_remote(&target) || !shell.can_recycle(&target),
        });
        id
    });
    plan.total_bytes = plan
        .total_bytes
        .saturating_add(if s.is_dir { 0 } else { s.size });
    plan.total_files += usize::from(!s.is_dir);
    plan.has_folder |= s.is_dir;
    plan.items.push(Item {
        source: source.clone(),
        target: target.clone(),
        stamp: s.clone(),
        parent,
        root,
        conflict,
    });
    let mut complete = true;
    if s.is_dir {
        for (p, s) in io.children(&source)? {
            let to = child(&target, &file_name(&p))?;
            complete &= walk(
                plan,
                io,
                p,
                to,
                s,
                Some(index),
                root,
                existing.as_ref().is_some_and(|s| s.is_dir),
                options,
                control,
                shell,
            )?;
        }
    }
    Ok(complete)
}
fn resolve(plan: &Plan, answers: &[Answer], io: &mut Io) -> Result<Vec<ResolvedItem>, OpError> {
    let decisions = plan.decide(answers);
    if decisions.first_open.is_some() {
        return Err(OpError::new(87, "", "conflict answer missing"));
    }
    let mut out: Vec<ResolvedItem> = Vec::new();
    let mut reserved = HashSet::new();
    for item in &plan.items {
        let mut target = item.target.clone();
        let (mut skip, mut rebased) = (false, false);
        if let Some(p) = item.parent {
            skip = out[p].skip;
            rebased = out[p].rebased;
            target = child(&out[p].target, &file_name(&item.source))?;
        }
        let mut replace = false;
        if !skip && !rebased {
            if let Some((c, r)) = item
                .conflict
                .and_then(|c| decisions.chosen[c].map(|r| (c, r)))
            {
                match r {
                    Resolution::Skip => skip = true,
                    Resolution::Replace => replace = !plan.conflicts[c].can_merge,
                    Resolution::KeepBoth => {
                        let p = parent(&target)
                            .ok_or_else(|| OpError::new(87, &target, "missing parent"))?;
                        let mut error = None;
                        let n = unique_name(
                            std::ffi::OsStr::new(&file_name(&target)),
                            item.stamp.is_dir,
                            NameStyle::KeepBoth,
                            |n| {
                                let result = child(&p, &n.to_string_lossy()).and_then(|t| {
                                    Ok(reserved.contains(&key(&t)) || io.stat(&t)?.is_some())
                                });
                                match result {
                                    Ok(v) => v,
                                    Err(e) => {
                                        error = Some(e);
                                        false
                                    }
                                }
                            },
                        );
                        if let Some(e) = error {
                            return Err(e);
                        }
                        target = child(&p, &n.to_string_lossy())?;
                        rebased = true;
                    }
                }
            }
        }
        if !skip && !reserved.insert(key(&target)) {
            return Err(OpError::new(183, &target, "duplicate destination"));
        }
        out.push(ResolvedItem {
            target,
            skip,
            replace,
            rebased,
        });
    }
    Ok(out)
}

pub(crate) fn execute(
    plan: Plan,
    answers: &[Answer],
    texts: &Texts,
    shell: &dyn ShellOps,
    control: &Control,
    progress: &mut (dyn FnMut(Progress) + Send),
) -> Outcome {
    let spec = &plan.spec;
    let start = Instant::now();
    let mut meter = ProgressMeter::new(plan.total_bytes, plan.total_files);
    let (mut bytes, mut index) = (0, 0);
    let mut affected = Vec::new();
    let mut errors = plan.errors.clone();
    let result = (|| {
        let mut io = Io::new(shell, control)?;
        if !control.checkpoint() {
            return Err(OpError::new(1235, "", "cancelled"));
        }
        match spec {
            JobSpec::NewFolder { parent, base_name } => {
                crate::name::validate(base_name)
                    .map_err(|_| OpError::new(123, parent, "invalid folder name"))?;
                let target = child(parent, base_name)?;
                if io
                    .children(parent)?
                    .iter()
                    .any(|(p, _)| file_name(p) == *base_name)
                    || io.stat(&target)?.is_some()
                {
                    return Err(OpError::new(183, target, "name already exists"));
                }
                io.mkdir(&target)?;
                affected.push(target);
            }
            JobSpec::Rename { source, new_name } => {
                crate::name::validate(new_name)
                    .map_err(|_| OpError::new(123, source, "invalid name"))?;
                let target = child(
                    &parent(source)
                        .ok_or_else(|| OpError::new(87, source, "cannot rename root"))?,
                    new_name,
                )?;
                if key(source) != key(&target) {
                    if io.stat(&target)?.is_some() {
                        return Err(OpError::new(183, target, "name already exists"));
                    }
                    io.rename(source, &target)?;
                    affected.extend([source.clone(), target]);
                }
            }
            JobSpec::Delete { .. } => {
                for item in plan.items.iter().rev() {
                    if !control.checkpoint() {
                        break;
                    }
                    io.remove(&item.source, item.stamp.is_dir)?;
                    affected.push(item.source.clone());
                    bytes += if item.stamp.is_dir {
                        0
                    } else {
                        item.stamp.size
                    };
                    index += usize::from(!item.stamp.is_dir);
                    if let Some(p) = meter.update(
                        Sample {
                            now: start.elapsed(),
                            paused: control.paused_time(),
                            bytes,
                            current_file: item.source.clone(),
                            index,
                            explicit_percent: None,
                        },
                        false,
                    ) {
                        progress(p);
                    }
                }
            }
            _ => {
                let resolved = resolve(&plan, answers, &mut io)?;
                let mut renamed = HashSet::new();
                for (node, (item, r)) in plan.items.iter().zip(&resolved).enumerate() {
                    if r.skip || renamed.contains(&item.root) {
                        continue;
                    }
                    if !control.checkpoint() {
                        break;
                    }
                    gate(&r.target)?;
                    let existing = io.stat(&r.target)?;
                    let streaming = !item.stamp.is_dir
                        && !(matches!(spec, JobSpec::Move { .. })
                            && io.same_connection(&item.source, &r.target));
                    if r.replace {
                        // Defer file replacement until the complete stream is closed.
                        if let Some(s) = existing.as_ref().filter(|s| !streaming || s.is_dir) {
                            io.replace_existing(&r.target, s, shell, control)?;
                        }
                    } else if existing.as_ref().is_some_and(|s| {
                        !s.is_dir || !item.stamp.is_dir || item.conflict.is_none() || r.rebased
                    }) {
                        return Err(OpError::new(
                            183,
                            &r.target,
                            "destination appeared after planning",
                        ));
                    }
                    if plan.remote_rename_roots.contains(&node) && (existing.is_none() || r.replace)
                    {
                        io.rename(&item.source, &r.target)?;
                        for entry in plan
                            .items
                            .iter()
                            .filter(|i| i.root == node && !i.stamp.is_dir)
                        {
                            bytes += entry.stamp.size;
                            index += 1;
                        }
                        affected.extend([r.target.clone(), item.source.clone()]);
                        renamed.insert(node);
                        if let Some(p) = meter.update(
                            Sample {
                                now: start.elapsed(),
                                paused: control.paused_time(),
                                bytes,
                                current_file: item.source.clone(),
                                index,
                                explicit_percent: None,
                            },
                            false,
                        ) {
                            progress(p);
                        }
                        continue;
                    }
                    if item.stamp.is_dir {
                        if existing.is_none() || r.replace {
                            io.mkdir(&r.target)?;
                        }
                        affected.push(r.target.clone());
                        continue;
                    }
                    let moving = matches!(spec, JobSpec::Move { .. });
                    if moving && io.same_connection(&item.source, &r.target) {
                        io.rename(&item.source, &r.target)?;
                        bytes += item.stamp.size;
                    } else {
                        io.copy(&item.source, r, shell, item.stamp.size, control, &mut |n| {
                            bytes += n;
                            if let Some(p) = meter.update(
                                Sample {
                                    now: start.elapsed(),
                                    paused: control.paused_time(),
                                    bytes,
                                    current_file: item.source.clone(),
                                    index,
                                    explicit_percent: None,
                                },
                                false,
                            ) {
                                progress(p);
                            }
                        })?;
                        if moving {
                            io.remove(&item.source, false)?;
                        }
                    }
                    affected.push(r.target.clone());
                    if moving {
                        affected.push(item.source.clone());
                    }
                    index += 1;
                }
                if matches!(spec, JobSpec::Move { .. }) && !control.cancelled() {
                    for (item, _) in
                        plan.items.iter().zip(&resolved).rev().filter(|(i, r)| {
                            i.stamp.is_dir && !r.skip && !renamed.contains(&i.root)
                        })
                    {
                        if io.children(&item.source)?.is_empty() {
                            io.remove(&item.source, true)?;
                            affected.push(item.source.clone());
                        }
                    }
                }
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        errors.push(e);
    }
    let cancelled = control.cancelled();
    let success = !cancelled && errors.is_empty();
    if let Some(p) = meter.update(
        Sample {
            now: start.elapsed(),
            paused: control.paused_time(),
            bytes,
            current_file: PathBuf::new(),
            index,
            explicit_percent: success.then_some(100.0),
        },
        true,
    ) {
        progress(p);
    }
    let summary = summarize(&errors, !affected.is_empty(), &texts.partial_failure);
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
        error: summary.clone(),
        description: format_current(Key::Text_remote_1, &[&(texts.description)]),
        item_count: plan
            .top_level_count
            .max(affected.len())
            .min(u32::MAX as usize) as u32,
    };
    Outcome {
        success,
        affected_paths: affected,
        errors,
        error_summary: summary,
        cancelled,
        record: None,
        undo_remaining: None,
        log,
    }
}

/// Planning failures also enter the action log; no transport is opened here.
pub(crate) fn failed(spec: JobSpec, error: OpError, texts: &Texts, control: &Control) -> Outcome {
    let errors = vec![error];
    let error_summary = summarize(&errors, false, &texts.partial_failure);
    let log = LogEntry {
        timestamp: Timestamp::now(),
        operation: spec.operation().into(),
        sources: spec
            .sources()
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        destination: spec.destination().map(|p| p.to_string_lossy().into_owned()),
        success: false,
        error: error_summary.clone(),
        description: format_current(Key::Text_remote_1, &[&(texts.description)]),
        item_count: spec.sources().len().min(u32::MAX as usize) as u32,
    };
    Outcome {
        success: false,
        affected_paths: vec![],
        errors,
        error_summary,
        cancelled: control.cancelled(),
        record: None,
        undo_remaining: None,
        log,
    }
}

//! One source walk; execution consumes this inventory and never enumerates sources again.
use crate::{
    jobs::*,
    naming::{unique_name, NameStyle},
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    Replace,
    KeepBoth,
    Skip,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    pub resolution: Resolution,
    pub apply_to_rest: bool,
}
#[derive(Clone, Debug)]
pub struct Conflict {
    pub node: usize,
    pub source: PathBuf,
    pub target: PathBuf,
    pub source_stamp: Stamp,
    pub target_stamp: Stamp,
    pub can_merge: bool,
    pub permanent: bool,
}
#[derive(Clone, Debug)]
pub struct Item {
    pub source: PathBuf,
    pub target: PathBuf,
    pub stamp: Stamp,
    pub parent: Option<usize>,
    pub root: usize,
    pub conflict: Option<usize>,
}
#[derive(Clone, Debug)]
pub struct Plan {
    pub spec: JobSpec,
    pub items: Vec<Item>,
    pub conflicts: Vec<Conflict>,
    pub total_bytes: u64,
    pub total_files: usize,
    pub has_folder: bool,
    pub errors: Vec<OpError>,
    pub top_level_count: usize,
    /// Complete remote source trees eligible for a server-side move (no skipped Office files).
    pub remote_rename_roots: Vec<usize>,
}
pub(crate) fn path_key(p: &Path) -> String {
    p.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_lowercase()
}
fn real(p: &Path) -> Result<PathBuf, OpError> {
    std::fs::canonicalize(p).map_err(|e| OpError::io(e, p))
}
pub fn plan(
    spec: JobSpec,
    options: &Options,
    shell: &dyn ShellOps,
    control: &Control,
) -> Result<Plan, OpError> {
    if crate::remote::applies(&spec) {
        return crate::remote::plan(spec, options, shell, control);
    }
    if let JobSpec::Redo(record) = &spec {
        let mut planned = plan(*record.spec.clone(), options, shell, control)?;
        planned.spec = spec;
        return Ok(planned);
    }
    let mut p = Plan {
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
    if matches!(spec, JobSpec::Undo(_) | JobSpec::Extract { .. }) {
        return Ok(p);
    }
    if let JobSpec::BatchRename { items } = &spec {
        // No walk: the executor checks each item itself (two-phase, i / n progress).
        p.total_files = items.len();
        return Ok(p);
    }
    let mut reserved = HashSet::new();
    let sources = if matches!(spec, JobSpec::Copy { .. }) {
        shell.copy_sources(spec.sources(), control)?
    } else {
        spec.sources()
    };
    for source in &sources {
        if !control.checkpoint() {
            return Err(OpError::new(1235, source, ""));
        }
        let stamp = match Stamp::read(source) {
            Ok(s) => s,
            Err(e) => {
                p.errors.push(e);
                continue;
            }
        };
        let src = match real(source) {
            Err(e) if matches!(spec, JobSpec::Compress { .. }) => {
                p.errors.push(e);
                continue;
            }
            other => other?,
        };
        if stamp.is_dir
            && sources
                .iter()
                .any(|other| other != source && real(other).is_ok_and(|o| o.starts_with(&src)))
        {
            return Err(OpError::new(87, source, "overlapping sources"));
        }
        let (parent, style) = match &spec {
            JobSpec::Copy { dest, .. } | JobSpec::Move { dest, .. } => (Some(dest.clone()), None),
            JobSpec::Duplicate { suffix, .. } => (
                source.parent().map(Path::to_owned),
                Some(NameStyle::Duplicate(suffix)),
            ),
            JobSpec::Shortcut { dest, suffix, .. } => {
                (Some(dest.clone()), Some(NameStyle::Shortcut(suffix)))
            }
            _ => (None, None),
        };
        let target = if let Some(parent) = parent {
            let dest = real(&parent)?;
            if !dest.is_dir() {
                return Err(OpError::new(3, &parent, "destination is not a directory"));
            }
            if stamp.is_dir && dest.starts_with(&src) {
                return Err(OpError::new(87, source, "self or descendant target"));
            }
            let name = source
                .file_name()
                .ok_or_else(|| OpError::new(87, source, "missing filename"))?;
            let mut target = parent.join(name);
            if let Some(style) = style {
                target = parent.join(unique_name(name, stamp.is_dir, style, |n| {
                    parent.join(n).exists() || reserved.contains(&path_key(&parent.join(n)))
                }));
            } else if path_key(&real(source)?)
                == path_key(&std::fs::canonicalize(&target).unwrap_or(target.clone()))
            {
                if matches!(spec, JobSpec::Move { .. }) {
                    continue;
                }
                target = parent.join(unique_name(name, stamp.is_dir, NameStyle::KeepBoth, |n| {
                    parent.join(n).exists() || reserved.contains(&path_key(&parent.join(n)))
                }));
            }
            if reserved.contains(&path_key(&target)) {
                target = parent.join(unique_name(name, stamp.is_dir, NameStyle::KeepBoth, |n| {
                    parent.join(n).exists() || reserved.contains(&path_key(&parent.join(n)))
                }));
            }
            reserved.insert(path_key(&target));
            target
        } else {
            source.clone()
        };
        let root = p.items.len();
        let recurse = matches!(
            spec,
            JobSpec::Copy { .. }
                | JobSpec::Move { .. }
                | JobSpec::Duplicate { .. }
                | JobSpec::Compress { .. }
        );
        let checkpoint = (
            p.items.len(),
            p.conflicts.len(),
            p.total_bytes,
            p.total_files,
            p.has_folder,
        );
        if let Err(error) = p.walk(
            Node {
                source: source.clone(),
                target,
                metadata: None,
                target_may_exist: true,
            },
            None,
            root,
            recurse,
            options,
            control,
            shell,
        ) {
            if control.cancelled() {
                return Err(error);
            }
            p.items.truncate(checkpoint.0);
            p.conflicts.truncate(checkpoint.1);
            p.total_bytes = checkpoint.2;
            p.total_files = checkpoint.3;
            p.has_folder = checkpoint.4;
            p.errors.push(error);
        }
    }
    Ok(p)
}
impl Plan {
    pub(crate) fn exact_move(
        source: &Path,
        target: &Path,
        options: &Options,
        shell: &dyn ShellOps,
        control: &Control,
    ) -> Result<Self, OpError> {
        if target.exists() {
            return Err(OpError::new(183, target, "exists"));
        }
        let parent = target
            .parent()
            .ok_or_else(|| OpError::new(87, target, "missing parent"))?;
        if source.is_dir() && real(parent)?.starts_with(real(source)?) {
            return Err(OpError::new(87, target, "self or descendant target"));
        }
        let mut p = Self {
            remote_rename_roots: vec![],
            spec: JobSpec::Move {
                sources: vec![source.to_owned()],
                dest: parent.into(),
            },
            items: vec![],
            conflicts: vec![],
            total_bytes: 0,
            total_files: 0,
            has_folder: false,
            errors: vec![],
            top_level_count: 1,
        };
        p.walk(
            Node {
                source: source.to_owned(),
                target: target.to_owned(),
                metadata: None,
                target_may_exist: true,
            },
            None,
            0,
            true,
            options,
            control,
            shell,
        )?;
        Ok(p)
    }
    #[allow(clippy::too_many_arguments)] // Recursion carries the source inventory's parent/root identities.
    fn walk(
        &mut self,
        node: Node,
        parent: Option<usize>,
        root: usize,
        recurse: bool,
        options: &Options,
        control: &Control,
        shell: &dyn ShellOps,
    ) -> Result<(), OpError> {
        let Node {
            source,
            target,
            metadata,
            target_may_exist,
        } = node;
        if !control.checkpoint() {
            return Err(OpError::new(1235, &source, ""));
        }
        // Children come with the directory entry's own data (no open per item);
        // top-level sources are read once here.
        let m = match metadata {
            Some(m) => m,
            None => std::fs::symlink_metadata(&source).map_err(|e| OpError::io(e, &source))?,
        };
        use std::os::windows::fs::MetadataExt;
        if recurse
            && (m.file_type().is_symlink()
                || matches!(self.spec, JobSpec::Compress { .. })
                    && m.file_attributes() & 0x400 != 0)
        {
            return Err(OpError::new(87, &source, "reparse traversal refused"));
        }
        let stamp = Stamp::from_metadata(&m, &source)?;
        let index = self.items.len();
        // Below a target folder that does not exist nothing can collide, so the
        // per-item existence check is skipped there (the executor never
        // overwrites anyway: `COPY_FILE_FAIL_IF_EXISTS` / no `REPLACE_EXISTING`).
        let target_exists = recurse
            && target_may_exist
            && path_key(&source) != path_key(&target)
            && target.exists();
        let conflict = if target_exists {
            let target_stamp = Stamp::read(&target)?;
            let id = self.conflicts.len();
            self.conflicts.push(Conflict {
                node: index,
                source: source.clone(),
                target: target.clone(),
                can_merge: stamp.is_dir && target_stamp.is_dir,
                source_stamp: stamp.clone(),
                target_stamp,
                permanent: !shell.can_recycle(&target),
            });
            Some(id)
        } else {
            None
        };
        self.has_folder |= stamp.is_dir;
        if !stamp.is_dir {
            self.total_bytes = self.total_bytes.saturating_add(stamp.size);
            self.total_files += 1;
        }
        self.items.push(Item {
            source: source.clone(),
            target: target.clone(),
            stamp: stamp.clone(),
            parent,
            root,
            conflict,
        });
        if stamp.is_dir && recurse {
            let mut children = Vec::new();
            for row in std::fs::read_dir(&source).map_err(|e| OpError::io(e, &source))? {
                match row {
                    Err(e) if matches!(self.spec, JobSpec::Compress { .. }) => {
                        self.errors.push(OpError::io(e, &source))
                    }
                    other => children.push(other.map_err(|e| OpError::io(e, &source))?),
                }
            }
            children.sort_by_key(|e| e.file_name());
            for e in children {
                // `DirEntry::metadata` on Windows is the `FindNextFileW` data: no
                // open per item (the walk used to open every item three times).
                let metadata = match e.metadata() {
                    Err(err) if matches!(self.spec, JobSpec::Compress { .. }) => {
                        self.errors.push(OpError::io(err, &e.path()));
                        continue;
                    }
                    other => other.map_err(|err| OpError::io(err, &e.path()))?,
                };
                if options.skip_office_temporary
                    && !matches!(self.spec, JobSpec::Move { .. } | JobSpec::Compress { .. })
                    && e.file_name().to_string_lossy().starts_with("~$")
                    && !metadata.is_dir()
                {
                    continue;
                }
                let result = self.walk(
                    Node {
                        source: e.path(),
                        target: target.join(e.file_name()),
                        metadata: Some(metadata),
                        target_may_exist: target_exists,
                    },
                    Some(index),
                    root,
                    true,
                    options,
                    control,
                    shell,
                );
                if let Err(error) = result {
                    if matches!(self.spec, JobSpec::Compress { .. }) && !control.cancelled() {
                        self.errors.push(error)
                    } else {
                        return Err(error);
                    }
                }
            }
        }
        Ok(())
    }
    /// Walks the inventory in order (parents before children) and hands out the
    /// answers only to conflicts that still matter: a conflict under a skipped or
    /// keep-both-renamed parent, or after an "apply to the rest", consumes none.
    /// Unanswered relevant conflicts are counted as open; their children are
    /// assumed relevant (an upper bound for "k of N").
    pub(crate) fn decide(&self, answers: &[Answer]) -> Decisions {
        let mut d = Decisions {
            chosen: vec![None; self.conflicts.len()],
            first_open: None,
            open: 0,
        };
        let mut flags: Vec<(bool, bool)> = Vec::with_capacity(self.items.len());
        let mut inherited = None;
        let mut at = 0;
        for item in &self.items {
            let (mut skip, mut rebased) = item.parent.map_or((false, false), |p| flags[p]);
            if let Some(c) = item.conflict.filter(|_| !skip && !rebased) {
                let r = inherited.or_else(|| {
                    let a = answers.get(at)?;
                    at += 1;
                    if a.apply_to_rest {
                        inherited = Some(a.resolution);
                    }
                    Some(a.resolution)
                });
                match r {
                    Some(r) => {
                        d.chosen[c] = Some(r);
                        skip = r == Resolution::Skip;
                        rebased = r == Resolution::KeepBoth;
                    }
                    None => {
                        d.first_open.get_or_insert(c);
                        d.open += 1;
                    }
                }
            }
            flags.push((skip, rebased));
        }
        d
    }
    /// The next conflict the UI must ask about, given the answers so far.
    pub fn next_conflict(&self, answers: &[Answer]) -> Option<&Conflict> {
        self.decide(answers).first_open.map(|c| &self.conflicts[c])
    }
    /// Relevant conflicts still unanswered (upper bound), for "第 k 个，共 N 个".
    pub fn open_conflicts(&self, answers: &[Answer]) -> usize {
        self.decide(answers).open
    }
    /// Missing answers are an error, never implicit permission to replace. Nested
    /// conflicts need no answer when a parent is skipped or renamed keep-both.
    pub fn resolve(&self, answers: &[Answer]) -> Result<Vec<ResolvedItem>, OpError> {
        let d = self.decide(answers);
        if d.first_open.is_some() {
            return Err(OpError::new(87, "", "conflict answer missing"));
        }
        let chosen = d.chosen;
        let mut output: Vec<ResolvedItem> = vec![];
        let mut reserved = HashSet::new();
        for item in &self.items {
            let mut target = item.target.clone();
            let mut skip = false;
            let mut rebased = false;
            if let Some(parent) = item.parent {
                let p = &output[parent];
                skip = p.skip;
                rebased = p.rebased;
                target = p.target.join(item.target.file_name().unwrap_or_default());
            }
            let mut replace = false;
            if !skip && !rebased {
                if let Some(r) = item.conflict.and_then(|c| chosen[c].map(|r| (c, r))) {
                    match r.1 {
                        Resolution::Skip => skip = true,
                        Resolution::Replace => replace = !self.conflicts[r.0].can_merge,
                        Resolution::KeepBoth => {
                            let parent = target.parent().unwrap_or(Path::new(""));
                            target = parent.join(unique_name(
                                target.file_name().unwrap_or_default(),
                                item.stamp.is_dir,
                                NameStyle::KeepBoth,
                                |n| {
                                    parent.join(n).exists()
                                        || reserved.contains(&path_key(&parent.join(n)))
                                },
                            ));
                            rebased = true;
                        }
                    }
                }
            }
            reserved.insert(path_key(&target));
            output.push(ResolvedItem {
                target,
                skip,
                replace,
                rebased,
            });
        }
        Ok(output)
    }
}
/// One source item to inventory: its metadata when the directory listing
/// already supplied it, and whether its target can exist at all (only below
/// a target folder that exists).
struct Node {
    source: PathBuf,
    target: PathBuf,
    metadata: Option<std::fs::Metadata>,
    target_may_exist: bool,
}
pub(crate) struct Decisions {
    pub(crate) chosen: Vec<Option<Resolution>>,
    pub(crate) first_open: Option<usize>,
    open: usize,
}
#[derive(Clone, Debug)]
pub struct ResolvedItem {
    pub target: PathBuf,
    pub skip: bool,
    pub replace: bool,
    pub(crate) rebased: bool,
}

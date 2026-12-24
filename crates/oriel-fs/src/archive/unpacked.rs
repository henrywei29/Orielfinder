//! Files of 7z and RAR archives whose entries must be decoded in stored order.
//!
//! Reaching one such entry means decoding everything before it. The files met on the way are
//! kept for the most recently used archive, so stepping through its pictures or opening a
//! second document does not start over each time.
use super::{
    native,
    staging::{expired_dirs, ordinary, staging_dir, Error},
    Key,
};
use oriel_archive::{ArchiveIndex, Node};
use oriel_core::identity::CURRENT;
use std::{
    cell::RefCell,
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, TryLockError},
    time::Duration,
};

/// Largest archive that is unpacked completely once a second entry is asked for.
pub(super) const WHOLE_LIMIT: u64 = 512 << 20;
/// Files beyond this are dropped again as soon as the requested entry has been copied out.
const KEEP_LIMIT: u64 = 1 << 30;

/// The outcome of one ordered pass. The directory goes when this does.
pub(super) struct Unpacked {
    dir: PathBuf,
    /// Engine names of the entries that were written completely, under their own name.
    done: HashSet<String>,
    bytes: u64,
}
impl Drop for Unpacked {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
impl Unpacked {
    /// Where the engine wrote an entry, if it is there with the promised size.
    pub(super) fn file(&self, node: &Node) -> Option<PathBuf> {
        let native = node.native.as_deref()?;
        if !native.has_safe_path() || !self.done.contains(&native.name) {
            return None;
        }
        let mut path = self.dir.clone();
        path.extend(
            native
                .name
                .split(['/', '\\'])
                .filter(|p| !p.is_empty() && *p != "."),
        );
        fs::symlink_metadata(&path)
            .is_ok_and(|m| m.is_file() && ordinary(&m) && m.len() == node.size)
            .then_some(path)
    }
}

type Last = Option<(Key, Unpacked)>;
static LAST: Mutex<Last> = Mutex::new(None);
/// One archive is decoded at a time. A waiting request can still be cancelled.
fn last(cancel: &impl Fn() -> bool) -> Result<MutexGuard<'static, Last>, Error> {
    loop {
        match LAST.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(TryLockError::WouldBlock) => {}
        }
        if cancel() {
            return Err(Error::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
/// Delete the kept files. Called when the program exits.
pub fn release() {
    if let Ok(mut last) = LAST.try_lock() {
        *last = None;
    }
}

/// Decode in stored order until every wanted entry is written, or to the end. What was
/// completed before a failure stays usable.
pub(super) fn unpack(
    path: &Path,
    password: Option<&crate::remote::Secret>,
    temp: &Path,
    wanted: Option<&HashSet<&str>>,
    cancel: &impl Fn() -> bool,
) -> Result<(Unpacked, Result<(), Error>), Error> {
    #[derive(Default)]
    struct Pass {
        current: Option<String>,
        /// Names that differ only by case share one file name on disk; the first one has it.
        taken: HashSet<String>,
        done: HashSet<String>,
        found: usize,
        bytes: u64,
        cancelled: bool,
    }
    impl Pass {
        fn complete(&mut self, wanted: Option<&HashSet<&str>>) -> bool {
            if let Some(name) = self.current.take() {
                self.found += usize::from(wanted.is_some_and(|w| w.contains(&*name)));
                self.done.insert(name);
            }
            wanted.is_some_and(|w| self.found >= w.len())
        }
    }
    expired_dirs(temp, CURRENT.archive_staging_prefix, 8);
    let mut unpacked = Unpacked {
        dir: staging_dir(temp)?,
        done: HashSet::new(),
        bytes: 0,
    };
    let pass = RefCell::new(Pass::default());
    let result = native::extract_in_order(path, &unpacked.dir, password, &|name, bytes| {
        let mut pass = pass.borrow_mut();
        pass.bytes = bytes;
        if pass.complete(wanted) {
            return true;
        }
        pass.cancelled = cancel();
        pass.current = pass
            .taken
            .insert(name.to_lowercase())
            .then(|| name.to_owned());
        pass.cancelled
    });
    let mut pass = pass.into_inner();
    if result.is_ok() {
        pass.complete(wanted);
    }
    let found = wanted.is_some_and(|w| pass.found >= w.len());
    let result = match result {
        _ if pass.cancelled => Err(Error::Cancelled),
        Err(code @ (-21 | -22)) if password.is_some() => Err(code.into()),
        Err(code) if !found => Err(super::NativeError::from(code).0.into()),
        _ => Ok(()),
    };
    unpacked.done = pass.done;
    unpacked.bytes = pass.bytes;
    Ok((unpacked, result))
}

/// Run `copy` on the decoded file of one entry.
pub(super) fn with_file(
    (path, password): (&Path, Option<&crate::remote::Secret>),
    key: &Key,
    index: &ArchiveIndex,
    node: &Node,
    temp: &Path,
    cancel: &impl Fn() -> bool,
    copy: impl FnOnce(&Path) -> Result<(), Error>,
) -> Result<(), Error> {
    let native = node.native.as_deref().ok_or(Error::NotFound)?;
    let mut last = last(cancel)?;
    let known = last.as_ref().filter(|(k, _)| k == key);
    if let Some(file) = known.and_then(|(_, unpacked)| unpacked.file(node)) {
        return copy(&file);
    }
    let whole = known.is_some() && index.summary().original <= WHOLE_LIMIT;
    // Delete the old files first: they may be what fills the drive.
    *last = None;
    let wanted = HashSet::from([&*native.name]);
    let (unpacked, result) = unpack(path, password, temp, (!whole).then_some(&wanted), cancel)?;
    if password.is_some() && matches!(result, Err(Error::ArchiveCorrupt | Error::ArchiveEncrypted))
    {
        return result;
    }
    let result = match (result, unpacked.file(node)) {
        (Err(Error::Cancelled), _) => Err(Error::Cancelled),
        (_, Some(file)) => copy(&file),
        (Err(e), None) => Err(e),
        // A link, or a name another entry already took.
        (Ok(()), None) => Err(Error::NotFound),
    };
    if unpacked.bytes <= KEEP_LIMIT {
        *last = Some((key.clone(), unpacked));
    }
    result
}
/// Whether the kept files already cover these entries.
pub(super) fn covers(key: &Key, nodes: &[&Node], cancel: &impl Fn() -> bool) -> bool {
    last(cancel).is_ok_and(|last| {
        last.as_ref()
            .is_some_and(|(k, u)| k == key && nodes.iter().all(|n| u.file(n).is_some()))
    })
}

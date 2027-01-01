use super::*;
use crate::{files::OpenFile, source::same_zone};
use oriel_ops::{
    jobs::DeleteResult,
    naming::{candidate, NameStyle},
};
use std::{fs, io::Read};
use windows::Win32::{Foundation::GENERIC_WRITE, Storage::FileSystem::DELETE};

fn classify(code: u32, path: &Path, fallback: Issue) -> Issue {
    // Windows Shell HRESULTs (this crate does not enable Win32_UI_Shell).
    const COPYENGINE_E_SHARING_VIOLATION_SRC: u32 = 0x80270027;
    const COPYENGINE_E_SHARING_VIOLATION_DEST: u32 = 0x80270028;
    let code = match code {
        0..=0xffff => code,
        0x80070000..=0x8007ffff => code & 0xffff,
        COPYENGINE_E_SHARING_VIOLATION_SRC | COPYENGINE_E_SHARING_VIOLATION_DEST => {
            return Issue::Busy
        }
        _ => return fallback,
    };
    match code {
        5 | 32 | 33 => Issue::Busy,
        15 | 21 | 55 | 433 | 1167 => Issue::Disconnected,
        2 | 3
            if !path
                .parent()
                .is_some_and(|p| files::directory_id(p).is_ok()) =>
        {
            Issue::Disconnected
        }
        112 => Issue::NoSpace,
        _ => fallback,
    }
}

fn problem(error: io::Error, path: &Path, fallback: Issue) -> Issue {
    let code = error.raw_os_error().or_else(|| {
        error
            .get_ref()?
            .downcast_ref::<windows::core::Error>()
            .map(|e| e.code().0)
    });
    classify(code.unwrap_or_default() as u32, path, fallback)
}

fn changed(issue: Issue, fallback: Issue) -> Issue {
    if issue == Issue::SourceChanged {
        fallback
    } else {
        issue
    }
}

impl Record {
    pub(super) fn open(&self, access: u32) -> Result<OpenFile, Issue> {
        let file = OpenFile::with_access(&self.path, access)
            .map_err(|e| problem(e, &self.path, Issue::SourceChanged))?;
        if file.id != self.id
            || file.stamp.size != self.size
            || file.stamp.modified != self.modified
        {
            return Err(Issue::SourceChanged);
        }
        Ok(file)
    }
}

impl Engine {
    fn read_chunk(&self, mut file: &fs::File, buf: &mut [u8]) -> io::Result<()> {
        #[cfg(test)]
        if let Some(code) = self.test.read_error {
            return Err(io::Error::from_raw_os_error(code));
        }
        file.read_exact(buf)
    }

    fn same_bytes(
        &self,
        a: (&fs::File, &Path),
        b: (&fs::File, &Path),
        size: u64,
    ) -> Result<bool, Issue> {
        let mut left = size;
        let mut x = vec![0; 256 * 1024];
        let mut y = vec![0; x.len()];
        while left > 0 {
            if self.shared.stopping.load(Ordering::Acquire) {
                return Err(Issue::Copy);
            }
            if self.shared.blocked(&[a.1, b.1]) {
                return Err(Issue::Disconnected);
            }
            let count = left.min(x.len() as u64) as usize;
            self.read_chunk(a.0, &mut x[..count])
                .map_err(|e| problem(e, a.1, Issue::Copy))?;
            self.read_chunk(b.0, &mut y[..count])
                .map_err(|e| problem(e, b.1, Issue::Copy))?;
            if x[..count] != y[..count] {
                return Ok(false);
            }
            left -= count as u64;
        }
        Ok(true)
    }
}

pub(super) fn cleanup(p: &mut Place) -> Result<(), Issue> {
    let Some(path) = &p.temp else { return Ok(()) };
    if path
        .try_exists()
        .map_err(|e| problem(e, path, Issue::Cleanup))?
    {
        let file =
            OpenFile::with_access(path, DELETE.0).map_err(|e| problem(e, path, Issue::Cleanup))?;
        if Some(file.id) != p.owned || !journal::is_temp(path) {
            return Err(Issue::Cleanup);
        }
        file.delete_on_close()
            .map_err(|e| problem(e, path, Issue::Cleanup))?;
    } else if !path
        .parent()
        .is_some_and(|p| files::directory_id(p).is_ok())
        && p.owned.is_some()
    {
        return Err(Issue::Disconnected);
    }
    p.temp = None;
    p.owned = None;
    Ok(())
}

pub(super) fn cleanup_inactive(p: &mut Place) -> Option<Issue> {
    let issue = cleanup(p).err();
    if issue == Some(Issue::Busy) {
        if !journal::Retry::schedule(&mut p.retry) {
            p.phase = Phase::Failed;
        }
    } else {
        p.retry = None;
    }
    issue
}

struct Location {
    source: Record,
    folder: PathBuf,
    src_dir: FileId,
    target_dir: FileId,
    checked: OpenFile,
}

struct Prepared {
    folder: PathBuf,
    target_dir: FileId,
    file: OpenFile,
    marked: bool,
    rename: bool,
}

impl Engine {
    pub(super) fn progress(&mut self, i: usize, slot: usize, bytes: u64, now: Instant) {
        if self
            .last_progress
            .is_some_and(|last| now.duration_since(last) < std::time::Duration::from_millis(100))
        {
            return;
        }
        self.last_progress = Some(now);
        self.shared.update(|view| {
            let task = &mut view.tasks[i];
            let entry = if slot == task.targets.len() {
                task.restore.as_mut().unwrap()
            } else {
                &mut task.targets[slot]
            };
            entry.bytes = bytes;
            entry.sampled = now;
        });
    }

    pub fn recover(&mut self, i: usize, slot: usize) {
        let t = &mut self.book.tasks[i];
        let p = t.place(slot);
        // A final path alone is never proof. Verify both identity and recorded stamp.
        if let Some(output) = &p.output {
            let opened = output.open(0);
            if let Err(issue @ (Issue::Busy | Issue::Disconnected)) = opened {
                t.place_mut(slot).fail(issue);
                return;
            }
            if opened.is_ok() {
                let moved = p.temp.is_none();
                t.place_mut(slot).finish();
                if moved {
                    Self::moved(t, slot);
                }
                return;
            }
            let before = p.temp.as_deref().unwrap_or(&t.current().path);
            let issue = match before.try_exists() {
                Ok(true) => None,
                Ok(false) => Some(classify(2, before, Issue::Verification)),
                Err(e) => Some(problem(e, before, Issue::Verification)),
            };
            if let Some(issue) = issue {
                t.place_mut(slot).fail(issue);
                return;
            }
        }
        let p = t.place_mut(slot);
        if let Err(issue) = cleanup(p) {
            p.fail(issue);
            return;
        }
        p.output = None;
        p.phase = Phase::Waiting;
        p.issue = None;
    }

    fn moved(t: &mut Task, slot: usize) {
        if slot == 0 {
            t.moved = true;
        } else if slot == t.places.len() {
            t.places[0].phase = Phase::Returned;
        }
    }

    pub fn transfer(&mut self, i: usize, slot: usize, control: &Control) -> io::Result<()> {
        let task = &self.book.tasks[i];
        let restore = slot == task.places.len();
        if task.place(slot).temp.is_some() || task.place(slot).output.is_some() {
            self.recover(i, slot);
            if !self.book.tasks[i].place(slot).ready() {
                return Ok(());
            }
        }
        let result = self.place_file(i, slot, control);
        if let Err(mut issue) = result {
            let p = self.book.tasks[i].place_mut(slot);
            if let Err(reason) = cleanup(p) {
                issue = reason;
            } else {
                p.output = None;
            }
            if (issue == Issue::Journal || control.cancelled()) && p.temp.is_none() {
                p.phase = Phase::Waiting;
                p.issue = None;
            } else {
                let folder = p.folder.clone();
                let volume_error = self.checked_folder(&folder).err();
                self.book.tasks[i]
                    .place_mut(slot)
                    .fail(volume_error.unwrap_or(issue));
                if restore && self.book.tasks[i].place(slot).phase == Phase::Failed {
                    for p in &mut self.book.tasks[i].places {
                        if p.phase == Phase::Done {
                            p.issue = Some(Issue::Restore);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn locate(&mut self, i: usize, slot: usize) -> Result<Location, Issue> {
        let t = &self.book.tasks[i];
        let source = t.current().clone();
        let dest = t.place(slot).folder.clone();
        let moved_from = t.moved.then(|| t.places[0].folder.clone());
        let folder = self.checked_folder(&dest)?;
        let parent = source.path.parent().ok_or(Issue::SourceChanged)?;
        if let Some(main) = &moved_from {
            if self.book.resolve(main, &self.roots)? != parent {
                return Err(Issue::WrongVolume);
            }
        }
        let src_dir = match volume::directory(parent, false) {
            Ok(id) => id,
            Err(_) => {
                if let Some(main) = moved_from {
                    if self.checked_folder(&main)? == parent
                        && matches!(parent.try_exists(), Ok(false))
                    {
                        return Err(Issue::SourceChanged);
                    }
                }
                return Err(Issue::Disconnected);
            }
        };
        let checked = source.open(0)?;
        let target_dir = volume::directory(&folder, true)?;
        Ok(Location {
            source,
            folder,
            src_dir,
            target_dir,
            checked,
        })
    }

    fn place_file(&mut self, i: usize, slot: usize, control: &Control) -> Result<(), Issue> {
        let Location {
            source,
            folder,
            src_dir,
            target_dir,
            checked,
        } = self.locate(i, slot)?;
        let t = &self.book.tasks[i];
        let restore = slot == t.places.len();
        let dest = &t.place(slot).folder;
        #[cfg(test)]
        self.test.cut();
        if src_dir == target_dir || (restore && !t.moved) {
            let p = self.book.tasks[i].place_mut(slot);
            p.output = Some(source);
            p.finish();
            return Ok(());
        }
        let rename = (restore || (slot == 0 && !t.anchored()))
            && self.same_volume(t, dest)
            && src_dir.volume == target_dir.volume;
        if !restore
            && t.places.iter().filter_map(|p| p.output.as_ref()).any(|r| {
                r.path.parent().and_then(|p| files::directory_id(p).ok()) == Some(target_dir)
            })
        {
            self.book.tasks[i].place_mut(slot).phase = Phase::Cancelled;
            return Ok(());
        }
        if control.cancelled() {
            return Err(Issue::Copy);
        }
        let (file, marked) = if rename {
            drop(checked);
            let file = source.open(DELETE.0)?;
            let marked = crate::source::read_stream(&source.path).is_ok_and(|z| z.marked);
            if source.marked && !marked {
                return Err(Issue::Unmarked);
            }
            (file, marked)
        } else {
            self.verified_copy(i, slot, checked, &folder, control)?
        };
        if restore {
            self.monitor
                .mark_handled(file.id)
                .map_err(|_| Issue::Busy)?;
            #[cfg(test)]
            self.test.cut();
        }
        let ready = Prepared {
            folder,
            target_dir,
            file,
            marked,
            rename,
        };
        self.publish_file(i, slot, ready, control)
    }

    fn verified_copy(
        &mut self,
        i: usize,
        slot: usize,
        checked: OpenFile,
        folder: &Path,
        control: &Control,
    ) -> Result<(OpenFile, bool), Issue> {
        let source = self.book.tasks[i].current().clone();
        let restore = slot == self.book.tasks[i].places.len();
        if self.volumes.available(folder)? < source.size {
            return Err(Issue::NoSpace);
        }
        let file = self.copy(i, slot, &source, folder, control)?;
        #[cfg(test)]
        if self.test.change_source {
            drop(checked);
            fs::write(&source.path, b"modified during transfer").unwrap();
            source.open(0)?;
            panic!("source stamp was ignored");
        }
        source.open(0)?;
        let marked = same_zone(&source.path, &file.0);
        if restore
            && (!marked
                || !self.same_bytes(
                    (&checked.handle, &source.path),
                    (&file.1.handle, &file.0),
                    source.size,
                )?)
        {
            return Err(Issue::Verification);
        }
        Ok((file.1, marked))
    }

    fn publish_file(
        &mut self,
        i: usize,
        slot: usize,
        ready: Prepared,
        control: &Control,
    ) -> Result<(), Issue> {
        let Prepared {
            folder,
            target_dir,
            file,
            marked,
            rename,
        } = ready;
        let dest = self.book.tasks[i].place(slot).folder.clone();
        let leaf = self.book.tasks[i]
            .original
            .path
            .file_name()
            .ok_or(Issue::SourceChanged)?
            .to_owned();
        for n in 0..10000 {
            let path = folder.join(candidate(&leaf, false, NameStyle::KeepBoth, n));
            if path
                .try_exists()
                .map_err(|e| problem(e, &path, Issue::Folder))?
            {
                continue;
            }
            let p = self.book.tasks[i].place_mut(slot);
            p.phase = Phase::Copying;
            p.output = Some(Record {
                path: path.clone(),
                id: file.id,
                size: file.stamp.size,
                modified: file.stamp.modified,
                marked,
            });
            self.persist().map_err(|_| Issue::Journal)?;
            if !control.checkpoint() {
                return Err(Issue::Copy);
            }
            if self.checked_folder(&dest)? != folder {
                return Err(Issue::WrongVolume);
            }
            if volume::directory(&folder, false)? != target_dir {
                return Err(Issue::WrongVolume);
            }
            match file.rename(&path) {
                Ok(()) => {
                    #[cfg(test)]
                    self.test.cut();
                    let task = &mut self.book.tasks[i];
                    task.place_mut(slot).finish();
                    if rename {
                        Self::moved(task, slot);
                    }
                    return Ok(());
                }
                Err(_) if path.try_exists().unwrap_or(false) => continue,
                Err(e) => return Err(problem(e, &path, Issue::Copy)),
            }
        }
        Err(Issue::Folder)
    }

    fn copy(
        &mut self,
        i: usize,
        slot: usize,
        source: &Record,
        folder: &Path,
        control: &Control,
    ) -> Result<(PathBuf, OpenFile), Issue> {
        let temp = folder.join(format!(
            ".oriel-{}-{}-{i}-{slot}.tmp",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let p = self.book.tasks[i].place_mut(slot);
        p.phase = Phase::Copying;
        p.temp = Some(temp.clone());
        p.issue = None;
        self.publish(None);
        if self.retry_save.is_some() {
            return Err(Issue::Journal);
        }
        let mut failed_save = false;
        let copy_problem = |code, path: &Path, creating: bool| {
            if creating && matches!(code, 5 | 0x80070005) {
                Issue::Folder
            } else {
                classify(code, path, Issue::Copy)
            }
        };
        #[cfg(test)]
        if let Some(code) = self.test.create_error {
            return Err(copy_problem(code, &temp, true));
        }
        let result = oriel_ops::copy_tracked(&source.path, &temp, control, &mut |bytes, handle| {
            let p = self.book.tasks[i].place_mut(slot);
            if p.owned.is_none() {
                let Ok(id) = files::handle_id(&handle) else {
                    return false;
                };
                p.owned = Some(id);
                if self.save().is_err() {
                    failed_save = true;
                    control.cancel();
                    return true; // PROGRESS_CANCEL also asks Windows to remove its partial copy.
                }
                #[cfg(test)]
                if self.test.stop_copy {
                    return false;
                }
                #[cfg(test)]
                if let Some(hook) = &self.test.during_copy {
                    hook(control);
                }
            }
            self.progress(i, slot, bytes.min(source.size), Instant::now());
            true
        });
        #[cfg(test)]
        {
            if self.test.stop_copy {
                panic!("simulated loss during copy");
            }
            self.test.cut();
            self.test.after_copy(&temp);
            if let Some(code) = self.test.copy_error {
                return Err(copy_problem(code, &temp, false));
            }
        }
        if failed_save {
            return Err(Issue::Journal);
        }
        result.map_err(|e| {
            copy_problem(
                e.code,
                &e.path,
                self.book.tasks[i].place(slot).owned.is_none(),
            )
        })?;
        let copied = OpenFile::with_access(&temp, DELETE.0 | GENERIC_WRITE.0)
            .map_err(|e| problem(e, &temp, Issue::Copy))?;
        if Some(copied.id) != self.book.tasks[i].place(slot).owned {
            return Err(Issue::Cleanup);
        }
        copied
            .handle
            .sync_all()
            .map_err(|e| problem(e, &temp, Issue::Copy))?;
        #[cfg(test)]
        self.test.cut();
        if copied.stamp.size != source.size {
            return Err(Issue::Verification);
        }
        Ok((temp, copied))
    }

    // The original is only ever disposed here, never during undo. Hold both
    // handles until the disposition has succeeded and the original is closed.
    pub fn remove_original(&mut self, i: usize) -> io::Result<()> {
        self.book.tasks[i].deleting = true;
        if self.persist().is_err() {
            self.book.tasks[i].deleting = false;
            return Ok(());
        }
        let folder = self.book.tasks[i].places[0].folder.clone();
        let primary = self.checked_folder(&folder);
        let t = &self.book.tasks[i];
        let source = &t.original;
        let saved = t.places[0].output.as_ref().unwrap();
        let check = || {
            if primary.as_deref().ok() != saved.path.parent() {
                return Err(Issue::Disconnected);
            }
            let a = source.open(DELETE.0)?;
            let b = saved.open(0).map_err(|e| changed(e, Issue::Verification))?;
            if !saved.marked || !same_zone(&source.path, &saved.path) {
                return Err(Issue::Unmarked);
            }
            if a.id == b.id
                || source.size != saved.size
                || !self.same_bytes(
                    (&a.handle, &source.path),
                    (&b.handle, &saved.path),
                    source.size,
                )?
            {
                return Err(Issue::Verification);
            }
            a.delete_on_close()
                .map_err(|e| problem(e, &source.path, Issue::Cleanup))
        };
        let result = check();
        #[cfg(test)]
        self.test.cut();
        let t = &mut self.book.tasks[i];
        if result == Err(Issue::Disconnected)
            || (result.is_err() && self.shared.stopping.load(Ordering::Acquire))
        {
            t.retry_delete = None;
            return Ok(());
        }
        t.deleting = false;
        t.moved = result.is_ok();
        if result == Err(Issue::Busy) && journal::Retry::schedule(&mut t.retry_delete) {
            return Ok(());
        }
        t.retry_delete = None;
        t.retained = result.err();
        Ok(())
    }

    pub fn resolve_deletion(&mut self, i: usize) {
        let retry = self.book.tasks[i].retry_delete.take();
        let original = self.book.tasks[i].original.clone();
        let Some(parent) = original.path.parent() else {
            return;
        };
        let bound = self.book.bindings.contains_key(parent);
        if bound && self.checked_folder(parent).as_deref() != Ok(parent) {
            return;
        }
        let opened = match files::directory_id(parent) {
            Ok(dir) if dir.volume == original.id.volume => OpenFile::open(&original.path),
            Ok(_) => return,
            Err(e) if !bound && e.kind() == io::ErrorKind::NotFound => return,
            Err(e) => Err(e),
        };
        let (gone, retained) = match opened {
            Ok(file) if file.id != original.id => (true, None),
            Ok(file) => {
                let changed =
                    file.stamp.size != original.size || file.stamp.modified != original.modified;
                (false, changed.then_some(Issue::SourceChanged))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (true, None),
            Err(error) => match problem(error, &original.path, Issue::SourceChanged) {
                Issue::Busy => {
                    self.retry_resolution(i, retry);
                    return;
                }
                Issue::Disconnected => return,
                _ => (false, Some(Issue::SourceChanged)),
            },
        };
        if gone {
            let primary = &self.book.tasks[i].places[0];
            let folder = primary.folder.clone();
            let saved = primary.output.clone().unwrap();
            if self.checked_folder(&folder).as_deref().ok() != saved.path.parent() {
                return;
            }
            match saved.open(0) {
                Err(Issue::Busy) => {
                    self.retry_resolution(i, retry);
                    return;
                }
                Err(Issue::Disconnected) if self.checked_folder(&folder).is_err() => return,
                _ => {}
            }
        }
        let t = &mut self.book.tasks[i];
        t.moved = gone;
        t.retained = retained;
        t.deleting = false;
    }

    fn retry_resolution(&mut self, i: usize, mut retry: Option<journal::Retry>) {
        journal::Retry::schedule(&mut retry);
        self.book.tasks[i].retry_delete = retry;
    }

    pub fn recycle(&mut self, i: usize, slot: usize) -> io::Result<()> {
        let p = &mut self.book.tasks[i].places[slot];
        let previous = p.phase;
        let resuming = previous == Phase::Recycling;
        p.phase = Phase::Recycling;
        if self.persist().is_err() {
            self.book.tasks[i].places[slot].phase = previous;
            return Ok(());
        }
        let folder = self.book.tasks[i].places[slot].folder.clone();
        let resolved = self.checked_folder(&folder);
        let t = &self.book.tasks[i];
        let restored = t.back.as_ref().unwrap().output.as_ref().unwrap();
        let copy = t.places[slot].output.as_ref().unwrap();
        let attempt = || {
            let parent = copy.path.parent().ok_or(Issue::Disconnected)?;
            if resolved.as_deref() != Ok(parent) || files::directory_id(parent).is_err() {
                return Err(Issue::Disconnected);
            }
            let guard = restored.open(0).map_err(|e| changed(e, Issue::Restore))?;
            if resuming && matches!(copy.path.try_exists(), Ok(false)) {
                return Ok(());
            }
            if restored.id == copy.id {
                return Err(Issue::Restore);
            }
            let check = copy.open(0).map_err(|e| changed(e, Issue::ChangedCopy))?;
            if copy.size != restored.size
                || (copy.marked && !same_zone(&restored.path, &copy.path))
                || !self.same_bytes(
                    (&guard.handle, &restored.path),
                    (&check.handle, &copy.path),
                    copy.size,
                )?
            {
                return Err(Issue::ChangedCopy);
            }
            drop(check); // Shell must be able to rename the checked copy.
            let result =
                self.shell
                    .recycle_only(std::slice::from_ref(&copy.path), &mut |_| {}, &|| {
                        self.shared.stopping.load(Ordering::Acquire)
                    });
            match result.first() {
                Some(DeleteResult::Deleted { .. }) => Ok(()),
                Some(DeleteResult::Failed { code, .. }) => {
                    Err(classify(*code, &copy.path, Issue::Recycle))
                }
                _ => Err(Issue::Recycle),
            }
        };
        let result = attempt();
        #[cfg(test)]
        self.test.cut();
        if result.is_err() && self.shared.stopping.load(Ordering::Acquire) {
            return Ok(());
        }
        let p = &mut self.book.tasks[i].places[slot];
        if result == Err(Issue::Busy) {
            p.fail(Issue::Busy);
            return Ok(());
        }
        p.retry = None;
        p.phase = if result.is_ok() {
            Phase::Recycled
        } else {
            Phase::Kept
        };
        p.issue = result.err();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_win32_hresult_does_not_alias_low_bits() {
        let path = Path::new("sample.bin");
        for code in [0x80270020, 0x80270015, 0x10005, 0x80040070] {
            assert_eq!(classify(code, path, Issue::Recycle), Issue::Recycle);
        }
    }

    #[test]
    fn shell_sharing_errors_are_busy() {
        for code in [0x80270027, 0x80270028] {
            assert_eq!(
                classify(code, Path::new("sample.bin"), Issue::Recycle),
                Issue::Busy
            );
        }
    }

    #[test]
    fn hresult_and_win32_busy_and_unplugged() {
        let path = Path::new("sample.bin");
        for code in [5, 32, 33] {
            assert_eq!(classify(code | 0x80070000, path, Issue::Copy), Issue::Busy);
        }
        for code in [15, 21, 55, 433, 1167] {
            assert_eq!(classify(code, path, Issue::Copy), Issue::Disconnected);
        }
    }
}

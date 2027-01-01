//! Keeps the index of a folder on a server. The server can be gone at any time, and one question
//! to it can take a minute. Only the threads of this index wait for that.

use super::*;
use crate::{ErrorKind, FsError};

/// After the share has not answered.
const RETRY: Duration = Duration::from_secs(5 * 60);
/// Between two readings of a share whose server does not report changes.
const POLL: Duration = Duration::from_secs(60 * 60);

/// Nothing counts of a reading in which the share was gone. Otherwise the folders that did not
/// answer would look deleted or empty.
pub(in crate::index::service) fn list_folder(
    job: &Job,
    config: &IndexConfig,
    stop: &CancellationToken,
) -> Option<Vec<Item>> {
    let root = config.roots.as_ref()?.first()?;
    let listed = listing(job, config, stop);
    let share_answers = || ask_whether_to_enter(root).is_ok();
    if is_share_gone(&listed, &job.path, root, share_answers) {
        stop.cancel();
    }
    listed.ok().flatten()
}

fn is_share_gone<T>(
    listed: &Result<Option<T>, FsError>,
    folder: &Path,
    root: &Path,
    share_answers: impl FnOnce() -> bool,
) -> bool {
    match listed {
        Ok(Some(_)) => false,
        // Change reports use lowercase paths. A root asking for a password again must
        // keep its old names even if the report spells it differently.
        Ok(None) | Err(_) if key(folder) == key(root) => true,
        Ok(None) => false,
        Err(error) => match error.kind {
            ErrorKind::AccessDenied => false,
            ErrorKind::NetworkDisconnected => true,
            // Somebody may just have deleted this folder. A drive letter that has lost its share
            // gives the same answer.
            _ => !share_answers(),
        },
    }
}

/// When all folders are read again. `planned` is what was due before and is not done yet.
fn next_refresh(
    now: Instant,
    planned: Option<Instant>,
    is_complete: bool,
    is_watched: bool,
) -> Option<Instant> {
    let wanted = match (is_complete, is_watched) {
        (false, _) => Some(now + RETRY),
        (true, false) => Some(now + POLL),
        (true, true) => None,
    };
    planned.into_iter().chain(wanted).min()
}

/// Soon, but a share that loses changes again and again is not read all the time.
fn refresh_after_missed_changes(now: Instant, last: LastScan, timing: RescanTiming) -> Instant {
    let quiet = now + timing.quiet;
    let rested = last.map(|(end, took)| end + timing.cooldown_after(took));
    rested.map_or(quiet, |rested| rested.max(quiet))
}

impl<R: Fn(IndexEvent)> Worker<'_, R> {
    pub(super) fn follow_share(&mut self) -> Result<Infallible, Stopped> {
        if self.has_index {
            // Searches get the names from the last time before anything asks the server.
            self.load_saved_index(&mut Work::default())?;
        }
        // Without an index the thread would only wake up for a search.
        self.shared.pending.set_dormant(false);
        let mut watcher = None;
        let mut planned = None;
        let mut work = Work {
            refresh: true,
            ..Default::default()
        };
        loop {
            self.go_on()?;
            if work.refresh {
                planned = None;
                if watcher.is_none() {
                    // Before the folders are read, so that no change in between is missed.
                    watcher = self.watch_share();
                }
            }
            let was_complete = self.last_scan.is_some();
            let is_complete = self.read_share(work)?;
            if !is_complete {
                watcher = None;
                // A failed incremental read supersedes any earlier poll or overflow deadline.
                if was_complete {
                    planned = None;
                }
            }
            planned = next_refresh(Instant::now(), planned, is_complete, watcher.is_some());
            work = self.wait_for_share(&mut watcher, &mut planned)?;
        }
    }

    /// Reads all folders or only the changed ones. Returns whether the index is complete: after a
    /// reading in which the share was gone, only a new one of all folders makes it so.
    fn read_share(&mut self, mut work: Work) -> Step<bool> {
        let has_read = self.read_what_is_due(&mut work, false)?;
        self.go_on()?;
        self.shared.pending.finish_own_changes();
        self.finish_round(work.save_now, has_read)?;
        Ok(self.last_scan.is_some())
    }

    /// Returns what is to be read next.
    fn wait_for_share(
        &self,
        watcher: &mut Option<Watcher>,
        planned: &mut Option<Instant>,
    ) -> Step<Work> {
        let save_at = self.save_at().filter(|_| self.is_save_pending);
        let wake_at = planned.iter().copied().chain(save_at).min();
        let pending = &self.shared.pending;
        let mut work = pending.wait(self.timing.batch, wake_at, None);
        if work.stop {
            return Err(Stopped);
        }
        let now = Instant::now();
        let (has_ended, has_overflowed) = pending.take_missed_changes();
        if has_ended {
            *watcher = None;
        }
        // A failed read already scheduled a full retry. Its watcher often fails as well.
        if self.last_scan.is_some() && (has_ended || has_overflowed) {
            let soon = refresh_after_missed_changes(now, self.last_scan, self.timing.rescan);
            *planned = Some(planned.map_or(soon, |planned| planned.min(soon)));
        }
        work.refresh |= work.rebuild || planned.is_some_and(|planned| planned <= now);
        Ok(work)
    }

    /// `None` if the server does not report changes or does not answer.
    fn watch_share(&self) -> Option<Watcher> {
        let root = self.roots[0].clone();
        let (config, pending) = (self.config.clone(), self.shared.pending.clone());
        let (answer, has_started) = mpsc::channel();
        // It is used up by the first answer. Every later failure ends a watcher that has worked.
        let answer = Cell::new(Some(answer));
        let number = pending.begin_watch();
        let watcher = Watcher::start_network(self.roots[0].clone(), move |event| match event {
            WatchEvent::Ready | WatchEvent::Failed { .. } => match answer.take() {
                Some(answer) => {
                    let _ = answer.send(matches!(event, WatchEvent::Ready));
                }
                None => pending.end_watch(number),
            },
            event => note_changes(event, &root, &config.excluded, &pending),
        });
        let watcher = watcher.ok()?;
        has_started.recv().ok()?.then_some(watcher)
    }
}

#[cfg(test)]
mod tests;

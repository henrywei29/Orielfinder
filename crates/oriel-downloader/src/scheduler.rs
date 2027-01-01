use super::*;
use crate::backend::Fetch;
use oriel_downloads::FolderError;
use std::time::Instant;

const IDLE: Duration = Duration::from_secs(2);
pub(super) const CANDIDATE_STABLE: Duration = Duration::from_secs(10);

pub(super) fn retry_delay(tasks: &[Task], current: u64) -> Duration {
    tasks
        .iter()
        .filter_map(|task| match task.phase {
            Phase::RetryAt(at) if at > current => Some(Duration::from_secs(at - current)),
            _ => None,
        })
        .fold(IDLE, Duration::min)
}

impl Queue {
    pub(super) fn wake(&self) -> io::Result<()> {
        wake(&self.state, &self.backend)
    }
}

pub(super) fn wake(shared: &Arc<Mutex<State>>, backend: &Arc<dyn Backend>) -> io::Result<()> {
    let mut state = shared.lock().unwrap();
    if state.stopping {
        return Ok(());
    }
    if state.driving {
        if let Some(worker) = &state.driver {
            worker.thread().unpark();
        }
        return Ok(());
    }
    if !state.pending()
        && (state.guard.is_some() || !state.paths.downloader_queue().try_exists()?)
    {
        return Ok(());
    }
    let shared = shared.clone();
    let backend = backend.clone();
    state.driver = Some(
        thread::Builder::new()
            .name("download-queue".into())
            .spawn(move || drive(shared, backend))?,
    );
    state.driving = true;
    Ok(())
}

fn drive(shared: Arc<Mutex<State>>, backend: Arc<dyn Backend>) {
    let mut retry_copy = Instant::now();
    let mut retry_cleanup = Instant::now();
    loop {
        let mut state = shared.lock().unwrap();
        if state.stopping && state.guard.is_none() {
            break;
        }
        if state.guard.is_none() && !matches!(state.acquire(), Ok(true)) {
            drop(state);
            thread::park_timeout(IDLE);
            continue;
        }
        state = update_handed_off(&shared, state);
        let mut changed = state.collect();
        if changed || state.stopping || Instant::now() >= retry_cleanup {
            changed |= state.cleanup();
            retry_cleanup = Instant::now() + Duration::from_secs(1);
        }
        if !state.stopping && !state.dirty {
            changed |= state.schedule(&shared, backend.as_ref());
        }
        if changed || state.dirty {
            let _ = state.save();
        }
        // Attachment Services is synchronous. A published file still has its
        // durable rename record, so shutdown can leave that check to recovery.
        if !state.pending()
            || state.stopping
                && state
                    .active
                    .values()
                    .all(|run| run.is_checking_attachment())
        {
            state.driving = false;
            break;
        }
        if !state.stopping && !state.dirty && Instant::now() >= retry_copy {
            let pending = state
                .tasks
                .iter()
                .filter(|t| t.phase == Phase::Complete && t.owned.is_some())
                .map(|task| (task.clone(), state.reservations.contains_key(&task.id)))
                .collect::<Vec<_>>();
            if !pending.is_empty() {
                let config = state.config.clone();
                drop(state);
                for (task, reserved) in pending {
                    if reserved {
                        if let (Some(copier), Some(id)) = (&config.copier, task.owned) {
                            if copier.claim(id).is_err() {
                                continue;
                            }
                            shared.lock().unwrap().release_path(task.id);
                        }
                    }
                    if handoff(&config, &task).is_ok() {
                        let mut state = shared.lock().unwrap();
                        if let Ok(task) = state.task(task.id) {
                            task.owned = None;
                            let _ = state.save();
                        }
                    }
                }
                retry_copy = Instant::now() + Duration::from_secs(2);
                continue;
            }
        }
        let delay = if !state.active.is_empty() {
            Duration::from_millis(25)
        } else {
            let now_instant = Instant::now();
            state
                .tasks
                .iter()
                .filter(|t| t.watches_candidate())
                .filter_map(|t| t.candidate_due)
                .map(|due| due.saturating_duration_since(now_instant))
                .fold(retry_delay(&state.tasks, now()), Duration::min)
        };
        drop(state);
        thread::park_timeout(delay);
    }
}

fn update_handed_off<'a>(
    shared: &'a Mutex<State>,
    state: std::sync::MutexGuard<'a, State>,
) -> std::sync::MutexGuard<'a, State> {
    if state.stopping {
        return state;
    }
    let at = Instant::now();
    let polls = state
        .tasks
        .iter()
        .filter_map(|task| task.candidate_poll(at))
        .collect::<Vec<_>>();
    if polls.is_empty() {
        return state;
    }
    let stable_for = state.config.stable_duration();
    let interval = state.config.handed_off_poll();
    drop(state);
    let results = polls
        .into_iter()
        .map(|mut poll| {
            let due = poll.check(Instant::now(), stable_for, interval);
            (poll, due)
        })
        .collect::<Vec<_>>();
    let mut state = shared.lock().unwrap();
    for (poll, due) in results {
        if let Ok(task) = state.task(poll.id) {
            poll.apply(task, due);
        }
    }
    state
}

fn handoff(config: &Config, task: &Task) -> io::Result<()> {
    if let Some(rule) = config.rules.matching(&task.site) {
        let id = task.owned.ok_or(io::ErrorKind::InvalidData)?;
        // Only abandon the copy when the original volume is present.
        if oriel_downloads::directory_id(&task.folder)?.volume != id.volume {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        match File::open(task.path()) {
            Ok(file) => {
                if oriel_downloads::file_id(&file)? != id || file.metadata()?.len() != task.size {
                    return Ok(());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
        let copier = config.copier.as_ref().ok_or(io::ErrorKind::WouldBlock)?;
        copier.submit(&task.path(), id, task.size, task.marked, rule)?;
    }
    Ok(())
}

impl State {
    fn pending(&self) -> bool {
        self.dirty
            || !self.active.is_empty()
            || self.tasks.iter().any(|t| match t.phase {
                Phase::Complete => t.owned.is_some(),
                Phase::HandedOff { .. } => !t.is_handoff_receipt(),
                Phase::Paused | Phase::Failed(_) | Phase::WaitingForBrowser => {
                    t.publishing.is_some() || t.needs_remote_control()
                }
                _ => true,
            })
    }

    fn cleanup(&mut self) -> bool {
        let old_len = self.tasks.len();
        self.tasks.retain_mut(|t| {
            t.phase != Phase::Cancelling
                || self.active.contains_key(&t.id)
                || t.external_id.is_some()
                || (t.owned.is_some() && (t.available().is_err() || t.discard().is_err()))
        });
        self.prune() || self.tasks.len() != old_len
    }

    fn collect(&mut self) -> bool {
        let mut changed = false;
        let external_retry_seconds = self.config.external_retry_seconds();
        for task in &mut self.tasks {
            let Some(run) = self.active.get_mut(&task.id) else {
                continue;
            };
            let Some(result) = run.finish() else { continue };
            self.active.remove(&task.id);
            if self.actions.contains(&task.id) {
                self.run_finished.notify_all();
            }
            changed = true;
            if task.phase == Phase::Complete {
                continue;
            }
            if task.is_remote_cancellation() {
                if task.external_id.is_some() {
                    task.external_retry = now() + 30;
                }
                continue;
            }
            let reason = match result {
                Ok(path) => {
                    if task.complete(path).is_err() {
                        task.phase = Phase::RetryAt(now() + 2);
                    }
                    continue;
                }
                Err(reason) => reason,
            };
            task.publishing = None;
            // A definitive aria2 failure clears the GID before returning. With a
            // GID still present, try status again without releasing its path.
            if matches!(
                reason,
                Failure::ExternalUnavailable | Failure::ExternalAuthentication
            ) || (task.external_id.is_some() && reason != Failure::Stopped)
            {
                task.backend_wait = Some(reason);
                task.external_retry = now() + external_retry_seconds;
                if task.phase == Phase::Downloading {
                    task.phase = Phase::RetryAt(task.external_retry);
                }
                continue;
            }
            if task.needs_remote_control() {
                continue;
            }
            if task.phase != Phase::Downloading {
                continue;
            }
            if reason != Failure::Network {
                task.network_delay = 0;
            }
            task.phase = match reason {
                _ if task.form => Phase::Failed(reason.for_form()),
                Failure::Network => task.retry_network(now()),
                Failure::Stopped => Phase::Queued,
                Failure::Retry(at) => Phase::RetryAt(at),
                Failure::Stale => task.start_over(),
                Failure::AttachmentBlocked => Phase::Failed(reason),
                _ => task.available().err().unwrap_or(Phase::Failed(reason)),
            };
        }
        changed
    }

    fn schedule(&mut self, shared: &Arc<Mutex<State>>, backend: &dyn Backend) -> bool {
        let mut changed = false;
        let mut attached = Vec::new();
        let mut hosts = HashMap::<String, usize>::new();
        for task in &self.tasks {
            if self.active.contains_key(&task.id) {
                *hosts.entry(task.host.clone()).or_default() += 1;
            }
        }
        for task in &mut self.tasks {
            if self.active.len() >= self.config.max_active.clamp(1, 10) {
                break;
            }
            if self.active.contains_key(&task.id) || self.actions.contains(&task.id) {
                continue;
            }
            if task.external_retry > now() || matches!(task.phase, Phase::RetryAt(at) if at > now())
            {
                continue;
            }
            if task.publishing.is_some() {
                changed = true;
                if task.recover_publication(&mut self.active) {
                    continue;
                }
            }
            let controlling = task.needs_remote_control();
            if !controlling && !matches!(task.phase, Phase::Queued | Phase::RetryAt(_)) {
                continue;
            }
            if task.form {
                task.phase = Phase::Failed(Failure::ClickAgain);
                changed = true;
                continue;
            }
            if task.from_browser && task.identity.is_none() {
                task.phase = Phase::WaitingForBrowser;
                changed = true;
                continue;
            }
            let count = hosts.entry(task.host.clone()).or_default();
            if !controlling && *count >= trial::PER_SITE {
                continue;
            }
            changed = true;
            match task.start(
                shared.clone(),
                backend,
                self.config.speed_limit,
                self.config.allow_loopback(),
            ) {
                Ok(run) => {
                    if task.external_id.is_some()
                        && task.name.is_some()
                        && !task.is_remote_cancellation()
                    {
                        attached.push((task.id, task.path()));
                    }
                    self.active.insert(task.id, run);
                    if !controlling {
                        task.phase = Phase::Downloading;
                    }
                    *count += 1;
                }
                Err(phase) => task.phase = phase,
            }
        }
        for (id, path) in attached {
            self.reserve_path(id, path);
        }
        changed
    }
}

impl Task {
    fn needs_remote_control(&self) -> bool {
        self.external_id.is_some()
            && (self.phase == Phase::Cancelling
                || self.phase == Phase::Paused
                    && (!self.external_paused || self.backend_wait.is_some()))
    }

    fn start_over(&mut self) -> Phase {
        match self.discard() {
            Ok(()) => Phase::Queued,
            Err(_) => Phase::Failed(Failure::Denied),
        }
    }

    pub(super) fn retry_network(&mut self, current: u64) -> Phase {
        self.network_delay = (self.network_delay * 2).clamp(30, 300);
        Phase::RetryAt(current + self.network_delay)
    }

    pub(super) fn available(&mut self) -> Result<(), Phase> {
        let offline = Phase::RetryAt(now() + 2);
        let path = oriel_downloads::resolve_folder(&self.folder).map_err(|e| match e {
            FolderError::Network | FolderError::Missing => offline,
            _ => Phase::Failed(Failure::Denied),
        })?;
        let volume = oriel_downloads::directory_id(&path)
            .map_err(|_| offline)?
            .volume;
        if self.volume.is_some_and(|v| v != volume) {
            return Err(offline);
        }
        self.volume = Some(volume);
        self.folder = path;
        Ok(())
    }

    // A crash between rename and the completion record must not download twice.
    fn recover_publication(&mut self, active: &mut HashMap<u64, Box<dyn Running>>) -> bool {
        if let Err(phase) = self.available() {
            self.phase = phase;
            return true;
        }
        let Some(path) = self.publishing.clone() else {
            return false;
        };
        let result = if self.from_browser {
            self.published_file(&path)
                .and_then(|_| Fetch::recover_attachment(path, self.checkpoint.clone()))
                .map(|run| {
                    active.insert(self.id, run);
                    self.phase = Phase::Downloading;
                })
        } else {
            self.complete(path)
        };
        let Err(error) = result else {
            return true;
        };
        if self.part().is_file() {
            self.publishing = None;
            return false;
        }
        if matches!(
            error.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::InvalidData
        ) && matches!(self.part().try_exists(), Ok(false))
            && self.available().is_ok()
        {
            self.reset_part();
            self.phase = Phase::Failed(Failure::Missing);
            return true;
        }
        self.phase = Phase::RetryAt(now() + 2);
        true
    }

    fn start(
        &mut self,
        state: Arc<Mutex<State>>,
        backend: &dyn Backend,
        limit: u64,
        allow_loopback: bool,
    ) -> Result<Box<dyn Running>, Phase> {
        #[cfg(not(test))]
        let _ = allow_loopback;
        let cancelling = self.is_remote_cancellation();
        if !cancelling {
            self.available()?;
        }
        // Before opening a connection, because a link may work only once.
        if matches!(self.backend, Selection::BuiltIn) && self.checkpoint.is_empty() {
            self.skip_foreign_parts()
                .map_err(|_| Phase::Failed(Failure::Denied))?;
        }
        let expired = Phase::Failed(Failure::Expired);
        let url = if cancelling {
            String::new()
        } else {
            self.plain_link().ok_or(expired)?
        };
        let work = Work {
            id: self.id,
            url,
            part: self.part(),
            name: self.hint.clone(),
            limit,
            checkpoint: self.checkpoint.clone(),
            replacing: self.replacing,
            identity: self.identity.clone(),
            trial: None,
            state,
            #[cfg(test)]
            allow_loopback,
        };
        if cancelling {
            return match &self.backend {
                Selection::Aria2(remote) => remote.start(work).map_err(|_| Phase::Cancelling),
                _ => Err(Phase::Cancelling),
            };
        }
        let backend = self.backend.backend(backend);
        let run = if self.checkpoint.is_empty() && self.external_id.is_none() {
            backend.submit(work)
        } else {
            backend.resume(work)
        };
        run.map_err(|_| Phase::Failed(Failure::Io))
    }
}

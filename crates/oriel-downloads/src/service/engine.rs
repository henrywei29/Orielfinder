use super::*;
use std::{collections::HashSet, time::Duration};
use volume::{directory, Roots, Volumes};

const EJECT_TIMEOUT: Duration = Duration::from_secs(10);

enum Confirmation {
    Automatic(FileId),
    Manual(FileId),
}

pub(super) struct Engine {
    pub paths: AppPaths,
    pub monitor: Monitor,
    pub shell: Arc<dyn ShellOps>,
    pub shared: Arc<Shared>,
    pub volumes: Box<dyn Volumes>,
    pub roots: Roots,
    pub book: Book,
    pub days: u32,
    pub(super) retry_save: Option<(Instant, usize)>,
    pub(super) manual: Option<HashSet<FileId>>,
    pub(super) last_progress: Option<Instant>,
    pending_ack: Vec<Confirmation>,
    deferred: Vec<Download>,
    reserved_downloads: Vec<Download>,
    history_full: bool,
    offline: HashSet<(FileId, usize)>,
    #[cfg(test)]
    pub test: tests::Faults,
}

fn offline_places(book: &Book) -> HashSet<(FileId, usize)> {
    book.tasks
        .iter()
        .flat_map(|task| {
            task.places
                .iter()
                .chain(&task.back)
                .enumerate()
                .filter(|(_, place)| place.phase == Phase::Offline)
                .map(|(slot, _)| (task.original.id, slot))
        })
        .collect()
}

impl Engine {
    pub fn new(
        paths: AppPaths,
        monitor: Monitor,
        shell: Arc<dyn ShellOps>,
        shared: Arc<Shared>,
        volumes: Box<dyn Volumes>,
        days: u32,
    ) -> io::Result<Self> {
        let mut book = Book::load(&paths)?;
        book.prune(days);
        let roots = volumes.roots();
        Ok(Self {
            paths,
            monitor,
            shell,
            shared,
            volumes,
            roots,
            offline: offline_places(&book),
            book,
            days,
            retry_save: None,
            manual: None,
            last_progress: None,
            pending_ack: Vec::new(),
            deferred: Vec::new(),
            reserved_downloads: Vec::new(),
            history_full: false,
            #[cfg(test)]
            test: Default::default(),
        })
    }

    pub fn run(&mut self, rx: Receiver<Command>, mut rules: Rules) -> io::Result<()> {
        self.reconcile(&rules)?;
        loop {
            if self.shared.stopping.load(Ordering::Acquire) {
                break;
            }
            self.check_ejections(Instant::now(), &rules)?;
            if self.retry_save.is_some_and(|(at, _)| Instant::now() >= at) && self.save().is_ok() {
                self.reconcile(&rules)?;
            }
            let command = match rx.try_recv() {
                Ok(cmd) => cmd,
                Err(_) if self.step()? => continue,
                Err(_) => {
                    let Some(delay) = self.delay() else {
                        self.command(rx.recv().map_err(|_| stopped())?, &mut rules)?;
                        continue;
                    };
                    match rx.recv_timeout(delay) {
                        Ok(cmd) => cmd,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if self.expiry_delay() != Some(Duration::ZERO) {
                                continue;
                            }
                            Command::History(self.days)
                        }
                        Err(_) => break,
                    }
                }
            };
            self.command(command, &mut rules)?;
        }
        Ok(())
    }

    fn selected(&self, task: &Task) -> bool {
        self.manual
            .as_ref()
            .is_none_or(|ids| ids.contains(&task.original.id))
            && !self.shared.reserved(&task.current().path)
    }

    fn eject_deadline(&self) -> Option<Instant> {
        self.shared
            .ejecting
            .lock()
            .unwrap()
            .values()
            .min()
            .map(|start| *start + EJECT_TIMEOUT)
    }

    pub(super) fn check_ejections(&mut self, now: Instant, rules: &Rules) -> io::Result<()> {
        if self.eject_deadline().is_some_and(|due| due <= now) {
            self.shared
                .ejecting
                .lock()
                .unwrap()
                .retain(|_, start| *start + EJECT_TIMEOUT > now);
            self.refresh(rules)?;
        }
        Ok(())
    }

    pub(super) fn delay(&self) -> Option<Duration> {
        let mut next = self.retry_save.map(|(at, _)| at);
        if next.is_none() {
            for task in self
                .book
                .tasks
                .iter()
                .filter(|t| self.selected(t) && t.ended.is_none())
            {
                if let Some(retry) = task.retry_delete {
                    next = Some(next.map_or(retry.due, |at| at.min(retry.due)));
                }
                if task.deleting {
                    continue;
                }
                for p in task.places.iter().chain(&task.back) {
                    if let Some(retry) = p.retry {
                        if p.phase == Phase::Waiting
                            || (p.temp.is_some()
                                && matches!(p.phase, Phase::Cancelled | Phase::Paused))
                        {
                            next = Some(next.map_or(retry.due, |at| at.min(retry.due)));
                        }
                    }
                }
            }
        }
        let delay = next
            .into_iter()
            .chain(self.eject_deadline())
            .min()
            .map(|at| at.saturating_duration_since(Instant::now()));
        self.expiry_delay().into_iter().chain(delay).min()
    }

    fn expiry_delay(&self) -> Option<std::time::Duration> {
        let first = self.book.tasks.iter().filter_map(|t| t.ended).min()?;
        let expires = first.saturating_add(u64::from(self.days.clamp(1, 90)) * 86400);
        Some(std::time::Duration::from_secs(
            expires.saturating_sub(journal::now()),
        ))
    }

    pub(super) fn command(&mut self, cmd: Command, rules: &mut Rules) -> io::Result<()> {
        match cmd {
            Command::Inbox => self.monitor.inbox(),
            Command::Claim(id, reply) => {
                let result = self.monitor.mark_handled(id);
                if result.is_ok() {
                    self.reserved_downloads.retain(|item| item.id != id);
                    self.deferred.retain(|item| item.id != id);
                    // The monitor may already have sent this identity before the claim.
                    while let Ok(item) = self.monitor.downloads.try_recv() {
                        if item.id != id {
                            self.accept(item)?;
                        }
                    }
                }
                let _ = reply.send(result);
                Ok(())
            }
            Command::PathReleased => {
                for item in std::mem::take(&mut self.reserved_downloads) {
                    self.accept(item)?;
                }
                Ok(())
            }
            Command::BuiltIn(item, reply) => {
                let known = self.book.tasks.iter().any(|task| task.includes(item.id));
                let result = if known {
                    self.persist()
                } else {
                    self.enqueue(item, true).and_then(|accepted| {
                        if accepted && self.retry_save.is_none() {
                            Ok(())
                        } else {
                            Err(io::Error::other("download handoff pending"))
                        }
                    })
                };
                let _ = reply.send(result);
                Ok(())
            }
            Command::Organize(items) => {
                let mut rejected = Vec::new();
                for item in items {
                    let path = item.path.clone();
                    if self.shared.reserved(&path) || !self.enqueue(item, true)? {
                        rejected.push(path);
                    }
                }
                if !rejected.is_empty() {
                    self.shared
                        .update(|v| v.events.push(Event::NotOrganized(rejected)));
                }
                Ok(())
            }
            Command::Incoming => {
                while let Ok(item) = self.monitor.downloads.try_recv() {
                    self.accept(item)?;
                }
                Ok(())
            }
            Command::Action(id, target, action) => self.apply(id, target, action),
            Command::Volumes => self.refresh(rules),
            Command::Ejecting => Ok(()),
            Command::Reselect(folder) => {
                self.book.bindings.remove(&folder);
                for task in &mut self.book.tasks {
                    if self
                        .manual
                        .as_ref()
                        .is_some_and(|ids| !ids.contains(&task.original.id))
                    {
                        continue;
                    }
                    for p in &mut task.places {
                        if p.folder == folder
                            && matches!(p.phase, Phase::Failed | Phase::Offline)
                            && p.temp.is_none()
                            && p.output.is_none()
                        {
                            p.phase = Phase::Waiting;
                        }
                    }
                }
                self.reconcile(rules)
            }
            Command::Rules(new) => {
                self.monitor.set_rules(new.clone())?;
                *rules = new;
                self.reconcile(rules)
            }
            Command::Pause(value) => self.monitor.set_paused(value),
            Command::History(days) => {
                self.days = days;
                self.book.prune(days);
                self.retry_deferred()?;
                self.publish(None);
                Ok(())
            }
            Command::Stop => Ok(()),
        }
    }

    // Called by the timer and at journal boundaries. Never unwind inside CopyFileEx.
    pub(super) fn save(&mut self) -> io::Result<()> {
        if let Err(error) = self.book.save(&self.paths) {
            let attempt = self.retry_save.map_or(0, |(_, n)| n);
            if attempt == 0 {
                self.shared.update(|v| {
                    v.journal_failed = true;
                    v.events.push(Event::StorageError);
                });
            }
            let delay = [1, 5, 30][attempt.min(2)];
            self.retry_save = Some((Instant::now() + Duration::from_secs(delay), attempt + 1));
            return Err(error);
        }
        if self.retry_save.take().is_some() {
            self.shared.update(|v| v.journal_failed = false);
        }
        for confirmation in self.pending_ack.drain(..) {
            // The monitor retains and retries its own unsaved acknowledgements.
            let _ = match confirmation {
                Confirmation::Automatic(id) => self.monitor.acknowledge(id),
                Confirmation::Manual(id) => self.monitor.mark_handled(id),
            };
        }
        Ok(())
    }

    pub fn persist(&mut self) -> io::Result<()> {
        if self.retry_save.is_some() {
            return Err(io::Error::other("download journal pending"));
        }
        self.save()?;
        #[cfg(test)]
        self.test.cut();
        Ok(())
    }

    pub fn publish(&mut self, completed: Option<usize>) {
        let _ = self.persist();
        let mut alerts = Vec::new();
        let offline = offline_places(&self.book);
        if !offline.is_subset(&self.offline) {
            alerts.push(Event::Offline);
        }
        self.offline = offline;
        let mut tasks = Vec::with_capacity(self.book.tasks.len());
        for t in &mut self.book.tasks {
            let snapshot = t.snapshot();
            if !t.notified_failure && t.needs_attention() {
                alerts.push(Event::NeedsAttention(Box::new(snapshot.clone())));
                t.notified_failure = true;
            }
            tasks.push(snapshot);
        }
        // Both control and publication take active before view.
        let active = self.shared.active.lock().unwrap();
        if let Some(copy) = active.as_ref().filter(|a| a.control.paused()) {
            copy.show_pause(&mut tasks);
        }
        self.shared.update(|view| {
            view.events.extend(alerts);
            if let Some(i) = completed {
                view.events
                    .push(Event::Completed(Box::new(tasks[i].clone())));
            }
            view.tasks = tasks;
        });
    }

    fn retry_deferred(&mut self) -> io::Result<()> {
        for item in std::mem::take(&mut self.deferred) {
            self.accept(item)?;
        }
        self.history_full = !self.deferred.is_empty();
        Ok(())
    }

    pub fn accept(&mut self, item: Download) -> io::Result<()> {
        if self.shared.reserved(&item.path) {
            self.reserved_downloads.push(item);
            return Ok(());
        }
        self.enqueue(item, false).map(|_| ())
    }

    fn enqueue(&mut self, item: Download, manual: bool) -> io::Result<bool> {
        if self.deferred.iter().any(|d| d.id == item.id) {
            return Ok(false);
        }
        let original = Record {
            path: item.path.clone(),
            id: item.id,
            size: item.size,
            modified: item.modified,
            marked: item.marked,
        };
        let Some(parent) = original.path.parent() else {
            return Ok(false);
        };
        if manual && (directory(parent, false).is_err() || original.open(0).is_err()) {
            return Ok(false);
        }
        let mut replaced = None;
        if let Some(index) = self.book.tasks.iter().position(|t| t.includes(item.id)) {
            if manual {
                if !self.book.tasks[index].fully_undone() {
                    return Ok(false);
                }
                replaced = Some(self.book.tasks.remove(index));
            } else {
                self.pending_ack.push(Confirmation::Automatic(item.id));
                self.publish(None);
                return Ok(false);
            }
        }
        let places = self.rule_places(&item.rule, &original, parent);
        self.book.tasks.push(Task {
            original,
            places,
            moved: false,
            deleting: false,
            retry_delete: None,
            notified_failure: false,
            retained: None,
            back: None,
            ended: None,
        });
        let accepted = self.book.make_room()?;
        if accepted {
            if let Some(ids) = &mut self.manual {
                ids.insert(item.id);
            }
            self.history_full = !self.deferred.is_empty();
            self.pending_ack.push(if manual {
                Confirmation::Manual(item.id)
            } else {
                Confirmation::Automatic(item.id)
            });
        } else {
            self.book.tasks.pop();
            if let Some(old) = replaced {
                self.book.tasks.push(old);
            }
            if !self.history_full {
                self.history_full = true;
                self.shared.update(|v| v.events.push(Event::HistoryFull));
            }
            if !manual {
                self.deferred.push(item);
            }
        }
        self.publish(None);
        Ok(accepted)
    }

    fn rule_places(&mut self, rule: &crate::Rule, original: &Record, parent: &Path) -> Vec<Place> {
        let home = files::directory_id(parent).ok();
        let _ = self.book.resolve(parent, &self.roots);
        let mut seen = Vec::new();
        let mut places = Vec::new();
        for folder in rule.folders() {
            let mut place = Place::new(folder.clone());
            match self.book.resolve(folder, &self.roots) {
                Err(issue) => place.fail(issue),
                Ok(path) => {
                    if let Ok(id) = directory(&path, false) {
                        if seen.contains(&id) {
                            continue;
                        }
                        seen.push(id);
                        if Some(id) == home && original.open(0).is_ok() {
                            place.output = Some(original.clone());
                            place.finish();
                        }
                    }
                }
            }
            places.push(place);
        }
        places
    }

    pub fn refresh(&mut self, rules: &Rules) -> io::Result<()> {
        self.roots = self.volumes.roots();
        self.shared
            .ejecting
            .lock()
            .unwrap()
            .retain(|root, _| self.roots.contains_key(root));
        self.reconcile(rules)
    }

    fn reconcile(&mut self, rules: &Rules) -> io::Result<()> {
        let mut wrong = Vec::new();
        for folder in rules.entries().iter().flat_map(|r| r.folders()) {
            if self.book.resolve(folder, &self.roots) == Err(Issue::WrongVolume) {
                wrong.push(folder.clone());
            }
        }
        self.shared.view.lock().unwrap().wrong = wrong;
        if self.retry_save.is_some() {
            self.publish(None);
            return Ok(());
        }
        for i in 0..self.book.tasks.len() {
            let task = &self.book.tasks[i];
            if !self.selected(task) {
                continue;
            }
            let deleting = task.deleting;
            let count = if deleting {
                1
            } else {
                task.places.len() + usize::from(task.back.is_some())
            };
            for slot in 0..count {
                let location = self.update_place_paths(i, slot);
                if !deleting {
                    self.reconcile_place(i, slot, location);
                }
            }
            if deleting
                && self.book.tasks[i]
                    .retry_delete
                    .is_none_or(|r| r.due <= Instant::now())
            {
                self.resolve_deletion(i);
            }
        }
        self.publish(None);
        Ok(())
    }

    fn update_place_paths(&mut self, i: usize, slot: usize) -> Result<(), Issue> {
        let folder = self.book.tasks[i].place(slot).folder.clone();
        let path = self.book.resolve(&folder, &self.roots)?;
        let p = self.book.tasks[i].place_mut(slot);
        for name in p
            .temp
            .iter_mut()
            .chain(p.output.iter_mut().map(|r| &mut r.path))
        {
            if let Some(leaf) = name.file_name() {
                *name = path.join(leaf);
            }
        }
        Ok(())
    }

    fn reconcile_place(&mut self, i: usize, slot: usize, location: Result<(), Issue>) {
        let task = &self.book.tasks[i];
        if self
            .shared
            .blocked(&[&task.current().path, &task.place(slot).folder])
        {
            return;
        }
        let p = self.book.tasks[i].place_mut(slot);
        if p.retry.is_some_and(|r| r.due > Instant::now())
            || (p.phase == Phase::Failed && p.issue == Some(Issue::Busy))
        {
            return;
        }
        if p.temp.is_some() && matches!(p.phase, Phase::Cancelled | Phase::Paused) {
            // A pending cleanup must never reactivate a cancelled transfer.
            p.issue = match location {
                Ok(()) => super::transfer::cleanup_inactive(p),
                Err(issue) => Some(issue),
            };
        } else if matches!(p.phase, Phase::Offline | Phase::Copying) || p.temp.is_some() {
            match location {
                Ok(()) => self.recover(i, slot),
                Err(issue) => p.fail(issue),
            }
        }
    }

    pub fn apply(&mut self, id: FileId, target: Option<usize>, action: Action) -> io::Result<()> {
        let Some(task) = self.book.tasks.iter_mut().find(|t| t.original.id == id) else {
            return Ok(());
        };
        if let Some(ids) = &mut self.manual {
            ids.insert(id);
        }
        if action == Action::Retry
            && task.retained == Some(Issue::Busy)
            && target.is_none_or(|slot| slot == 0)
            && task.back.is_none()
        {
            task.retained = None;
            task.ended = None;
        }
        if let Some(back) = &mut task.back {
            if action == Action::Retry {
                for p in &mut task.places {
                    if p.phase == Phase::Failed && p.issue == Some(Issue::Busy) {
                        task.notified_failure = false;
                        p.phase = Phase::Waiting;
                    }
                }
            }
            if action == Action::Retry && back.phase == Phase::Failed {
                task.notified_failure = false;
                back.phase = Phase::Waiting;
                back.retry = None;
                back.issue = None;
                task.ended = None;
            }
        } else {
            for (slot, p) in task.places.iter_mut().enumerate() {
                if target.is_some_and(|j| j != slot) {
                    continue;
                }
                let command = if action == Action::Undo {
                    Action::Cancel
                } else {
                    action
                };
                if command == Action::Pause
                    && p.phase == Phase::Offline
                    && self
                        .shared
                        .ejecting
                        .lock()
                        .unwrap()
                        .keys()
                        .any(|root| volume::on_drive(&p.folder, root))
                {
                    continue;
                }
                if !p.phase.allows(command) {
                    continue;
                }
                if command == Action::Retry {
                    task.notified_failure = false;
                }
                if command == Action::Retry || p.temp.is_none() {
                    p.retry = None;
                }
                p.phase = match command {
                    Action::Resume | Action::Retry => Phase::Waiting,
                    Action::Pause => Phase::Paused,
                    _ => Phase::Cancelled,
                };
                p.issue = None;
                task.ended = None;
            }
            if action == Action::Undo {
                if !task.deleting {
                    task.retry_delete = None;
                }
                task.back = Some(Place::new(task.original.path.parent().unwrap().to_owned()));
                task.ended = None;
            }
        }
        self.publish(None);
        Ok(())
    }

    fn next(&self) -> Option<(usize, usize)> {
        let mut waiting = None;
        for (i, t) in self
            .book
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| self.selected(t) && t.ended.is_none() && !t.deleting)
        {
            if let Some(back) = &t.back {
                if back.ready() {
                    return Some((i, t.places.len()));
                }
                continue;
            }
            if let Some(slot) = t.places.iter().position(Place::ready) {
                if slot == 0 && !t.anchored() && self.same_volume(t, &t.places[0].folder) {
                    return Some((i, slot));
                }
                waiting.get_or_insert((i, slot));
            }
        }
        waiting
    }

    pub fn same_volume(&self, t: &Task, folder: &Path) -> bool {
        #[cfg(test)]
        if self.test.cross {
            return false;
        }
        let Some((serial, _)) = self.book.bindings.get(folder) else {
            return false;
        };
        self.roots
            .iter()
            .any(|(root, id)| *id == Some(*serial) && t.current().path.starts_with(root))
    }

    pub fn step(&mut self) -> io::Result<bool> {
        if self.retry_save.is_some() {
            return Ok(false);
        }
        if let Some((i, slot)) = self.next() {
            self.run_transfer(i, slot)?;
            self.publish(None);
            return Ok(true);
        }
        for i in 0..self.book.tasks.len() {
            let t = &self.book.tasks[i];
            if !self.selected(t) || t.ended.is_some() {
                continue;
            }
            let advanced = if t.deleting {
                self.resolve_pending_deletion(i)
            } else {
                self.cleanup_pending_temp(i) || self.recycle_next(i)? || self.delete_if_ready(i)?
            };
            if advanced {
                self.publish(None);
                return Ok(true);
            }
            if self.finish_if_ready(i)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn run_transfer(&mut self, i: usize, slot: usize) -> io::Result<()> {
        let control = Arc::new(Control::default());
        let id = self.book.tasks[i].original.id;
        let task = &self.book.tasks[i];
        let source = task.current().path.clone();
        let dest = task.place(slot).folder.clone();
        let target = self.book.resolve(&dest, &self.roots).unwrap_or(dest);
        let paths = [source, target];
        *self.shared.active.lock().unwrap() = Some(Active {
            id,
            slot,
            paths: paths.clone(),
            control: control.clone(),
        });
        let listeners = self.listen_for_eject(&paths);
        let result = if self.shared.stopping.load(Ordering::Acquire)
            || self.shared.blocked(&paths)
            || self.shared.reserved(&paths[0])
        {
            Ok(())
        } else {
            self.transfer(i, slot, &control)
        };
        self.finish_transfer(i, slot, &paths);
        // Dropping a listener may join its query-remove callback. Signal release
        // first or that callback will still be waiting for us.
        drop(listeners);
        result
    }

    fn listen_for_eject(&self, paths: &[PathBuf]) -> Vec<Box<dyn Send>> {
        let mut listeners = Vec::new();
        if let Some(protect) = self.shared.protect.filter(|_| !self.shared.blocked(paths)) {
            for root in self
                .roots
                .keys()
                .filter(|r| paths.iter().any(|p| volume::on_drive(p, r)))
            {
                let shared = self.shared.clone();
                let drive = root.clone();
                if let Some(listener) =
                    protect(root, Box::new(move |timeout| shared.eject(&drive, timeout)))
                {
                    listeners.push(listener);
                }
            }
        }
        listeners
    }

    fn finish_transfer(&mut self, i: usize, slot: usize, paths: &[PathBuf]) {
        let mut active = self.shared.active.lock().unwrap();
        let place = self.book.tasks[i].place_mut(slot);
        if self.shared.blocked(paths)
            && matches!(place.phase, Phase::Waiting | Phase::Copying | Phase::Paused)
        {
            place.fail(Issue::Disconnected);
        }
        *active = None;
        self.shared.released.notify_all();
    }

    fn resolve_pending_deletion(&mut self, i: usize) -> bool {
        if self.book.tasks[i]
            .retry_delete
            .is_none_or(|r| r.due > Instant::now())
        {
            return false;
        }
        self.resolve_deletion(i);
        true
    }

    fn cleanup_pending_temp(&mut self, i: usize) -> bool {
        let Some(p) = self.book.tasks[i].places.iter_mut().find(|p| {
            matches!(p.phase, Phase::Paused | Phase::Cancelled)
                && p.temp.is_some()
                && p.retry.is_some_and(|r| r.due <= Instant::now())
        }) else {
            return false;
        };
        p.issue = super::transfer::cleanup_inactive(p);
        true
    }

    fn recycle_next(&mut self, i: usize) -> io::Result<bool> {
        let t = &self.book.tasks[i];
        let Some(back) = t.back.as_ref().filter(|b| b.phase == Phase::Done) else {
            return Ok(false);
        };
        let restored = back.output.as_ref().unwrap().id;
        let Some(slot) = t.places.iter().position(|p| {
            (matches!(p.phase, Phase::Done | Phase::Recycling) || p.ready())
                && p.output.as_ref().is_some_and(|o| o.id != restored)
        }) else {
            return Ok(false);
        };
        self.recycle(i, slot)?;
        Ok(true)
    }

    fn delete_if_ready(&mut self, i: usize) -> io::Result<bool> {
        let t = &self.book.tasks[i];
        if t.back.is_some()
            || t.retry_delete.is_some_and(|r| r.due > Instant::now())
            || t.moved
            || t.anchored()
            || t.retained.is_some()
            || t.places[0].phase != Phase::Done
        {
            return Ok(false);
        }
        self.remove_original(i)?;
        Ok(true)
    }

    fn finish_if_ready(&mut self, i: usize) -> io::Result<bool> {
        let t = &mut self.book.tasks[i];
        if t.deleting {
            return Ok(false);
        }
        if let Some(back) = &t.back {
            if back.phase != Phase::Done {
                return Ok(false);
            }
        } else if t.retry_delete.is_some_and(|r| r.due > Instant::now())
            || t.places
                .iter()
                .any(|p| !matches!(p.phase, Phase::Done | Phase::Cancelled))
        {
            return Ok(false);
        }
        if t.places
            .iter()
            .any(|p| p.temp.is_some() || matches!(p.phase, Phase::Waiting | Phase::Failed))
        {
            return Ok(false);
        }
        t.ended = Some(journal::now());
        self.publish(Some(i));
        self.retry_deferred()?;
        Ok(true)
    }
}

impl Task {
    fn includes(&self, id: FileId) -> bool {
        self.original.id == id
            || self
                .places
                .iter()
                .chain(&self.back)
                .any(|p| p.output.as_ref().is_some_and(|f| f.id == id))
    }

    fn fully_undone(&self) -> bool {
        self.ended.is_some()
            && self.back.as_ref().is_some_and(|p| p.phase == Phase::Done)
            && self.places.iter().all(|p| {
                matches!(
                    p.phase,
                    Phase::Recycled | Phase::Returned | Phase::Cancelled
                ) || (p.phase == Phase::Done
                    && p.output.as_ref().is_some_and(|f| f.id == self.original.id))
            })
    }

    pub fn needs_attention(&self) -> bool {
        if self.deleting || self.retry_delete.is_some() {
            return false;
        }
        let mut failed = false;
        for p in self.places.iter().chain(&self.back) {
            match p.phase {
                Phase::Waiting
                | Phase::Copying
                | Phase::Recycling
                | Phase::Paused
                | Phase::Offline => return false,
                Phase::Failed => failed = true,
                _ => {}
            }
        }
        failed
    }

    pub fn anchored(&self) -> bool {
        self.places.iter().any(|p| {
            self.original.path.parent() == Some(&p.folder)
                || p.output.as_ref().is_some_and(|f| f.id == self.original.id)
        })
    }
}

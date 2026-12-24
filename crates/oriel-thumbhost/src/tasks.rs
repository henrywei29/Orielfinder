//! Worker-side request bookkeeping (spec 13 § 消息类型与语义): admission with the
//! `maxCancelledId` rule, per-task 7 s deadline, `cancel` / `cancel-batch`. Pure.
use oriel_shell::thumbs::protocol::{ErrorCode, Gen, WORKER_TASK_TIMEOUT_MS};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

struct Entry {
    deadline: Instant,
    started: bool,
    cancelled: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Finish {
    /// Send the task's own result.
    Send,
    /// The task was cancelled while running: send `err cancelled`.
    Cancelled,
    /// A reply was already sent (timeout / cancel before start): send nothing.
    Gone,
}

#[derive(Default)]
pub struct Tasks {
    max_cancelled: u64,
    queue: VecDeque<Gen>,
    entries: HashMap<u64, Entry>,
    completed: u64,
    pub stopped: bool,
}

impl Tasks {
    pub fn timeout() -> Duration {
        Duration::from_millis(WORKER_TASK_TIMEOUT_MS)
    }

    /// Registers a `gen`. Errors are replied immediately by the caller.
    pub fn admit(&mut self, gen: Gen, now: Instant) -> Result<(), ErrorCode> {
        if gen.id <= self.max_cancelled {
            return Err(ErrorCode::CancelledPreStart);
        }
        if self.entries.contains_key(&gen.id) {
            return Err(ErrorCode::Internal("DuplicateId".into()));
        }
        self.entries.insert(
            gen.id,
            Entry {
                deadline: now + Self::timeout(),
                started: false,
                cancelled: false,
            },
        );
        // 13 re-checks after registration. Admission and cancel-batch run on the same read
        // loop here, so this cannot trigger; it is kept for parity with the protocol.
        if gen.id <= self.max_cancelled {
            self.entries.remove(&gen.id);
            return Err(ErrorCode::CancelledPostRegister);
        }
        self.queue.push_back(gen);
        Ok(())
    }

    /// Next queued task for a generator thread.
    pub fn take(&mut self) -> Option<Gen> {
        let gen = self.queue.pop_front()?;
        if let Some(entry) = self.entries.get_mut(&gen.id) {
            entry.started = true;
        }
        Some(gen)
    }

    fn cancel_one(&mut self, id: u64) -> Option<u64> {
        let entry = self.entries.get_mut(&id)?;
        if entry.started {
            entry.cancelled = true; // the running task reports `err cancelled` itself
            None
        } else {
            self.entries.remove(&id);
            self.queue.retain(|g| g.id != id);
            Some(id)
        }
    }

    /// Returns the id when `err cancelled` must be sent now (task had not started).
    pub fn cancel(&mut self, id: u64) -> Option<u64> {
        self.cancel_one(id)
    }

    /// Raises `maxCancelledId` to `max(cur, max_id)` and cancels ids in `[min_id, max_id]`.
    /// Returns ids that need an immediate `err cancelled`.
    pub fn cancel_batch(&mut self, min_id: u64, max_id: u64) -> Vec<u64> {
        self.max_cancelled = self.max_cancelled.max(max_id);
        let mut ids: Vec<u64> = self
            .entries
            .keys()
            .copied()
            .filter(|id| (min_id..=max_id).contains(id))
            .collect();
        ids.sort_unstable();
        ids.into_iter()
            .filter_map(|id| self.cancel_one(id))
            .collect()
    }

    /// Tasks past their 7 s deadline: removed now, `err cancelled` sent by the caller.
    pub fn expire(&mut self, now: Instant) -> Vec<u64> {
        let mut ids: Vec<u64> = self
            .entries
            .iter()
            .filter(|(_, e)| now >= e.deadline)
            .map(|(&id, _)| id)
            .collect();
        ids.sort_unstable();
        for id in &ids {
            self.entries.remove(id);
        }
        self.queue.retain(|g| !ids.contains(&g.id));
        ids
    }

    /// Whether a running task should still write its output.
    pub fn is_live(&self, id: u64) -> bool {
        self.entries.get(&id).is_some_and(|e| !e.cancelled)
    }

    pub fn finish(&mut self, id: u64, succeeded: bool) -> Finish {
        match self.entries.remove(&id) {
            None => Finish::Gone,
            Some(e) if e.cancelled => Finish::Cancelled,
            Some(_) => {
                if succeeded {
                    self.completed += 1;
                }
                Finish::Send
            }
        }
    }

    pub fn completed(&self) -> u64 {
        self.completed
    }

    #[cfg(test)]
    pub fn has_entries(&self) -> bool {
        !self.entries.is_empty()
    }

    #[cfg(test)]
    pub fn queued(&self) -> bool {
        !self.queue.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gen(id: u64) -> Gen {
        Gen {
            id,
            path: "p".into(),
            size: 96,
            mode: String::new(),
            is_cloud_only: false,
            apply_exif: true,
            theme: String::new(),
            dpi: 96,
            cache_path: "c".into(),
            file_size: 0,
            mtime: 0,
        }
    }

    #[test]
    fn cancel_batch_raises_max_and_pre_start_rejects() {
        let now = Instant::now();
        let mut t = Tasks::default();
        for id in 1..=4 {
            t.admit(gen(id), now).unwrap();
        }
        assert_eq!(t.take().unwrap().id, 1); // 1 running
        assert_eq!(t.cancel_batch(0, 3), vec![2, 3]); // queued ones replied now
        assert!(!t.is_live(1));
        assert_eq!(t.finish(1, true), Finish::Cancelled);
        assert_eq!(t.take().unwrap().id, 4);
        assert_eq!(t.admit(gen(3), now), Err(ErrorCode::CancelledPreStart));
        assert_eq!(t.admit(gen(2), now), Err(ErrorCode::CancelledPreStart));
        // max never decreases
        assert_eq!(t.cancel_batch(0, 1), Vec::<u64>::new());
        assert_eq!(t.admit(gen(3), now), Err(ErrorCode::CancelledPreStart));
        t.admit(gen(5), now).unwrap();
        assert_eq!(t.finish(4, true), Finish::Send);
        assert_eq!(t.completed(), 1);
        assert_eq!(
            t.admit(gen(5), now),
            Err(ErrorCode::Internal("DuplicateId".into()))
        );
    }

    #[test]
    fn single_cancel_and_deadlines() {
        let now = Instant::now();
        let mut t = Tasks::default();
        t.admit(gen(10), now).unwrap();
        t.admit(gen(11), now + Duration::from_secs(1)).unwrap();
        assert_eq!(t.cancel(11), Some(11)); // not started
        assert_eq!(t.cancel(99), None);
        assert_eq!(t.take().unwrap().id, 10);
        assert!(t.take().is_none());
        assert_eq!(t.cancel(10), None); // running: reports itself
        assert_eq!(t.finish(10, false), Finish::Cancelled);
        t.admit(gen(12), now).unwrap();
        t.admit(gen(13), now + Duration::from_secs(5)).unwrap();
        assert!(t.expire(now + Duration::from_millis(6999)).is_empty());
        assert_eq!(t.expire(now + Tasks::timeout()), vec![12]);
        assert_eq!(t.take().unwrap().id, 13);
        assert_eq!(t.expire(now + Duration::from_secs(12)), vec![13]);
        assert_eq!(t.finish(13, true), Finish::Gone);
        assert!(!t.has_entries() && !t.queued());
    }
}

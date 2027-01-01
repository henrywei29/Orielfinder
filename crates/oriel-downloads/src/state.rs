use crate::FileId;
use oriel_core::paths::AppPaths;
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, Read},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_DONE: usize = 8192;
const MAX_STATE_BYTES: usize = 4 * 1024 * 1024;
const SECOND: u64 = 10_000_000;
const RETENTION: u64 = 30 * 86400 * SECOND;

fn now() -> u64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    (elapsed.as_secs() + 11_644_473_600) * SECOND + u64::from(elapsed.subsec_nanos() / 100)
}

type Key = (u64, [u8; 16]);
type Saved = (Key, u64, u64, Vec<(Key, u64, u64)>, HashSet<Key>);

fn key(id: FileId) -> Key {
    (id.volume, id.number)
}

pub(crate) struct State {
    pub(crate) paths: AppPaths,
    directory: Key,
    enabled: u64,
    retired: u64,
    // Creation time and acknowledgement time, both Windows FILETIME.
    done: HashMap<Key, (u64, u64)>,
    // A late browser hint may reopen only an unmatched observation, never an undo.
    unmatched: HashSet<Key>,
    // Outstanding deliveries are exceptions to the retired time range.
    outstanding: HashSet<Key>,
}

impl State {
    pub fn open(paths: AppPaths, directory: FileId) -> io::Result<Self> {
        let current = now();
        let mut state = Self {
            paths,
            directory: key(directory),
            enabled: current,
            retired: current,
            done: HashMap::new(),
            unmatched: HashSet::new(),
            outstanding: HashSet::new(),
        };
        let mut bytes = Vec::new();
        match File::open(state.paths.download_state()) {
            Ok(file) => {
                file.take(MAX_STATE_BYTES as u64).read_to_end(&mut bytes)?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        if let Ok((saved, skipped)) = serde_json::from_slice::<(Saved, HashSet<Key>)>(&bytes) {
            state.restore(saved, current);
            state.unmatched = skipped
                .into_iter()
                .filter(|id| state.done.contains_key(id))
                .collect();
        } else if let Ok(saved) = serde_json::from_slice::<Saved>(&bytes) {
            state.restore(saved, current);
        }
        Ok(state)
    }

    fn restore(&mut self, (directory, enabled, retired, rows, outstanding): Saved, current: u64) {
        if directory != self.directory
            || enabled == 0
            || enabled > retired
            || retired > current
            || rows.len() > MAX_DONE
            || rows.iter().any(|(id, created, ack)| {
                *created <= retired || *ack < *created || *ack > current || outstanding.contains(id)
            })
        {
            return;
        }
        self.enabled = enabled;
        self.retired = retired;
        self.outstanding = outstanding;
        self.done = rows
            .into_iter()
            .map(|(id, created, ack)| (id, (created, ack)))
            .collect();
    }

    pub fn check_directory(&self, id: FileId) -> io::Result<()> {
        if key(id) != self.directory {
            return Err(io::Error::other("watched directory replaced"));
        }
        Ok(())
    }

    pub fn new_enough(&self, created: u64) -> bool {
        created > self.enabled && created <= now()
    }

    pub fn handled(&self, id: FileId, created: u64) -> bool {
        self.done.contains_key(&key(id))
            || (created <= self.retired && !self.outstanding.contains(&key(id)))
    }

    pub fn reopen_unmatched(&mut self, id: FileId) {
        if self.unmatched.remove(&key(id)) {
            self.done.remove(&key(id));
        }
    }

    pub fn mark_handled(&mut self, id: FileId, created: Option<u64>) {
        self.unmatched.remove(&key(id));
        let current = now();
        self.outstanding.remove(&key(id));
        // An undo can register a new identity before its final name is visible.
        self.done
            .insert(key(id), (created.unwrap_or(current), current));
    }

    pub fn skip_unmatched(&mut self, id: FileId, created: u64) {
        // Losing a mark after delivery cannot acknowledge the caller's work.
        if !self.outstanding.contains(&key(id)) {
            self.unmatched.insert(key(id));
            self.done.insert(key(id), (created, now()));
        }
    }

    fn prune(&mut self, current: u64) {
        // Retire an old creation-time range along with the IDs. Otherwise a restart
        // would present the same retained originals again as soon as IDs expire.
        let expired = current.saturating_sub(RETENTION);
        for &(created, ack) in self.done.values() {
            if ack <= expired {
                self.retired = self.retired.max(created);
            }
        }
        if self.done.len() > MAX_DONE {
            let mut times: Vec<_> = self.done.values().map(|v| v.0).collect();
            let last_removed = times.len() - MAX_DONE - 1;
            self.retired = self.retired.max(*times.select_nth_unstable(last_removed).1);
        }
        self.done.retain(|_, (created, _)| *created > self.retired);
        self.unmatched.retain(|id| self.done.contains_key(id));
    }

    pub fn save(&mut self, deliveries: impl Iterator<Item = FileId>) -> io::Result<()> {
        self.prune(now());
        // Only publish new deliveries in memory if the same batch reached disk.
        let mut outstanding = self.outstanding.clone();
        outstanding.extend(deliveries.map(key));
        let rows: Vec<_> = self
            .done
            .iter()
            .map(|(&id, &(created, ack))| (id, created, ack))
            .collect();
        let saved = (
            self.directory,
            self.enabled,
            self.retired,
            rows,
            &outstanding,
        );
        // Keep the original tuple readable by older builds when no unmatched IDs need saving.
        let bytes = if self.unmatched.is_empty() {
            serde_json::to_vec(&saved)?
        } else {
            serde_json::to_vec(&(saved, &self.unmatched))?
        };
        if bytes.len() > MAX_STATE_BYTES {
            return Err(io::Error::other("too many outstanding downloads"));
        }
        self.paths.save_download_state(&bytes)?;
        self.outstanding = outstanding;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impossible_acknowledgement_time_reactivates() {
        let dir = oriel_core::test_root::TestDir::new("downloads", "invalid");
        let paths = AppPaths::from_local_app_data(dir.path());
        let folder = FileId {
            volume: 1,
            number: [1; 16],
        };
        let old = now() - SECOND;
        let rows = vec![((1, [2; 16]), old + 2, old + 1)];
        let saved: Saved = (key(folder), old, old, rows, HashSet::new());
        paths
            .save_download_state(&serde_json::to_vec(&saved).unwrap())
            .unwrap();
        let state = State::open(paths, folder).unwrap();
        assert!(!state.new_enough(old + 3));
    }

    #[test]
    fn retiring_a_newer_file_does_not_hide_outstanding_work() {
        let dir = oriel_core::test_root::TestDir::new("downloads", "retire");
        let paths = AppPaths::from_local_app_data(dir.path());
        let folder = FileId {
            volume: 1,
            number: [1; 16],
        };
        let mut state = State::open(paths.clone(), folder).unwrap();
        let current = now();
        state.enabled = current - RETENTION * 2;
        state.retired = state.enabled;
        let pending = FileId {
            volume: 1,
            number: [2; 16],
        };
        let created = state.enabled + 1;
        state
            .done
            .insert((1, [3; 16]), (created + 1, current - RETENTION));
        state.save(std::iter::once(pending)).unwrap();
        let state = State::open(paths, folder).unwrap();
        assert!(state.new_enough(created) && !state.handled(pending, created));
        assert!(state.handled(
            FileId {
                volume: 1,
                number: [3; 16]
            },
            created + 1
        ));
    }

    #[test]
    fn retirement_bounds_records_without_replaying_them() {
        let dir = oriel_core::test_root::TestDir::new("downloads", "state");
        let paths = AppPaths::from_local_app_data(dir.path());
        let mut state = State::open(
            paths,
            FileId {
                volume: 1,
                number: [1; 16],
            },
        )
        .unwrap();
        let start = state.enabled;
        for i in 1..=MAX_DONE as u64 + 24 {
            state.done.insert((i, [2; 16]), (start + i, start + i));
        }
        state.prune(start + MAX_DONE as u64 + 24);
        assert_eq!(state.done.len(), MAX_DONE);
        assert_eq!(state.retired, start + 24);
        state.prune(start + RETENTION + MAX_DONE as u64 + 24);
        assert!(state.done.is_empty());
    }
}

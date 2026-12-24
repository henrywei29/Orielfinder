use std::collections::HashMap;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Key {
    path: String,
    size: u64,
    written: u64,
}

impl Key {
    pub fn new(path: String, size: u64, written: u64) -> Self {
        Self {
            path: path.to_uppercase(),
            size,
            written,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Queued,
    Started,
    Finished,
}

struct Entry<T> {
    users: usize,
    used: u64,
    phase: Phase,
    result: Option<T>,
}

pub struct Cache<T> {
    entries: HashMap<Key, Entry<T>>,
    used: u64,
}

impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            used: 0,
        }
    }
}

impl<T> Cache<T> {
    pub fn request(&mut self, key: Key) -> (Phase, bool) {
        self.used += 1;
        let mut created = false;
        let entry = self.entries.entry(key).or_insert_with(|| {
            created = true;
            Entry {
                users: 0,
                used: 0,
                phase: Phase::Queued,
                result: None,
            }
        });
        entry.users += 1;
        entry.used = self.used;
        (entry.phase, created)
    }

    pub fn start(&mut self, key: &Key) -> bool {
        self.entries.get_mut(key).is_some_and(|entry| {
            if entry.phase != Phase::Queued || entry.users == 0 {
                return false;
            }
            entry.phase = Phase::Started;
            true
        })
    }

    pub fn get(&self, key: &Key) -> Option<&T> {
        self.entries.get(key)?.result.as_ref()
    }

    pub fn release(&mut self, key: &Key) -> Option<Phase> {
        let entry = self.entries.get_mut(key)?;
        entry.users = entry.users.saturating_sub(1);
        if entry.users != 0 {
            return None;
        }
        let phase = entry.phase;
        if phase == Phase::Queued {
            self.entries.remove(key);
        }
        Some(phase)
    }

    pub fn trim_after_release(&mut self, key: &Key) -> (Option<Phase>, Vec<T>) {
        (self.release(key), self.trim())
    }

    pub fn finish(&mut self, key: &Key, result: Option<T>) -> Vec<T> {
        match (self.entries.get_mut(key), result) {
            (Some(entry), Some(result)) => {
                entry.phase = Phase::Finished;
                entry.result = Some(result);
            }
            (_, result) => {
                self.entries.remove(key);
                return result.into_iter().collect();
            }
        }
        self.trim()
    }

    pub fn invalidate(&mut self, current: &Key) -> Vec<T> {
        let mut removed = Vec::new();
        self.entries.retain(|key, entry| {
            if key.path == current.path && key != current && entry.phase == Phase::Finished {
                removed.extend(entry.result.take());
                false
            } else {
                true
            }
        });
        removed
    }

    fn trim(&mut self) -> Vec<T> {
        let mut idle: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.users == 0 && entry.phase == Phase::Finished)
            .map(|(key, entry)| (entry.used, key.clone()))
            .collect();
        let excess = idle.len().saturating_sub(4);
        idle.sort_unstable_by_key(|(used, _)| *used);
        idle.into_iter()
            .take(excess)
            .filter_map(|(_, key)| self.entries.remove(&key)?.result)
            .collect()
    }
}

use std::collections::VecDeque;

pub(crate) struct Lru<K, V> {
    entries: VecDeque<(K, V)>,
    capacity: usize,
}

impl<K: PartialEq, V: Clone> Lru<K, V> {
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            capacity,
        }
    }
    pub(crate) fn get_or_insert_with(&mut self, key: K, create: impl FnOnce() -> V) -> V {
        if let Some(position) = self.entries.iter().position(|(k, _)| *k == key) {
            if let Some(entry) = self.entries.remove(position) {
                let value = entry.1.clone();
                self.entries.push_back(entry);
                return value;
            }
        }
        let value = create();
        if self.capacity > 0 {
            if self.entries.len() >= self.capacity {
                self.entries.pop_front();
            }
            self.entries.push_back((key, value.clone()));
        }
        value
    }
}

pub(crate) struct Queue<T> {
    pub(crate) urgent: VecDeque<T>,
    visible: VecDeque<(u64, T)>,
    prefetch: VecDeque<(u64, T)>,
    pub(crate) stopped: bool,
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self {
            urgent: VecDeque::new(),
            visible: VecDeque::new(),
            prefetch: VecDeque::new(),
            stopped: false,
        }
    }
}

impl<T> Queue<T> {
    pub(crate) fn replace(&mut self, owner: u64, visible: Vec<T>, prefetch: Vec<T>) {
        self.retain_batches(|queued| queued != owner);
        self.visible
            .extend(visible.into_iter().map(|job| (owner, job)));
        self.prefetch
            .extend(prefetch.into_iter().map(|job| (owner, job)));
    }
    pub(crate) fn retain_owners(&mut self, owners: &[u64]) {
        self.retain_batches(|owner| owners.contains(&owner));
    }
    fn retain_batches(&mut self, keep: impl Fn(u64) -> bool) {
        self.visible.retain(|(owner, _)| keep(*owner));
        self.prefetch.retain(|(owner, _)| keep(*owner));
    }
    pub(crate) fn pop(&mut self) -> Option<T> {
        if self.stopped {
            return None;
        }
        self.urgent.pop_front().or_else(|| {
            self.visible
                .pop_front()
                .or_else(|| self.prefetch.pop_front())
                .map(|(_, job)| job)
        })
    }
    pub(crate) fn stop(&mut self) {
        self.stopped = true;
        self.urgent.clear();
        self.visible.clear();
        self.prefetch.clear();
    }
}

pub(crate) fn pixels_for_scale(scale: f64) -> u32 {
    if !scale.is_finite() || scale <= 0.0 {
        return 16;
    }
    (16.0 * scale).round().clamp(16.0, 256.0) as u32
}
pub(crate) fn per_file(ext: &str, attributes: u32, drive_root: bool) -> bool {
    if drive_root {
        return true;
    }
    // The icon is in the file, and reading it would download what is only in the cloud.
    if oriel_preview::cloud_only(attributes) {
        return false;
    }
    if attributes & 0x10 != 0 {
        return attributes & (0x1 | 0x4) != 0;
    }
    matches!(
        ext.trim_start_matches('.').to_ascii_lowercase().as_str(),
        "exe" | "lnk" | "ico" | "url" | "cur" | "ani" | "msi" | "scr" | "appref-ms"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_and_replacement_preserve_urgent() {
        let mut q = Queue::default();
        q.urgent.extend([1, 2]);
        q.replace(0, vec![3], vec![4]);
        q.replace(0, vec![5, 6], vec![7]);
        assert_eq!(
            (q.pop(), q.pop(), q.pop(), q.pop(), q.pop(), q.pop()),
            (Some(1), Some(2), Some(5), Some(6), Some(7), None)
        );
    }

    #[test]
    fn batches_preserve_other_owners_and_priority_order() {
        let mut q = Queue::default();
        q.replace(1, vec![10, 11], vec![12, 13]);
        q.replace(2, vec![20, 21], vec![22, 23]);
        assert_eq!(q.pop(), Some(10));
        assert_eq!(q.pop(), Some(11));

        q.replace(1, vec![14], vec![15]);
        let order: Vec<_> = std::iter::from_fn(|| q.pop()).collect();
        assert_eq!(order, [20, 21, 14, 22, 23, 15]);
    }

    #[test]
    fn retaining_owners_preserves_urgent() {
        let mut q = Queue::default();
        q.urgent.push_back(1);
        q.replace(1, vec![10], vec![11]);
        q.replace(2, vec![20], vec![21]);
        q.retain_owners(&[2]);
        let order: Vec<_> = std::iter::from_fn(|| q.pop()).collect();
        assert_eq!(order, [1, 20, 21]);
    }

    #[test]
    fn stop_discards_every_priority() {
        let mut q = Queue::default();
        q.urgent.push_back(1);
        q.replace(0, vec![2], vec![3]);
        q.stop();
        assert!(q.stopped);
        assert_eq!(q.pop(), None);
    }

    #[test]
    fn lru_evicts_least_recently_used_at_128() {
        let mut lru = Lru::new(128);
        for i in 0..128 {
            lru.get_or_insert_with(i, || i);
        }
        assert_eq!(lru.entries.len(), 128);
        assert_eq!(lru.get_or_insert_with(0, || 999), 0);
        lru.get_or_insert_with(128, || 128);
        assert_eq!(lru.entries.len(), 128);
        assert_eq!(lru.get_or_insert_with(1, || 999), 999);
        assert_eq!(lru.get_or_insert_with(0, || 999), 0);
    }

    #[test]
    fn failures_are_cached_without_retry() {
        let mut lru = Lru::new(128);
        assert_eq!(lru.get_or_insert_with("bad", || Err::<i32, _>(5)), Err(5));
        assert_eq!(lru.get_or_insert_with("bad", || Ok(9)), Err(5));
    }

    #[test]
    fn dpi_mapping_and_invalid_scales() {
        for (scale, px) in [
            (1.0, 16),
            (1.25, 20),
            (1.5, 24),
            (2.0, 32),
            (1.1, 18),
            (3.0, 48),
            (100.0, 256),
            (0.1, 16),
        ] {
            assert_eq!(pixels_for_scale(scale), px);
        }
        for scale in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
            assert_eq!(pixels_for_scale(scale), 16);
        }
    }

    #[test]
    fn classification_uses_attributes_and_all_special_extensions() {
        for ext in [
            "exe",
            "lnk",
            "ico",
            "url",
            "cur",
            "ani",
            "msi",
            "scr",
            "appref-ms",
            ".EXE",
        ] {
            assert!(per_file(ext, 0, false), "{ext}");
        }
        assert!(!per_file("txt", 0, false));
        assert!(!per_file("", 0x10, false));
        assert!(per_file("", 0x11, false));
        assert!(per_file("", 0x14, false));
        assert!(!per_file("txt", 0x4, false));
        assert!(per_file("", 0x10, true));
    }

    #[test]
    fn an_icon_is_never_read_from_what_is_only_in_the_cloud() {
        const FOLDER_WITH_OWN_ICON: u32 = 0x11;
        for only_in_the_cloud in [0x1000, 0x4_0000, 0x40_0000] {
            for ext in ["exe", "ico", "lnk", "msi"] {
                assert!(!per_file(ext, only_in_the_cloud, false), "{ext}");
            }
            let folder = FOLDER_WITH_OWN_ICON | only_in_the_cloud;
            assert!(!per_file("", folder, false));
        }
    }
}

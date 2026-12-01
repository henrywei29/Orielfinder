//! Pure thumbnail planning, generation filtering and bounded CPU-pixel ownership.
use oriel_shell::thumbs::{
    ThumbBitmap, ThumbOutcome, ThumbPriority, ThumbRequest, ThumbSize, ThumbSource,
};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

pub fn thread_count(logical: usize) -> usize {
    (logical / 2).clamp(4, 8)
}

struct Slot {
    outcome: ThumbOutcome,
    source: Option<ThumbSource>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VisibleStats {
    pub visible: usize,
    pub bitmaps: usize,
    pub none: usize,
    pub sources: [usize; 7],
}
impl VisibleStats {
    pub fn sources_json(&self) -> String {
        let names = [
            "Memory",
            "Disk",
            "WindowsCache",
            "Wic",
            "Shell",
            "Worker",
            "Unknown",
        ];
        format!(
            "{{{}}}",
            names
                .iter()
                .zip(self.sources)
                .map(|(n, c)| format!("\"{n}\":{c}"))
                .collect::<Vec<_>>()
                .join(",")
        )
    }
}
pub struct ThumbStore {
    pub generation: u64,
    pub class: ThumbSize,
    slots: HashMap<u32, Slot>,
    keep: HashSet<u32>,
    last: Option<Vec<(u32, ThumbPriority)>>,
    released: Vec<Arc<[u8]>>,
    visible: Vec<u32>,
    planned: Option<(u64, ThumbSize, usize, usize, [usize; 2], usize)>,
}
impl Default for ThumbStore {
    fn default() -> Self {
        Self {
            generation: 1,
            class: ThumbSize::for_pixels(20),
            slots: HashMap::new(),
            keep: HashSet::new(),
            last: None,
            released: Vec::new(),
            visible: Vec::new(),
            planned: None,
        }
    }
}
impl ThumbStore {
    pub fn invalidate_item(&mut self, id: u32) {
        if let Some(slot) = self.slots.remove(&id) {
            if let ThumbOutcome::Bitmap(b) = slot.outcome {
                self.released.push(b.pixels);
            }
        }
        self.generation += 1;
        self.replan();
    }
    /// New listing / diff-sync changes entry identities. Keep no result from the
    /// old identity space, including late results already in the UI channel.
    pub fn reset(&mut self) {
        self.generation += 1;
        for (_, slot) in self.slots.drain() {
            if let ThumbOutcome::Bitmap(b) = slot.outcome {
                self.released.push(b.pixels);
            }
        }
        self.keep.clear();
        self.last = None;
        self.visible.clear();
        self.invalidate_plan();
    }
    pub(crate) fn replan(&mut self) {
        self.last = None;
        self.invalidate_plan();
    }
    pub fn invalidate_plan(&mut self) {
        self.planned = None;
    }
    /// Map only entries whose metadata still matches. Removed/modified slots
    /// release device pixels; ready buffers retain their Arc identity.
    pub fn remap(&mut self, map: &[Option<u32>]) {
        self.remap_by(&|id| map.get(id as usize).copied().flatten());
    }
    pub fn remap_by(&mut self, remap: &dyn Fn(u32) -> Option<u32>) {
        self.generation += 1;
        self.slots = std::mem::take(&mut self.slots)
            .into_iter()
            .filter_map(|(id, slot)| {
                if let Some(new) = remap(id) {
                    Some((new, slot))
                } else {
                    if let ThumbOutcome::Bitmap(b) = slot.outcome {
                        self.released.push(b.pixels);
                    }
                    None
                }
            })
            .collect();
        self.keep.clear();
        self.visible.clear();
        self.last = None;
        self.invalidate_plan();
    }
    pub fn set_class(&mut self, class: ThumbSize) -> bool {
        if self.class == class {
            return false;
        }
        self.reset();
        self.class = class;
        true
    }
    pub fn bitmap(&self, id: u32) -> Option<&ThumbBitmap> {
        match self.slots.get(&id).map(|s| &s.outcome) {
            Some(ThumbOutcome::Bitmap(b)) => Some(b),
            _ => None,
        }
    }
    pub fn take_released(&mut self) -> Vec<Arc<[u8]>> {
        std::mem::take(&mut self.released)
    }
    pub fn accept(&mut self, generation: u64, key: u64, outcome: ThumbOutcome) -> bool {
        self.accept_sourced(generation, key, outcome, None)
    }
    pub fn accept_sourced(
        &mut self,
        generation: u64,
        key: u64,
        outcome: ThumbOutcome,
        source: Option<ThumbSource>,
    ) -> bool {
        let Ok(id) = u32::try_from(key) else {
            return false;
        };
        if generation != self.generation || !self.keep.contains(&id) {
            return false;
        }
        if let Some(Slot {
            outcome: ThumbOutcome::Bitmap(old),
            ..
        }) = self.slots.insert(id, Slot { outcome, source })
        {
            self.released.push(old.pixels);
        }
        true
    }
    /// `request` returns None for folders / unsupported types. Visible first,
    /// then a small prefetch; each batch replaces the service's pending queue.
    pub fn plan(
        &mut self,
        view: &[u32],
        visible: Range<usize>,
        prefetch: [usize; 2],
        request: impl Fn(u32) -> Option<ThumbRequest>,
    ) -> Option<Vec<ThumbRequest>> {
        let end = visible.end.min(view.len());
        let start = visible.start.min(end);
        let window = if visible.is_empty() && prefetch == [0; 2] {
            0
        } else {
            (end - start).max(1) * 3
        };
        let prefetch = prefetch.map(|n| n.min(window));
        let key = (
            self.generation,
            self.class,
            start,
            end,
            prefetch,
            view.len(),
        );
        // Arriving results never trigger a re-send: the service keeps the rest of
        // the batch queued, and each `request_batch` hashes every request under
        // the queue lock the decoder threads wait on (M3.3 review: ~67 batches per
        // open). Only a new range / generation / class / listing size re-plans.
        if self.planned == Some(key) {
            return None;
        }
        self.planned = Some(key);
        self.keep = view[start.saturating_sub(window)..end.saturating_add(window).min(view.len())]
            .iter()
            .copied()
            .collect();
        self.slots.retain(|id, slot| {
            if self.keep.contains(id) || matches!(slot.outcome, ThumbOutcome::None) {
                return true;
            }
            if let ThumbOutcome::Bitmap(b) = &slot.outcome {
                self.released.push(b.pixels.clone());
            }
            false
        });
        let positions = (start..end)
            .map(|p| (p, ThumbPriority::Visible))
            .chain(
                (start.saturating_sub(prefetch[0])..start)
                    .rev()
                    .map(|p| (p, ThumbPriority::Prefetch)),
            )
            .chain(
                (end..end.saturating_add(prefetch[1]).min(view.len()))
                    .map(|p| (p, ThumbPriority::Prefetch)),
            );
        self.visible.clear();
        let mut keys = Vec::new();
        let mut batch = Vec::new();
        for (p, priority) in positions {
            let id = view[p];
            if self.slots.contains_key(&id) {
                if priority == ThumbPriority::Visible {
                    self.visible.push(id);
                }
                continue;
            }
            let Some(mut r) = request(id) else {
                continue;
            };
            if priority == ThumbPriority::Visible {
                self.visible.push(id);
            }
            r.priority = priority;
            keys.push((id, priority));
            batch.push(r);
        }
        if self.last.as_ref() == Some(&keys) {
            return None;
        }
        self.last = Some(keys);
        Some(batch)
    }
    /// "Ready" means a terminal miss or a bitmap actually uploaded by drawing.
    pub fn visible_ready(&self, uploaded: impl Fn(&Arc<[u8]>) -> bool) -> bool {
        !self.visible.is_empty() && self.visible_stats(uploaded).0
    }
    /// Only counts terminal misses and bitmaps actually resident after drawing.
    /// Empty eligible ranges are complete, so a mixed/empty bench folder works.
    pub fn visible_stats(&self, uploaded: impl Fn(&Arc<[u8]>) -> bool) -> (bool, VisibleStats) {
        let mut stats = VisibleStats {
            visible: self.visible.len(),
            ..Default::default()
        };
        let mut ready = true;
        for id in &self.visible {
            let Some(slot) = self.slots.get(id) else {
                ready = false;
                continue;
            };
            match &slot.outcome {
                ThumbOutcome::None => stats.none += 1,
                ThumbOutcome::Bitmap(b) if uploaded(&b.pixels) => stats.bitmaps += 1,
                _ => {
                    ready = false;
                    continue;
                }
            }
            let index = match slot.source {
                Some(ThumbSource::Memory) => 0,
                Some(ThumbSource::Disk) => 1,
                Some(ThumbSource::WindowsCache) => 2,
                Some(ThumbSource::Wic) => 3,
                Some(ThumbSource::Shell) => 4,
                Some(ThumbSource::Worker) => 5,
                None => 6,
            };
            stats.sources[index] += 1;
        }
        (ready, stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presented_counts_sources_only_visible_uploaded_results() {
        let mut s = ThumbStore::default();
        s.plan(&[0, 1, 2], 0..2, [0, 1], request);
        s.accept_sourced(s.generation, 0, bitmap(), Some(ThumbSource::Disk));
        s.accept_sourced(s.generation, 1, ThumbOutcome::None, None);
        s.accept_sourced(s.generation, 2, bitmap(), Some(ThumbSource::Wic));
        let (ready, stats) = s.visible_stats(|_| false);
        assert!(!ready);
        assert_eq!((stats.visible, stats.bitmaps, stats.none), (2, 0, 1));
        let (ready, stats) = s.visible_stats(|_| true);
        assert!(ready);
        assert_eq!((stats.visible, stats.bitmaps, stats.none), (2, 1, 1));
        assert_eq!(stats.sources, [0, 1, 0, 0, 0, 0, 1]);
        assert!(stats.sources_json().contains("\"Disk\":1"));
    }
    #[test]
    fn remap_keeps_ready_and_none_but_replans_removed_and_modified_slots() {
        let mut s = ThumbStore::default();
        let view: Vec<_> = (0..6).collect();
        s.plan(&view, 0..6, [0, 0], request);
        for id in [0, 1, 2] {
            s.accept(s.generation, id, bitmap());
        }
        s.accept(s.generation, 5, ThumbOutcome::None);
        let pixels = s.bitmap(0).unwrap().pixels.clone();
        let old = s.generation;
        // 0 unchanged -> 2; 1 removed; 2 modified; cached None 5 -> 0.
        s.remap(&[Some(2), None, None, None, None, Some(0)]);
        assert!(Arc::ptr_eq(&s.bitmap(2).unwrap().pixels, &pixels));
        assert_eq!(s.take_released().len(), 2);
        assert!(!s.accept(old, 0, bitmap()));
        let b = s.plan(&[0, 1, 2], 0..3, [0, 0], request).unwrap();
        assert_eq!(b.iter().map(|r| r.key).collect::<Vec<_>>(), vec![1]);
    }
    #[test]
    fn unchanged_plan_never_calls_request_and_ready_slots_skip_request() {
        use std::cell::Cell;
        let mut s = ThumbStore::default();
        let calls = Cell::new(0);
        let r = |id| {
            calls.set(calls.get() + 1);
            request(id)
        };
        s.plan(&[0, 1], 0..2, [0, 0], r);
        assert_eq!(calls.get(), 2);
        s.plan(&[0, 1], 0..2, [0, 0], r);
        assert_eq!(calls.get(), 2);
        // A result alone does not re-plan (no request calls, no re-sent batch).
        s.accept(s.generation, 0, bitmap());
        assert!(s.plan(&[0, 1], 0..2, [0, 0], r).is_none());
        assert_eq!(calls.get(), 2);
        // A re-plan skips the ready slot: only id 1 is built again.
        s.invalidate_plan();
        s.plan(&[1, 0], 0..2, [0, 0], r);
        assert_eq!(calls.get(), 3);
    }
    #[test]
    fn empty_batches_cancel_old_work_once_per_generation() {
        let mut s = ThumbStore::default();
        assert!(s.plan(&[], 0..0, [0, 0], request).unwrap().is_empty());
        assert!(s.plan(&[], 0..0, [0, 0], request).is_none());
        s.reset();
        assert!(s.plan(&[], 0..0, [0, 0], request).unwrap().is_empty());
    }
    fn request(id: u32) -> Option<ThumbRequest> {
        (id != 3 && id != 4).then(|| ThumbRequest {
            key: u64::from(id),
            path: format!("{id}.jpg").into(),
            file_size: 7,
            modified: 9,
            attributes: 0,
            priority: ThumbPriority::Visible,
        })
    }
    fn bitmap() -> ThumbOutcome {
        ThumbOutcome::Bitmap(ThumbBitmap {
            width: 1,
            height: 1,
            stride: 4,
            pixels: vec![255; 4].into(),
        })
    }
    #[test]
    fn threads_follow_hub_rule() {
        for (n, want) in [(1, 4), (2, 4), (8, 4), (12, 6), (16, 8), (20, 8), (64, 8)] {
            assert_eq!(thread_count(n), want);
        }
    }
    #[test]
    fn batches_are_visible_first_skip_ineligible_and_do_not_repeat_misses() {
        let mut s = ThumbStore::default();
        let view: Vec<_> = (0..20).collect();
        let b = s.plan(&view, 5..7, [2, 3], request).unwrap();
        assert_eq!(
            b.iter().map(|r| r.key).collect::<Vec<_>>(),
            vec![5, 6, 7, 8, 9]
        );
        assert_eq!(b[0].priority, ThumbPriority::Visible);
        assert_eq!(b[2].priority, ThumbPriority::Prefetch);
        assert!(s.plan(&view, 5..7, [2, 3], request).is_none());
        assert!(s.accept(s.generation, 5, ThumbOutcome::None));
        // A result alone never re-sends the batch (the service still holds the rest).
        assert!(s.plan(&view, 5..7, [2, 3], request).is_none());
        // A new range re-plans and never re-requests the terminal miss.
        assert!(!s
            .plan(&view, 4..7, [2, 3], request)
            .unwrap()
            .iter()
            .any(|r| r.key == 5));
        assert!(s.plan(&view, 4..7, [2, 3], request).is_none());
        let old = s.generation;
        assert!(s.set_class(ThumbSize::for_pixels(204)));
        assert!(s.generation > old);
        assert!(!s.accept(old, 6, bitmap()));
        assert!(s
            .plan(&view, 5..7, [2, 3], request)
            .unwrap()
            .iter()
            .any(|r| r.key == 5));
    }
    #[test]
    fn evictions_return_pixels_and_late_results_outside_window_are_dropped() {
        let mut s = ThumbStore::default();
        let view: Vec<_> = (0..100).collect();
        s.plan(&view, 0..2, [1, 2], request);
        s.accept(s.generation, 0, bitmap());
        s.accept(s.generation, 1, ThumbOutcome::None);
        assert!(!s.visible_ready(|_| false));
        assert!(s.visible_ready(|_| true));
        s.plan(&view, 90..92, [1, 2], request);
        assert!(s.bitmap(0).is_none());
        assert_eq!(s.take_released().len(), 1);
        assert!(!s.accept(s.generation, 0, bitmap()));
        let b = s.plan(&view, 0..2, [1, 2], request).unwrap();
        assert!(b.iter().any(|r| r.key == 0));
        assert!(!b.iter().any(|r| r.key == 1));
    }
    #[test]
    fn reset_releases_pixels_and_stales_the_old_identity_space() {
        let mut s = ThumbStore::default();
        s.plan(&[0], 0..1, [0, 0], request);
        s.accept(s.generation, 0, bitmap());
        let old = s.generation;
        s.reset();
        assert_eq!(s.take_released().len(), 1);
        assert!(!s.accept(old, 0, bitmap()));
    }
}

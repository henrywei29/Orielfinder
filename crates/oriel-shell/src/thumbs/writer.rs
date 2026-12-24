//! Bounded background writer for `ThumbCacheV2` entries.
//!
//! Decode threads only enqueue (`push` never blocks on I/O and never waits for space); one
//! lazily started thread encodes and writes (tmp → atomic rename, unchanged). Overload drops
//! the incoming entry (it is decoded again next session). After `stop` the thread drains for
//! at most [`DRAIN_AFTER_STOP`], or until `seal` says no more entries can arrive, then exits;
//! it never keeps the process alive.
use super::disk::{self, CacheKey};
use super::{ItemProfile, ProfileKind, Stages, ThumbOutcome, ThumbRequest, ThumbSize};
use crate::lock;
use std::collections::{HashMap, VecDeque};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};

/// At most this many entries wait for the disk (≈ 1.5 full 1080p windows of class-48 items).
pub(super) const MAX_ENTRIES: usize = 256;
/// At most this many encoded bytes wait (≈ 400 class-96 or 32 class-512 entries).
pub(super) const MAX_BYTES: usize = 32 * 1024 * 1024;
/// How long the thread keeps draining after `stop` (inside the app's 200 ms exit budget).
pub(super) const DRAIN_AFTER_STOP: Duration = Duration::from_millis(150);

pub(super) struct WriteItem {
    pub key: CacheKey,
    pub request: ThumbRequest,
    pub size: ThumbSize,
    pub outcome: ThumbOutcome,
    pub queued: Instant,
}

impl WriteItem {
    /// Encoded size: `OTH2` header + pixels.
    fn cost(&self) -> usize {
        disk::HEADER
            + match &self.outcome {
                ThumbOutcome::None => 0,
                ThumbOutcome::Bitmap(b) => b.pixels.len(),
            }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Push {
    Queued,
    /// Replaced the pending entry for the same key in place (keeps its position).
    Coalesced,
    Dropped,
}

/// Pure queue core (no I/O, no threads).
pub(super) struct WriteQueue {
    order: VecDeque<CacheKey>,
    items: HashMap<CacheKey, WriteItem>,
    bytes: usize,
    max_entries: usize,
    max_bytes: usize,
    /// The entry being written, still visible to `pending` until its rename finished.
    in_flight: Option<(CacheKey, ThumbOutcome)>,
    pub dropped: u64,
    stop_at: Option<Instant>,
    sealed: bool,
}

impl WriteQueue {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            order: VecDeque::new(),
            items: HashMap::new(),
            bytes: 0,
            max_entries,
            max_bytes,
            in_flight: None,
            dropped: 0,
            stop_at: None,
            sealed: false,
        }
    }
    fn closed(&self, now: Instant) -> bool {
        self.sealed
            || self
                .stop_at
                .is_some_and(|at| now.saturating_duration_since(at) >= DRAIN_AFTER_STOP)
    }
    pub fn push(&mut self, item: WriteItem, now: Instant) -> Push {
        if self.closed(now) {
            self.dropped += 1;
            return Push::Dropped;
        }
        let cost = item.cost();
        if let Some(old) = self.items.get_mut(&item.key) {
            let old_cost = old.cost();
            if self.bytes - old_cost + cost > self.max_bytes {
                self.dropped += 1;
                return Push::Dropped;
            }
            self.bytes = self.bytes - old_cost + cost;
            *old = item;
            return Push::Coalesced;
        }
        if self.items.len() >= self.max_entries || self.bytes + cost > self.max_bytes {
            self.dropped += 1;
            return Push::Dropped;
        }
        self.bytes += cost;
        self.order.push_back(item.key);
        self.items.insert(item.key, item);
        Push::Queued
    }
    /// Next entry in FIFO order; it stays visible to `pending` until `done`.
    pub fn pop(&mut self) -> Option<WriteItem> {
        let key = self.order.pop_front()?;
        let item = self.items.remove(&key)?;
        self.bytes -= item.cost();
        self.in_flight = Some((key, item.outcome.clone()));
        Some(item)
    }
    pub fn done(&mut self) {
        self.in_flight = None;
    }
    pub fn pending(&self, key: &CacheKey) -> Option<ThumbOutcome> {
        if let Some(item) = self.items.get(key) {
            return Some(item.outcome.clone());
        }
        self.in_flight
            .as_ref()
            .filter(|(k, _)| k == key)
            .map(|(_, o)| o.clone())
    }
    pub fn idle(&self) -> bool {
        self.order.is_empty() && self.in_flight.is_none()
    }
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.order.len()
    }
    pub fn stop(&mut self, now: Instant) {
        self.stop_at.get_or_insert(now);
    }
    /// No more entries can arrive (every decode thread exited).
    pub fn seal(&mut self) {
        self.sealed = true;
    }
    /// Whether the writer thread should exit now; abandons what is left after the drain window.
    pub fn should_exit(&mut self, now: Instant) -> bool {
        let Some(at) = self.stop_at else {
            return false;
        };
        if now.saturating_duration_since(at) >= DRAIN_AFTER_STOP {
            self.order.clear();
            self.items.clear();
            self.bytes = 0;
            return true;
        }
        self.sealed && self.order.is_empty()
    }
    /// Time left in the drain window (None = not stopped).
    pub fn drain_left(&self, now: Instant) -> Option<Duration> {
        self.stop_at
            .map(|at| DRAIN_AFTER_STOP.saturating_sub(now.saturating_duration_since(at)))
    }
}

struct State {
    queue: WriteQueue,
    started: bool,
    exited: bool,
}

pub(super) struct Writer {
    state: Mutex<State>,
    /// Wakes the writer thread (new entry, stop, seal).
    work: Condvar,
    /// Wakes waiters (idle, exited).
    idle: Condvar,
    profile: Option<mpsc::Sender<ItemProfile>>,
}

impl Writer {
    pub fn new(profile: Option<mpsc::Sender<ItemProfile>>) -> Self {
        Self {
            state: Mutex::new(State {
                queue: WriteQueue::new(MAX_ENTRIES, MAX_BYTES),
                started: false,
                exited: false,
            }),
            work: Condvar::new(),
            idle: Condvar::new(),
            profile,
        }
    }
    /// Never blocks on I/O. Starts the thread on the first entry; a spawn failure drops the
    /// entry (disk caching is best effort).
    pub fn push(self: &Arc<Self>, cache: &Arc<disk::Cache>, item: WriteItem) -> Push {
        let mut state = lock(&self.state);
        let pushed = state.queue.push(item, Instant::now());
        if pushed == Push::Dropped {
            return pushed;
        }
        if !state.started {
            state.started = true;
            let writer = self.clone();
            let cache = cache.clone();
            let spawned = std::thread::Builder::new()
                .name("oriel-thumbs-disk-writer".into())
                .spawn(move || writer.run(&cache));
            if spawned.is_err() {
                state.queue.order.clear();
                state.queue.items.clear();
                state.queue.bytes = 0;
                state.queue.dropped += 1;
                state.exited = true;
                return Push::Dropped;
            }
        }
        drop(state);
        self.work.notify_one();
        pushed
    }
    pub fn pending(&self, key: &CacheKey) -> Option<ThumbOutcome> {
        lock(&self.state).queue.pending(key)
    }
    pub fn dropped(&self) -> u64 {
        lock(&self.state).queue.dropped
    }
    pub fn stop(&self) {
        lock(&self.state).queue.stop(Instant::now());
        self.work.notify_all();
    }
    pub fn seal(&self) {
        lock(&self.state).queue.seal();
        self.work.notify_all();
    }
    /// Waits until nothing is queued or being written (or the writer exited).
    pub fn flush(&self, timeout: Duration) -> bool {
        self.wait(timeout, |s| s.queue.idle() || s.exited || !s.started)
    }
    /// Waits until the thread exited (true at once if it never started).
    pub fn wait_exited(&self, timeout: Duration) -> bool {
        self.wait(timeout, |s| s.exited || !s.started)
    }
    fn wait(&self, timeout: Duration, done: impl Fn(&State) -> bool) -> bool {
        let start = Instant::now();
        let mut state = lock(&self.state);
        while !done(&state) {
            let left = timeout.saturating_sub(start.elapsed());
            if left.is_zero() {
                return false;
            }
            state = self
                .idle
                .wait_timeout(state, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        true
    }
    fn run(&self, cache: &disk::Cache) {
        // Background I/O: same below-normal priority as the decode threads, never ahead of the
        // UI thread. SAFETY: pseudo-handle of this thread; nothing retained or closed.
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) }; // Best-effort hint.
        loop {
            let mut state = lock(&self.state);
            let item = loop {
                let now = Instant::now();
                if state.queue.should_exit(now) {
                    state.exited = true;
                    drop(state);
                    self.idle.notify_all();
                    return;
                }
                if let Some(item) = state.queue.pop() {
                    break item;
                }
                self.idle.notify_all();
                state = match state.queue.drain_left(now) {
                    Some(left) => {
                        self.work
                            .wait_timeout(state, left)
                            .unwrap_or_else(|p| p.into_inner())
                            .0
                    }
                    None => self.work.wait(state).unwrap_or_else(|p| p.into_inner()),
                };
            };
            drop(state);
            let popped = Instant::now();
            cache.write(&item.key, &item.request, item.size, &item.outcome);
            let done = Instant::now();
            lock(&self.state).queue.done();
            if let Some(profile) = &self.profile {
                let _ = profile.send(ItemProfile {
                    kind: ProfileKind::Write,
                    key: item.request.key,
                    thread: usize::MAX,
                    ext: super::extension_of(&item.request),
                    route: "",
                    source: None,
                    outcome: if matches!(item.outcome, ThumbOutcome::None) {
                        "none"
                    } else {
                        "bitmap"
                    },
                    queued: item.queued,
                    popped,
                    done,
                    stages: Stages {
                        disk_write: done - popped,
                        ..Stages::default()
                    },
                }); // Diagnostics only; a gone receiver is fine.
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thumbs::{ThumbBitmap, ThumbPriority};
    use std::path::PathBuf;

    fn item(n: u8, pixels: usize) -> WriteItem {
        WriteItem {
            key: [n; 20],
            request: ThumbRequest {
                key: u64::from(n),
                path: PathBuf::from(format!("{n}.jpg")),
                file_size: 1,
                modified: 0,
                attributes: 0,
                priority: ThumbPriority::Visible,
            },
            size: ThumbSize::for_pixels(48),
            outcome: if pixels == 0 {
                ThumbOutcome::None
            } else {
                ThumbOutcome::Bitmap(ThumbBitmap {
                    width: 1,
                    height: 1,
                    stride: 4,
                    pixels: vec![n; pixels].into(),
                })
            },
            queued: Instant::now(),
        }
    }
    fn pixels_of(o: &ThumbOutcome) -> Option<u8> {
        match o {
            ThumbOutcome::Bitmap(b) => Some(b.pixels[0]),
            ThumbOutcome::None => None,
        }
    }

    #[test]
    fn bounded_by_entries_and_bytes_dropping_the_incoming_entry() {
        let now = Instant::now();
        let mut q = WriteQueue::new(2, 10_000);
        assert_eq!(q.push(item(1, 0), now), Push::Queued);
        assert_eq!(q.push(item(2, 0), now), Push::Queued);
        assert_eq!(q.push(item(3, 0), now), Push::Dropped);
        assert_eq!((q.len(), q.dropped), (2, 1));
        assert!(q.pending(&[3; 20]).is_none());

        let mut q = WriteQueue::new(100, 2 * disk::HEADER + 100);
        assert_eq!(q.push(item(1, 60), now), Push::Queued);
        assert_eq!(q.push(item(2, 60), now), Push::Dropped);
        assert_eq!(q.push(item(3, 40), now), Push::Queued);
        assert_eq!(q.pop().unwrap().key, [1; 20]);
        q.done();
        assert_eq!(q.push(item(4, 60), now), Push::Queued);
        assert_eq!(q.dropped, 1);
    }

    #[test]
    fn coalescing_keeps_position_and_replaces_payload() {
        let now = Instant::now();
        let mut q = WriteQueue::new(10, 1 << 20);
        q.push(item(1, 0), now);
        q.push(item(2, 0), now);
        let mut newer = item(1, 8);
        newer.request.key = 99;
        assert_eq!(q.push(newer, now), Push::Coalesced);
        assert_eq!(q.len(), 2);
        assert_eq!(pixels_of(&q.pending(&[1; 20]).unwrap()), Some(1));
        let first = q.pop().unwrap();
        assert_eq!((first.key, first.request.key), ([1; 20], 99));
        // Still visible while being written; gone after `done`.
        assert!(q.pending(&[1; 20]).is_some());
        assert!(!q.idle());
        q.done();
        assert!(q.pending(&[1; 20]).is_none());
        assert_eq!(q.pop().unwrap().key, [2; 20]);
        q.done();
        assert!(q.idle());
    }

    #[test]
    fn stop_drains_within_the_window_then_abandons() {
        let t0 = Instant::now();
        let mut q = WriteQueue::new(10, 1 << 20);
        q.push(item(1, 0), t0);
        q.push(item(2, 0), t0);
        q.stop(t0);
        // Entries finishing on decode threads right after stop are still accepted.
        assert_eq!(q.push(item(3, 0), t0), Push::Queued);
        assert!(!q.should_exit(t0));
        assert_eq!(q.drain_left(t0), Some(DRAIN_AFTER_STOP));
        assert!(q.pop().is_some());
        q.done();
        let late = t0 + DRAIN_AFTER_STOP;
        assert_eq!(q.push(item(4, 0), late), Push::Dropped);
        assert!(q.should_exit(late));
        assert_eq!(q.len(), 0);
        assert!(q.idle());
    }

    #[test]
    fn seal_exits_once_empty() {
        let t0 = Instant::now();
        let mut q = WriteQueue::new(10, 1 << 20);
        q.push(item(1, 0), t0);
        assert!(!q.should_exit(t0));
        q.seal();
        assert!(!q.should_exit(t0), "not stopped: keep running");
        q.stop(t0);
        assert!(!q.should_exit(t0), "sealed but not empty");
        assert_eq!(q.push(item(2, 0), t0), Push::Dropped);
        q.pop();
        q.done();
        assert!(q.should_exit(t0));
    }
}

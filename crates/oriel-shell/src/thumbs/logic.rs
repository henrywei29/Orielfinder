//! Pure routing, priority queue, EXIF mapping and byte-bounded LRU.
use super::{disk::CacheKey, ThumbOutcome, ThumbPriority, ThumbRequest, ThumbSize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

const IMAGES: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "bmp", "dib", "gif", "tif", "tiff", "ico", "webp", "heic",
    "heif", "avif", "jxr", "wdp",
];
const WORKER_TYPES: &[&str] = &[
    "mp4", "mov", "avi", "mkv", "wmv", "webm", "m4v", "flv", "3gp", "mpg", "mpeg", "ts", "m2ts",
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "psd", "clip", "svg", "ai", "eps",
];
fn extension(ext: &str) -> String {
    ext.trim_start_matches('.').to_ascii_lowercase()
}
pub(super) fn supported(ext: &str) -> bool {
    let ext = extension(ext);
    IMAGES.contains(&ext.as_str()) || WORKER_TYPES.contains(&ext.as_str())
}
pub(super) fn needs_worker(ext: &str) -> bool {
    WORKER_TYPES.contains(&extension(ext).as_str())
}
fn matches_utf16(ext: &[u16], names: &[&str]) -> bool {
    let ext = ext.strip_prefix(&[u16::from(b'.')]).unwrap_or(ext);
    names.iter().any(|name| {
        name.len() == ext.len()
            && name
                .bytes()
                .zip(ext)
                .all(|(a, &b)| b <= 127 && a.eq_ignore_ascii_case(&(b as u8)))
    })
}
pub(super) fn supported_utf16(ext: &[u16]) -> bool {
    matches_utf16(ext, IMAGES) || matches_utf16(ext, WORKER_TYPES)
}
pub(super) fn needs_worker_utf16(ext: &[u16]) -> bool {
    matches_utf16(ext, WORKER_TYPES)
}
pub(super) fn cloud(attributes: u32) -> bool {
    attributes & (0x0040_0000 | 0x1000) != 0
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Image,
    LargeImage,
    Worker,
    Cloud,
}
/// Cloud-only images: Windows cache in-process only. Cloud-only non-images go to the worker
/// with `isCloudOnly` (cache lookup only there), so no Shell call for a non-image ever runs
/// in-process.
pub(super) fn route(request: &ThumbRequest) -> Route {
    let ext = extension(
        request
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or(""),
    );
    if IMAGES.contains(&ext.as_str()) {
        if cloud(request.attributes) {
            Route::Cloud
        } else if request.file_size <= 10 * 1024 * 1024 {
            Route::Image
        } else {
            Route::LargeImage
        }
    } else {
        Route::Worker
    }
}
/// WIC's transform bits: R0=0, R90=1, R180=2, R270=3, FlipH=8, FlipV=16.
pub(super) fn orientation(value: u16) -> u32 {
    match value {
        2 => 8,
        3 => 2,
        4 => 16,
        5 => 3 | 8,
        6 => 1,
        7 => 1 | 8,
        8 => 3,
        _ => 0,
    }
}
pub(super) fn fit(
    width: u32,
    height: u32,
    px: u32,
    orientation: u16,
) -> Option<(u32, u32, u32, u32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let swap = (5..=8).contains(&orientation);
    let (ow, oh) = if swap {
        (height, width)
    } else {
        (width, height)
    };
    let scale = (px as f64 / ow as f64).min(px as f64 / oh as f64).min(1.0);
    let (tw, th) = (
        ((ow as f64 * scale).round() as u32).max(1),
        ((oh as f64 * scale).round() as u32).max(1),
    );
    let (sw, sh) = if swap { (th, tw) } else { (tw, th) };
    Some((tw, th, sw, sh))
}

/// Whether an embedded `tw`×`th` thumbnail of a `w`×`h` frame can produce the `sw`×`sh`
/// (stored-coordinate) target: no upscaling, same aspect ratio within 1 %.
pub(super) fn embedded_usable(w: u32, h: u32, tw: u32, th: u32, sw: u32, sh: u32) -> bool {
    if w == 0 || h == 0 || tw < sw || th < sh || tw == 0 || th == 0 {
        return false;
    }
    let (a, b) = (u64::from(w) * u64::from(th), u64::from(h) * u64::from(tw));
    a.abs_diff(b) * 100 <= a.max(b)
}

pub(super) struct Job {
    pub generation: u64,
    pub size: ThumbSize,
    pub request: ThumbRequest,
    pub cache_key: CacheKey,
    /// Set when the worker route failed for this job: use the in-process fallback.
    pub no_worker: bool,
    /// When `request_batch` accepted the item until a thread pops it, then when processing
    /// started (queue wait excluded from reported `elapsed`).
    pub started: std::time::Instant,
}
type JobId = (u64, u64, ThumbSize);
impl Job {
    fn id(&self) -> JobId {
        (self.generation, self.request.key, self.size)
    }
}
#[derive(Default)]
pub(super) struct Queue {
    generation: Option<u64>,
    visible: VecDeque<Job>,
    prefetch: VecDeque<Job>,
    busy: HashSet<JobId>,
    pub stopped: bool,
}
impl Queue {
    /// Whether `accept(generation)` would succeed (no state change).
    pub fn can_accept(&self, generation: u64) -> bool {
        !self.stopped && self.generation.is_none_or(|g| generation >= g)
    }
    pub fn accept(&mut self, generation: u64) -> bool {
        if !self.can_accept(generation) {
            return false;
        }
        self.generation = Some(generation);
        true
    }
    pub fn replace(&mut self, jobs: Vec<Job>) {
        self.visible.clear();
        self.prefetch.clear();
        let mut seen = HashSet::new();
        for job in jobs {
            if self.busy.contains(&job.id()) || !seen.insert(job.id()) {
                continue;
            }
            match job.request.priority {
                ThumbPriority::Visible => self.visible.push_back(job),
                ThumbPriority::Prefetch => self.prefetch.push_back(job),
            }
        }
    }
    pub fn pop(&mut self) -> Option<Job> {
        let job = self
            .visible
            .pop_front()
            .or_else(|| self.prefetch.pop_front())?;
        self.busy.insert(job.id());
        Some(job)
    }
    #[cfg(test)]
    pub fn finish(&mut self, job: &Job) {
        self.busy.remove(&job.id());
    }
    pub fn finish_id(&mut self, id: (u64, u64, ThumbSize)) {
        self.busy.remove(&id);
    }
    /// Re-queues a job whose worker route failed, ahead of other visible work, if its
    /// generation is still current.
    pub fn retry(&mut self, job: Job) {
        if !self.stopped && self.generation == Some(job.generation) {
            self.visible.push_front(job);
        }
    }
    pub fn stop(&mut self) {
        self.stopped = true;
        self.visible.clear();
        self.prefetch.clear();
    }
}

pub(super) struct Memory {
    entries: HashMap<CacheKey, (ThumbOutcome, u64, usize)>,
    recency: BTreeMap<u64, CacheKey>,
    clock: u64,
    budget: usize,
    bytes: usize,
}
impl Memory {
    pub fn new(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            recency: BTreeMap::new(),
            clock: 0,
            budget,
            bytes: 0,
        }
    }
    fn tick(&mut self) -> u64 {
        if self.clock == u64::MAX {
            // Once in 2^64 accesses: compact the ordering without a wrap/collision.
            let ordered: Vec<_> = self.recency.values().copied().collect();
            self.recency.clear();
            for (i, key) in ordered.into_iter().enumerate() {
                let tick = i as u64;
                if let Some(entry) = self.entries.get_mut(&key) {
                    entry.1 = tick;
                }
                self.recency.insert(tick, key);
            }
            self.clock = self.entries.len() as u64;
        }
        let tick = self.clock;
        self.clock += 1;
        tick
    }
    pub fn get(&mut self, key: &CacheKey) -> Option<ThumbOutcome> {
        let tick = self.tick();
        let entry = self.entries.get_mut(key)?;
        self.recency.remove(&entry.1);
        entry.1 = tick;
        self.recency.insert(tick, *key);
        Some(entry.0.clone())
    }
    pub fn insert(&mut self, key: CacheKey, outcome: ThumbOutcome) {
        let cost = 64
            + match &outcome {
                ThumbOutcome::None => 0,
                ThumbOutcome::Bitmap(b) => b.pixels.len(),
            };
        if let Some((_, tick, bytes)) = self.entries.remove(&key) {
            self.recency.remove(&tick);
            self.bytes -= bytes;
        }
        // An oversized single image must not evict every otherwise useful entry.
        if cost > self.budget {
            return;
        }
        let tick = self.tick();
        self.entries.insert(key, (outcome, tick, cost));
        self.recency.insert(tick, key);
        self.bytes += cost;
        if self.bytes > self.budget {
            let target = self.budget / 10 * 7 + self.budget % 10 * 7 / 10;
            while self.bytes > target {
                let Some((_, key)) = self.recency.pop_first() else {
                    break;
                };
                if let Some((_, _, bytes)) = self.entries.remove(&key) {
                    self.bytes -= bytes;
                }
            }
        }
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    fn req(ext: &str, size: u64, attr: u32) -> ThumbRequest {
        ThumbRequest {
            key: 1,
            path: PathBuf::from(format!("file.{ext}")),
            file_size: size,
            modified: 0,
            attributes: attr,
            priority: ThumbPriority::Visible,
        }
    }
    #[test]
    fn routes_never_load_non_image_handlers_or_hydrate_cloud() {
        for ext in IMAGES {
            assert_eq!(route(&req(ext, 10 * 1024 * 1024, 0)), Route::Image);
            assert_eq!(route(&req(ext, 10 * 1024 * 1024 + 1, 0)), Route::LargeImage);
        }
        for ext in WORKER_TYPES.iter().copied().chain(["xyz", ""]) {
            assert_eq!(route(&req(ext, 1, 0)), Route::Worker);
        }
        for attr in [0x400000, 0x1000, 0x401000] {
            assert_eq!(route(&req("jpg", u64::MAX, attr)), Route::Cloud);
            assert_eq!(route(&req("png", 1, attr)), Route::Cloud);
            for ext in ["pdf", "xyz", "mp4"] {
                assert_eq!(route(&req(ext, 1, attr)), Route::Worker);
            }
        }
        assert_eq!(route(&req("JpG", 1, 0)), Route::Image);
    }
    #[test]
    fn all_exif_mappings_and_fit_use_oriented_dimensions() {
        for (o, bits) in [
            (0, 0),
            (1, 0),
            (2, 8),
            (3, 2),
            (4, 16),
            (5, 11),
            (6, 1),
            (7, 9),
            (8, 3),
            (9, 0),
            (65535, 0),
        ] {
            assert_eq!(orientation(o), bits);
        }
        for o in 1..=8 {
            let (w, h, sw, sh) = fit(400, 200, 96, o).unwrap();
            assert_eq!((sw, sh), (96, 48));
            assert_eq!((w, h), if o >= 5 { (48, 96) } else { (96, 48) });
        }
        assert_eq!(fit(20, 10, 96, 6), Some((10, 20, 20, 10)));
        assert_eq!(fit(0, 10, 96, 1), None);
    }
    #[test]
    fn embedded_thumbnail_only_when_large_enough_and_same_aspect() {
        // 12 MP 4:3 with a 160x120 EXIF thumbnail: class 48 / 96 / 128 yes, 192 no.
        for px in [48, 96, 128] {
            let (_, _, sw, sh) = fit(4000, 3000, px, 1).unwrap();
            assert!(embedded_usable(4000, 3000, 160, 120, sw, sh), "{px}");
        }
        let (_, _, sw, sh) = fit(4000, 3000, 192, 1).unwrap();
        assert!(!embedded_usable(4000, 3000, 160, 120, sw, sh));
        // Portrait by EXIF (stored landscape): target in stored coordinates still fits.
        let (_, _, sw, sh) = fit(4000, 3000, 96, 6).unwrap();
        assert!(embedded_usable(4000, 3000, 160, 120, sw, sh));
        // 3:2 or 16:9 frame with a letterboxed 4:3 thumbnail: rejected.
        let (_, _, sw, sh) = fit(6000, 4000, 48, 1).unwrap();
        assert!(!embedded_usable(6000, 4000, 160, 120, sw, sh));
        let (_, _, sw, sh) = fit(1920, 1080, 48, 1).unwrap();
        assert!(!embedded_usable(1920, 1080, 160, 120, sw, sh));
        assert!(embedded_usable(1920, 1080, 160, 90, sw, sh));
        // Rounding of odd sizes stays within 1 %; empty sizes never pass.
        assert!(embedded_usable(4032, 3024, 160, 121, 48, 36));
        assert!(!embedded_usable(0, 3000, 160, 120, 48, 36));
        assert!(!embedded_usable(4000, 3000, 0, 0, 0, 0));
    }
    fn job(generation: u64, key: u64, priority: ThumbPriority) -> Job {
        let mut r = req("jpg", 1, 0);
        r.key = key;
        r.priority = priority;
        Job {
            generation,
            size: ThumbSize::for_pixels(96),
            request: r,
            cache_key: [key as u8; 20],
            no_worker: false,
            started: std::time::Instant::now(),
        }
    }
    #[test]
    fn visible_keep_viewport_order_prefetch_waits_retry_goes_first() {
        let mut q = Queue::default();
        assert!(q.can_accept(1) && q.accept(1));
        // The UI sends visible positions top-left first, then prefetch (above, below).
        q.replace(vec![
            job(1, 10, ThumbPriority::Visible),
            job(1, 11, ThumbPriority::Visible),
            job(1, 5, ThumbPriority::Prefetch),
            job(1, 12, ThumbPriority::Visible),
            job(1, 20, ThumbPriority::Prefetch),
        ]);
        let mut order = vec![q.pop().unwrap().request.key];
        q.retry(job(1, 99, ThumbPriority::Visible));
        // A stale-generation retry is discarded.
        q.retry(job(0, 98, ThumbPriority::Visible));
        while let Some(job) = q.pop() {
            order.push(job.request.key);
        }
        assert_eq!(order, [10, 99, 11, 12, 5, 20]);
        assert!(!q.can_accept(0));
        assert!(q.can_accept(1) && q.can_accept(2));
        q.stop();
        assert!(!q.can_accept(3));
    }
    #[test]
    fn queue_replaces_both_priorities_preserves_busy_drops_old_generations() {
        let mut q = Queue::default();
        assert!(q.accept(1));
        q.replace(vec![
            job(1, 1, ThumbPriority::Prefetch),
            job(1, 2, ThumbPriority::Visible),
        ]);
        let busy = q.pop().unwrap();
        assert_eq!(busy.request.key, 2);
        q.replace(vec![
            job(1, 2, ThumbPriority::Visible),
            job(1, 3, ThumbPriority::Prefetch),
        ]);
        assert_eq!(q.pop().unwrap().request.key, 3);
        assert!(q.pop().is_none());
        q.finish(&busy);
        assert!(q.accept(2));
        q.replace(vec![job(2, 4, ThumbPriority::Visible)]);
        assert!(!q.accept(1));
        assert_eq!(q.pop().unwrap().generation, 2);
        q.stop();
        assert!(!q.accept(3));
    }
    #[test]
    fn memory_accounts_pixels_recency_and_eviction_to_seventy_percent() {
        let mut m = Memory::new(640);
        for n in 0..10 {
            m.insert([n; 20], ThumbOutcome::None);
        }
        assert_eq!(m.bytes(), 640);
        assert!(m.get(&[0; 20]).is_some());
        m.insert([10; 20], ThumbOutcome::None);
        assert_eq!(m.bytes(), 448);
        assert!(m.get(&[1; 20]).is_none());
        assert!(m.get(&[0; 20]).is_some());
        let bitmap = super::super::ThumbBitmap {
            width: 2,
            height: 2,
            stride: 8,
            pixels: vec![0; 16].into(),
        };
        m.insert([20; 20], ThumbOutcome::Bitmap(bitmap.clone()));
        assert_eq!(m.bytes(), 528);
        m.insert([20; 20], ThumbOutcome::None);
        assert_eq!(m.bytes(), 512);
        m.clock = u64::MAX;
        assert!(m.get(&[20; 20]).is_some());
        let mut tiny = Memory::new(63);
        tiny.insert([0; 20], ThumbOutcome::None);
        assert_eq!(tiny.bytes(), 0);
    }
}

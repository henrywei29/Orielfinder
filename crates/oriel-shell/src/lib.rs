//! Safe, UI-independent system icon service.
//!
//! Start after the first frame. Drain results on a posted UI message, dropping stale
//! generations. The wake callback runs on workers and must be quick and non-panicking.
//! Pending batches are replaced; already running work and urgent requests survive.
//! No Shell calls, COM objects, HWNDs or rendering resources cross the public boundary.
#[cfg(any(test, feature = "release"))]
pub mod archive_assoc;
mod background;
pub mod clipboard;
pub mod context_menu;
pub mod dark_mode;
pub mod default_fm;
pub mod dragdrop;
pub mod external_downloaders;
pub mod fetch;
pub mod file_dialog_reg;
pub mod fileops;
mod find_program;
pub mod folder_window;
pub mod home;
mod http;
pub use http::{local_download_rpc, new_download_rpc_id};
pub mod icon_files;
mod logic;
pub mod marked;
mod media;
mod native;
pub mod ocr;
pub mod quick_access;
pub mod recent_opens;
pub mod ui_language;
pub mod update;
pub mod wsearch;
pub use media::{media_playback_available, MediaProperties};
pub mod office;
pub mod pdf;
pub mod recycle;
mod registry;
pub mod rotate;
pub mod shellnew;
pub mod suggestions;
pub mod system_items;
pub use find_program::find_program;
pub use home::{
    DriveInfo, DriveKind, FavoritesSource, HomeData, HomeEvent, HomeService, QuickFolder,
};
pub use recycle::{
    BinBackend, BinError, BinEvent, BinItem, BinItemId, BinTotals, ItemResult, NativeBin,
    RecycleService,
};
pub use system_items::ItemId;
pub mod thumbs;
pub use thumbs::{
    default_cache_dir, supports_thumbnail, ThumbBitmap, ThumbConfig, ThumbOutcome, ThumbPriority,
    ThumbRequest, ThumbResult, ThumbSize, ThumbSource, ThumbnailService,
};
#[doc(hidden)]
pub use thumbs::{ItemProfile, ProfileKind, Stages};

use logic::{Lru, Queue};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{Error, Result};

/// The high bits above the pane-local generation hold the request owner.
pub const OWNER_SHIFT: u32 = 40;

/// Extracts the request owner. Untagged generations belong to owner 0.
pub fn owner_of(generation: u64) -> u64 {
    generation >> OWNER_SHIFT
}

/// Exact output dimensions, clamped to 1..=256 (the largest system image list).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct IconSize(u32);

impl IconSize {
    pub fn new(pixels: u32) -> Self {
        Self(pixels.clamp(1, 256))
    }
    /// 100/125/150/200% maps to 16/20/24/32. Other positive finite scales
    /// round 16*scale to whole pixels, clamped to 16..=256; invalid scales use 16.
    pub fn from_scale(scale: f64) -> Self {
        Self(logic::pixels_for_scale(scale))
    }
    pub fn pixels(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Debug)]
pub struct IconBitmap {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    /// Top-down 32bpp premultiplied BGRA, exactly width*height*4 bytes.
    pub pixels: Arc<[u8]>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum GenericKind {
    File,
    Folder,
}

#[derive(Clone, Debug)]
pub enum IconSource {
    /// A dummy filename and USEFILEATTRIBUTES; never probes the disk.
    Extension(String),
    Folder,
    /// Caller-supplied WIN32_FIND_DATA attributes; no caller-thread attribute query.
    Path {
        path: PathBuf,
        attributes: u32,
    },
    /// Something that Windows knows without a path, such as a program from the Store.
    Item(ItemId),
}

impl IconSource {
    pub fn extension(ext: impl Into<String>) -> Self {
        Self::Extension(ext.into())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IconPriority {
    Visible,
    Prefetch,
}

#[derive(Clone, Debug)]
pub struct IconRequest {
    pub key: u64,
    pub source: IconSource,
    pub priority: IconPriority,
}

impl IconRequest {
    pub fn visible(key: u64, source: IconSource) -> Self {
        Self {
            key,
            source,
            priority: IconPriority::Visible,
        }
    }
}

/// Per-file extraction is required for custom folders, drive roots and executable/
/// shortcut/icon types. `attributes` is the ordinary Win32 attribute bitmask.
pub fn requires_per_file(ext: &str, attributes: u32, drive_root: bool) -> bool {
    logic::per_file(ext, attributes, drive_root)
}

#[derive(Debug)]
pub enum ShellResult {
    Icon {
        generation: u64,
        key: u64,
        bitmap: Result<IconBitmap>,
        elapsed: Duration,
    },
    TypeName {
        generation: u64,
        key: u64,
        name: Result<String>,
        elapsed: Duration,
    },
    Opened {
        generation: u64,
        key: u64,
        result: Result<()>,
        elapsed: Duration,
    },
    WorkerError {
        worker: usize,
        error: Error,
    },
}

enum Job {
    Icon {
        generation: u64,
        size: IconSize,
        request: IconRequest,
    },
    TypeName {
        generation: u64,
        key: u64,
        ext: Option<String>,
    },
    Open {
        generation: u64,
        key: u64,
        path: PathBuf,
    },
}

type Cell<T> = Arc<OnceLock<Result<T>>>;
type BitmapLru = Lru<(i32, IconSize), Cell<IconBitmap>>;
type ItemLru = Lru<(ItemId, IconSize), Cell<IconBitmap>>;

#[derive(Default)]
struct Caches {
    indices: Mutex<HashMap<Option<String>, Cell<i32>>>,
    // Only USEFILEATTRIBUTES type indices enter this shared map.
    bitmaps: Mutex<HashMap<(i32, IconSize), Cell<IconBitmap>>>,
    file_bitmaps: Mutex<Option<BitmapLru>>,
    item_bitmaps: Mutex<Option<ItemLru>>,
    names: Mutex<HashMap<Option<String>, Cell<String>>>,
    generic: Mutex<HashMap<(GenericKind, IconSize), IconBitmap>>,
    files: Mutex<Option<Lru<Vec<u16>, Cell<i32>>>>,
}

// A poisoned lock can only come from a caller's unwind; preserve owned data rather
// than panicking (the application uses panic=abort). No user callback runs locked.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn cell<K: Eq + std::hash::Hash, V>(map: &Mutex<HashMap<K, Cell<V>>>, key: K) -> Cell<V> {
    lock(map).entry(key).or_default().clone()
}

fn extension(ext: &str) -> String {
    ext.trim_start_matches('.').to_lowercase()
}

impl Caches {
    fn bitmap_cell(&self, index: i32, size: IconSize, per_file: bool) -> Cell<IconBitmap> {
        if !per_file {
            return cell(&self.bitmaps, (index, size));
        }
        if let Some(entry) = lock(&self.bitmaps).get(&(index, size)).cloned() {
            return entry;
        }
        lock(&self.file_bitmaps)
            .get_or_insert_with(|| Lru::new(256))
            .get_or_insert_with((index, size), Cell::default)
    }
    fn warm_generic(
        &self,
        native: &mut native::Native,
        size: IconSize,
        wake: &Arc<dyn Fn() + Send + Sync>,
    ) {
        for kind in [GenericKind::File, GenericKind::Folder] {
            if lock(&self.generic).contains_key(&(kind, size)) {
                continue;
            }
            let source = match kind {
                GenericKind::File => IconSource::extension(""),
                GenericKind::Folder => IconSource::Folder,
            };
            // Failure remains None for the cheap getter; index/bitmap errors are
            // cached, so subsequent attempts cannot loop through Shell calls.
            if let Ok(bitmap) = self.icon(native, source, size) {
                let fresh = lock(&self.generic).insert((kind, size), bitmap).is_none();
                if fresh {
                    wake();
                }
            }
        }
    }
    fn index(&self, ext: Option<String>) -> Result<i32> {
        let entry = cell(&self.indices, ext.clone());
        entry
            .get_or_init(|| native::type_info(ext.as_deref(), false).map(|i| i.iIcon))
            .clone()
    }
    fn name(&self, ext: Option<String>) -> Result<String> {
        let entry = cell(&self.names, ext.clone());
        entry
            .get_or_init(|| {
                native::type_info(ext.as_deref(), true).map(|info| {
                    let end = info
                        .szTypeName
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(info.szTypeName.len());
                    String::from_utf16_lossy(&info.szTypeName[..end])
                })
            })
            .clone()
    }
    fn cached_name(&self, ext: Option<String>) -> Option<String> {
        let entry = lock(&self.names).get(&ext).cloned()?;
        entry.get()?.as_ref().ok().cloned()
    }
    fn bitmap(
        &self,
        native: &mut native::Native,
        index: i32,
        size: IconSize,
        per_file: bool,
    ) -> Result<IconBitmap> {
        // The selector drops all mutex guards before OnceLock may invoke WIC/Shell.
        let entry = self.bitmap_cell(index, size, per_file);
        entry
            .get_or_init(|| native.render(index, size.pixels()))
            .clone()
    }
    fn item_bitmap(
        &self,
        native: &native::Native,
        item: ItemId,
        size: IconSize,
    ) -> Result<IconBitmap> {
        let entry = lock(&self.item_bitmaps)
            .get_or_insert_with(|| Lru::new(256))
            .get_or_insert_with((item.clone(), size), Cell::default);
        entry
            .get_or_init(|| native.render_item(&item, size.pixels()))
            .clone()
    }
    fn icon(
        &self,
        native: &mut native::Native,
        source: IconSource,
        size: IconSize,
    ) -> Result<IconBitmap> {
        let (index, per_file) = match source {
            IconSource::Item(item) => return self.item_bitmap(native, item, size),
            IconSource::Extension(ext) => (self.index(Some(extension(&ext)))?, false),
            IconSource::Folder => (self.index(None)?, false),
            IconSource::Path { path, attributes } => {
                let ext = path
                    .extension()
                    .map(|e| extension(&e.to_string_lossy()))
                    .unwrap_or_default();
                if requires_per_file(&ext, attributes, native::is_drive_root(&path)) {
                    let entry = lock(&self.files)
                        .get_or_insert_with(|| Lru::new(128))
                        .get_or_insert_with(native::path_key(&path), Cell::default);
                    (
                        entry.get_or_init(|| native::file_index(&path)).clone()?,
                        true,
                    )
                } else {
                    (
                        self.index(if attributes & 0x10 != 0 {
                            None
                        } else {
                            Some(ext)
                        })?,
                        false,
                    )
                }
            }
        };
        self.bitmap(native, index, size, per_file)
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    use windows::Win32::Foundation::E_FAIL;

    #[test]
    fn per_file_bitmaps_are_bounded_without_growing_type_map() {
        let caches = Caches::default();
        for index in 0..1024 {
            for size in [IconSize::new(16), IconSize::new(32)] {
                let entry = caches.bitmap_cell(index, size, true);
                entry.get_or_init(|| {
                    if index % 2 == 0 {
                        Ok(IconBitmap {
                            width: 1,
                            height: 1,
                            stride: 4,
                            pixels: Arc::from([0; 4]),
                        })
                    } else {
                        Err(Error::from_hresult(E_FAIL))
                    }
                });
                assert!(
                    lock(&caches.bitmaps).is_empty(),
                    "per-file index leaked into type cache"
                );
                assert!(lock(&caches.file_bitmaps).as_ref().map_or(0, Lru::len) <= 256);
            }
        }
        assert_eq!(lock(&caches.file_bitmaps).as_ref().unwrap().len(), 256);
    }

    #[test]
    fn per_file_bitmap_failures_are_reused_until_eviction() {
        let caches = Caches::default();
        let size = IconSize::new(20);
        let original = caches.bitmap_cell(1, size, true);
        original.get_or_init(|| Err(Error::from_hresult(E_FAIL)));
        let cached = caches.bitmap_cell(1, size, true);
        assert!(Arc::ptr_eq(&original, &cached));
        assert!(cached
            .get_or_init(|| panic!("cached failure must not render again"))
            .is_err());
        for index in 2..=257 {
            caches.bitmap_cell(index, size, true);
        }
        assert!(!Arc::ptr_eq(&original, &caches.bitmap_cell(1, size, true)));
    }

    #[test]
    fn per_file_bitmap_reuses_existing_type_cell() {
        let caches = Caches::default();
        let size = IconSize::new(24);
        let shared = caches.bitmap_cell(7, size, false);
        let file = caches.bitmap_cell(7, size, true);
        assert!(Arc::ptr_eq(&shared, &file));
        assert!(lock(&caches.file_bitmaps).is_none());
        assert_eq!(lock(&caches.bitmaps).len(), 1);
    }
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue<Job>>,
    changed: Condvar,
    caches: Caches,
}

impl Shared {
    fn stop(&self) {
        lock(&self.queue).stop();
        self.changed.notify_all();
    }
    fn next(&self) -> Option<Job> {
        let mut queue = lock(&self.queue);
        loop {
            if queue.stopped {
                return None;
            }
            if let Some(job) = queue.pop() {
                return Some(job);
            }
            queue = self.changed.wait(queue).unwrap_or_else(|p| p.into_inner());
        }
    }
}

pub struct IconService {
    shared: Arc<Shared>,
    exited: Mutex<mpsc::Receiver<()>>,
}

/// Shared M2.2 caches handed to a preview worker before it initializes COM.
#[derive(Clone)]
pub struct PreviewAssets(Arc<Shared>);

/// Thread-local Shell/WIC client sharing the existing icon and type-name caches.
pub struct PreviewShell {
    shared: Arc<Shared>,
    native: Option<native::Native>,
    images: Option<thumbs::wic::Native>,
    _apartment: native::Apartment,
}

/// Preview-panel image: top-down premultiplied BGRA (`stride * height` bytes) and the
/// displayed (EXIF-oriented) size of the original. `original` is the bitmap size for a
/// cached Shell thumbnail, whose source size is unknown.
pub struct PreviewImage {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub pixels: Arc<[u8]>,
    pub original: [u32; 2],
    pub orientation: u16,
}

impl PreviewAssets {
    pub fn open(self) -> Result<PreviewShell> {
        Ok(PreviewShell {
            shared: self.0,
            native: None,
            images: None,
            _apartment: native::Apartment::initialize()?,
        })
    }
}

impl PreviewShell {
    pub fn type_name(&self, ext: Option<&str>) -> Result<String> {
        self.shared.caches.name(ext.map(extension))
    }

    pub fn icon(&mut self, source: IconSource, size: IconSize) -> Result<IconBitmap> {
        let native = match &mut self.native {
            Some(native) => native,
            slot @ None => slot.insert(native::Native::new()?),
        };
        self.shared.caches.icon(native, source, size)
    }

    fn images(&mut self) -> Result<&thumbs::wic::Native> {
        Ok(match &mut self.images {
            Some(images) => images,
            slot @ None => slot.insert(thumbs::wic::Native::preview()?),
        })
    }

    /// WIC decode of frame 0 (EXIF applied) fitted into `bound` displayed pixels and
    /// `max_pixels`, never upscaled. Reads the file; never use it for cloud placeholders.
    pub fn decode_image(
        &mut self,
        path: &Path,
        bound: [u32; 2],
        max_pixels: u64,
    ) -> Result<PreviewImage> {
        let decoded = self.images()?.decode_preview(path, bound, max_pixels)?;
        Ok(PreviewImage {
            width: decoded.bitmap.width,
            height: decoded.bitmap.height,
            stride: decoded.bitmap.stride,
            pixels: decoded.bitmap.pixels,
            original: decoded.original,
            orientation: decoded.orientation,
        })
    }

    /// Shell thumbnail (at most 512 px). `cached_only` never generates one, so a cloud
    /// placeholder is never downloaded.
    pub fn thumbnail_image(
        &mut self,
        path: &Path,
        pixels: u32,
        cached_only: bool,
    ) -> Result<PreviewImage> {
        let bitmap =
            self.images()?
                .shell(path, thumbs::ThumbSize::for_pixels(pixels), cached_only)?;
        Ok(PreviewImage {
            width: bitmap.width,
            height: bitmap.height,
            stride: bitmap.stride,
            original: [bitmap.width, bitmap.height],
            pixels: bitmap.pixels,
            orientation: 1,
        })
    }
}

impl IconService {
    pub fn preview_assets(&self) -> PreviewAssets {
        PreviewAssets(self.shared.clone())
    }

    /// Starts exactly two named STA workers. Thread-spawn failures are synchronous
    /// I/O errors; apartment/WIC failures arrive as WorkerError and request errors.
    pub fn start(
        results: mpsc::Sender<ShellResult>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let (exit_tx, exit_rx) = mpsc::channel();
        for worker in 0..2 {
            let state = shared.clone();
            let tx = results.clone();
            let wake = wake.clone();
            let exit_tx = exit_tx.clone();
            if let Err(error) = std::thread::Builder::new()
                .name(format!("oriel-icons-sta-{worker}"))
                .spawn(move || {
                    worker_loop(worker, &state, &tx, &wake);
                    // Exit is acknowledged after releasing all thread-local COM state.
                    // A dropped service no longer needs the acknowledgement.
                    let _ = exit_tx.send(());
                })
            {
                shared.stop();
                return Err(error);
            }
        }
        Ok(Self {
            shared,
            exited: Mutex::new(exit_rx),
        })
    }

    pub fn request_batch(&self, generation: u64, size: IconSize, items: Vec<IconRequest>) {
        let mut visible = Vec::new();
        let mut prefetch = Vec::new();
        for request in items {
            let priority = request.priority;
            let job = Job::Icon {
                generation,
                size,
                request,
            };
            match priority {
                IconPriority::Visible => visible.push(job),
                IconPriority::Prefetch => prefetch.push(job),
            }
        }
        let mut queue = lock(&self.shared.queue);
        if queue.stopped {
            return;
        }
        queue.replace(owner_of(generation), visible, prefetch);
        drop(queue);
        self.shared.changed.notify_all();
    }

    /// Drops queued visible and prefetch icons for owners outside `owners`.
    pub fn retain_owners(&self, owners: &[u64]) {
        lock(&self.shared.queue).retain_owners(owners);
    }

    fn urgent(&self, job: Job) {
        let mut queue = lock(&self.shared.queue);
        if queue.stopped {
            return;
        }
        queue.urgent.push_back(job);
        drop(queue);
        self.shared.changed.notify_one();
    }
    pub fn open_default(&self, generation: u64, key: u64, path: impl Into<PathBuf>) {
        self.urgent(Job::Open {
            generation,
            key,
            path: path.into(),
        });
    }
    pub fn type_name(&self, generation: u64, key: u64, ext: &str) {
        self.urgent(Job::TypeName {
            generation,
            key,
            ext: Some(extension(ext)),
        });
    }
    pub fn folder_type_name(&self, generation: u64, key: u64) {
        self.urgent(Job::TypeName {
            generation,
            key,
            ext: None,
        });
    }
    pub fn cached_type_name(&self, ext: &str) -> Option<String> {
        self.shared.caches.cached_name(Some(extension(ext)))
    }
    pub fn cached_folder_type_name(&self) -> Option<String> {
        self.shared.caches.cached_name(None)
    }
    /// Startup pre-renders file/folder icons at 16, 20, 24, 32 px on a worker.
    /// Other sizes are warmed when a batch at that size starts on a worker.
    /// Returns None before ready or after extraction failure. Never calls Shell.
    pub fn generic_icon(&self, kind: GenericKind, size: IconSize) -> Option<IconBitmap> {
        lock(&self.shared.caches.generic)
            .get(&(kind, size))
            .cloned()
    }
    /// Stops pending work, then waits only for exit notices within `budget`.
    /// A stuck Shell extension is detached; this never joins a worker.
    pub fn shutdown(self, budget: Duration) -> bool {
        let start = Instant::now();
        self.request_stop();
        self.wait_stopped(budget.saturating_sub(start.elapsed()))
    }
    /// Signal without waiting so the app can stop both icon and thumbnail STAs
    /// before spending one shared shutdown budget.
    pub fn request_stop(&self) {
        self.shared.stop();
    }
    pub fn wait_stopped(self, budget: Duration) -> bool {
        let start = Instant::now();
        let exited = lock(&self.exited);
        (0..2).all(|_| {
            exited
                .recv_timeout(budget.saturating_sub(start.elapsed()))
                .is_ok()
        })
    }
}

impl Drop for IconService {
    fn drop(&mut self) {
        self.shared.stop();
    }
}

fn send(tx: &mpsc::Sender<ShellResult>, wake: &Arc<dyn Fn() + Send + Sync>, result: ShellResult) {
    if tx.send(result).is_ok() {
        wake();
    }
}

fn worker_loop(
    worker: usize,
    shared: &Shared,
    tx: &mpsc::Sender<ShellResult>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) {
    // Declaration order matters: native is released before the apartment guard.
    let apartment = native::Apartment::initialize();
    let mut native = apartment
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|_| native::Native::new());
    if let Err(error) = &native {
        send(
            tx,
            wake,
            ShellResult::WorkerError {
                worker,
                error: error.clone(),
            },
        );
    }
    if worker == 0 {
        if let Ok(native) = &mut native {
            for px in [16, 20, 24, 32] {
                if lock(&shared.queue).stopped {
                    break;
                }
                shared.caches.warm_generic(native, IconSize::new(px), wake);
            }
        }
    }
    while let Some(job) = shared.next() {
        let start = Instant::now();
        let result = match job {
            Job::Icon {
                generation,
                size,
                request,
            } => {
                let bitmap = native.as_mut().map_err(|e| e.clone()).and_then(|n| {
                    shared.caches.warm_generic(n, size, wake);
                    shared.caches.icon(n, request.source, size)
                });
                ShellResult::Icon {
                    generation,
                    key: request.key,
                    bitmap,
                    elapsed: start.elapsed(),
                }
            }
            Job::TypeName {
                generation,
                key,
                ext,
            } => {
                let name = native
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|_| shared.caches.name(ext));
                ShellResult::TypeName {
                    generation,
                    key,
                    name,
                    elapsed: start.elapsed(),
                }
            }
            Job::Open {
                generation,
                key,
                path,
            } => {
                let result = native
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|_| native::open(&path));
                ShellResult::Opened {
                    generation,
                    key,
                    result,
                    elapsed: start.elapsed(),
                }
            }
        };
        send(tx, wake, result);
    }
    drop(native);
    drop(apartment);
}

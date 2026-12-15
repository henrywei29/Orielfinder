//! Real WIC / Shell integration for the in-process thumbnail path. Temp files live under
//! `CARGO_TARGET_TMPDIR` (inside the build directory); the real `ThumbCacheV2` is never used.
use oriel_shell::{
    default_cache_dir, supports_thumbnail, ThumbBitmap, ThumbConfig, ThumbOutcome, ThumbPriority,
    ThumbRequest, ThumbResult, ThumbSize, ThumbSource, ThumbnailService,
};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Barrier};
use std::time::{Duration, Instant};
use windows::core::{w, GUID, PROPVARIANT};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, StructuredStorage::IPropertyBag2, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED,
};

const RED: [u8; 3] = [0, 0, 255]; // BGR
const BLUE: [u8; 3] = [255, 0, 0];

fn temp_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("thumbs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 24bpp BGR pixels: `w x h`, blue with a red `w/4 x h/4` marker in the top-left corner.
fn marker_pixels(w: u32, h: u32) -> Vec<u8> {
    let mut px = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            px.extend_from_slice(if x < w / 4 && y < h / 4 { &RED } else { &BLUE });
        }
    }
    px
}

/// Encodes BGR pixels with WIC (`container` = JPEG / PNG), optionally with EXIF orientation.
fn encode(path: &Path, container: &GUID, w: u32, h: u32, orientation: Option<u16>) {
    encode_with(path, container, w, h, orientation, None);
}

/// 24bpp BGR: green with a red `w/4 x h/4` marker top-left (embedded thumbnails).
fn thumb_pixels(w: u32, h: u32) -> Vec<u8> {
    marker_pixels(w, h)
        .chunks(3)
        .flat_map(|p| if p == BLUE { GREEN } else { RED })
        .collect()
}
const GREEN: [u8; 3] = [0, 255, 0];
fn is_green(p: [u8; 4]) -> bool {
    p[1] > 180 && p[0] < 80 && p[2] < 80
}

/// `encode` plus an embedded `tw x th` thumbnail (`thumb_pixels`), as cameras write.
fn encode_with(
    path: &Path,
    container: &GUID,
    w: u32,
    h: u32,
    orientation: Option<u16>,
    thumbnail: Option<(u32, u32)>,
) {
    // SAFETY: test-thread MTA (idempotent), owned COM objects, buffers outlive the calls.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
        let stream = factory.CreateStream().unwrap();
        let wide: Vec<u16> = path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain([0])
            .collect();
        stream
            .InitializeFromFilename(windows::core::PCWSTR(wide.as_ptr()), 0x4000_0000)
            .unwrap();
        let encoder = factory.CreateEncoder(container, std::ptr::null()).unwrap();
        encoder
            .Initialize(&stream, WICBitmapEncoderNoCache)
            .unwrap();
        let mut frame: Option<IWICBitmapFrameEncode> = None;
        let mut bag: Option<IPropertyBag2> = None;
        encoder.CreateNewFrame(&mut frame, &mut bag).unwrap();
        let frame = frame.unwrap();
        frame.Initialize(bag.as_ref()).unwrap();
        frame.SetSize(w, h).unwrap();
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format).unwrap();
        assert_eq!(format, GUID_WICPixelFormat24bppBGR);
        if let Some(o) = orientation {
            let writer = frame.GetMetadataQueryWriter().unwrap();
            writer
                .SetMetadataByName(w!("/app1/ifd/{ushort=274}"), &PROPVARIANT::from(o))
                .unwrap();
        }
        if let Some((tw, th)) = thumbnail {
            let tpx = thumb_pixels(tw, th);
            let thumb = factory
                .CreateBitmapFromMemory(tw, th, &GUID_WICPixelFormat24bppBGR, tw * 3, &tpx)
                .unwrap();
            frame.SetThumbnail(&thumb).unwrap();
        }
        let px = marker_pixels(w, h);
        frame.WritePixels(h, w * 3, &px).unwrap();
        frame.Commit().unwrap();
        encoder.Commit().unwrap();
    }
}

/// Plain 24-bit bottom-up BMP (no WIC), used for the > 10 MiB large-image route.
pub fn write_bmp(path: &Path, w: u32, h: u32) {
    let row = (w * 3).next_multiple_of(4);
    let size = 54 + row * h;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(b"BM");
    for v in [size, 0, 54, 40] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    for v in [0u32, row * h, 2835, 2835, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let pixels = marker_pixels(w, h);
    for y in (0..h).rev() {
        let start = (y * w * 3) as usize;
        out.extend_from_slice(&pixels[start..start + (w * 3) as usize]);
        out.resize(out.len() + (row - w * 3) as usize, 0);
    }
    std::fs::write(path, out).unwrap();
}

fn request(key: u64, path: &Path) -> ThumbRequest {
    let meta = std::fs::metadata(path).ok();
    ThumbRequest {
        key,
        path: path.to_path_buf(),
        file_size: meta.as_ref().map_or(0, |m| m.len()),
        modified: meta.as_ref().map_or(0, |m| m.last_write_time()),
        attributes: 0,
        priority: ThumbPriority::Visible,
    }
}

struct Svc {
    service: ThumbnailService,
    rx: mpsc::Receiver<ThumbResult>,
}

impl Svc {
    fn start(config: ThumbConfig) -> Self {
        let (tx, rx) = mpsc::channel();
        let service = ThumbnailService::start(config, tx, Arc::new(|| {})).unwrap();
        assert!(service.wait_ready(Duration::from_secs(30)));
        Self { service, rx }
    }
    /// Next thumbnail result (worker errors are skipped and returned separately).
    fn next(&self) -> (u64, u64, ThumbOutcome, Option<ThumbSource>) {
        loop {
            match self.rx.recv_timeout(Duration::from_secs(30)).unwrap() {
                ThumbResult::Thumb {
                    generation,
                    key,
                    outcome,
                    source,
                    ..
                } => return (generation, key, outcome, source),
                ThumbResult::WorkerError { .. } => continue,
            }
        }
    }
    fn one(
        &self,
        generation: u64,
        px: u32,
        req: ThumbRequest,
    ) -> (ThumbOutcome, Option<ThumbSource>) {
        self.service
            .request_batch(generation, ThumbSize::for_pixels(px), vec![req]);
        let (g, _, outcome, source) = self.next();
        assert_eq!(g, generation);
        (outcome, source)
    }
}

fn no_worker(cache: Option<PathBuf>) -> ThumbConfig {
    let mut config = ThumbConfig::new(cache);
    config.worker_exe = Some(PathBuf::from("Z:\\definitely\\missing\\worker.exe"));
    config
}

fn bitmap(outcome: ThumbOutcome) -> ThumbBitmap {
    match outcome {
        ThumbOutcome::Bitmap(b) => b,
        ThumbOutcome::None => panic!("expected a bitmap"),
    }
}

fn pixel(b: &ThumbBitmap, x: u32, y: u32) -> [u8; 4] {
    let at = (y * b.stride + x * 4) as usize;
    b.pixels[at..at + 4].try_into().unwrap()
}

fn is_red(p: [u8; 4]) -> bool {
    p[2] > 180 && p[0] < 80
}
fn is_blue(p: [u8; 4]) -> bool {
    p[0] > 180 && p[2] < 80
}

#[test]
fn public_size_classes_and_defaults() {
    for (input, expected) in [
        (0, 48),
        (48, 48),
        (49, 96),
        (97, 128),
        (129, 192),
        (193, 256),
        (257, 384),
        (385, 512),
        (999, 512),
    ] {
        assert_eq!(ThumbSize::for_pixels(input).pixels(), expected);
    }
    let config = ThumbConfig::new(None);
    assert_eq!(config.threads, 4);
    assert_eq!(config.memory_budget, 192 * 1024 * 1024);
    assert_eq!(
        default_cache_dir(Path::new("data")),
        PathBuf::from("data").join("ThumbCacheV2")
    );
    for ext in ["JPG", ".jpeg", "pdf", "clip", "SVG", "m2ts"] {
        assert!(supports_thumbnail(ext));
    }
    assert!(!supports_thumbnail("xyz"));
}

#[test]
fn every_exif_orientation_decodes_upright() {
    let dir = temp_dir("orient");
    let svc = Svc::start(no_worker(None));
    // Where the stored top-left marker must appear after applying each orientation.
    let corner = |o: u16| match o {
        1 | 5 => (false, false),
        2 | 6 => (true, false),
        3 | 7 => (true, true),
        _ => (false, true), // 4, 8
    };
    for o in 1..=8u16 {
        let path = dir.join(format!("orient-{o}.jpg"));
        encode(&path, &GUID_ContainerFormatJpeg, 400, 200, Some(o));
        let (outcome, source) = svc.one(u64::from(o), 96, request(u64::from(o), &path));
        assert_eq!(source, Some(ThumbSource::Wic), "orientation {o}");
        let b = bitmap(outcome);
        let expected = if o >= 5 { (48, 96) } else { (96, 48) };
        assert_eq!((b.width, b.height), expected, "orientation {o}");
        assert_eq!(b.stride, b.width * 4);
        assert_eq!(b.pixels.len(), (b.stride * b.height) as usize);
        let (right, bottom) = corner(o);
        let (mx, my) = (b.width / 16, b.height / 16);
        let at = |r: bool, d: bool| {
            pixel(
                &b,
                if r { b.width - 1 - mx } else { mx },
                if d { b.height - 1 - my } else { my },
            )
        };
        assert!(is_red(at(right, bottom)), "orientation {o}: marker corner");
        assert!(
            is_blue(at(!right, !bottom)),
            "orientation {o}: opposite corner"
        );
        assert_eq!(pixel(&b, b.width / 2, b.height / 2)[3], 255, "opaque");
    }
    assert!(svc.service.shutdown(Duration::from_secs(5)));
}

#[test]
fn png_decodes_and_disk_cache_round_trips_exactly() {
    let dir = temp_dir("png");
    let cache = dir.join("ThumbCacheV2");
    let path = dir.join("picture.png");
    encode(&path, &GUID_ContainerFormatPng, 300, 200, None);
    let svc = Svc::start(no_worker(Some(cache.clone())));
    let (first, source) = svc.one(1, 96, request(7, &path));
    assert!(matches!(
        source,
        Some(ThumbSource::Wic | ThumbSource::WindowsCache)
    ));
    let first = bitmap(first);
    assert_eq!((first.width, first.height), (96, 64));
    assert!(is_red(pixel(&first, 2, 2)) && is_blue(pixel(&first, 90, 60)));
    // Memory hit, answered synchronously by request_batch.
    svc.service
        .request_batch(2, ThumbSize::for_pixels(96), vec![request(7, &path)]);
    match svc.rx.try_recv().unwrap() {
        ThumbResult::Thumb {
            generation: 2,
            source: Some(ThumbSource::Memory),
            outcome,
            ..
        } => assert_eq!(bitmap(outcome), first),
        other => panic!("{other:?}"),
    }
    assert!(svc.service.memory_bytes() >= first.pixels.len());
    assert!(svc.service.shutdown(Duration::from_secs(5)));
    if source == Some(ThumbSource::Wic) {
        // Fresh service, same disk cache: identical pixels from ThumbCacheV2.
        let svc = Svc::start(no_worker(Some(cache.clone())));
        let (again, source) = svc.one(1, 96, request(7, &path));
        assert_eq!(source, Some(ThumbSource::Disk));
        assert_eq!(bitmap(again), first);
        assert!(svc.service.shutdown(Duration::from_secs(5)));
    }
    assert_only_complete_entries(&cache);
}

#[test]
fn embedded_thumbnail_stands_in_only_when_large_enough_and_same_aspect() {
    let dir = temp_dir("embedded");
    let svc = Svc::start(no_worker(None));
    let mut generation = 0;
    let mut one = |px: u32, path: &Path| {
        generation += 1;
        let (outcome, source) = svc.one(generation, px, request(generation, path));
        assert_eq!(source, Some(ThumbSource::Wic), "{}", path.display());
        bitmap(outcome)
    };
    // Marker corner after the orientation (1: top-left, 6: top-right) — same rule as the frame.
    for (o, right, dims) in [(1u16, false, (96, 72)), (6, true, (72, 96))] {
        let path = dir.join(format!("camera-{o}.jpg"));
        encode_with(
            &path,
            &GUID_ContainerFormatJpeg,
            1600,
            1200,
            Some(o),
            Some((160, 120)),
        );
        let b = one(96, &path);
        assert_eq!((b.width, b.height), dims, "orientation {o}");
        assert!(
            is_green(pixel(&b, b.width / 2, b.height / 2)),
            "thumbnail used"
        );
        let x = if right { b.width - 3 } else { 2 };
        assert!(is_red(pixel(&b, x, 2)), "orientation {o}: marker corner");
        // Class 192 needs more than 160 x 120: the frame itself is decoded (blue).
        let b = one(192, &path);
        assert!(is_blue(pixel(&b, b.width / 2, b.height / 2)), "frame used");
    }
    // 16:9 frame with a letterboxed 4:3 thumbnail: never used.
    let path = dir.join("wide.jpg");
    encode_with(
        &path,
        &GUID_ContainerFormatJpeg,
        1920,
        1080,
        None,
        Some((160, 120)),
    );
    let b = one(48, &path);
    assert_eq!((b.width, b.height), (48, 27));
    assert!(is_blue(pixel(&b, b.width / 2, b.height / 2)));
    assert!(svc.service.shutdown(Duration::from_secs(5)));
}

#[test]
fn disk_writes_run_in_background_and_shutdown_never_waits_for_them() {
    let dir = temp_dir("writer");
    let cache = dir.join("ThumbCacheV2");
    let paths: Vec<_> = (0..16)
        .map(|n| {
            let path = dir.join(format!("p{n:02}.png"));
            encode(&path, &GUID_ContainerFormatPng, 300, 200, None);
            path
        })
        .collect();
    let batch = |svc: &Svc, generation: u64, px: u32| {
        let items = paths
            .iter()
            .enumerate()
            .map(|(n, p)| request(n as u64, p))
            .collect();
        svc.service
            .request_batch(generation, ThumbSize::for_pixels(px), items);
        (0..paths.len())
            .map(|_| {
                let (g, _, outcome, source) = svc.next();
                assert_eq!(g, generation);
                assert!(matches!(outcome, ThumbOutcome::Bitmap(_)));
                source
            })
            .collect::<Vec<_>>()
    };
    let svc = Svc::start(no_worker(Some(cache.clone())));
    let sources = batch(&svc, 1, 96);
    assert!(svc.service.flush_disk_writes(Duration::from_secs(10)));
    assert_eq!(svc.service.disk_writes_dropped(), 0);
    assert!(svc.service.shutdown(Duration::from_secs(5)));
    if sources.iter().all(|s| *s == Some(ThumbSource::Wic)) {
        let svc = Svc::start(no_worker(Some(cache.clone())));
        assert!(batch(&svc, 1, 96)
            .iter()
            .all(|s| *s == Some(ThumbSource::Disk)));
        assert!(svc.service.shutdown(Duration::from_secs(5)));
    }
    // New class → 16 new writes; the app's exit path does not wait for them at all.
    let svc = Svc::start(no_worker(Some(cache.clone())));
    batch(&svc, 1, 192);
    let start = Instant::now();
    let _ = svc.service.shutdown(Duration::ZERO);
    assert!(
        start.elapsed() < Duration::from_millis(50),
        "{:?}",
        start.elapsed()
    );
    // The writer finishes or abandons within its 150 ms drain window; never a partial entry.
    std::thread::sleep(Duration::from_millis(400));
    assert_only_complete_entries(&cache);
    let svc = Svc::start(no_worker(Some(cache.clone())));
    assert!(batch(&svc, 1, 192).iter().all(|s| matches!(
        s,
        Some(ThumbSource::Disk | ThumbSource::Wic | ThumbSource::WindowsCache)
    )));
    assert!(svc.service.shutdown(Duration::from_secs(5)));
}

fn assert_only_complete_entries(cache: &Path) {
    for prefix in std::fs::read_dir(cache).unwrap() {
        for file in std::fs::read_dir(prefix.unwrap().path()).unwrap() {
            let name = file.unwrap().file_name().to_string_lossy().into_owned();
            assert!(name.ends_with(".thm") && !name.contains(".tmp"), "{name}");
        }
    }
}

#[test]
fn corrupt_image_falls_through_to_none_and_is_cached_on_disk() {
    let dir = temp_dir("corrupt");
    let cache = dir.join("ThumbCacheV2");
    let path = dir.join("broken.jpg");
    std::fs::write(&path, b"\xFF\xD8 definitely not a jpeg").unwrap();
    let svc = Svc::start(no_worker(Some(cache.clone())));
    assert_eq!(svc.one(1, 96, request(1, &path)).0, ThumbOutcome::None);
    assert!(svc.service.shutdown(Duration::from_secs(5)));
    let svc = Svc::start(no_worker(Some(cache.clone())));
    assert_eq!(
        svc.one(1, 96, request(1, &path)),
        (ThumbOutcome::None, Some(ThumbSource::Disk))
    );
    assert!(svc.service.shutdown(Duration::from_secs(5)));
    assert_only_complete_entries(&cache);
}

#[test]
fn worker_types_without_worker_are_none_in_memory_only() {
    let dir = temp_dir("noworker");
    let cache = dir.join("ThumbCacheV2");
    let path = dir.join("unsupported.xyz");
    std::fs::write(&path, b"no handler").unwrap();
    let svc = Svc::start(no_worker(Some(cache.clone())));
    assert_eq!(svc.one(1, 96, request(5, &path)).0, ThumbOutcome::None);
    assert!(
        svc.service.worker_disabled(),
        "missing exe disables the worker route"
    );
    assert!(svc.service.worker_pids().is_empty());
    svc.service
        .request_batch(2, ThumbSize::for_pixels(96), vec![request(5, &path)]);
    let hit = loop {
        match svc.rx.try_recv().unwrap() {
            ThumbResult::WorkerError { .. } => continue,
            other => break other,
        }
    };
    assert!(matches!(
        hit,
        ThumbResult::Thumb {
            generation: 2,
            outcome: ThumbOutcome::None,
            source: Some(ThumbSource::Memory),
            ..
        }
    ));
    assert!(svc.service.shutdown(Duration::from_secs(5)));
    // "Worker unavailable" is not persisted: the worker may work next session.
    assert!(!cache.exists() || std::fs::read_dir(&cache).unwrap().next().is_none());
}

#[test]
fn large_image_without_worker_uses_in_process_shell() {
    let dir = temp_dir("large");
    let path = dir.join("large.bmp");
    write_bmp(&path, 2000, 1800); // 10.8 MB > 10 MiB
    assert!(std::fs::metadata(&path).unwrap().len() > 10 * 1024 * 1024);
    let svc = Svc::start(no_worker(Some(dir.join("ThumbCacheV2"))));
    let (outcome, source) = svc.one(1, 96, request(1, &path));
    assert!(
        matches!(source, Some(ThumbSource::Shell | ThumbSource::WindowsCache)),
        "{source:?}"
    );
    let b = bitmap(outcome);
    assert!(b.width <= 96 && b.height <= 96 && b.width.max(b.height) >= 90);
    assert!(svc.service.shutdown(Duration::from_secs(5)));
}

#[test]
fn stale_generations_are_ignored_and_batches_replace_pending_work() {
    let dir = temp_dir("batches");
    let mut paths = Vec::new();
    for n in 0..24 {
        let path = dir.join(format!("p{n}.png"));
        encode(&path, &GUID_ContainerFormatPng, 64, 64, None);
        paths.push(path);
    }
    let mut config = no_worker(None);
    config.threads = 1;
    let svc = Svc::start(config);
    let all = |g: u64| -> Vec<ThumbRequest> {
        paths
            .iter()
            .enumerate()
            .map(|(k, p)| request(k as u64 + g * 100, p))
            .collect()
    };
    svc.service
        .request_batch(5, ThumbSize::for_pixels(48), all(5));
    // An older generation is refused outright; a replacement batch drops pending items.
    svc.service
        .request_batch(4, ThumbSize::for_pixels(48), all(4));
    svc.service
        .request_batch(5, ThumbSize::for_pixels(48), all(5)[..2].to_vec());
    let mut seen = Vec::new();
    while let Ok(ThumbResult::Thumb {
        generation, key, ..
    }) = svc.rx.recv_timeout(Duration::from_millis(1500))
    {
        assert_eq!(generation, 5);
        seen.push(key);
    }
    assert!(seen.contains(&500) && seen.contains(&501));
    assert!(
        seen.len() < 24,
        "replacement dropped pending work: {seen:?}"
    );
    assert!(svc.service.shutdown(Duration::from_secs(5)));
}

#[test]
fn idle_shutdown_under_shared_app_budget() {
    let mut samples = [Duration::ZERO; 5];
    for sample in &mut samples {
        let svc = Svc::start(ThumbConfig::new(None));
        let now = Instant::now();
        svc.service.request_stop();
        *sample = if svc.service.wait_stopped(Duration::from_millis(45)) {
            now.elapsed()
        } else {
            Duration::MAX
        };
    }
    samples.sort_unstable();
    assert!(samples[2] < Duration::from_millis(50), "{samples:?}");
}

#[test]
fn shutdown_budget_detaches_a_blocked_thread() {
    let dir = temp_dir("blocked");
    let path = dir.join("p.png");
    encode(&path, &GUID_ContainerFormatPng, 64, 64, None);
    let barrier = Arc::new(Barrier::new(2));
    let gate = barrier.clone();
    let (tx, rx) = mpsc::channel();
    let mut config = no_worker(None);
    config.threads = 1;
    let service = ThumbnailService::start(
        config,
        tx,
        Arc::new(move || {
            gate.wait(); // the STA thread blocks inside the wake callback
        }),
    )
    .unwrap();
    assert!(service.wait_ready(Duration::from_secs(30)));
    service.request_batch(1, ThumbSize::for_pixels(48), vec![request(1, &path)]);
    while rx.try_recv().is_err() {
        std::thread::sleep(Duration::from_millis(1));
    }
    let now = Instant::now();
    assert!(!service.shutdown(Duration::ZERO));
    assert!(now.elapsed() < Duration::from_millis(100));
    barrier.wait(); // release the detached thread
}

#[test]
fn disk_cleanup_deletes_only_own_stale_entries() {
    use std::fs::{self, FileTimes, OpenOptions};
    use std::time::SystemTime;
    let dir = PathBuf::from(temp_dir("cleanup").to_string_lossy().replace('/', "\\"));
    let cache = dir.join("ThumbCacheV2");
    let legacy = dir.join("ThumbCache");
    let outside = dir.join("outside");
    for d in [
        cache.join("aa"),
        cache.join("bb"),
        cache.join("zz"),
        legacy.join("aa"),
        outside.clone(),
    ] {
        fs::create_dir_all(d).unwrap();
    }
    let now = SystemTime::now();
    let days = |n: u64| now - Duration::from_secs(n * 86400);
    let put = |path: &Path, accessed: SystemTime, modified: SystemTime| {
        fs::write(path, b"OTH2-test").unwrap();
        let f = OpenOptions::new().write(true).open(path).unwrap();
        f.set_times(
            FileTimes::new()
                .set_accessed(accessed)
                .set_modified(modified),
        )
        .unwrap();
    };
    let name = |c: char| format!("{}.thm", c.to_string().repeat(40));
    let old = cache.join("aa").join(name('a'));
    let fresh = cache.join("aa").join(name('b'));
    let stale_tmp = cache.join("aa").join(format!("{}.tmp.1.2", name('c')));
    let young_tmp = cache.join("aa").join(format!("{}.tmp.3.4", name('d')));
    let foreign = cache.join("aa").join("notes.txt");
    let not_prefix = cache.join("zz").join(name('e'));
    let legacy_file = legacy.join("aa").join(name('f'));
    let outside_file = outside.join(name('1'));
    put(&old, days(8), days(8));
    put(&fresh, now, days(30));
    put(&stale_tmp, days(30), now - Duration::from_secs(7200));
    put(&young_tmp, days(30), now);
    for f in [&foreign, &not_prefix, &legacy_file, &outside_file] {
        put(f, days(30), days(30));
    }
    // A junction posing as a prefix directory must not be followed.
    let junction = cache.join("cc");
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(&outside)
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");

    let svc = Svc::start(no_worker(Some(cache.clone())));
    svc.service.cleanup_disk_cache().unwrap().join().unwrap();
    assert!(svc.service.shutdown(Duration::from_secs(5)));

    assert!(!old.exists(), "7+ days unused entry deleted");
    assert!(!stale_tmp.exists(), "tmp older than 1 hour deleted");
    assert!(!cache.join("bb").exists(), "empty prefix dir removed");
    for kept in [
        &fresh,
        &young_tmp,
        &foreign,
        &not_prefix,
        &legacy_file,
        &outside_file,
    ] {
        assert!(kept.exists(), "{} must be untouched", kept.display());
    }
    assert!(junction.exists(), "junction left alone");
    let _ = fs::remove_dir(&junction);
}

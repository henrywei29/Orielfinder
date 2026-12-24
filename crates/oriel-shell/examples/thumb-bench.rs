//! Visible-set thumbnail latency (M3 budget: 1080p window, cold <= 150 ms, warm <= 60 ms).
//!
//! `thumb-bench <folder> [--count 48] [--px 96] [--runs 5] [--threads 4] [--cache-dir <dir>]
//!               [--mode cold|warm|both] [--out <file.jsonl>] [--worker-exe <exe>]
//!               [--profile <file.jsonl>]`
//!
//! Per run: a fresh service and a fresh, empty disk cache (`cold`), then a second batch with a
//! new generation on the same service (`warm_memory`, memory LRU) and a fresh service reusing
//! that disk cache (`warm_disk`). The clock runs from just before `request_batch` until all
//! `count` results arrived; thread start + prewarm is reported separately (`start_to_ready_ms`).
//! The Windows thumbnail cache is not cleared: the source counts show where pixels came from.
//! `--profile` writes one record per cold item / disk write (stage times in microseconds,
//! offsets from the batch start) and prints per-stage, per-extension and per-thread summaries.
use oriel_shell::{
    supports_thumbnail, ItemProfile, ProfileKind, ThumbConfig, ThumbPriority, ThumbRequest,
    ThumbResult, ThumbSize, ThumbSource, ThumbnailService,
};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const COLD_BUDGET_MS: f64 = 150.0;
const WARM_BUDGET_MS: f64 = 60.0;

struct Options {
    folder: PathBuf,
    count: usize,
    px: u32,
    runs: usize,
    threads: usize,
    cache_dir: PathBuf,
    mode: String,
    out: Option<PathBuf>,
    worker_exe: Option<PathBuf>,
    profile: Option<PathBuf>,
}

fn parse() -> Result<Options, String> {
    let mut args = std::env::args_os().skip(1);
    let folder = PathBuf::from(args.next().ok_or("usage: thumb-bench <folder> [options]")?);
    let mut o = Options {
        // Stable (warm runs reuse it) and off drive C; the perf script passes --cache-dir.
        cache_dir: PathBuf::from(oriel_core::test_root::ROOT).join(r"runs\thumb-bench-cache"),
        folder,
        count: 48,
        px: 96,
        runs: 5,
        threads: 4,
        mode: "both".into(),
        out: None,
        worker_exe: None,
        profile: None,
    };
    while let Some(flag) = args.next() {
        let flag = flag.to_string_lossy().into_owned();
        let value = args.next().ok_or(format!("{flag} needs a value"))?;
        let text = value.to_string_lossy().into_owned();
        let number = || {
            text.parse::<usize>()
                .map_err(|_| format!("{flag}: not a number"))
        };
        match flag.as_str() {
            "--count" => o.count = number()?,
            "--px" => o.px = number()? as u32,
            "--runs" => o.runs = number()?.max(1),
            "--threads" => o.threads = number()?.max(1),
            "--cache-dir" => o.cache_dir = PathBuf::from(value),
            "--mode" if ["cold", "warm", "both"].contains(&text.as_str()) => o.mode = text,
            "--out" => o.out = Some(PathBuf::from(value)),
            "--worker-exe" => o.worker_exe = Some(PathBuf::from(value)),
            "--profile" => o.profile = Some(PathBuf::from(value)),
            _ => return Err(format!("unknown or invalid argument {flag} {text}")),
        }
    }
    if o.worker_exe.is_none() {
        o.worker_exe = std::env::current_exe()
            .ok()
            .and_then(|exe| find_worker(&exe));
    }
    Ok(o)
}

/// Cargo examples live one directory below the worker's normal release/debug directory.
fn find_worker(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let name = oriel_core::identity::CURRENT.data_dir_name;
    [Some(dir), dir.parent()]
        .into_iter()
        .flatten()
        .flat_map(|dir| {
            [
                dir.join(format!("{name}.Thumbs.exe")),
                dir.join(format!("{name}-Thumbs.exe")),
            ]
        })
        .find(|path| path.is_file())
}

#[cfg(test)]
mod worker_lookup_tests {
    use super::*;
    struct Cleanup {
        root: PathBuf,
        build: PathBuf,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            // Both are absolute; only remove the direct child this test created under build.
            if self.root.parent() == Some(self.build.as_path()) {
                let _ = std::fs::remove_dir_all(&self.root); // Test cleanup is best effort.
            }
        }
    }
    #[test]
    fn cargo_example_finds_identity_worker_in_parent_and_keeps_local_precedence() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let build = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../build")
            .canonicalize()
            .unwrap();
        let root = build.join(format!(
            "bench-worker-{}-{unique}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        let _cleanup = Cleanup {
            root: root.clone(),
            build,
        };
        let examples = root.join("release/examples");
        std::fs::create_dir_all(&examples).unwrap();
        let exe = examples.join("thumb-bench.exe");
        assert_eq!(find_worker(&exe), None);
        let name = oriel_core::identity::CURRENT.data_dir_name;
        let cargo = root.join(format!("release/{name}-Thumbs.exe"));
        std::fs::write(&cargo, []).unwrap();
        assert_eq!(find_worker(&exe), Some(cargo));
        let identity = root.join(format!("release/{name}.Thumbs.exe"));
        std::fs::write(&identity, []).unwrap();
        assert_eq!(find_worker(&exe), Some(identity));
        let local = examples.join(format!("{name}-Thumbs.exe"));
        std::fs::write(&local, []).unwrap();
        assert_eq!(find_worker(&exe), Some(local));
    }
}

fn requests(folder: &Path, count: usize) -> std::io::Result<Vec<ThumbRequest>> {
    let mut files: Vec<_> = std::fs::read_dir(folder)?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| {
            e.path()
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(supports_thumbnail)
        })
        .collect();
    files.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    Ok(files
        .into_iter()
        .take(count)
        .enumerate()
        .filter_map(|(key, e)| {
            let meta = e.metadata().ok()?;
            Some(ThumbRequest {
                key: key as u64,
                path: e.path(),
                file_size: meta.len(),
                modified: meta.last_write_time(),
                attributes: meta.file_attributes(),
                priority: ThumbPriority::Visible,
            })
        })
        .collect())
}

struct Batch {
    start: Instant,
    ms: f64,
    sources: BTreeMap<&'static str, usize>,
    item_p50_ms: f64,
    item_max_ms: f64,
    bitmaps: usize,
}

fn source_name(s: Option<ThumbSource>) -> &'static str {
    match s {
        Some(ThumbSource::Memory) => "memory",
        Some(ThumbSource::Disk) => "disk",
        Some(ThumbSource::WindowsCache) => "windows_cache",
        Some(ThumbSource::Wic) => "wic",
        Some(ThumbSource::Shell) => "shell",
        Some(ThumbSource::Worker) => "worker",
        None => "none",
    }
}

fn run_batch(
    service: &ThumbnailService,
    rx: &mpsc::Receiver<ThumbResult>,
    generation: u64,
    size: ThumbSize,
    items: &[ThumbRequest],
) -> Batch {
    let start = Instant::now();
    service.request_batch(generation, size, items.to_vec());
    let mut sources = BTreeMap::new();
    let mut elapsed = Vec::new();
    let mut bitmaps = 0;
    while elapsed.len() < items.len() {
        match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(ThumbResult::Thumb {
                generation: g,
                outcome,
                source,
                elapsed: e,
                ..
            }) if g == generation => {
                *sources.entry(source_name(source)).or_default() += 1;
                bitmaps += usize::from(matches!(outcome, oriel_shell::ThumbOutcome::Bitmap(_)));
                elapsed.push(e.as_secs_f64() * 1000.0);
            }
            Ok(ThumbResult::WorkerError { worker, error }) => {
                eprintln!("worker {worker} error: {error}")
            }
            Ok(_) => {}
            Err(_) => {
                eprintln!("timed out waiting for results");
                break;
            }
        }
    }
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    elapsed.sort_by(f64::total_cmp);
    Batch {
        start,
        ms,
        sources,
        item_p50_ms: percentile(&elapsed, 0.5),
        item_max_ms: elapsed.last().copied().unwrap_or(0.0),
        bitmaps,
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[rank.min(sorted.len() - 1)]
}

type Profiles = Option<mpsc::Receiver<ItemProfile>>;

fn start(
    o: &Options,
    cache: &Path,
) -> (ThumbnailService, mpsc::Receiver<ThumbResult>, f64, Profiles) {
    let mut config = ThumbConfig::new(Some(cache.to_path_buf()));
    config.threads = o.threads;
    config.worker_exe = o.worker_exe.clone();
    config.logs_dir = Some(o.cache_dir.join("logs"));
    let mut profiles = None;
    if o.profile.is_some() {
        let (ptx, prx) = mpsc::channel();
        config.profile = Some(ptx);
        profiles = Some(prx);
    }
    let (tx, rx) = mpsc::channel();
    let t = Instant::now();
    let service = ThumbnailService::start(config, tx, Arc::new(|| {})).expect("start service");
    if !service.wait_ready(Duration::from_secs(30)) {
        eprintln!("service threads not ready after 30 s");
    }
    (service, rx, t.elapsed().as_secs_f64() * 1000.0, profiles)
}

fn us(d: Duration) -> f64 {
    d.as_secs_f64() * 1e6
}

fn since(t0: Instant, t: Instant) -> f64 {
    us(t.saturating_duration_since(t0))
}

/// Stage name -> value (microseconds) of one record.
fn stages(p: &ItemProfile) -> [(&'static str, f64); 11] {
    let s = &p.stages;
    [
        (
            "queue_wait",
            us(p.popped.saturating_duration_since(p.queued)),
        ),
        ("memory", us(s.memory)),
        ("disk_read", us(s.disk_read)),
        ("win_cache", us(s.win_cache)),
        ("win_parse", us(s.win_parse)),
        ("open", us(s.open)),
        ("reduce", us(s.reduce)),
        ("pixels", us(s.pixels)),
        ("shell", us(s.shell)),
        ("send", us(s.send)),
        ("disk_write", us(s.disk_write)),
    ]
}

fn profile_json(run: usize, t0: Instant, p: &ItemProfile) -> String {
    let mut line = format!(
        "{{\"run\":{run},\"kind\":\"{}\",\"key\":{},\"thread\":{},\"ext\":\"{}\",\"route\":\"{}\",\"source\":\"{}\",\"outcome\":\"{}\",\"path\":\"{}\",\"w\":{},\"h\":{},\"queued_us\":{:.0},\"popped_us\":{:.0},\"done_us\":{:.0},\"total_us\":{:.0}",
        if p.kind == ProfileKind::Item { "item" } else { "write" },
        p.key,
        if p.thread == usize::MAX { -1 } else { p.thread as i64 },
        p.ext,
        p.route,
        source_name(p.source),
        p.outcome,
        p.stages.path,
        p.stages.width,
        p.stages.height,
        since(t0, p.queued),
        since(t0, p.popped),
        since(t0, p.done),
        us(p.done.saturating_duration_since(p.popped)),
    );
    for (name, value) in stages(p) {
        let _ = write!(line, ",\"{name}_us\":{value:.0}");
    }
    line.push('}');
    line
}

#[derive(Default)]
struct ProfileSummary {
    stages: BTreeMap<&'static str, Vec<f64>>,
    /// ext -> (count, sum of total us, max total us).
    ext: BTreeMap<String, (usize, f64, f64)>,
    /// Per thread and run: busy share of [batch start, last result].
    busy: Vec<f64>,
    /// Per run: longest idle gap of any thread before the last result (us).
    idle_gap: Vec<f64>,
    /// Per run: last item done (us from batch start).
    last_done: Vec<f64>,
    writes: Vec<f64>,
    write_wait: Vec<f64>,
}

impl ProfileSummary {
    fn add_run(&mut self, t0: Instant, records: &[ItemProfile], threads: usize) {
        let items: Vec<_> = records
            .iter()
            .filter(|p| p.kind == ProfileKind::Item)
            .collect();
        for p in &items {
            for (name, value) in stages(p) {
                self.stages.entry(name).or_default().push(value);
            }
            let total = us(p.done.saturating_duration_since(p.popped));
            self.stages.entry("total").or_default().push(total);
            let e = self.ext.entry(p.ext.clone()).or_default();
            e.0 += 1;
            e.1 += total;
            e.2 = e.2.max(total);
        }
        for p in records.iter().filter(|p| p.kind == ProfileKind::Write) {
            self.writes.push(us(p.stages.disk_write));
            self.write_wait
                .push(us(p.popped.saturating_duration_since(p.queued)));
        }
        let end = items.iter().map(|p| since(t0, p.done)).fold(0.0, f64::max);
        if end <= 0.0 {
            return;
        }
        self.last_done.push(end);
        let mut gap: f64 = 0.0;
        for thread in 0..threads {
            let mut spans: Vec<_> = items
                .iter()
                .filter(|p| p.thread == thread)
                .map(|p| (since(t0, p.popped), since(t0, p.done)))
                .collect();
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let busy: f64 = spans.iter().map(|(a, b)| b - a).sum();
            self.busy.push(busy / end);
            let mut cursor = 0.0;
            for (a, b) in spans {
                gap = gap.max(a - cursor);
                cursor = b;
            }
            gap = gap.max(end - cursor);
        }
        self.idle_gap.push(gap);
    }
    fn print(&mut self) {
        eprintln!("\nprofile (cold items, us)  p50       p95       max       sum");
        for (name, values) in &mut self.stages {
            values.sort_by(f64::total_cmp);
            let sum: f64 = values.iter().sum();
            eprintln!(
                "{name:<20} {:>9.0} {:>9.0} {:>9.0} {:>9.0}",
                percentile(values, 0.5),
                percentile(values, 0.95),
                values.last().copied().unwrap_or(0.0),
                sum
            );
        }
        eprintln!("\nper extension           count   mean us    max us");
        for (ext, (n, sum, max)) in &self.ext {
            eprintln!("{ext:<20} {n:>8} {:>9.0} {max:>9.0}", sum / *n as f64);
        }
        for (name, values) in [
            ("thread busy share", &mut self.busy),
            ("max idle gap us", &mut self.idle_gap),
            ("last item done us", &mut self.last_done),
            ("disk write us", &mut self.writes),
            ("write queue wait us", &mut self.write_wait),
        ] {
            values.sort_by(f64::total_cmp);
            eprintln!(
                "{name:<20} p50 {:>9.2}  p5 {:>9.2}  max {:>9.2}  n {}",
                percentile(values, 0.5),
                percentile(values, 0.05),
                values.last().copied().unwrap_or(0.0),
                values.len()
            );
        }
    }
}

fn sources_json(s: &BTreeMap<&'static str, usize>) -> String {
    let body: Vec<String> = s.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
    format!("{{{}}}", body.join(","))
}

fn batch_json(name: &str, b: &Batch) -> String {
    format!(
        "\"{name}_ms\":{:.2},\"{name}_sources\":{},\"{name}_item_p50_ms\":{:.2},\"{name}_item_max_ms\":{:.2},\"{name}_bitmaps\":{}",
        b.ms,
        sources_json(&b.sources),
        b.item_p50_ms,
        b.item_max_ms,
        b.bitmaps
    )
}

fn main() {
    let o = match parse() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let items = requests(&o.folder, o.count).expect("read folder");
    if items.is_empty() {
        eprintln!("no thumbnail-capable files in {}", o.folder.display());
        std::process::exit(2);
    }
    let size = ThumbSize::for_pixels(o.px);
    let mut out = o
        .out
        .as_ref()
        .map(|p| std::fs::File::create(p).expect("create --out file"));
    let mut metrics: BTreeMap<&'static str, Vec<f64>> = BTreeMap::new();
    let mut profile_out = o
        .profile
        .as_ref()
        .map(|p| std::fs::File::create(p).expect("create --profile file"));
    let mut summary = ProfileSummary::default();
    eprintln!(
        "thumb-bench: {} items from {} at {} px (class {}), {} threads, {} runs, mode {}",
        items.len(),
        o.folder.display(),
        o.px,
        size.pixels(),
        o.threads,
        o.runs,
        o.mode
    );
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for run in 0..o.runs {
        let cache = o.cache_dir.join(format!("cache-{unique}-{run}"));
        let _ = std::fs::remove_dir_all(&cache);
        let mut line = format!(
            "{{\"kind\":\"thumb_bench\",\"run\":{run},\"items\":{},\"px\":{},\"class\":{},\"threads\":{}",
            items.len(),
            o.px,
            size.pixels(),
            o.threads
        );
        let (service, rx, ready_ms, profiles) = start(&o, &cache);
        let _ = write!(line, ",\"start_to_ready_ms\":{ready_ms:.2}");
        metrics
            .entry("start_to_ready_ms")
            .or_default()
            .push(ready_ms);
        let cold = run_batch(&service, &rx, 1, size, &items);
        // The warm-disk phase needs every entry on disk; the app never waits for this.
        let flushed = service.flush_disk_writes(Duration::from_secs(10));
        let _ = write!(
            line,
            ",\"disk_flushed\":{flushed},\"disk_writes_dropped\":{}",
            service.disk_writes_dropped()
        );
        if let Some(prx) = &profiles {
            let records: Vec<_> = prx.try_iter().collect();
            if let Some(file) = profile_out.as_mut() {
                for p in &records {
                    let _ = writeln!(file, "{}", profile_json(run, cold.start, p));
                }
            }
            summary.add_run(cold.start, &records, o.threads);
        }
        if o.mode != "warm" {
            let _ = write!(line, ",{}", batch_json("cold", &cold));
            metrics.entry("cold_ms").or_default().push(cold.ms);
        }
        if o.mode != "cold" {
            let warm = run_batch(&service, &rx, 2, size, &items);
            let _ = write!(line, ",{}", batch_json("warm_memory", &warm));
            metrics.entry("warm_memory_ms").or_default().push(warm.ms);
            let _ = write!(line, ",\"memory_bytes\":{}", service.memory_bytes());
        }
        service.shutdown(Duration::from_millis(200));
        if o.mode != "cold" {
            let (service, rx, _, _) = start(&o, &cache);
            let disk = run_batch(&service, &rx, 1, size, &items);
            let _ = write!(line, ",{}", batch_json("warm_disk", &disk));
            metrics.entry("warm_disk_ms").or_default().push(disk.ms);
            service.shutdown(Duration::from_millis(200));
        }
        line.push('}');
        println!("{line}");
        if let Some(file) = out.as_mut() {
            let _ = writeln!(file, "{line}");
        }
        let _ = std::fs::remove_dir_all(&cache);
    }
    eprintln!("\nmetric               p50       p95       max     budget");
    for (name, values) in &mut metrics {
        values.sort_by(f64::total_cmp);
        let budget = match *name {
            "cold_ms" => format!("{COLD_BUDGET_MS:.0}"),
            "warm_memory_ms" | "warm_disk_ms" => format!("{WARM_BUDGET_MS:.0}"),
            _ => "-".into(),
        };
        eprintln!(
            "{name:<18} {:>8.2}  {:>8.2}  {:>8.2}  {budget:>8}",
            percentile(values, 0.5),
            percentile(values, 0.95),
            values.last().copied().unwrap_or(0.0)
        );
    }
    if o.profile.is_some() {
        summary.print();
    }
}

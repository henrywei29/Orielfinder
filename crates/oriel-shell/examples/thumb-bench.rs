//! Visible-set thumbnail latency (M3 budget: 1080p window, cold <= 150 ms, warm <= 60 ms).
//!
//! `thumb-bench <folder> [--count 48] [--px 96] [--runs 5] [--threads 4] [--cache-dir <dir>]
//!               [--mode cold|warm|both] [--out <file.jsonl>] [--worker-exe <exe>]`
//!
//! Per run: a fresh service and a fresh, empty disk cache (`cold`), then a second batch with a
//! new generation on the same service (`warm_memory`, memory LRU) and a fresh service reusing
//! that disk cache (`warm_disk`). The clock runs from just before `request_batch` until all
//! `count` results arrived; thread start + prewarm is reported separately (`start_to_ready_ms`).
//! The Windows thumbnail cache is not cleared: the source counts show where pixels came from.
use oriel_shell::{
    supports_thumbnail, ThumbConfig, ThumbPriority, ThumbRequest, ThumbResult, ThumbSize,
    ThumbSource, ThumbnailService,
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
}

fn parse() -> Result<Options, String> {
    let mut args = std::env::args_os().skip(1);
    let folder = PathBuf::from(args.next().ok_or("usage: thumb-bench <folder> [options]")?);
    let mut o = Options {
        cache_dir: std::env::temp_dir().join("oriel-thumb-bench"),
        folder,
        count: 48,
        px: 96,
        runs: 5,
        threads: 4,
        mode: "both".into(),
        out: None,
        worker_exe: None,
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
            _ => return Err(format!("unknown or invalid argument {flag} {text}")),
        }
    }
    Ok(o)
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

fn start(o: &Options, cache: &Path) -> (ThumbnailService, mpsc::Receiver<ThumbResult>, f64) {
    let mut config = ThumbConfig::new(Some(cache.to_path_buf()));
    config.threads = o.threads;
    config.worker_exe = o.worker_exe.clone();
    config.logs_dir = Some(o.cache_dir.join("logs"));
    let (tx, rx) = mpsc::channel();
    let t = Instant::now();
    let service = ThumbnailService::start(config, tx, Arc::new(|| {})).expect("start service");
    if !service.wait_ready(Duration::from_secs(30)) {
        eprintln!("service threads not ready after 30 s");
    }
    (service, rx, t.elapsed().as_secs_f64() * 1000.0)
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
        let (service, rx, ready_ms) = start(&o, &cache);
        let _ = write!(line, ",\"start_to_ready_ms\":{ready_ms:.2}");
        metrics
            .entry("start_to_ready_ms")
            .or_default()
            .push(ready_ms);
        let cold = run_batch(&service, &rx, 1, size, &items);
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
            let (service, rx, _) = start(&o, &cache);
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
}

//! Repeatable disk enumeration/key-generation/sort benchmark; no window or Shell.
use oriel_fs::{read_folder, CancellationToken};
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::GetCurrentProcess;

fn process_memory() -> windows::core::Result<PROCESS_MEMORY_COUNTERS> {
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: borrowed current-process pseudo handle, correctly sized writable
    // output; the API retains neither. This measurement is outside timed spans.
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    }?;
    Ok(counters)
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    }
}

fn prepare(root: &Path, count: usize) -> io::Result<PathBuf> {
    let path = root.join(count.to_string());
    fs::create_dir_all(&path)?;
    for i in 0..count {
        // Deterministic corpus, one-time create, never overwrite an existing file.
        let filename = if i % 7 == 0 {
            format!("资料 {i}.txt")
        } else {
            format!("file {i}.txt")
        };
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path.join(filename))
        {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    path.canonicalize()
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let root = args
        .next()
        .map(PathBuf::from)
        .ok_or("usage: fs-bench <worktree/build/fs-bench> [runs >= 5]")?;
    let runs = args
        .next()
        .map(|n| n.to_string_lossy().parse::<usize>())
        .transpose()?
        .unwrap_or(7);
    if runs < 5 || args.next().is_some() {
        return Err("runs must be >= 5; unexpected arguments are not accepted".into());
    }
    let expected_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../build");
    fs::create_dir_all(&expected_root)?;
    let expected_root = expected_root.canonicalize()?;
    let parent = root
        .parent()
        .ok_or("benchmark root needs a parent directory")?
        .canonicalize()?;
    if !parent.starts_with(&expected_root) {
        return Err("benchmark data must stay under this worktree's build directory".into());
    }
    fs::create_dir_all(&root)?;
    let root = root.canonicalize()?;
    if !root.starts_with(&expected_root) {
        return Err("benchmark data must stay under this worktree's build directory".into());
    }
    for (count, budget) in [(5000, 16.0), (25000, 80.0)] {
        let path = prepare(&root, count)?;
        let cancel = CancellationToken::default();
        for _ in 0..2 {
            read_folder(&path, false, &cancel)?.ok_or("unexpected cancellation")?;
        }
        let mut enumeration = Vec::new();
        let mut sort = Vec::new();
        let mut total = Vec::new();
        let mut combined = Vec::new();
        let mut storage_bytes = 0;
        let mut working_set = 0;
        let mut peak_working_set = 0;
        let mut samples = Vec::new();
        for _ in 0..runs {
            let listing = read_folder(&path, false, &cancel)?.ok_or("unexpected cancellation")?;
            if listing.entries.len() != count {
                return Err(
                    format!("expected {count} entries, got {}", listing.entries.len()).into(),
                );
            }
            let e = listing.timings.enumerate.as_secs_f64() * 1000.0;
            let s = listing.timings.sort.as_secs_f64() * 1000.0;
            let t = listing.timings.total.as_secs_f64() * 1000.0;
            enumeration.push(e);
            sort.push(s);
            total.push(t);
            combined.push(e + s);
            storage_bytes = listing
                .entries
                .iter()
                .map(|e| e.storage_bytes())
                .sum::<usize>()
                + (listing.entries.capacity() - listing.entries.len())
                    * std::mem::size_of::<oriel_fs::Entry>();
            let memory = process_memory()?;
            working_set = working_set.max(memory.WorkingSetSize);
            peak_working_set = peak_working_set.max(memory.PeakWorkingSetSize);
            samples.push(format!(
                "{{\"enumerate_ms\":{e:.4},\"sort_ms\":{s:.4},\"total_ms\":{t:.4}}}"
            ));
        }
        let enum_ms = median(&mut enumeration);
        let sort_ms = median(&mut sort);
        let total_ms = median(&mut total);
        let combined_ms = median(&mut combined);
        println!("{{\"entries\":{count},\"warmups\":2,\"runs\":{runs},\"median_enumerate_ms\":{enum_ms:.4},\"median_sort_ms\":{sort_ms:.4},\"median_total_ms\":{total_ms:.4},\"median_enumerate_sort_ms\":{combined_ms:.4},\"budget_ms\":{budget:.1},\"within_budget\":{},\"entry_storage_bytes\":{storage_bytes},\"max_working_set_bytes\":{working_set},\"peak_working_set_bytes\":{peak_working_set},\"samples\":[{}]}}", combined_ms <= budget, samples.join(","));
    }
    Ok(())
}
fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fs-bench: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

//! OrielFolder isolated thumbnail worker (spec 13 § 缩略图隔离 worker 进程).
//!
//! Started by the main process with `--pipe <name> --cache <dir> [--logs <dir>] --parent <pid>`
//! inside a KILL_ON_JOB_CLOSE job object. Loads third-party Shell thumbnail handlers so the main
//! process never does. Exit codes: 0 normal (shutdown / EOF / read failure), 1 fatal, 2 bad
//! command line (missing `--pipe`), 3 no connection within 30 s, 4 secure pipe unavailable.
#![windows_subsystem = "windows"]

mod args;
mod log;
mod server;
mod tasks;

use log::Log;
use oriel_shell::thumbs::generate::{idle_timeout, Generator};
use oriel_shell::thumbs::pipe::Pipe;
use oriel_shell::thumbs::protocol::{self, ErrorCode, Gen, LineEvent, LineReader, Message};
use oriel_shell::{ThumbBitmap, ThumbOutcome};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tasks::{Finish, Tasks};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::GetCurrentProcess;

/// Generator threads inside the worker (requests run in parallel, as in 13).
const GEN_THREADS: usize = 2;
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

struct Worker {
    pipe: Pipe,
    write: Mutex<()>,
    tasks: Mutex<Tasks>,
    work: Condvar,
    cache_root: PathBuf,
    log: Log,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Worker {
    /// Serialized writes (13's worker wrote lock-free from several tasks).
    fn send(&self, message: &Message) {
        let _guard = lock(&self.write);
        if let Err(e) = self
            .pipe
            .write_all(protocol::encode(message).as_bytes(), Some(WRITE_TIMEOUT))
        {
            self.log.line(&format!("write failed: {e}"));
        }
    }

    fn reply(&self, id: u64, code: ErrorCode) {
        if !matches!(code, ErrorCode::Cancelled | ErrorCode::NoThumbnail) {
            self.log.line(&format!("gen {id}: {}", code.as_string()));
        }
        self.send(&code.reply(id));
    }
}

fn main() {
    let code = run();
    // Never wait for generator threads: one may be stuck inside a third-party handler.
    std::process::exit(code);
}

fn run() -> i32 {
    let Ok(args) = args::parse(std::env::args_os().skip(1)) else {
        return 2;
    };
    let paths = oriel_core::paths::AppPaths::new().ok();
    let logs = args
        .logs
        .clone()
        .or_else(|| paths.as_ref().map(|p| p.logs()));
    let log = Log::open(logs.as_deref());
    let Some(cache_root) = args.cache.clone().or_else(|| {
        paths
            .as_ref()
            .map(|p| oriel_shell::default_cache_dir(&p.data))
    }) else {
        log.line("FATAL: no cache directory");
        return 1;
    };
    log.line(&format!(
        "start pipe={} cache={} parent={:?}",
        args.pipe,
        cache_root.display(),
        args.parent
    ));
    let pipe = match server::create(&args.pipe) {
        Ok(pipe) => pipe,
        Err(e) => {
            log.line(&format!("FATAL: secure pipe creation failed: {e}"));
            return 4;
        }
    };
    match server::wait_connect(&pipe, args.connect_timeout) {
        Ok(()) => {}
        Err(server::ConnectError::Timeout) => {
            log.line("no client connected in time");
            return 3;
        }
        Err(server::ConnectError::Failed(e)) => {
            log.line(&format!("FATAL: connect failed: {e}"));
            return 1;
        }
    }
    if let Some(parent) = args.parent {
        match server::client_pid(&pipe) {
            Ok(pid) if pid == parent => {}
            other => {
                log.line(&format!("FATAL: unexpected pipe client {other:?}"));
                return 4;
            }
        }
    }
    log.line("connected");
    let worker = Arc::new(Worker {
        pipe,
        write: Mutex::new(()),
        tasks: Mutex::new(Tasks::default()),
        work: Condvar::new(),
        cache_root,
        log,
    });
    for n in 0..GEN_THREADS {
        let w = worker.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("thumbhost-gen-{n}"))
            .spawn(move || gen_loop(&w));
        if let Err(e) = spawned {
            worker.log.line(&format!("FATAL: thread start failed: {e}"));
            return 1;
        }
    }
    let w = worker.clone();
    if std::thread::Builder::new()
        .name("thumbhost-watchdog".into())
        .spawn(move || watchdog(&w))
        .is_err()
    {
        return 1;
    }
    read_loop(&worker);
    lock(&worker.tasks).stopped = true;
    worker.work.notify_all();
    worker.log.line("exit 0");
    0
}

fn read_loop(worker: &Worker) {
    let mut reader = LineReader::default();
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        let n = match worker.pipe.read(&mut buffer) {
            Ok(0) => {
                worker.log.line("pipe closed");
                return;
            }
            Ok(n) => n,
            Err(e) => {
                worker.log.line(&format!("read failed: {e}"));
                return;
            }
        };
        for event in reader.push(&buffer[..n]) {
            let line = match event {
                LineEvent::Line(line) => line,
                LineEvent::Oversized => {
                    worker.log.line("oversized line dropped");
                    continue;
                }
                LineEvent::InvalidUtf8 => {
                    worker.log.line("invalid UTF-8 line dropped");
                    continue;
                }
            };
            match protocol::decode(&line) {
                Ok(None) => {}
                Ok(Some(message)) => {
                    if !handle(worker, message) {
                        return;
                    }
                }
                Err(protocol::DecodeError::UnknownType(t)) => {
                    worker.log.line(&format!("Unknown type {t:?}"));
                }
                Err(e) => worker.log.line(&format!("unparsable line skipped: {e:?}")),
            }
        }
    }
}

/// Returns false on `shutdown`.
fn handle(worker: &Worker, message: Message) -> bool {
    match message {
        Message::Gen(gen) => {
            let id = gen.id;
            let admitted = lock(&worker.tasks).admit(gen, Instant::now());
            match admitted {
                Ok(()) => worker.work.notify_one(),
                Err(code) => worker.reply(id, code),
            }
        }
        Message::Cancel { id } => {
            let reply = lock(&worker.tasks).cancel(id);
            if let Some(id) = reply {
                worker.reply(id, ErrorCode::Cancelled);
            }
        }
        Message::CancelBatch { min_id, max_id } => {
            worker
                .log
                .line(&format!("cancel-batch {min_id}..={max_id}"));
            let replies = lock(&worker.tasks).cancel_batch(min_id, max_id);
            for id in replies {
                worker.reply(id, ErrorCode::Cancelled);
            }
        }
        Message::Ping => {
            let completed = lock(&worker.tasks).completed();
            worker.send(&Message::Pong {
                mem_mb: working_set_mb(),
                completed: completed as i64,
            });
        }
        Message::Shutdown => {
            worker.log.line("shutdown requested");
            return false;
        }
        other => worker
            .log
            .line(&format!("unexpected message ignored: {other:?}")),
    }
    true
}

fn working_set_mb() -> i64 {
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: pseudo process handle and a correctly sized output structure.
    match unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) } {
        Ok(()) => (counters.WorkingSetSize / (1024 * 1024)) as i64,
        Err(_) => 0,
    }
}

fn watchdog(worker: &Worker) {
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let expired = {
            let mut tasks = lock(&worker.tasks);
            if tasks.stopped {
                return;
            }
            tasks.expire(Instant::now())
        };
        for id in expired {
            worker.log.line(&format!("gen {id}: timed out"));
            worker.reply(id, ErrorCode::Cancelled);
        }
    }
}

fn gen_loop(worker: &Worker) {
    let generator = Generator::new();
    if let Err(e) = &generator {
        worker.log.line(&format!("generator init failed: {e}"));
    }
    loop {
        let gen = {
            let mut tasks = lock(&worker.tasks);
            let deadline = idle_timeout(generator.as_ref().is_ok_and(Generator::has_decoder))
                .map(|idle| Instant::now() + idle);
            loop {
                if tasks.stopped {
                    return;
                }
                if let Some(gen) = tasks.take() {
                    break Some(gen);
                }
                tasks = if let Some(deadline) = deadline {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break None;
                    }
                    worker
                        .work
                        .wait_timeout(tasks, remaining)
                        .unwrap_or_else(|p| p.into_inner())
                        .0
                } else {
                    worker.work.wait(tasks).unwrap_or_else(|p| p.into_inner())
                };
            }
        };
        let Some(gen) = gen else {
            if let Ok(generator) = &generator {
                generator.release_decoder();
            }
            continue;
        };
        let id = gen.id;
        let result = match &generator {
            Ok(generator) => process(worker, generator, &gen),
            Err(_) => Err(ErrorCode::Internal("ComInit".into())),
        };
        let finish = lock(&worker.tasks).finish(id, result.is_ok());
        match (finish, result) {
            (Finish::Gone, _) => {}
            (Finish::Cancelled, _) => worker.reply(id, ErrorCode::Cancelled),
            (Finish::Send, Ok(message)) => worker.send(&message),
            (Finish::Send, Err(code)) => worker.reply(id, code),
        }
    }
}

/// 13 § gen 处理顺序: path → cachePath → root check → generate → tmp + atomic rename → ok.
fn process(worker: &Worker, generator: &Generator, gen: &Gen) -> Result<Message, ErrorCode> {
    if gen.path.is_empty() {
        return Err(ErrorCode::MissingPath);
    }
    if gen.cache_path.is_empty() {
        return Err(ErrorCode::MissingCachePath);
    }
    let target = protocol::check_cache_path(&worker.cache_root, &gen.cache_path)
        .ok_or(ErrorCode::CachePathOutOfRoot)?;
    let size = u32::try_from(gen.size).unwrap_or(0).clamp(1, 1024);
    let (bitmap, applied_exif) = generator
        .generate(
            Path::new(&gen.path),
            size,
            gen.is_cloud_only,
            gen.apply_exif,
        )
        .ok_or(ErrorCode::NoThumbnail)?;
    if !lock(&worker.tasks).is_live(gen.id) {
        return Err(ErrorCode::Cancelled); // replaced by `Finish::Cancelled` / `Gone`
    }
    write_entry(&target, gen, &bitmap)?;
    Ok(Message::Ok {
        id: gen.id,
        cache_path: target.to_string_lossy().into_owned(),
        width: bitmap.width as i32,
        height: bitmap.height as i32,
        applied_exif,
    })
}

fn write_entry(target: &Path, gen: &Gen, bitmap: &ThumbBitmap) -> Result<(), ErrorCode> {
    let parent = target.parent().ok_or(ErrorCode::CachePathOutOfRoot)?;
    std::fs::create_dir_all(parent).map_err(|_| ErrorCode::MoveFailed)?;
    let bytes = oriel_shell::thumbs::disk::encode_entry(
        gen.file_size,
        gen.mtime,
        u32::try_from(gen.size).unwrap_or(0),
        &ThumbOutcome::Bitmap(bitmap.clone()),
    );
    let mut tmp = target.as_os_str().to_owned();
    tmp.push(format!(".tmp.{}.{}", std::process::id(), gen.id));
    if oriel_shell::thumbs::disk::write_atomic(target, Path::new(&tmp), &bytes) {
        Ok(())
    } else {
        Err(ErrorCode::MoveFailed)
    }
}

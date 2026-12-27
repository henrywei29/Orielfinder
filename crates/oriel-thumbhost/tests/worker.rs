//! Real worker-process integration: exit codes, wire protocol, pipe ACL, the main-side pool
//! (spawn, job object, kill / recovery, cancel-batch, shutdown). Temp dirs live under
//! `CARGO_TARGET_TMPDIR`; logs and caches never go to the real data directory.
use oriel_shell::thumbs::pipe::{OwnedHandle, Pipe};
use oriel_shell::thumbs::protocol::{self, Gen, LineEvent, LineReader, Message};
use oriel_shell::{
    ThumbConfig, ThumbOutcome, ThumbPriority, ThumbRequest, ThumbResult, ThumbSize, ThumbSource,
    ThumbnailService,
};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{LocalFree, BOOL, GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, GetSecurityInfo, SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{
    GetAce, GetTokenInformation, TokenUser, ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING,
};
use windows::Win32::System::JobObjects::IsProcessInJob;
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, TerminateProcess, WaitForSingleObject,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};

const EXE: &str = env!("CARGO_BIN_EXE_OrielFolderDev-Thumbs");

fn temp_dir(name: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "thumbhost-{name}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Windows paths with backslashes only, as enumeration produces them.
    PathBuf::from(dir.to_string_lossy().replace('/', "\\"))
}

fn write_bmp(path: &Path, w: u32, h: u32, seed: u8) {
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
    for y in 0..h {
        for x in 0..w {
            out.extend_from_slice(&[(x as u8) ^ seed, (y as u8).wrapping_add(seed), 128]);
        }
        out.resize(out.len() + (row - w * 3) as usize, 0);
    }
    std::fs::write(path, out).unwrap();
}

fn request(key: u64, path: &Path) -> ThumbRequest {
    let meta = std::fs::metadata(path).unwrap();
    ThumbRequest {
        key,
        path: path.to_path_buf(),
        file_size: meta.len(),
        modified: meta.last_write_time(),
        attributes: 0,
        priority: ThumbPriority::Visible,
    }
}

fn config(dir: &Path) -> ThumbConfig {
    let mut config = ThumbConfig::new(Some(dir.join("ThumbCacheV2")));
    config.worker_exe = Some(PathBuf::from(EXE));
    config.logs_dir = Some(dir.join("logs"));
    config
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
    fn next(&self, timeout: Duration) -> Option<(u64, u64, ThumbOutcome, Option<ThumbSource>)> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.checked_duration_since(Instant::now())?;
            match self.rx.recv_timeout(left).ok()? {
                ThumbResult::Thumb {
                    generation,
                    key,
                    outcome,
                    source,
                    ..
                } => return Some((generation, key, outcome, source)),
                ThumbResult::WorkerError { worker, error } => {
                    eprintln!("worker {worker} error: {error}");
                }
            }
        }
    }
    fn wait_pids(&self, timeout: Duration) -> Vec<u32> {
        let deadline = Instant::now() + timeout;
        loop {
            let pids = self.service.worker_pids();
            if !pids.is_empty() || Instant::now() > deadline {
                return pids;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn open_process(pid: u32) -> OwnedHandle {
    // SAFETY: plain process open; the handle is owned by the returned guard.
    let h = unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
            false,
            pid,
        )
    }
    .unwrap();
    // SAFETY: freshly opened handle.
    unsafe { OwnedHandle::new(h) }.unwrap()
}

fn exited_within(process: &OwnedHandle, timeout: Duration) -> bool {
    // SAFETY: owned process handle.
    unsafe { WaitForSingleObject(process.raw(), timeout.as_millis() as u32) }.0 == 0
}

fn wait_exit(child: &mut Child, timeout: Duration) -> Option<i32> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status.code();
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn exit_code_2_without_pipe_and_3_without_client() {
    let mut child = Command::new(EXE).spawn().unwrap();
    assert_eq!(wait_exit(&mut child, Duration::from_secs(10)), Some(2));
    let dir = temp_dir("exit3");
    let start = Instant::now();
    let mut child = Command::new(EXE)
        .args([
            "--pipe",
            &format!("oriel-test-exit3-{}", std::process::id()),
        ])
        .arg("--cache")
        .arg(dir.join("ThumbCacheV2"))
        .arg("--logs")
        .arg(dir.join("logs"))
        .args(["--connect-timeout-ms", "200"])
        .spawn()
        .unwrap();
    assert_eq!(wait_exit(&mut child, Duration::from_secs(10)), Some(3));
    assert!(start.elapsed() < Duration::from_secs(5));
}

fn token_sid() -> String {
    // SAFETY: test-only token query; buffers outlive the calls; strings freed with LocalFree.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).unwrap();
        let token = OwnedHandle::new(token).unwrap();
        let mut needed = 0;
        let _ = GetTokenInformation(token.raw(), TokenUser, None, 0, &mut needed);
        let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
        GetTokenInformation(
            token.raw(),
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
        .unwrap();
        sid_string((*(buffer.as_ptr() as *const TOKEN_USER)).User.Sid)
    }
}

/// # Safety
/// `sid` must point to a valid SID.
unsafe fn sid_string(sid: PSID) -> String {
    let mut text = PWSTR::null();
    // SAFETY: caller guarantees a valid SID; string freed below.
    unsafe {
        ConvertSidToStringSidW(sid, &mut text).unwrap();
        let s = text.to_string().unwrap();
        let _ = LocalFree(HLOCAL(text.0.cast()));
        s
    }
}

fn connect(name: &str, child: &mut Child) -> Pipe {
    let path = HSTRING::from(format!(r"\\.\pipe\{name}"));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        // SAFETY: valid path; handle owned below.
        let opened = unsafe {
            CreateFileW(
                &path,
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
        };
        if let Ok(h) = opened {
            // SAFETY: freshly opened handle.
            return Pipe::new(unsafe { OwnedHandle::new(h) }.unwrap());
        }
        assert!(child.try_wait().unwrap().is_none(), "worker exited early");
        assert!(Instant::now() < deadline, "connect timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct Wire {
    pipe: Pipe,
    reader: LineReader,
    lines: std::collections::VecDeque<String>,
}

impl Wire {
    fn send_raw(&self, bytes: &[u8]) {
        self.pipe
            .write_all(bytes, Some(Duration::from_secs(5)))
            .unwrap();
    }
    fn send(&self, m: &Message) {
        self.send_raw(protocol::encode(m).as_bytes());
    }
    fn recv(&mut self) -> Message {
        loop {
            if let Some(line) = self.lines.pop_front() {
                if let Ok(Some(m)) = protocol::decode(&line) {
                    return m;
                }
                continue;
            }
            let mut buf = [0u8; 4096];
            let n = self.pipe.read(&mut buf).unwrap();
            assert!(n > 0, "worker closed the pipe");
            for e in self.reader.push(&buf[..n]) {
                if let LineEvent::Line(l) = e {
                    self.lines.push_back(l);
                }
            }
        }
    }
}

fn gen(id: u64, path: &str, cache_path: &str) -> Message {
    Message::Gen(Gen {
        id,
        path: path.into(),
        size: 96,
        mode: "SingleItem".into(),
        is_cloud_only: false,
        apply_exif: true,
        theme: "Default".into(),
        dpi: 96,
        cache_path: cache_path.into(),
        file_size: 0,
        mtime: 0,
    })
}

#[test]
fn wire_protocol_acl_errors_and_shutdown() {
    let dir = temp_dir("wire");
    let cache = dir.join("ThumbCacheV2");
    let name = format!("oriel-test-wire-{}", std::process::id());
    let mut child = Command::new(EXE)
        .args(["--pipe", &name, "--parent", &std::process::id().to_string()])
        .arg("--cache")
        .arg(&cache)
        .arg("--logs")
        .arg(dir.join("logs"))
        .spawn()
        .unwrap();
    let pipe = connect(&name, &mut child);

    // The pipe DACL has exactly one ACE: allow the current user's SID.
    // SAFETY: test-only security query on our own pipe handle; descriptor freed below.
    unsafe {
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let status = GetSecurityInfo(
            pipe.raw(),
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut dacl),
            None,
            Some(&mut sd),
        );
        assert_eq!(status.0, 0);
        assert_eq!((*dacl).AceCount, 1);
        let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
        GetAce(dacl, 0, &mut ace).unwrap();
        let ace = &*(ace as *const ACCESS_ALLOWED_ACE);
        assert_eq!(ace.Header.AceType, 0, "ACCESS_ALLOWED_ACE_TYPE");
        let sid = sid_string(PSID(&ace.SidStart as *const u32 as *mut _));
        assert_eq!(sid, token_sid());
        let _ = LocalFree(HLOCAL(sd.0));
    }

    let mut wire = Wire {
        pipe,
        reader: LineReader::default(),
        lines: Default::default(),
    };
    // Oversized line, garbage, unknown type and blank lines are skipped; the connection stays.
    let mut big = vec![b'x'; protocol::MAX_LINE + 10];
    big.push(b'\n');
    wire.send_raw(&big);
    wire.send_raw(b"{not json\n\n\r\n");
    wire.send_raw(b"{\"type\":\"bogus\",\"id\":1}\n");
    wire.send(&Message::Ping);
    assert!(matches!(wire.recv(), Message::Pong { completed: 0, .. }));

    let err = |m: Message| match m {
        Message::Err {
            id,
            error,
            retryable,
        } => (id, error, retryable),
        other => panic!("{other:?}"),
    };
    wire.send(&gen(10, "", "x"));
    assert_eq!(err(wire.recv()), (10, "missing-path".into(), false));
    wire.send(&gen(11, "C:\\x.mp4", ""));
    assert_eq!(err(wire.recv()), (11, "missing-cache-path".into(), false));
    let outside = dir
        .join("elsewhere")
        .join("ab")
        .join(format!("ab{}.thm", "0".repeat(38)));
    wire.send(&gen(12, "C:\\x.mp4", &outside.to_string_lossy()));
    assert_eq!(
        err(wire.recv()),
        (12, "cache-path-out-of-root".into(), false)
    );
    let inside = cache.join("ab").join(format!("ab{}.thm", "0".repeat(38)));
    let missing = dir.join("does-not-exist.mp4");
    wire.send(&gen(
        13,
        &missing.to_string_lossy(),
        &inside.to_string_lossy(),
    ));
    assert_eq!(err(wire.recv()), (13, "no-thumbnail".into(), false));
    wire.send(&Message::CancelBatch {
        min_id: 0,
        max_id: 20,
    });
    wire.send(&gen(20, "C:\\x.mp4", &inside.to_string_lossy()));
    assert_eq!(err(wire.recv()), (20, "cancelled-pre-start".into(), false));

    // A real generation through the wire: > 10 MiB BMP via the Shell, written atomically.
    let bmp = dir.join("big.bmp");
    write_bmp(&bmp, 2000, 1800, 1);
    wire.send(&gen(21, &bmp.to_string_lossy(), &inside.to_string_lossy()));
    match wire.recv() {
        Message::Ok {
            id: 21,
            cache_path,
            width,
            height,
            ..
        } => {
            assert_eq!(PathBuf::from(&cache_path), inside);
            assert!(width <= 96 && height <= 96 && width.max(height) >= 90);
            assert!(std::fs::metadata(&cache_path).unwrap().len() > 44);
        }
        other => panic!("{other:?}"),
    }
    for entry in std::fs::read_dir(inside.parent().unwrap()).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.contains(".tmp"), "{name}");
    }
    wire.send(&Message::Ping);
    assert!(matches!(wire.recv(), Message::Pong { completed: 1, .. }));

    wire.send(&Message::Shutdown);
    assert_eq!(wait_exit(&mut child, Duration::from_secs(10)), Some(0));
    let logs: Vec<_> = std::fs::read_dir(dir.join("logs"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(logs.len(), 1);
    assert!(logs[0].starts_with("thumbhost-") && logs[0].ends_with(".log"));
    let text = std::fs::read_to_string(dir.join("logs").join(&logs[0])).unwrap();
    assert!(text.starts_with("=== OrielFolder Thumbs Worker Log - "));
    for needle in [
        "oversized line dropped",
        "Unknown type",
        "unparsable line",
        "cancel-batch 0..=20",
        "shutdown requested",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in log:\n{text}");
    }
}

#[test]
fn wrong_parent_pid_is_rejected() {
    let dir = temp_dir("parent");
    let name = format!("oriel-test-parent-{}", std::process::id());
    let mut child = Command::new(EXE)
        .args(["--pipe", &name, "--parent", "4"]) // the System process, never us
        .arg("--cache")
        .arg(dir.join("ThumbCacheV2"))
        .arg("--logs")
        .arg(dir.join("logs"))
        .spawn()
        .unwrap();
    let _pipe = connect(&name, &mut child);
    assert_eq!(wait_exit(&mut child, Duration::from_secs(10)), Some(4));
}

#[test]
fn service_uses_worker_for_large_images_and_unknown_types() {
    let dir = temp_dir("service");
    let bmp = dir.join("large.bmp");
    write_bmp(&bmp, 2000, 1800, 2);
    let other = dir.join("file.xyz");
    std::fs::write(&other, b"no thumbnail handler").unwrap();
    let svc = Svc::start(config(&dir));
    svc.service.request_batch(
        1,
        ThumbSize::for_pixels(96),
        vec![request(1, &bmp), request(2, &other)],
    );
    let mut got = std::collections::HashMap::new();
    for _ in 0..2 {
        let (g, key, outcome, source) = svc.next(Duration::from_secs(30)).unwrap();
        assert_eq!(g, 1);
        got.insert(key, (outcome, source));
    }
    let (bitmap, source) = &got[&1];
    assert_eq!(*source, Some(ThumbSource::Worker));
    let ThumbOutcome::Bitmap(b) = bitmap else {
        panic!()
    };
    assert!(b.width <= 96 && b.height <= 96 && b.width.max(b.height) >= 90);
    assert_eq!(got[&2], (ThumbOutcome::None, Some(ThumbSource::Worker)));

    // Every worker runs inside the job object.
    let pids = svc.service.worker_pids();
    assert!(!pids.is_empty());
    for pid in &pids {
        let process = open_process(*pid);
        let mut in_job = BOOL(0);
        // SAFETY: owned process handle; null job = "any job".
        unsafe { IsProcessInJob(process.raw(), None, &mut in_job) }.unwrap();
        assert!(in_job.as_bool(), "worker {pid} is not in a job");
    }

    // Memory hits for both on a new generation.
    svc.service.request_batch(
        2,
        ThumbSize::for_pixels(96),
        vec![request(1, &bmp), request(2, &other)],
    );
    for _ in 0..2 {
        let (g, _, _, source) = svc.next(Duration::from_secs(5)).unwrap();
        assert_eq!((g, source), (2, Some(ThumbSource::Memory)));
    }

    // Shutdown with live workers is bounded and the children are gone soon after.
    let handles: Vec<_> = pids.iter().map(|&p| open_process(p)).collect();
    let now = Instant::now();
    assert!(svc.service.shutdown(Duration::from_millis(90)));
    assert!(
        now.elapsed() < Duration::from_millis(100),
        "{:?}",
        now.elapsed()
    );
    for h in &handles {
        assert!(exited_within(h, Duration::from_secs(2)));
    }

    // A fresh service finds both on disk (the worker wrote the bitmap, main the "none").
    let svc = Svc::start(config(&dir));
    svc.service.request_batch(
        1,
        ThumbSize::for_pixels(96),
        vec![request(1, &bmp), request(2, &other)],
    );
    for _ in 0..2 {
        let (_, _, _, source) = svc.next(Duration::from_secs(10)).unwrap();
        assert_eq!(source, Some(ThumbSource::Disk));
    }
    assert!(
        svc.service.worker_pids().is_empty(),
        "no worker needed for cache hits"
    );
    assert!(svc.service.shutdown(Duration::from_secs(1)));
}

#[test]
fn killed_worker_is_replaced_after_backoff() {
    let dir = temp_dir("kill");
    let svc = Svc::start(config(&dir));
    svc.service.prewarm_worker();
    let pids = svc.wait_pids(Duration::from_secs(10));
    assert_eq!(pids.len(), 1, "prewarm starts exactly one worker");
    let process = open_process(pids[0]);
    // SAFETY: terminating our own child worker (simulated crash).
    unsafe { TerminateProcess(process.raw(), 9) }.unwrap();
    assert!(exited_within(&process, Duration::from_secs(5)));
    // Wait until the pool noticed the crash.
    let deadline = Instant::now() + Duration::from_secs(5);
    while svc.service.worker_pids().contains(&pids[0]) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let bmp = dir.join("after-crash.bmp");
    write_bmp(&bmp, 2000, 1800, 3);
    let start = Instant::now();
    svc.service
        .request_batch(1, ThumbSize::for_pixels(96), vec![request(1, &bmp)]);
    let (_, _, outcome, source) = svc.next(Duration::from_secs(30)).unwrap();
    assert_eq!(source, Some(ThumbSource::Worker), "{outcome:?}");
    assert!(!svc.service.worker_disabled());
    let new = svc.service.worker_pids();
    assert!(!new.is_empty() && !new.contains(&pids[0]));
    eprintln!("recovered after {:?}", start.elapsed());
    assert!(svc.service.shutdown(Duration::from_secs(1)));
}

#[test]
fn generation_change_cancels_in_flight_worker_requests() {
    let dir = temp_dir("cancel");
    let mut bmps = Vec::new();
    for n in 0..8 {
        let path = dir.join(format!("big-{n}.bmp"));
        write_bmp(&path, 2000, 1800, 10 + n as u8);
        bmps.push(path);
    }
    let svc = Svc::start(config(&dir));
    svc.service.prewarm_worker();
    assert_eq!(svc.wait_pids(Duration::from_secs(10)).len(), 1);
    let batch: Vec<_> = bmps
        .iter()
        .enumerate()
        .map(|(k, p)| request(k as u64, p))
        .collect();
    svc.service
        .request_batch(1, ThumbSize::for_pixels(96), batch);
    // Let a couple of requests reach the worker, then navigate away.
    let deadline = Instant::now() + Duration::from_secs(10);
    let log_dir = dir.join("logs");
    std::thread::sleep(Duration::from_millis(60));
    let small = dir.join("small.bmp");
    write_bmp(&small, 64, 64, 99);
    svc.service
        .request_batch(2, ThumbSize::for_pixels(96), vec![request(100, &small)]);
    let mut old = 0;
    let mut new = 0;
    while let Some((g, _, _, _)) = svc.next(Duration::from_secs(3)) {
        if g == 1 {
            old += 1;
        } else {
            new += 1;
        }
    }
    assert_eq!(new, 1);
    assert!(
        old < 8,
        "replacement must drop / cancel old work (old results: {old})"
    );
    assert!(svc.service.shutdown(Duration::from_secs(1)));
    let text: String = std::fs::read_dir(&log_dir)
        .unwrap()
        .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    assert!(Instant::now() < deadline + Duration::from_secs(30));
    eprintln!("old results delivered: {old}; worker log:\n{text}");
}

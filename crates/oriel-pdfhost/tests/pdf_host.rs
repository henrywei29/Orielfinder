#![cfg(debug_assertions)]

use oriel_core::{log, paths::AppPaths, perf::ProcessClock};
use oriel_preview::pdf::{MAX_PDF_BYTES, STALE_AFTER};
use oriel_shell::pdf::{
    snapshot::{sweep_stale, Snapshot, SnapshotError},
    DocHandle, ErrorCode, Event, Output, Owner, PdfError, PdfHost, Rotation, Source, Ticket,
};
use oriel_shell::thumbs::pipe::OwnedHandle;
use std::{
    fmt::Write as _,
    fs::{self, File, FileTimes, OpenOptions},
    io,
    os::windows::{
        fs::{FileTimesExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    process::Command,
    sync::{mpsc, Arc, OnceLock},
    time::{Duration, Instant, SystemTime},
};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0},
    Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS,
    System::{
        Ioctl::FSCTL_SET_SPARSE,
        Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
        IO::DeviceIoControl,
    },
};

const OWNER: Owner = Owner {
    window: 17,
    pane: 9,
    generation: 1,
};
const WAIT: Duration = Duration::from_secs(8);

fn binary() -> PathBuf {
    static HOST: OnceLock<PathBuf> = OnceLock::new();
    HOST.get_or_init(|| {
        let exe = PathBuf::from(env!("CARGO_BIN_EXE_OrielFolderDev-PdfHost"));
        let dll = exe.with_file_name("pdfium.dll");
        let vendor =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/pdfium-8138/x64/pdfium.dll");
        if !dll.is_file() {
            fs::copy(vendor, dll).unwrap();
        }
        exe
    })
    .clone()
}

fn pdf(encrypted: bool) -> Vec<u8> {
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_string(),
        String::new(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut trailer = String::new();
    if encrypted {
        // PDF Standard Security revision 2, with precomputed O and U for this
        // fixture's synthetic passwords and document ID. The stream is empty.
        objects.push("<< /Filter /Standard /V 1 /R 2 /Length 40 /P -4 /O <8eeb095819662a774442fb072e3d9f19e9d130ec09a4d0061e78fe920f7ab62f> /U <60cd8d4e2074895daae2f87d7823889d5c5e2d3f3d7fae20a856c0dde0addc62> >>".into());
        trailer.push_str(" /Encrypt 6 0 R /ID [<00112233445566778899aabbccddeeff> <00112233445566778899aabbccddeeff>]");
    }
    let line = if encrypted {
        ""
    } else {
        "BT /F1 24 Tf 20 300 Td (Hello PDF) Tj ET\n"
    };
    objects[3] = format!("<< /Length {} >>\nstream\n{line}\nendstream", line.len());
    let mut pdf = "%PDF-1.4\n".to_string();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj\n{object}\nendobj", i + 1).unwrap();
    }
    let xref = pdf.len();
    let count = objects.len() + 1;
    pdf.push_str(&format!("xref\n0 {count}\n0000000000 65535 f \n"));
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").unwrap();
    }
    write!(
        pdf,
        "trailer\n<< /Size {count} /Root 1 0 R{trailer} >>\nstartxref\n{xref}\n%%EOF\n"
    )
    .unwrap();
    pdf.into_bytes()
}

fn open(host: &PdfHost, owner: Owner, bytes: Vec<u8>) -> (DocHandle, mpsc::Receiver<Event>) {
    open_source(host, owner, Source::Bytes(bytes))
}

fn open_source(host: &PdfHost, owner: Owner, source: Source) -> (DocHandle, mpsc::Receiver<Event>) {
    let (tx, rx) = mpsc::channel();
    let handle = host
        .open(
            source,
            owner,
            Arc::new(move |event| {
                let _ = tx.send(event);
            }),
        )
        .unwrap();
    (handle, rx)
}

fn result(rx: &mpsc::Receiver<Event>, doc: &DocHandle, ticket: Ticket) -> Result<Output, PdfError> {
    let event = rx.recv_timeout(WAIT).expect("PDF callback");
    assert_eq!(
        (event.owner, event.doc_id, event.ticket),
        (doc.owner(), doc.id(), Some(ticket))
    );
    event.result
}

fn rendered(
    host: &PdfHost,
    doc: &DocHandle,
    rx: &mpsc::Receiver<Event>,
    bound: [u32; 2],
    rotation: Rotation,
    size: [u32; 2],
) -> Arc<[u8]> {
    let ticket = host.render(doc, 0, bound, rotation).unwrap();
    let Output::Rendered {
        page: 0,
        rotation: actual,
        bitmap,
    } = result(rx, doc, ticket).unwrap()
    else {
        panic!("missing PDF pixels");
    };
    assert_eq!(actual, rotation);
    assert_eq!([bitmap.width, bitmap.height], size);
    assert_eq!(bitmap.stride, size[0] * 4);
    assert_eq!(bitmap.pixels.len(), (size[0] * size[1] * 4) as usize);
    let (pixels, tail) = bitmap.pixels.as_chunks::<4>();
    assert!(tail.is_empty());
    assert!(pixels.iter().all(|p| p[3] == 255));
    assert!(pixels.iter().any(|p| p[..3].iter().all(|&v| v < 100)));
    assert_eq!(bitmap.pixels[..4], [255; 4]);
    bitmap.pixels
}

fn process_handle(pid: u32) -> OwnedHandle {
    // SAFETY: tests use the PID returned for their own live child; the wait handle is owned.
    unsafe { OwnedHandle::new(OpenProcess(PROCESS_SYNCHRONIZE, false, pid).unwrap()).unwrap() }
}

#[test]
fn real_host_opens_renders_extracts_and_recovers_with_retained_section() {
    let logging = Fixture::new();
    let mut logger = log::Logger::open(
        &AppPaths::from_local_app_data(&logging.0),
        ProcessClock::new().unwrap(),
    )
    .unwrap();
    log::install_global(&logger);
    let host = PdfHost::for_test(binary(), true).unwrap();
    host.prespawn().unwrap();
    host.prespawn().unwrap();
    let (doc, rx) = open(&host, OWNER, pdf(false));
    let Output::Opened { pages } = result(&rx, &doc, doc.open_ticket())
        .unwrap_or_else(|e| panic!("startup failed: {e:?}; diagnostics {:?}", host.counters()))
    else {
        panic!("missing page sizes");
    };
    assert_eq!(pages, [[300.0, 400.0]]);
    let original = host.pids()[0];
    let stats = host.counters();
    eprintln!(
        "PDF host integrity RID {} fallback {} (ready {} ms)",
        stats.integrity_rid, stats.integrity_fallback, stats.last_ready_ms
    );
    assert!(matches!(
        (stats.integrity_rid, stats.integrity_fallback),
        (4096, false) | (8192, true)
    ));
    if stats.integrity_fallback {
        logger.flush().unwrap();
        let log = fs::read_to_string(logger.path()).unwrap();
        let fallback = log
            .lines()
            .find(|line| line.contains("pdfhost_integrity {rid: 8192, fallback: true"))
            .expect("logged PDF host integrity fallback");
        eprintln!("{fallback}");
    }
    assert_eq!(stats.deaths, 0);
    assert!(stats.spawns == 1 || stats.integrity_fallback && stats.spawns == 2);
    let first = rendered(&host, &doc, &rx, [200, 200], Rotation::R0, [150, 200]);
    assert_eq!(
        first,
        rendered(&host, &doc, &rx, [200, 200], Rotation::R0, [150, 200])
    );
    rendered(&host, &doc, &rx, [600, 600], Rotation::R90, [600, 450]);
    // A previously delivered frame survives slot reuse and section replacement.
    assert_eq!(first.len(), 150 * 200 * 4);
    let ticket = host.text(&doc, 0).unwrap();
    let Output::Text { page: 0, chars } = result(&rx, &doc, ticket).unwrap() else {
        panic!("missing PDF text");
    };
    assert_eq!(
        chars.iter().filter_map(|c| c.unicode).collect::<String>(),
        "Hello PDF"
    );
    // Wire v2: displayed points from the top-left (baseline 300 pt up a 400 pt page).
    let [l, t, r, b] = chars[0].bounds.unwrap();
    assert!(
        l >= 15.0 && l < r && t >= 50.0 && t < b && b <= 130.0,
        "{:?}",
        chars[0]
    );
    let invalid = host.text(&doc, 1).unwrap();
    assert!(matches!(
        result(&rx, &doc, invalid),
        Err(PdfError::InvalidPage)
    ));

    for (bytes, expected) in [
        (b"not a PDF".to_vec(), ErrorCode::Corrupt),
        (pdf(true), ErrorCode::Password),
    ] {
        let (invalid, rx) = open(&host, OWNER, bytes);
        assert!(matches!(result(&rx, &invalid, invalid.open_ticket()),
            Err(PdfError::Document(code)) if code == expected));
        host.close(invalid);
    }

    host.crash_for_test().unwrap();
    let event = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(
        (event.owner, event.doc_id, event.ticket),
        (OWNER, doc.id(), None)
    );
    assert!(matches!(event.result, Err(PdfError::HostLost)));
    assert!(host.pids().is_empty());
    assert_eq!(host.counters().deaths, 1);
    assert_eq!(
        first,
        rendered(&host, &doc, &rx, [200, 200], Rotation::R0, [150, 200])
    );
    let respawn = host.pids()[0];
    assert_ne!(respawn, original);
    assert_eq!(host.counters().spawns, stats.spawns + 1);
    host.close(doc);

    let child = process_handle(respawn);
    let before = Instant::now();
    host.shutdown();
    assert!(before.elapsed() < WAIT);
    // SAFETY: the test owns a live SYNCHRONIZE handle to the child before shutdown.
    assert_eq!(
        unsafe { WaitForSingleObject(child.raw(), WAIT.as_millis() as u32) },
        WAIT_OBJECT_0
    );
}

#[test]
fn crash_is_rejected_without_the_flag_and_owner_can_be_cancelled() {
    let host = PdfHost::for_test(binary(), false).unwrap();
    let (doc, rx) = open(&host, OWNER, pdf(false));
    assert!(matches!(
        result(&rx, &doc, doc.open_ticket()),
        Ok(Output::Opened { .. })
    ));
    let pid = host.pids();
    host.crash_for_test().unwrap();
    let hang = host.hang_for_test(&doc).unwrap();
    assert!(matches!(
        result(&rx, &doc, hang),
        Err(PdfError::Document(ErrorCode::Unsupported))
    ));
    rendered(&host, &doc, &rx, [100, 100], Rotation::R0, [75, 100]);
    assert_eq!(host.pids(), pid);
    assert_eq!(host.counters().deaths, 0);
    host.kill_host_for_test().unwrap();
    let loss = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(loss.ticket, None);
    assert!(matches!(loss.result, Err(PdfError::HostLost)));
    assert!(result(&rx, &doc, host.reopen(&doc).unwrap()).is_ok());
    host.cancel_owner(OWNER);
    assert!(matches!(host.text(&doc, 0), Err(PdfError::HostUnavailable)));
    let (next, next_rx) = open(
        &host,
        Owner {
            generation: 2,
            ..OWNER
        },
        pdf(false),
    );
    assert!(matches!(
        result(&next_rx, &next, next.open_ticket()),
        Ok(Output::Opened { .. })
    ));
    host.close(next);
}

#[test]
fn a_failed_first_open_can_retry_with_the_same_document_handle() {
    let fx = Fixture::new();
    let bundled = binary();
    let exe = fx.0.join("OrielFolderDev.PdfHost.exe");
    fs::copy(&bundled, &exe).unwrap();
    let host = PdfHost::for_test(exe.clone(), false).unwrap();
    let (doc, rx) = open(&host, OWNER, pdf(false));
    assert!(matches!(
        result(&rx, &doc, doc.open_ticket()),
        Err(PdfError::HostUnavailable)
    ));
    fs::copy(
        bundled.with_file_name("pdfium.dll"),
        exe.with_file_name("pdfium.dll"),
    )
    .unwrap();
    let retry = host.reopen(&doc).unwrap();
    assert!(matches!(
        result(&rx, &doc, retry),
        Ok(Output::Opened { pages }) if pages == [[300.0, 400.0]]
    ));
    let child = process_handle(host.pids()[0]);
    host.shutdown();
    // SAFETY: live wait handle to this test's own child, retained through shutdown.
    assert_eq!(
        unsafe { WaitForSingleObject(child.raw(), WAIT.as_millis() as u32) },
        WAIT_OBJECT_0
    );
}

#[test]
fn third_host_death_in_the_window_disables_respawn() {
    let host = PdfHost::for_test(binary(), true).unwrap();
    let (doc, rx) = open(&host, OWNER, pdf(false));
    assert!(matches!(
        result(&rx, &doc, doc.open_ticket()),
        Ok(Output::Opened { .. })
    ));
    for death in 1..=3 {
        host.crash_for_test().unwrap();
        let lost = rx.recv_timeout(WAIT).unwrap();
        assert_eq!(lost.ticket, None);
        assert!(matches!(lost.result, Err(PdfError::HostLost)));
        assert_eq!(host.counters().deaths, death);
        if death < 3 {
            rendered(&host, &doc, &rx, [100, 100], Rotation::R0, [75, 100]);
        }
    }
    let disabled = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(disabled.ticket, None);
    assert!(matches!(disabled.result, Err(PdfError::HostUnavailable)));
    let attempts = host.counters().spawns;
    let ticket = host.text(&doc, 0).unwrap();
    assert!(matches!(
        result(&rx, &doc, ticket),
        Err(PdfError::HostUnavailable)
    ));
    assert_eq!(host.counters().spawns, attempts);
}

struct Fixture(PathBuf);

#[test]
fn hung_document_is_killed_then_poisoned_without_disabling_other_documents() {
    let host = PdfHost::for_test(binary(), true).unwrap();
    let fixture = Fixture::new();
    let file = fixture.0.join("original.pdf");
    fs::write(&file, pdf(false)).unwrap();
    let source = || Source::Snapshot(Snapshot::create(&fixture.root(), &file).unwrap());
    let (doc, rx) = open_source(&host, OWNER, source());
    assert!(result(&rx, &doc, doc.open_ticket()).is_ok());
    let before = Instant::now();
    let (second, second_rx) = open_source(&host, Owner { pane: 10, ..OWNER }, source());
    assert!(result(&second_rx, &second, second.open_ticket()).is_ok());
    let hung = host.hang_for_test(&doc).unwrap();
    assert!(matches!(result(&rx, &doc, hung), Err(PdfError::HostLost)));
    assert!(before.elapsed() < WAIT);
    let loss = second_rx.recv_timeout(WAIT).unwrap();
    assert!(matches!(loss.result, Err(PdfError::HostLost)));
    assert!(result(&rx, &doc, host.reopen(&doc).unwrap()).is_ok());
    assert!(result(&second_rx, &second, host.reopen(&second).unwrap()).is_ok());
    let hung = host.hang_for_test(&second).unwrap();
    assert!(matches!(
        result(&second_rx, &second, hung),
        Err(PdfError::Document(ErrorCode::Corrupt))
    ));
    let corrupt = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(corrupt.ticket, None);
    assert!(matches!(
        corrupt.result,
        Err(PdfError::Document(ErrorCode::Corrupt))
    ));
    let spawns = host.counters().spawns;
    assert!(matches!(
        result(&rx, &doc, host.reopen(&doc).unwrap()),
        Err(PdfError::Document(ErrorCode::Corrupt))
    ));
    assert_eq!(host.counters().spawns, spawns);
    assert_eq!(host.counters().deaths, 2);
    let (blocked, blocked_rx) = open_source(&host, Owner { pane: 11, ..OWNER }, source());
    assert!(matches!(
        result(&blocked_rx, &blocked, blocked.open_ticket()),
        Err(PdfError::Document(ErrorCode::Corrupt))
    ));
    assert_eq!(host.counters().spawns, spawns);
    let (other, events) = open(&host, Owner { pane: 12, ..OWNER }, pdf(false));
    assert!(result(&events, &other, other.open_ticket()).is_ok());
    assert_eq!(host.counters().deaths, 2);
}

impl Fixture {
    fn new() -> Self {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("build/m66-tests");
        fs::create_dir_all(&base).unwrap();
        static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = base.join(format!(
            "{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn root(&self) -> PathBuf {
        self.0.join("preview-cache-v2")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // Private, uniquely created test tree. Rust never follows directory symlinks.
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn snapshots_copy_with_shared_writer_and_release_only_owned_known_files() {
    let fx = Fixture::new();
    let source = fx.0.join("input.pdf");
    let bytes = pdf(false);
    fs::write(&source, &bytes).unwrap();
    let writer = OpenOptions::new().write(true).open(&source).unwrap();
    let snap = Snapshot::create(&fx.root(), &source).unwrap();
    assert_eq!(snap.len() as usize, bytes.len());
    let dir = snap.directory().to_path_buf();
    assert_eq!(fs::read(dir.join("source.pdf")).unwrap(), bytes);
    drop(snap);
    assert!(!dir.exists(), "snapshot directory was not released");
    assert_eq!(fs::read(&source).unwrap(), bytes);

    let snap = Snapshot::create(&fx.root(), &source).unwrap();
    let dir = snap.directory().to_path_buf();
    fs::write(dir.join("unexpected"), b"leave untouched").unwrap();
    drop(snap);
    assert!(dir.join("source.pdf").is_file());
    assert_eq!(
        fs::read(dir.join("unexpected")).unwrap(),
        b"leave untouched"
    );
    drop(writer);
}

#[test]
fn snapshot_drop_refuses_a_replacement_directory_with_the_same_name() {
    let fx = Fixture::new();
    let input = fx.0.join("input.pdf");
    fs::write(&input, pdf(false)).unwrap();
    let snapshot = Snapshot::create(&fx.root(), &input).unwrap();
    let dir = snapshot.directory().to_path_buf();
    let moved = fx.0.join("moved");
    fs::rename(&dir, &moved).unwrap();
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("source.pdf"), b"replacement").unwrap();
    drop(snapshot);
    assert_eq!(fs::read(dir.join("source.pdf")).unwrap(), b"replacement");
    assert_eq!(fs::read(moved.join("source.pdf")).unwrap(), pdf(false));
}

#[test]
fn oversized_sparse_file_is_rejected_before_snapshot_creation() {
    let fx = Fixture::new();
    let path = fx.0.join("large.pdf");
    let file = File::create(&path).unwrap();
    let mut returned = 0;
    // SAFETY: synchronous sparse-file request on this test's writable file handle.
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            FSCTL_SET_SPARSE,
            None,
            0,
            None,
            0,
            Some(&mut returned),
            None,
        )
        .unwrap();
    }
    file.set_len(u64::from(MAX_PDF_BYTES) + 1).unwrap();
    drop(file);
    assert!(matches!(
        Snapshot::create(&fx.root(), &path),
        Err(SnapshotError::TooLarge)
    ));
    assert!(!fx.root().exists());
}

fn age_directory(path: &Path) {
    let dir = OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .unwrap();
    let old = SystemTime::now() - STALE_AFTER - Duration::from_secs(5);
    dir.set_times(FileTimes::new().set_created(old)).unwrap();
}

#[test]
fn sweep_skips_live_recent_and_legacy_directories() {
    let fx = Fixture::new();
    let input = fx.0.join("input.pdf");
    fs::write(&input, pdf(false)).unwrap();
    let live = Snapshot::create(&fx.root(), &input).unwrap();
    age_directory(live.directory());
    let stale = fx.root().join("00000000000000000000000000000001");
    let recent = fx.root().join("00000000000000000000000000000002");
    let legacy =
        fx.0.join("preview-cache")
            .join("00000000000000000000000000000001");
    for dir in [&stale, &recent, &legacy] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("source.pdf"), b"keep unless stale v2").unwrap();
    }
    age_directory(&stale);
    age_directory(&legacy);
    assert_eq!(sweep_stale(&fx.root()).unwrap(), 1);
    assert!(!stale.exists());
    for dir in [live.directory(), &recent, &legacy] {
        assert!(dir.join("source.pdf").is_file(), "{dir:?}");
    }
    assert_eq!(
        sweep_stale(&fx.0.join("preview-cache")).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn snapshot_cleanup_refuses_real_reparse_points_when_allowed() {
    let fx = Fixture::new();
    let input = fx.0.join("input.pdf");
    fs::write(&input, pdf(false)).unwrap();
    let snapshot = Snapshot::create(&fx.root(), &input).unwrap();
    let directory = snapshot.directory().to_path_buf();
    let leaf = directory.join("source.pdf");
    fs::remove_file(&leaf).unwrap();
    match std::os::windows::fs::symlink_file(&input, &leaf) {
        Ok(()) => {}
        Err(e) if matches!(e.raw_os_error(), Some(5 | 1314)) => {
            eprintln!(
                "reparse fixture creation blocked: {e}; pure refusal rule tested in oriel-preview"
            );
            return;
        }
        Err(e) => panic!("could not create symlink fixture: {e}"),
    }
    drop(snapshot);
    assert!(fs::symlink_metadata(&leaf)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read(input).unwrap(), pdf(false));

    let outside = fx.0.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("source.pdf"), b"outside").unwrap();
    age_directory(&outside);
    let link = fx.root().join("00000000000000000000000000000003");
    std::os::windows::fs::symlink_dir(&outside, &link).unwrap();
    assert_eq!(sweep_stale(&fx.root()).unwrap(), 0);
    assert!(fs::symlink_metadata(link).unwrap().file_type().is_symlink());
    assert_eq!(fs::read(outside.join("source.pdf")).unwrap(), b"outside");
}

#[test]
fn isolated_localappdata_wins_in_a_fresh_process() {
    const FIXTURE: &str = "ORIEL_M66_CACHE_FIXTURE";
    if let Some(local) = std::env::var_os(FIXTURE) {
        let expected = PathBuf::from(local).join(r"OrielFolderDev\preview-cache-v2");
        assert_eq!(oriel_shell::pdf::snapshot::cache_root().unwrap(), expected);
        assert!(
            !expected.exists(),
            "resolving the cache path must not create it"
        );
        return;
    }
    let fx = Fixture::new();
    let local = fx.0.join("isolated-local");
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "isolated_localappdata_wins_in_a_fresh_process",
            "--nocapture",
        ])
        .env(FIXTURE, &local)
        .env("LOCALAPPDATA", &local)
        .env("USERPROFILE", fx.0.join("isolated-profile"))
        .env_remove("ORIEL_INSTANCE_SCOPE")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

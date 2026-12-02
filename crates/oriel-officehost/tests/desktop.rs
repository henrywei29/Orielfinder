//! Desktop-only tests. The D4 spike produced the three sample packages in
//! build/m6-d4-run/docs; each test stages its own input copies under build.
use oriel_preview::office::{App, Format};
use oriel_shell::office::{Event, OfficeHost, State, Timings};
use std::{
    fs,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    process::Command,
    sync::{atomic::AtomicBool, mpsc, Arc},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0},
    System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
};

const HOST: &str = env!("CARGO_BIN_EXE_OrielFolderDev-OfficeHost");

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = workspace().join("build").join("m67-office");
        static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = root.join(format!(
            "{}-{nonce}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned()
}

fn sample(dir: &Path, ext: &str, label: &str) -> PathBuf {
    let template = workspace()
        .join("build")
        .join("m6-d4-run")
        .join("docs")
        .join(format!("sample.{ext}"));
    let input = dir.join(format!("{label}.{ext}"));
    fs::copy(&template, &input)
        .unwrap_or_else(|error| panic!("D4 sample {ext} unavailable: {error}"));
    input
}

fn client(dir: &Path) -> OfficeHost {
    OfficeHost::dev_isolated(PathBuf::from(HOST), dir.join("preview-cache-v2")).unwrap()
}

fn state(client: &OfficeHost) -> State {
    let (tx, rx) = mpsc::channel();
    client.state(move |state| {
        let _ = tx.send(state);
    });
    rx.recv_timeout(Duration::from_secs(8))
        .unwrap()
        .expect("Office host state")
}

fn convert(client: &OfficeHost, input: &Path, format: Format) -> Timings {
    let original = fs::read(input).unwrap();
    let (tx, rx) = mpsc::channel();
    client
        .request(
            input.to_owned(),
            format,
            Arc::new(AtomicBool::new(false)),
            move |event| {
                let _ = tx.send(event);
            },
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(55);
    loop {
        match rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap()
        {
            Event::Ready { pdf, timings } => {
                assert!(pdf.read().unwrap().starts_with(b"%PDF-"));
                assert_eq!(fs::read(input).unwrap(), original);
                return timings;
            }
            Event::Failed(failure) => {
                panic!("{} preview failed: {failure:?}", format.app().label())
            }
            _ => {}
        }
    }
}

fn process(pid: u32) -> OwnedHandle {
    // SAFETY: OpenProcess transfers a wait-only handle on success.
    unsafe { OwnedHandle::from_raw_handle(OpenProcess(PROCESS_SYNCHRONIZE, false, pid).unwrap().0) }
}

fn exited(process: &OwnedHandle, timeout: u32) {
    // SAFETY: The owned wait-only handle remains live.
    assert_eq!(
        unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), timeout) },
        WAIT_OBJECT_0
    );
}

#[test]
fn cold_host_starts_during_preparation_and_wakes_for_state_and_quit() {
    let scratch = Scratch::new();
    let input = scratch.0.join("protected.docx");
    fs::write(&input, b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1").unwrap();
    let client = client(&scratch.0);
    let (tx, rx) = mpsc::channel();
    client
        .request(
            input,
            Format::Docx,
            Arc::new(AtomicBool::new(false)),
            move |event| {
                let _ = tx.send(event);
            },
        )
        .unwrap();
    let mut host_pid = None;
    loop {
        match rx.recv_timeout(Duration::from_secs(8)).unwrap() {
            Event::Spawned { pid, .. } => host_pid = Some(pid),
            Event::Failed(reason) => {
                assert_eq!(reason, oriel_preview::office::Failure::Convert);
                break;
            }
            Event::Progress(_) => {}
            Event::Ready { .. } => panic!("protected input should fail before activation"),
        }
    }
    let state = state(&client);
    assert_eq!(Some(state.pid), host_pid);
    assert!(state.owned.is_empty());
    let host = process(state.pid);
    client.shutdown();
    exited(&host, 2_000);
}

#[test]
#[ignore = "requires installed desktop Word, Excel and PowerPoint with no existing PowerPoint process"]
fn real_office_pdf_warm_reuse_and_idle_quit() {
    let scratch = Scratch::new();
    let client = client(&scratch.0);
    for (ext, kind, app) in [
        ("docx", Format::Docx, App::Word),
        ("xlsx", Format::Xlsx, App::Excel),
        ("pptx", Format::Pptx, App::PowerPoint),
    ] {
        let first = sample(&scratch.0, ext, "first");
        let second = sample(&scratch.0, ext, "second");
        let cold = convert(&client, &first, kind);
        assert!(!cold.warm);
        let ownership = state(&client);
        let pid = ownership
            .owned
            .iter()
            .find(|(kind, _)| *kind == app)
            .unwrap()
            .1;
        let warm = convert(&client, &second, kind);
        assert!(warm.warm);
        assert!(
            warm.convert < cold.convert,
            "{app:?}: warm {warm:?}, cold {cold:?}"
        );
        assert!(state(&client).owned.contains(&(app, pid)));
    }
    let ownership = state(&client);
    assert_eq!(ownership.owned.len(), 3);
    let handles: Vec<_> = ownership
        .owned
        .into_iter()
        .map(|(_, pid)| process(pid))
        .collect();
    client.dev_idle(500);
    for handle in handles {
        exited(&handle, 15_000);
    }
    assert!(state(&client).owned.is_empty());
    let host = process(ownership.pid);
    client.shutdown();
    exited(&host, 15_000);
}

#[test]
#[ignore = "requires installed desktop Word; starts this test executable as the host parent"]
fn real_office_host_exits_after_parent_death() {
    let scratch = Scratch::new();
    let mut parent = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "office_parent_child"])
        .env("ORIEL_M67_OFFICE_CHILD_DATA", &scratch.0)
        .spawn()
        .unwrap();
    let ready = scratch.0.join("host.pid");
    let started = Instant::now();
    let host = loop {
        if let Ok(pid) = fs::read_to_string(&ready) {
            if let Ok(pid) = pid.parse::<u32>() {
                break process(pid);
            }
        }
        assert!(
            parent.try_wait().unwrap().is_none(),
            "fixture parent exited before conversion"
        );
        assert!(
            started.elapsed() < Duration::from_secs(65),
            "fixture parent startup timed out"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    fs::write(scratch.0.join("parent-exit.signal"), b"").unwrap();
    assert!(parent.wait().unwrap().success());
    exited(&host, 15_000);
}

#[test]
#[ignore = "helper launched by real_office_host_exits_after_parent_death"]
fn office_parent_child() {
    let Some(dir) = std::env::var_os("ORIEL_M67_OFFICE_CHILD_DATA").map(PathBuf::from) else {
        return;
    };
    let client = client(&dir);
    let input = sample(&dir, "docx", "parent");
    convert(&client, &input, Format::Docx);
    let state = state(&client);
    assert!(state.owned.iter().any(|(app, _)| *app == App::Word));
    let pending = dir.join("host.pending");
    fs::write(&pending, state.pid.to_string()).unwrap();
    fs::rename(pending, dir.join("host.pid")).unwrap();
    let start = Instant::now();
    while !dir.join("parent-exit.signal").is_file() {
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(20));
    }
    // Skip destructors so the host has to observe the parent or broken pipe.
    std::process::exit(0);
}

//! Opt-in desktop integration. Only a newly created, uniquely named fixture is passed to verbs.
use oriel_core::favorites::path_key;
use oriel_shell::quick_access::{change, QuickAccessBackend, Worker};
use std::{
    fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, SystemTime},
};

fn run<T: Send + 'static>(
    worker: &Worker,
    op: impl FnOnce(&mut dyn QuickAccessBackend) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = mpsc::channel();
    worker.submit(move |backend| {
        let _ = tx.send(op(backend));
    })?;
    rx.recv_timeout(Duration::from_secs(15))
        .map_err(|e| e.to_string())?
}
struct Fixture {
    worker: Worker,
    path: PathBuf,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let path = self.path.clone();
        let _ = run(&self.worker, move |backend| {
            let key = path_key(&path);
            if backend.pinned()?.iter().any(|f| path_key(&f.path) == key) {
                change(backend, &path, false)?;
            }
            Ok(())
        });
        let _ = fs::remove_dir(&self.path);
    }
}
#[test]
#[ignore = "requires an interactive Explorer session and changes Quick Access for a disposable folder"]
fn desktop_pin_and_unpin_own_folder() {
    let root = Path::new(r"D:\codex\m7-tests");
    for ancestor in root.ancestors() {
        assert_eq!(
            ancestor.symlink_metadata().unwrap().file_attributes() & 0x400,
            0,
            "fixture root must exist on the physical drive"
        );
    }
    let worker = Worker::start().unwrap();
    static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = root.join(format!(
        "fav-{}-{nonce}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    fs::create_dir(&path).unwrap();
    let fixture = Fixture { worker, path };
    for pin in [true, false] {
        let path = fixture.path.clone();
        run(&fixture.worker, move |b| change(b, &path, pin).map(|_| ())).unwrap();
        let mut matched = false;
        for _ in 0..30 {
            let key = path_key(&fixture.path);
            matched = run(&fixture.worker, move |b| {
                Ok(b.pinned()?.iter().any(|f| path_key(&f.path) == key))
            })
            .unwrap()
                == pin;
            if matched {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(matched, "Explorer did not publish the expected pin state");
    }
}

use super::*;
use crate::window::index::{Change, IndexId, Notice};
use oriel_core::test_root::TestDir;
use oriel_fs::index::{drives::DriveFacts, IndexEvent};
use std::fs;
use windows::Win32::{
    Storage::FileSystem::{BusTypeNvme, BusTypeUsb},
    System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
};

// The directories stay readable even for absent or locked disks, so a wrong main root is visible.
#[derive(Clone, Copy)]
struct Disk {
    folder: &'static str,
    serial: Option<u32>,
    external: bool,
}

const LOCAL: Disk = Disk {
    folder: "local",
    serial: Some(3),
    external: false,
};
const DATA: Disk = Disk {
    folder: "usb",
    serial: Some(7),
    external: false,
};
const LOCKED: Disk = Disk {
    serial: None,
    ..DATA
};
const EXTERNAL: Disk = Disk {
    external: true,
    ..DATA
};

struct Fixture {
    dir: TestDir,
    indexes: Arc<Indexes>,
    scans: Arc<Mutex<Vec<IndexId>>>,
    worker: Worker,
    options: Arc<Options>,
    drives: Vec<Drive>,
    serial: u32,
    now: Instant,
    statuses: Arc<Mutex<Vec<usize>>>,
    send: Arc<mpsc::Sender<Request>>,
    receive: mpsc::Receiver<Request>,
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(120), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl Fixture {
    fn new(name: &str) -> Self {
        let mut fixture = Self::prepare(name);
        fixture.update();
        wait_for("initial saves", || {
            fixture.file(1).exists() && fixture.options.main.file.exists()
        });
        fixture
    }

    fn prepare(name: &str) -> Self {
        let dir = TestDir::new("imp019-indexes", name);
        let root = dir.path();
        let local = root.join("local");
        let usb = root.join("usb");
        fs::create_dir(&local).unwrap();
        fs::create_dir(&usb).unwrap();
        fs::write(usb.join("photo.jpg"), []).unwrap();
        let scans = Arc::<Mutex<Vec<IndexId>>>::default();
        let log = scans.clone();
        let statuses = Arc::<Mutex<Vec<usize>>>::default();
        let entries = statuses.clone();
        let (send, receive) = mpsc::channel();
        let send = Arc::new(send);
        let indexes = Indexes::new(Box::new(move |change| {
            if let Change::Status(status) = &change {
                if change.affects_search() {
                    lock(&entries).push(status.entries);
                }
            }
            if let Change::Index(id, Notice::Event(IndexEvent::Scan { .. })) = change {
                lock(&log).push(id);
            }
        }));
        let options = Options {
            enabled: true,
            include_external: true,
            protect: |_| None,
            directory: root.join("name-indexes"),
            main: IndexConfig {
                file: root.join("main.bin"),
                ..Default::default()
            },
        };
        Self {
            dir,
            scans,
            indexes,
            worker: Worker {
                wake: Arc::downgrade(&send),
                windows: Some(local.join("Windows")),
                ..Default::default()
            },
            now: Instant::now(),
            send,
            receive,
            statuses,
            options: Arc::new(options),
            drives: vec![Drive::Internal(local), Drive::External(usb)],
            serial: 1,
        }
    }

    fn update(&mut self) {
        self.discover(Some(self.drives.clone()));
    }

    fn discover(&mut self, found: Option<Vec<Drive>>) {
        self.worker.check_drives(
            &self.indexes,
            &Mutex::new(Some(self.options.clone())),
            &self.options,
            Probe {
                request: &Request::Search,
                now: self.now,
            },
            |_| found,
            |_| Some(self.serial),
        );
    }

    fn file(&self, serial: u32) -> PathBuf {
        self.options.directory.join(Kind::External.name(serial))
    }

    fn switch(&mut self, include_external: bool) {
        self.options = Arc::new(Options {
            include_external,
            enabled: true,
            protect: self.options.protect,
            directory: self.options.directory.clone(),
            main: self.options.main.clone(),
        });
        self.options.stop_previous(&self.indexes, true);
        assert_eq!(self.indexes.ids(), [IndexId::MAIN]);
        self.worker.reconfigure(&self.indexes, &self.options, true);
        self.update();
    }

    fn count(&self, id: IndexId) -> usize {
        lock(&self.scans).iter().filter(|&&of| of == id).count()
    }

    fn probe(&mut self, disks: &[Disk], request: Request) {
        let local = self.dir.path().join("local");
        let facts = disks.iter().map(|disk| DriveFacts {
            root: self.dir.path().join(disk.folder),
            kind: DRIVE_FIXED,
            bus: Some(BusTypeNvme),
            in_removable_enclosure: disk.external,
        });
        let found = drives::classify_drives(Some(&local.join("Windows")), facts).unwrap();
        let latest = Mutex::new(Some(self.options.clone()));
        self.worker.check_drives(
            &self.indexes,
            &latest,
            &self.options,
            Probe {
                request: &request,
                now: self.now,
            },
            |_| Some(found),
            |root| {
                assert!(latest.try_lock().is_ok());
                disks
                    .iter()
                    .find(|disk| root.ends_with(disk.folder))
                    .unwrap()
                    .serial
            },
        );
    }

    fn hits(&self, relative: &str) -> usize {
        let path = self.dir.path().join(relative);
        self.indexes
            .ids()
            .into_iter()
            .filter_map(|id| self.indexes.snapshot_of(id))
            .map(|snapshot| {
                snapshot
                    .query_subtree(path.parent().unwrap(), true, 100)
                    .iter()
                    .filter(|row| row.name.as_str() == path.file_name().unwrap().to_str().unwrap())
                    .count()
            })
            .sum()
    }

    fn boot(&mut self, disks: &[Disk]) {
        let home = self.dir.path().join("local/home.txt");
        if !home.exists() {
            fs::write(home, []).unwrap();
        }
        self.probe(disks, Request::Device);
        wait_for("main ready", || {
            self.options.main.file.exists() && self.indexes.snapshot_of(IndexId::MAIN).is_some()
        });
        assert_eq!(self.hits("local/home.txt"), 1);
    }

    fn late_file(&self) -> PathBuf {
        self.options.directory.join("late-00000007.bin")
    }

    fn expect_photo(&self) {
        assert_eq!(self.indexes.ids().len(), 2);
        wait_for("saved independent index", || {
            self.late_file().exists() && self.hits("usb/photo.jpg") > 0
        });
        assert_eq!(self.hits("usb/photo.jpg"), 1);
    }

    // Use the same UI decision and queued worker cleanup as the controller.
    fn configure(&mut self, change: impl FnOnce(&mut Options)) {
        let mut options = Options {
            enabled: true,
            include_external: self.options.include_external,
            directory: self.options.directory.clone(),
            protect: self.options.protect,
            main: self.options.main.clone(),
        };
        change(&mut options);
        let (send, receive) = mpsc::channel();
        let controller = Controller {
            current: Arc::new(Mutex::new(Some(self.options.clone()))),
            indexes: self.indexes.clone(),
            send: Arc::new(send),
        };
        controller.configure(options);
        let Request::Configure { options, keep_late } = receive.try_recv().unwrap() else {
            panic!("expected configuration")
        };
        self.worker.reconfigure(&self.indexes, &options, keep_late);
        self.options = options;
    }

    fn worker_for_test(&self) -> Worker {
        Worker {
            wake: Arc::downgrade(&self.send),
            windows: Some(self.dir.path().join("local/Windows")),
            ..Default::default()
        }
    }

    fn gone(&mut self, disks: &[Disk]) {
        self.probe(disks, Request::Device);
        assert_eq!(self.hits("usb/photo.jpg"), 1);
        self.now += Duration::from_secs(3);
        self.probe(disks, Request::Search);
        self.finish_release(disks);
        assert_eq!(self.hits("usb/photo.jpg"), 0);
        assert!(self.late_file().exists());
    }

    fn finish_release(&mut self, disks: &[Disk]) {
        assert!(self
            .worker
            .recheck
            .values()
            .any(|check| matches!(check, Recheck::Releasing)));
        assert!(self.worker.in_main(&self.dir.path().join("usb")));
        assert_eq!(self.indexes.ids(), [IndexId::MAIN]);
        let start = Instant::now();
        let request = loop {
            assert_eq!(self.hits("local/home.txt"), 1);
            if let Ok(done) = self.receive.try_recv() {
                break done;
            }
            assert!(start.elapsed() < Duration::from_secs(120));
            std::thread::yield_now();
        };
        assert_eq!(self.hits("usb/photo.jpg"), 0);
        self.probe(disks, request);
        assert_eq!(self.count(IndexId::MAIN), 1);
    }

    fn replace_disk(&mut self, disk: Disk, direct: bool) {
        let original = self.indexes.main().service().unwrap();
        if !direct {
            self.gone(&[LOCAL]);
        }
        let root = self.dir.path().join("usb");
        fs::rename(root.join("photo.jpg"), root.join("other.txt")).unwrap();
        let disks = [LOCAL, disk];
        self.probe(&disks, Request::Device);
        if direct {
            self.finish_release(&disks);
        }
        assert!(Arc::ptr_eq(
            &original,
            &self.indexes.main().service().unwrap()
        ));
        if disk.external && !self.options.include_external {
            assert_eq!(self.indexes.ids(), [IndexId::MAIN]);
            assert_eq!(self.hits("usb/other.txt"), 0);
            assert_eq!(self.hits("usb/photo.jpg"), 0);
        } else {
            assert_eq!(self.indexes.ids().len(), 2);
            wait_for("replacement searchable", || {
                assert_eq!(self.hits("usb/photo.jpg"), 0);
                self.hits("usb/other.txt") == 1
            });
            assert_eq!(self.hits("local/home.txt"), 1);
        }
    }

    fn restart(&mut self, disks: &[Disk]) {
        self.indexes.replace_main(None);
        self.indexes.remove_drives(false);
        self.indexes.finish_drive_stops(Kind::Late);
        self.worker = self.worker_for_test();
        self.boot(disks);
        assert_eq!(
            self.count(IndexId::MAIN),
            1,
            "must reuse the saved main index"
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.indexes.stop();
    }
}

#[test]
fn late_internal_clone_cannot_displace_main_on_restart() {
    for serial in [7, 0] {
        let mut fixture = Fixture::prepare("late-internal-clone");
        let local = Disk {
            serial: Some(serial),
            ..LOCAL
        };
        let backup = Disk {
            serial: Some(serial),
            ..DATA
        };
        fixture.boot(&[local]);
        fixture.probe(&[local, backup], Request::Device);
        assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
        assert_eq!(fixture.hits("local/home.txt"), 1);
        assert_eq!(fixture.hits("usb/photo.jpg"), 0);
        let saved = fixture.options.directory.join(Kind::Late.name(serial));
        assert!(!saved.exists());

        fixture.restart(&[local]);
        assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
        assert_eq!(fixture.hits("usb/photo.jpg"), 0);
        assert!(!saved.exists());
    }
}

#[test]
fn late_external_clone_keeps_its_own_search_results() {
    let mut fixture = Fixture::prepare("late-external-clone");
    let local = Disk {
        serial: EXTERNAL.serial,
        ..LOCAL
    };
    fixture.boot(&[local]);
    fixture.probe(&[local, EXTERNAL], Request::Device);
    assert_eq!(fixture.indexes.ids().len(), 2);
    wait_for("external clone saved", || {
        fixture.file(7).exists() && fixture.hits("usb/photo.jpg") == 1
    });
    assert_eq!(fixture.hits("local/home.txt"), 1);
    assert_eq!(fixture.hits("usb/photo.jpg"), 1);
    assert!(!fixture.late_file().exists());
    assert_eq!(fixture.count(IndexId::MAIN), 1);
}

#[test]
fn late_internal_appears_with_automatic_indexing_off() {
    let mut fixture = Fixture::prepare("late-off");
    Arc::get_mut(&mut fixture.options).unwrap().include_external = false;
    fixture.boot(&[LOCAL]);
    let main = fixture.indexes.snapshot_of(IndexId::MAIN).unwrap();
    fixture.probe(&[LOCAL, DATA], Request::Device);
    fixture.expect_photo();
    fixture.probe(&[LOCAL], Request::Device);
    assert_eq!(fixture.hits("usb/photo.jpg"), 0);
    assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
    assert!(fixture.late_file().exists());
    assert_eq!(fixture.count(IndexId::MAIN), 1);
    assert!(Arc::ptr_eq(
        &main,
        &fixture.indexes.snapshot_of(IndexId::MAIN).unwrap()
    ));
}

#[test]
fn late_locked_at_boot_unlocks_and_locks_on_search() {
    let mut fixture = Fixture::prepare("late-lock");
    fixture.boot(&[LOCAL, LOCKED]);
    assert_eq!(fixture.hits("usb/photo.jpg"), 0);
    fixture.probe(&[LOCAL, DATA], Request::Search);
    fixture.expect_photo();
    fixture.probe(&[LOCAL, LOCKED], Request::Search);
    assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
    assert_eq!(fixture.hits("usb/photo.jpg"), 0);
    assert!(fixture.late_file().exists());
    assert_eq!(fixture.count(IndexId::MAIN), 1);
}

#[test]
fn late_main_membership_keeps_the_same_drive_even_for_zero_serial() {
    for serial in [0, 7] {
        let mut fixture = Fixture::prepare("late-letter");
        let disk = Disk {
            serial: Some(serial),
            ..DATA
        };
        fixture.boot(&[LOCAL, disk]);
        let main = fixture.indexes.snapshot_of(IndexId::MAIN).unwrap();
        for request in [Request::Device, Request::Search] {
            fixture.probe(&[LOCAL, disk], request);
            assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
            assert_eq!(fixture.hits("usb/photo.jpg"), 1);
            assert!(Arc::ptr_eq(
                &main,
                &fixture.indexes.snapshot_of(IndexId::MAIN).unwrap()
            ));
        }
        assert_eq!(fixture.count(IndexId::MAIN), 1);
        assert!(
            !fixture.options.directory.exists()
                || fs::read_dir(&fixture.options.directory).unwrap().count() == 0
        );
        fixture.probe(&[LOCAL], Request::Device);
        assert_eq!(fixture.hits("usb/photo.jpg"), 1);
        fixture.now += Duration::from_secs(3);
        fixture.probe(&[LOCAL], Request::Device);
        fixture.finish_release(&[LOCAL]);
        let file = fixture.options.directory.join(Kind::Late.name(serial));
        assert!(file.exists());
        fixture.probe(&[LOCAL, disk], Request::Device);
        wait_for("returned", || fixture.hits("usb/photo.jpg") == 1);
        assert_eq!(fixture.indexes.ids().len(), 2);
        assert_eq!(fixture.count(IndexId::MAIN), 1);
    }
}

#[test]
fn release_missing_or_locked_disk_restores_saved_rows_before_refresh() {
    thread_local! {
        static GUARD: std::cell::RefCell<Option<oriel_fs::index::ProtectRead>> = const { std::cell::RefCell::new(None) };
    }
    for locked in [false, true] {
        let mut f = Fixture::prepare("release-return");
        Arc::get_mut(&mut f.options).unwrap().protect = |_| GUARD.with_borrow(Clone::clone);
        f.boot(&[LOCAL, DATA]);
        let original = f.indexes.main().service().unwrap();
        // The snapshot and its saved file can both exist before the first State event.
        // Each disk contributes its root and one file. Check the release without polling.
        wait_for("both disks reported", || f.indexes.status().entries == 4);
        let before = f.indexes.status().entries;
        f.gone(if locked { &[LOCAL, LOCKED] } else { &[LOCAL] });
        assert_eq!(f.indexes.status().entries, before - 2);
        assert_eq!(lock(&f.statuses).last(), Some(&f.indexes.status().entries));
        let root = f.dir.path().join("usb");
        fs::rename(root.join("photo.jpg"), root.join("new.txt")).unwrap();
        let (started, wait) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let paused = Mutex::new(paused);
        let limit = Duration::from_secs(120);
        GUARD.set(Some(Arc::new(move |_| {
            started.send(()).unwrap();
            lock(&paused).recv_timeout(limit).unwrap();
            Some(Box::new(()))
        })));
        f.probe(&[LOCAL, DATA], Request::Device);
        wait.recv_timeout(limit).unwrap();
        assert_eq!(f.hits("usb/photo.jpg"), 1);
        assert_eq!(f.hits("usb/new.txt"), 0);
        resume.send(()).unwrap();
        wait_for("new file", || f.hits("usb/new.txt") == 1);
        assert_eq!(f.hits("usb/photo.jpg"), 0);
        assert!(Arc::ptr_eq(&original, &f.indexes.main().service().unwrap()));
        assert_eq!(f.count(IndexId::MAIN), 1);
        GUARD.set(None);
    }
}

#[test]
fn release_replacement_after_gap_uses_another_file() {
    let mut f = Fixture::prepare("release-gap");
    f.boot(&[LOCAL, DATA]);
    f.replace_disk(
        Disk {
            serial: Some(8),
            ..DATA
        },
        false,
    );
}

#[test]
fn release_changed_serial_without_waiting() {
    let mut f = Fixture::prepare("release-direct");
    f.boot(&[LOCAL, DATA]);
    f.replace_disk(
        Disk {
            serial: Some(8),
            ..DATA
        },
        true,
    );
}

#[test]
fn release_external_replacement_respects_switch() {
    for enabled in [false, true] {
        let mut f = Fixture::prepare("release-external");
        Arc::get_mut(&mut f.options).unwrap().include_external = enabled;
        f.boot(&[LOCAL, DATA]);
        f.replace_disk(
            Disk {
                serial: Some(8),
                ..EXTERNAL
            },
            true,
        );
    }
}

#[test]
fn release_same_serial_external_and_windows_stay_in_main() {
    for enabled in [false, true] {
        let mut f = Fixture::prepare("release-same");
        f.worker.windows = Some(f.dir.path().join("LOCAL").join("Windows"));
        Arc::get_mut(&mut f.options).unwrap().include_external = enabled;
        f.boot(&[LOCAL, DATA]);
        let original = f.indexes.snapshot_of(IndexId::MAIN).unwrap();
        for _ in 0..2 {
            f.now += Duration::from_secs(4);
            f.probe(
                &[
                    Disk {
                        serial: None,
                        ..LOCAL
                    },
                    EXTERNAL,
                ],
                Request::Device,
            );
            assert!(f.worker.recheck.is_empty());
            assert_eq!(f.indexes.ids(), [IndexId::MAIN]);
            assert_eq!(f.hits("usb/photo.jpg"), 1);
            assert!(Arc::ptr_eq(
                &original,
                &f.indexes.snapshot_of(IndexId::MAIN).unwrap()
            ));
        }
    }
}

#[test]
fn release_restart_with_and_without_disk() {
    let mut f = Fixture::prepare("release-restart");
    f.boot(&[LOCAL, DATA]);
    f.gone(&[LOCAL]);
    f.restart(&[LOCAL, DATA]);
    f.expect_photo();
    f.restart(&[LOCAL]);
    assert_eq!(f.hits("usb/photo.jpg"), 0);
}

#[test]
fn release_moved_disk_opens_at_new_root_only_after_completion() {
    let mut f = Fixture::prepare("release-moved");
    f.boot(&[LOCAL, DATA]);
    let moved = Disk {
        folder: "moved",
        ..DATA
    };
    let path = f.dir.path().join(moved.folder);
    fs::create_dir(&path).unwrap();
    fs::write(path.join("photo.jpg"), []).unwrap();
    f.gone(&[LOCAL, moved]);
    assert_eq!(f.indexes.ids().len(), 2);
    wait_for("moved", || {
        assert_eq!(f.hits("usb/photo.jpg"), 0);
        f.hits("moved/photo.jpg") == 1
    });
}

#[test]
fn release_two_selected_folders_together() {
    let mut f = Fixture::prepare("release-selected");
    let base = f.dir.path();
    let one = base.join("usb").join("one");
    let two = base.join("usb").join("two");
    for folder in [&one, &two] {
        fs::create_dir(folder).unwrap();
        fs::write(folder.join("chosen.txt"), []).unwrap();
    }
    Arc::get_mut(&mut f.options).unwrap().main.roots = Some(vec![base.join("local"), one, two]);
    f.boot(&[LOCAL, DATA]);
    for phase in 0..3 {
        for file in ["usb/one/chosen.txt", "usb/two/chosen.txt"] {
            assert_eq!(
                f.hits(file),
                usize::from(phase != 1),
                "phase {phase}, {file}"
            );
        }
        assert_eq!(f.hits("usb/photo.jpg"), 0);
        if phase == 0 {
            f.probe(&[LOCAL], Request::Device);
            f.now += Duration::from_secs(3);
            f.probe(&[LOCAL], Request::Device);
            f.finish_release(&[LOCAL]);
        } else if phase == 1 {
            f.probe(&[LOCAL, DATA], Request::Device);
            wait_for("selected", || f.hits("usb/one/chosen.txt") == 1);
        }
    }
}

#[test]
fn release_new_main_forgets_pending_checks() {
    let mut f = Fixture::prepare("release-settings");
    f.boot(&[LOCAL, DATA]);
    f.probe(&[LOCAL], Request::Device);
    assert_eq!(f.worker.recheck.len(), 1);
    let skip = f.dir.path().join("local").join("ignored");
    f.configure(|o| o.main.excluded.push(skip));
    f.probe(&[LOCAL, DATA], Request::Device);
    assert!(f.worker.recheck.is_empty());
    wait_for("replacement ready", || f.hits("usb/photo.jpg") == 1);
}

#[test]
fn release_transient_loss_resets_the_full_delay() {
    for disks in [&[LOCAL][..], &[LOCAL, LOCKED]] {
        let mut f = Fixture::prepare("release-flash");
        f.boot(&[LOCAL, DATA]);
        let original = f.indexes.snapshot_of(IndexId::MAIN).unwrap();
        f.probe(disks, Request::Device);
        f.now += Duration::from_secs(3);
        f.discover(None);
        assert!(f
            .worker
            .recheck
            .values()
            .all(|check| matches!(check, Recheck::At(_))));
        f.probe(&[LOCAL, DATA], Request::Search);
        assert!(f.worker.recheck.is_empty());
        f.probe(disks, Request::Device);
        f.now += Duration::from_millis(2999);
        f.probe(disks, Request::Search);
        assert_eq!(f.worker.recheck.len(), 1);
        assert!(f
            .worker
            .recheck
            .values()
            .all(|check| matches!(check, Recheck::At(_))));
        assert!(Arc::ptr_eq(
            &original,
            &f.indexes.snapshot_of(IndexId::MAIN).unwrap()
        ));
        f.now += Duration::from_millis(1);
        f.probe(disks, Request::Device);
        f.finish_release(disks);
    }
}

#[test]
fn release_run_rechecks_on_timeout_without_device_notification() {
    use std::cell::Cell;
    let f = Fixture::prepare("release-timer");
    let now = Cell::new(Instant::now());
    let round = Cell::new(0);
    let local = f.dir.path().join("local");
    fs::write(local.join("home.txt"), []).unwrap();
    let mut step = 0;
    let receive = |delay| {
        step += 1;
        match step {
            1 => Ok(Request::Configure {
                options: f.options.clone(),
                keep_late: false,
            }),
            2 => {
                wait_for("initial scan", || f.hits("usb/photo.jpg") == 1);
                Ok(Request::Device)
            }
            3 => {
                assert_eq!(delay, Duration::from_secs(3));
                now.set(now.get() + delay);
                Err(mpsc::RecvTimeoutError::Timeout)
            }
            4 => f.receive.recv_timeout(Duration::from_secs(120)),
            _ => Err(mpsc::RecvTimeoutError::Disconnected),
        }
    };
    let enumerate = |_: Option<&[PathBuf]>| {
        round.set(round.get() + 1);
        let disks = if matches!(round.get(), 1 | 4) {
            vec![LOCAL, DATA]
        } else {
            vec![LOCAL]
        };
        drives::classify_drives(
            Some(&local.join("Windows")),
            disks.iter().map(|disk| DriveFacts {
                root: f.dir.path().join(disk.folder),
                kind: DRIVE_FIXED,
                bus: Some(BusTypeNvme),
                in_removable_enclosure: false,
            }),
        )
    };
    run(
        &f.indexes,
        &Mutex::new(Some(f.options.clone())),
        receive,
        || now.get(),
        enumerate,
        |p| if p == local { Some(3) } else { Some(7) },
        f.worker_for_test(),
    );
    assert_eq!(round.get(), 4);
    f.expect_photo();
    assert_eq!(f.count(IndexId::MAIN), 1);
}

#[test]
fn late_switch_only_stops_and_purges_external() {
    let mut fixture = Fixture::prepare("late-switch");
    let portable = Disk {
        folder: "portable",
        ..EXTERNAL
    };
    let folder = fixture.dir.path().join("portable");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("travel.txt"), []).unwrap();
    fixture.boot(&[LOCAL]);
    let disks = [LOCAL, DATA, portable];
    fixture.probe(&disks, Request::Device);
    assert_eq!(fixture.indexes.ids().len(), 3);
    wait_for("both saved", || {
        fixture.file(7).exists() && fixture.late_file().exists()
    });
    assert_eq!(fixture.hits("portable/travel.txt"), 1);
    let slot = fixture.indexes.slot_named("late-00000007.bin");
    let original = slot.service().unwrap();
    for enabled in [false, true] {
        fixture.configure(|options| options.include_external = enabled);
        assert_eq!(fixture.indexes.ids(), [IndexId::MAIN, slot.id()]);
        assert!(fixture.late_file().exists());
        assert!(!fixture.file(7).exists());
        assert_eq!(fixture.hits("portable/travel.txt"), 0);
        fixture.probe(&disks, Request::Device);
        assert!(Arc::ptr_eq(&original, &slot.service().unwrap()));
        assert_eq!(fixture.hits("usb/photo.jpg"), 1);
        assert_eq!(fixture.count(slot.id()), 1);
    }
    wait_for("external again", || fixture.file(7).exists());
    assert_eq!(fixture.hits("portable/travel.txt"), 1);
    assert_eq!(fixture.count(IndexId::MAIN), 1);
}

#[test]
fn late_restart_reuses_main_with_or_without_the_drive() {
    let mut fixture = Fixture::prepare("late-restart");
    fixture.boot(&[LOCAL]);
    fixture.probe(&[LOCAL, DATA], Request::Device);
    fixture.expect_photo();
    fixture.probe(&[LOCAL], Request::Device);
    assert_eq!(fixture.hits("usb/photo.jpg"), 0);
    fixture.probe(&[LOCAL, DATA], Request::Device);
    fixture.expect_photo();
    fixture.restart(&[LOCAL, DATA]);
    fixture.expect_photo();
    fixture.restart(&[LOCAL]);
    assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
    assert_eq!(fixture.hits("usb/photo.jpg"), 0);
    assert!(fixture.late_file().exists());
}

#[test]
fn late_reenable_keeps_a_saved_zero_serial_drive_independent() {
    let mut fixture = Fixture::prepare("late-reenable");
    fixture.boot(&[LOCAL]);
    let disks = [
        LOCAL,
        Disk {
            serial: Some(0),
            ..DATA
        },
    ];
    fixture.probe(&disks, Request::Device);
    let saved = fixture.options.directory.join("late-00000000.bin");
    assert_eq!(fixture.indexes.ids().len(), 2);
    wait_for("zero serial saved", || saved.exists());
    assert_eq!(fixture.hits("usb/photo.jpg"), 1);
    fixture.configure(|options| options.enabled = false);
    assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
    assert_eq!(fixture.hits("usb/photo.jpg"), 0);
    assert!(saved.exists());
    fixture.configure(|options| options.include_external = false);
    fixture.boot(&disks);
    assert_eq!(fixture.indexes.ids().len(), 2);
    wait_for("zero serial back", || fixture.hits("usb/photo.jpg") == 1);
    assert_eq!(fixture.count(IndexId::MAIN), 1);
}

#[test]
fn late_scope_change_adopts_only_connected_drives() {
    let mut fixture = Fixture::prepare("late-adopt");
    fixture.boot(&[LOCAL]);
    fixture.probe(&[LOCAL, DATA], Request::Device);
    fixture.expect_photo();
    let absent = fixture.options.directory.join("late-00000008.bin");
    fs::write(&absent, []).unwrap();
    let skip = fixture.dir.path().join("local/skip");
    let old = fixture.indexes.slot_named("late-00000007.bin");
    fixture.configure(|options| options.main.excluded.push(skip));
    assert!(!old.is_enabled());
    fixture.probe(&[LOCAL, DATA], Request::Device);
    assert!(old.service().is_none());
    assert!(!fixture.late_file().exists());
    assert!(absent.exists());
    assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
    wait_for("new main", || {
        fixture.count(IndexId::MAIN) == 2 && fixture.indexes.snapshot_of(IndexId::MAIN).is_some()
    });
    assert_eq!(fixture.hits("usb/photo.jpg"), 1);
    assert_eq!(fixture.hits("local/home.txt"), 1);
}

#[test]
fn late_respects_selection_and_exclusions() {
    for case in ["other", "folder", "excluded"] {
        let mut fixture = Fixture::prepare("late-scope");
        let root = fixture.dir.path();
        let chosen = root.join("usb").join("chosen");
        fs::create_dir(&chosen).unwrap();
        fs::write(chosen.join("chosen.txt"), []).unwrap();
        let main = &mut Arc::get_mut(&mut fixture.options).unwrap().main;
        match case {
            "other" => main.roots = Some(vec![root.join("local")]),
            "folder" => main.roots = Some(vec![root.join("local"), chosen]),
            _ => main.excluded.push(root.join("usb")),
        }
        fixture.boot(&[LOCAL]);
        fixture.probe(&[LOCAL, DATA], Request::Device);
        if case == "folder" {
            assert_eq!(fixture.indexes.ids().len(), 2);
            let id = fixture.indexes.ids()[1];
            wait_for("selected folder", || {
                fixture.late_file().exists() && fixture.indexes.snapshot_of(id).is_some()
            });
            assert_eq!(fixture.hits("usb/chosen/chosen.txt"), 1);
        } else {
            assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
            assert_eq!(fixture.hits("usb/chosen/chosen.txt"), 0);
        }
        assert_eq!(fixture.hits("usb/photo.jpg"), 0);
        assert_eq!(fixture.hits("local/home.txt"), 1);
    }
}

#[test]
fn late_reclassification_replaces_the_previous_slot_in_both_directions() {
    let mut fixture = Fixture::prepare("late-reclassify");
    fixture.boot(&[LOCAL]);
    fixture.probe(&[LOCAL, DATA], Request::Device);
    fixture.expect_photo();
    fixture.probe(&[LOCAL, EXTERNAL], Request::Device);
    assert_eq!(fixture.indexes.ids().len(), 2);
    assert!(!fixture.indexes.slot_named("late-00000007.bin").is_enabled());
    wait_for("external saved", || fixture.file(7).exists());
    assert_eq!(fixture.hits("usb/photo.jpg"), 1);
    fixture.probe(&[LOCAL, DATA], Request::Device);
    fixture.expect_photo();
    fixture.configure(|options| options.include_external = false);
    fixture.probe(&[LOCAL, EXTERNAL], Request::Device);
    assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
    assert_eq!(fixture.hits("usb/photo.jpg"), 0);
    assert_eq!(fixture.count(IndexId::MAIN), 1);
}

#[test]
fn late_reconnect_can_search_saved_rows_while_read_is_blocked() {
    use oriel_fs::index::ProtectRead;
    thread_local! {
        static GUARD: std::cell::RefCell<Option<ProtectRead>> = const { std::cell::RefCell::new(None) };
    }
    let mut fixture = Fixture::prepare("late-blocked");
    Arc::get_mut(&mut fixture.options).unwrap().protect = |_| GUARD.with_borrow(Clone::clone);
    fixture.boot(&[LOCAL]);
    fixture.probe(&[LOCAL, DATA], Request::Device);
    fixture.expect_photo();
    let config = fixture
        .options
        .config(Kind::Late, &fixture.worker.connected[&(Kind::Late, 7)]);
    assert_eq!(config.updates, IndexUpdates::OnRequest);
    assert!(config.refresh_on_start);
    fixture.probe(&[LOCAL], Request::Device);
    assert_eq!(fixture.hits("usb/photo.jpg"), 0);
    fs::write(fixture.dir.path().join("usb/new.txt"), []).unwrap();
    let (started, waiting) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let paused = Mutex::new(paused);
    let limit = Duration::from_secs(120);
    GUARD.set(Some(Arc::new(move |_| {
        started.send(()).unwrap();
        lock(&paused).recv_timeout(limit).unwrap();
        Some(Box::new(()))
    })));
    fixture.probe(&[LOCAL, DATA], Request::Device);
    waiting.recv_timeout(limit).unwrap();
    fixture.expect_photo();
    assert_eq!(fixture.hits("usb/new.txt"), 0);
    resume.send(()).unwrap();
    wait_for("refreshed", || fixture.hits("usb/new.txt") == 1);
    assert_eq!(fixture.hits("usb/photo.jpg"), 1);
    assert_eq!(fixture.count(IndexId::MAIN), 1);
}

#[test]
fn same_drives_requires_the_same_local_scope_and_automatic_switch() {
    let options = |include_external, roots| Options {
        enabled: true,
        include_external,
        protect: |_| None,
        directory: "cache".into(),
        main: IndexConfig {
            roots,
            ..Default::default()
        },
    };
    let original = options(true, None);
    assert!(original.same_drives(&options(true, None)));
    assert!(!original.same_drives(&options(false, None)));
    assert!(!original.same_drives(&options(true, Some(vec![r"D:\docs".into()]))));
}

#[test]
fn unchanged_local_options_do_not_restart_external_slots() {
    let fixture = Fixture::new("only-share-changed");
    let (send, receive) = mpsc::channel();
    let controller = Controller {
        current: Arc::new(Mutex::new(Some(fixture.options.clone()))),
        indexes: fixture.indexes.clone(),
        send: Arc::new(send),
    };
    let ids = fixture.indexes.ids();
    controller.configure(Options {
        enabled: true,
        include_external: true,
        protect: fixture.options.protect,
        directory: fixture.options.directory.clone(),
        main: fixture.options.main.clone(),
    });
    assert_eq!(fixture.indexes.ids(), ids);
    assert!(receive.try_recv().is_err());
}

#[test]
fn automatic_switch_leaves_network_slots_running() {
    let fixture = Fixture::new("independent-network");
    let name = "net-1234567890abcdef.bin";
    let network = fixture.indexes.add(
        name,
        IndexConfig {
            roots: Some(vec![]),
            file: fixture.options.directory.join(name),
            ..Default::default()
        },
    );
    let mut options = Options {
        enabled: true,
        include_external: false,
        protect: |_| None,
        directory: fixture.options.directory.clone(),
        main: fixture.options.main.clone(),
    };
    for enabled in [false, true] {
        options.include_external = enabled;
        options.stop_previous(&fixture.indexes, true);
        assert_eq!(fixture.indexes.ids(), [IndexId::MAIN, network]);
    }
}

#[test]
fn switching_off_then_on_forgets_every_volume_and_rescans_only_usb() {
    let mut fixture = Fixture::new("off-on");
    let main = fixture.indexes.snapshot_of(IndexId::MAIN).unwrap();
    let usb = fixture.indexes.ids()[1];
    assert!(fixture.indexes.snapshot_of(usb).is_some());
    let unrelated = fixture.options.directory.join("other.bin");
    fs::write(&unrelated, []).unwrap();
    fs::write(fixture.file(2), []).unwrap();
    fixture.switch(false);
    assert!(fixture.indexes.snapshot_of(usb).is_none());
    assert!(!fixture.file(1).exists() && !fixture.file(2).exists());
    assert!(unrelated.exists());
    fixture.switch(true);
    wait_for("a new index file", || fixture.file(1).exists());
    assert_eq!(fixture.count(usb), 2);
    assert_eq!(fixture.count(IndexId::MAIN), 1);
    assert!(Arc::ptr_eq(
        &main,
        &fixture.indexes.snapshot_of(IndexId::MAIN).unwrap()
    ));
}

#[test]
fn locked_removed_and_replaced_drives_leave_the_main_service_running() {
    let mut fixture = Fixture::new("exchange");
    let usb = fixture.indexes.ids()[1];
    let before = fixture
        .indexes
        .slot_named(&Kind::External.name(1))
        .service()
        .unwrap();
    fixture.update();
    let resumed = fixture
        .indexes
        .slot_named(&Kind::External.name(1))
        .service()
        .unwrap();
    assert!(Arc::ptr_eq(&before, &resumed));
    let disk = fixture.drives.pop().unwrap();
    fixture.update();
    assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
    assert!(fixture.file(1).exists());
    fixture.drives.push(disk);
    fixture.update();
    wait_for("reconnect refresh", || fixture.count(usb) == 2);
    fixture.serial = 2;
    fixture.update();
    wait_for("replacement file", || fixture.file(2).exists());
    assert!(!fixture.indexes.ids().contains(&usb));
    assert_eq!(fixture.count(IndexId::MAIN), 1);
}

#[test]
fn windows_on_usb_stays_searchable_in_main_with_automatic_indexing_off() {
    for (name, kind, bus, in_removable_enclosure) in [
        ("windows-fixed", DRIVE_FIXED, Some(BusTypeUsb), false),
        ("windows-removable", DRIVE_REMOVABLE, None, false),
        ("windows-thunderbolt", DRIVE_FIXED, Some(BusTypeNvme), true),
    ] {
        let mut fixture = Fixture::prepare(name);
        let root = fixture.dir.path().join("usb");
        let disk = DriveFacts {
            root: root.clone(),
            kind,
            bus,
            in_removable_enclosure,
        };
        fixture.drives = drives::classify_drives(Some(&root.join("Windows")), [disk]).unwrap();
        assert_eq!(fixture.drives, [Drive::Internal(root.clone())]);
        fs::create_dir(&fixture.options.directory).unwrap();
        fixture.switch(false);
        wait_for("main index saved", || fixture.options.main.file.exists());
        let saved = fs::read(&fixture.options.main.file).unwrap();
        let main = fixture.indexes.snapshot_of(IndexId::MAIN).unwrap();
        fixture.switch(true);
        assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
        assert_eq!(fs::read_dir(&fixture.options.directory).unwrap().count(), 0);

        fixture.switch(false);
        let current = fixture.indexes.snapshot_of(IndexId::MAIN).unwrap();
        assert!(Arc::ptr_eq(&main, &current));
        assert!(current
            .query_subtree(&root, true, 10)
            .iter()
            .any(|row| row.name.as_str() == "photo.jpg"));
        assert_eq!(fs::read(&fixture.options.main.file).unwrap(), saved);
        assert_eq!(fs::read_dir(&fixture.options.directory).unwrap().count(), 0);
    }
}

#[test]
fn failed_enumeration_preserves_both_services_until_a_successful_retry() {
    let mut fixture = Fixture::new("enumeration-failed");
    let main = fixture.indexes.snapshot_of(IndexId::MAIN).unwrap();
    let usb = fixture.indexes.ids()[1];
    let other = fixture.indexes.snapshot_of(usb).unwrap();
    fixture.worker.main = None;
    let unknown = drives::classify_drives(
        None,
        [DriveFacts {
            root: fixture.dir.path().join("usb"),
            kind: DRIVE_REMOVABLE,
            bus: None,
            in_removable_enclosure: false,
        }],
    );
    fixture.discover(unknown);
    assert!(fixture.worker.main.is_none());
    assert!(Arc::ptr_eq(
        &main,
        &fixture.indexes.snapshot_of(IndexId::MAIN).unwrap()
    ));
    assert!(Arc::ptr_eq(
        &other,
        &fixture.indexes.snapshot_of(usb).unwrap()
    ));
    assert!(fixture.options.main.file.exists() && fixture.file(1).exists());
    fixture.discover(Some(Vec::new()));
    assert!(fixture.worker.main.is_some());
    assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
}

#[test]
fn thunderbolt_hotplug_updates_search_without_restarting_main() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let fixture = Fixture::prepare("thunderbolt-hotplug");
    let indexes = &fixture.indexes;
    let local = fixture.dir.path().join("local");
    let enclosure = fixture.dir.path().join("usb");
    let attached = Arc::new(AtomicBool::new(false));
    let connected = attached.clone();
    let external = enclosure.clone();
    let (notify, probes) = mpsc::channel();
    let controller = Controller::start(
        indexes.clone(),
        move |_| {
            let mut disks = vec![DriveFacts {
                root: local.clone(),
                kind: DRIVE_FIXED,
                bus: Some(BusTypeNvme),
                in_removable_enclosure: false,
            }];
            if connected.load(Ordering::SeqCst) {
                disks.push(DriveFacts {
                    root: external.clone(),
                    kind: DRIVE_FIXED,
                    bus: Some(BusTypeNvme),
                    in_removable_enclosure: true,
                });
            }
            notify.send(()).unwrap();
            drives::classify_drives(Some(&local.join("Windows")), disks)
        },
        |_| Some(1),
    );
    let configure = |include_external| {
        controller.configure(Options {
            enabled: true,
            include_external,
            protect: |_| None,
            directory: fixture.options.directory.clone(),
            main: fixture.options.main.clone(),
        });
    };
    let device = |present| {
        attached.store(present, Ordering::SeqCst);
        controller.send.send(Request::Device).unwrap();
    };
    let searchable = || {
        indexes.ids().into_iter().any(|id| {
            indexes.snapshot_of(id).is_some_and(|snapshot| {
                snapshot
                    .query_subtree(&enclosure, true, 10)
                    .iter()
                    .any(|row| row.name.as_str() == "photo.jpg")
            })
        })
    };
    configure(true);
    wait_for("initial main index", || {
        fixture.options.main.file.exists() && indexes.snapshot_of(IndexId::MAIN).is_some()
    });
    let main = indexes.snapshot_of(IndexId::MAIN).unwrap();
    assert!(!searchable());
    device(true);
    wait_for("connected enclosure", || {
        searchable() && fixture.file(1).exists()
    });
    device(false);
    wait_for("removed enclosure", || {
        indexes.ids() == [IndexId::MAIN] && !searchable()
    });
    device(true);
    wait_for("reconnected enclosure", searchable);
    configure(false);
    wait_for("external cache removed", || {
        !searchable() && !fixture.file(1).exists()
    });
    device(true);
    // Disconnect after the last request. The worker drains its queue before dropping notify.
    drop(controller);
    let limit = Duration::from_secs(120);
    for _ in 0..6 {
        probes.recv_timeout(limit).unwrap();
    }
    assert_eq!(
        probes.recv_timeout(limit),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    assert!(!searchable() && !fixture.file(1).exists());
    assert_eq!(indexes.ids(), [IndexId::MAIN]);
    assert_eq!(fixture.count(IndexId::MAIN), 1);
    assert!(Arc::ptr_eq(
        &main,
        &indexes.snapshot_of(IndexId::MAIN).unwrap()
    ));
}

#[test]
fn main_is_searchable_while_an_external_serial_is_pending() {
    let dir = TestDir::new("imp019-indexes", "slow-serial");
    let local = dir.path().join("local");
    fs::create_dir(&local).unwrap();
    fs::write(local.join("needle.txt"), []).unwrap();
    let drives = vec![
        Drive::Internal(local.clone()),
        Drive::External(dir.path().join("usb")),
    ];
    let indexes = Indexes::new(Box::new(|_| {}));
    let (started, waiting) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let limit = Duration::from_secs(120);
    let controller = Controller::start(
        indexes.clone(),
        move |_| Some(drives.clone()),
        move |root| {
            if root.ends_with("local") {
                return Some(3);
            }
            started.send(()).unwrap();
            paused.recv_timeout(limit).ok()?;
            None
        },
    );
    controller.configure(Options {
        enabled: true,
        include_external: true,
        directory: dir.path().join("cache"),
        protect: |_| None,
        main: IndexConfig {
            file: dir.path().join("main.bin"),
            ..Default::default()
        },
    });
    waiting.recv_timeout(limit).unwrap();
    #[cfg(not(feature = "release"))]
    assert!(indexes.main().generation() > 0);
    wait_for("local search", || {
        indexes.snapshot_of(IndexId::MAIN).is_some_and(|snapshot| {
            snapshot
                .query_subtree(&local, true, 10)
                .iter()
                .any(|row| row.name.as_str() == "needle.txt")
        })
    });
    assert_eq!(indexes.ids(), [IndexId::MAIN]);
    resume.send(()).unwrap();
    indexes.stop();
}

#[test]
fn switching_off_during_a_serial_read_cannot_restore_a_drive() {
    let mut fixture = Fixture::new("switch-during-serial");
    let latest = Mutex::new(Some(fixture.options.clone()));
    fixture.worker.check_drives(
        &fixture.indexes,
        &latest,
        &fixture.options,
        Probe {
            request: &Request::Device,
            now: fixture.now,
        },
        |_| Some(fixture.drives.clone()),
        |_| {
            *lock(&latest) = None;
            fixture.indexes.remove_drives(false);
            Some(2)
        },
    );
    assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
}

#[test]
fn rapid_off_on_while_a_probe_sleeps_deletes_before_reopening() {
    let dir = TestDir::new("imp019-indexes", "slow-probe");
    let directory = dir.path().join("cache");
    fs::create_dir(&directory).unwrap();
    let saved = directory.join(Kind::External.name(1));
    fs::write(&saved, []).unwrap();
    let options = |include_external| Options {
        enabled: true,
        include_external,
        directory: directory.clone(),
        protect: |_| None,
        main: IndexConfig {
            file: dir.path().join("main.bin"),
            ..Default::default()
        },
    };
    let indexes = Indexes::new(Box::new(|_| {}));
    let (started, waiting) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let limit = Duration::from_secs(120);
    let controller = Controller::start(
        indexes.clone(),
        move |_| {
            started.send(saved.exists()).unwrap();
            paused.recv_timeout(limit).unwrap();
            Some(Vec::new())
        },
        |_| panic!(),
    );
    controller.configure(options(true));
    assert!(waiting.recv_timeout(limit).unwrap());
    controller.configure(options(false));
    controller.configure(options(true));
    resume.send(()).unwrap();
    assert!(!waiting.recv_timeout(limit).unwrap());
    #[cfg(not(feature = "release"))]
    assert_eq!(indexes.main().generation(), 0);
    resume.send(()).unwrap();
    wait_for("configured again", || dir.path().join("main.bin").exists());
    indexes.stop();
}

#[test]
fn the_volume_configuration_follows_the_selected_folders_and_idle_policy() {
    let options = Options {
        enabled: true,
        include_external: true,
        protect: |_| None,
        directory: "cache".into(),
        main: IndexConfig {
            excluded: vec!["skip".into()],
            ..Default::default()
        },
    };
    let drive = Volume {
        serial: 42,
        root: "usb".into(),
        folders: vec!["photos".into()],
    };
    let config = options.config(Kind::External, &drive);
    assert_eq!(config.updates, IndexUpdates::OnRequest);
    assert!(config.refresh_on_start);
    assert!(Arc::ptr_eq(&config.idle_check, &options.main.idle_check));
    assert_eq!(config.excluded, options.main.excluded);
    assert_eq!(config.roots.as_ref(), Some(&drive.folders));
    assert_eq!(config.file, options.directory.join("0000002a.bin"));
}

#[test]
fn disabling_during_a_scan_cannot_recreate_a_deleted_file() {
    let mut fixture = Fixture::new("cancel");
    let mut config = fixture.options.config(
        Kind::External,
        &fixture.worker.connected[&(Kind::External, 1)],
    );
    let (started, waiting) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let paused = Mutex::new(paused);
    let limit = Duration::from_secs(120);
    config.protect_read = Some(Arc::new(move |_| {
        started.send(()).unwrap();
        lock(&paused).recv_timeout(limit).unwrap();
        Some(Box::new(()))
    }));
    let name = Kind::External.name(1);
    fixture.indexes.add(&name, config);
    waiting.recv_timeout(limit).unwrap();
    let slot = fixture.indexes.slot_named(&name);
    wait_for("installed service", || slot.service().is_some());
    let service = slot.service().unwrap();
    assert!(service.state().scanning);
    let old = Arc::downgrade(&service);
    drop(service);
    fixture.switch(false);
    assert!(old.upgrade().is_none());
    resume.send(()).unwrap();
    assert!(matches!(
        waiting.recv_timeout(limit),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    assert!(!fixture.file(1).exists());
    assert!(!fixture.file(1).with_extension("tmp").exists());
    assert!(!fixture.file(1).with_extension("dirty").exists());
}

#[test]
fn manual_roots_and_disabling_persistence_preserve_files() {
    let mut fixture = Fixture::new("manual");
    let mut options = Options {
        enabled: false,
        include_external: true,
        protect: |_| None,
        directory: fixture.options.directory.clone(),
        main: fixture.options.main.clone(),
    };
    options.stop_previous(&fixture.indexes, false);
    fixture
        .worker
        .reconfigure(&fixture.indexes, &options, false);
    assert_eq!(fixture.indexes.ids(), [IndexId::MAIN]);
    assert!(fixture.file(1).exists());
    options.enabled = true;
    let mut settings = oriel_core::settings::Settings::default();
    // A spare drive letter may be an offline share. Use the drive of the fixture.
    let usb = fixture.dir.path().join("usb");
    settings.set_json("IndexRootsJson", oriel_core::json::json!([usb]));
    settings.set_json("IndexExternalDrivesEnabled", false.into());
    options.include_external = crate::window::index::include_external(&settings);
    assert!(options.include_external);
    options.main.roots = settings.index_roots();
    fixture
        .worker
        .reconfigure(&fixture.indexes, &options, false);
    assert!(fixture.file(1).exists());
    assert_eq!(options.scope(&fixture.drives).external.len(), 1);
}

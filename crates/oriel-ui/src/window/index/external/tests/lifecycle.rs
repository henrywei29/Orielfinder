use super::*;
use crate::window::index::{Change, IndexId, Notice};
use oriel_core::test_root::TestDir;
use oriel_fs::index::{drives::DriveFacts, IndexEvent};
use std::fs;
use windows::Win32::{
    Storage::FileSystem::{BusTypeNvme, BusTypeUsb},
    System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
};

struct Fixture {
    dir: TestDir,
    indexes: Arc<Indexes>,
    scans: Arc<Mutex<Vec<IndexId>>>,
    worker: Worker,
    options: Arc<Options>,
    drives: Vec<Drive>,
    serial: u32,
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
        let indexes = Indexes::new(Box::new(move |change| {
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
            worker: Worker::default(),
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
            &Request::Search,
            |_| found,
            |_| Some(self.serial),
        );
    }

    fn file(&self, serial: u32) -> PathBuf {
        self.options.directory.join(cache::name(serial))
    }

    fn switch(&mut self, include_external: bool) {
        self.options = Arc::new(Options {
            include_external,
            enabled: true,
            protect: self.options.protect,
            directory: self.options.directory.clone(),
            main: self.options.main.clone(),
        });
        self.options.stop_previous(&self.indexes);
        assert_eq!(self.indexes.ids(), [IndexId::MAIN]);
        self.worker.reconfigure(&self.indexes, &self.options);
        self.update();
    }

    fn count(&self, id: IndexId) -> usize {
        lock(&self.scans).iter().filter(|&&of| of == id).count()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.indexes.stop();
    }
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
        send,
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
        options.stop_previous(&fixture.indexes);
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
        .slot_named(&cache::name(1))
        .service()
        .unwrap();
    fixture.update();
    let resumed = fixture
        .indexes
        .slot_named(&cache::name(1))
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
    for _ in 0..4 {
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
        move |_| {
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
        &Request::Device,
        |_| Some(fixture.drives.clone()),
        |_| {
            *lock(&latest) = None;
            fixture.indexes.remove_drives();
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
    let saved = directory.join(cache::name(1));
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
    let config = options.config(&drive);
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
    let mut config = fixture.options.config(&fixture.worker.connected[&1]);
    let (started, waiting) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let paused = Mutex::new(paused);
    let limit = Duration::from_secs(120);
    config.protect_read = Some(Arc::new(move |_| {
        started.send(()).unwrap();
        lock(&paused).recv_timeout(limit).unwrap();
        Some(Box::new(()))
    }));
    let name = cache::name(1);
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
    options.stop_previous(&fixture.indexes);
    fixture.worker.reconfigure(&fixture.indexes, &options);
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
    fixture.worker.reconfigure(&fixture.indexes, &options);
    assert!(fixture.file(1).exists());
    assert_eq!(options.scope(&fixture.drives).external.len(), 1);
}

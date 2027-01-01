use super::*;
mod review;
use oriel_core::test_root::TestDir;
use std::{fs, time::Duration};

type CopyHook = Box<dyn Fn(&Control) + Send>;

#[derive(Default)]
pub(super) struct Faults {
    pub cross: bool,
    pub stop_copy: bool,
    cut_at: std::cell::Cell<usize>,
    strip: bool,
    pub change_source: bool,
    pub during_copy: Option<CopyHook>,
    pub copy_error: Option<u32>,
    pub create_error: Option<u32>,
    pub read_error: Option<i32>,
}

impl Faults {
    pub fn cut(&self) {
        let left = self.cut_at.get();
        if left == 1 {
            std::panic::panic_any("power cut");
        }
        self.cut_at.set(left.saturating_sub(1));
    }

    pub fn after_copy(&self, temp: &Path) {
        if self.strip {
            let mut stream = temp.as_os_str().to_owned();
            stream.push(":Zone.Identifier");
            fs::remove_file(stream).unwrap();
        }
    }
}

struct Drives(volume::Roots, u64);
impl volume::Volumes for Drives {
    fn serial(&self, root: &Path) -> Option<u32> {
        self.0.get(root).copied().flatten()
    }
    fn roots(&self) -> volume::Roots {
        self.0.clone()
    }
    fn available(&self, _: &Path) -> Result<u64, Issue> {
        Ok(self.1)
    }
}

impl Fixture {
    fn drives(&self) -> Drives {
        Drives([(self._dir.path().to_owned(), Some(1))].into(), u64::MAX)
    }

    fn engine(&self, cross: bool) -> Engine {
        let monitor =
            Monitor::start(self.root.clone(), self.paths.clone(), Rules::default()).unwrap();
        let mut engine = Engine::new(
            self.paths.clone(),
            monitor,
            self.bin.clone(),
            Arc::new(Shared::new(|| {})),
            Box::new(self.drives()),
            7,
        )
        .unwrap();
        engine.test.cross = cross;
        engine.refresh(&Rules::default()).unwrap();
        engine
    }
}

impl Engine {
    fn drain(&mut self) {
        for _ in 0..30 {
            if !self.step().unwrap() {
                return;
            }
        }
        panic!("task did not settle");
    }

    fn undo(&mut self) {
        self.apply(self.book.tasks[0].original.id, None, Action::Undo)
            .unwrap();
        self.drain();
    }
}

mod bin;
use bin::Bin;

struct Fixture {
    _dir: TestDir,
    paths: AppPaths,
    root: PathBuf,
    first: PathBuf,
    other: PathBuf,
    bin: Arc<Bin>,
}

impl Fixture {
    fn new() -> Self {
        let dir = TestDir::new("downloads", "tasks");
        let root = dir.path().join("in");
        fs::create_dir(&root).unwrap();
        Self {
            paths: AppPaths::from_local_app_data(dir.path()),
            first: dir.path().join("one"),
            other: dir.path().join("two"),
            _dir: dir,
            root,
            bin: Arc::default(),
        }
    }

    fn file(&self) -> PathBuf {
        self.root.join("sample.bin")
    }

    fn download(&self, folders: Vec<PathBuf>) -> Download {
        fs::write(self.file(), b"complete").unwrap();
        let mut ads = self.file().into_os_string();
        ads.push(":Zone.Identifier");
        fs::write(
            ads,
            ["[ZoneTransfer]\nZoneId=3\nHostUrl=https:", "//portal.test/"].concat(),
        )
        .unwrap();
        let mut rules = Rules::default();
        rules
            .add(crate::Rule::new("portal.test", folders, true).unwrap())
            .unwrap();
        crate::preview(&self.root, &rules).unwrap().pop().unwrap()
    }
}

#[test]
fn attachment_service_and_synthetic_marks_route_live_and_existing_downloads() {
    use windows::{
        core::HSTRING,
        Win32::{
            System::Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                COINIT_APARTMENTTHREADED,
            },
            UI::Shell::{AttachmentServices, IAttachmentExecute},
        },
    };

    fn save(path: &Path) -> windows::core::Result<()> {
        // SAFETY: the fixture is local to this STA. Save only stamps a text
        // file. The COM interface is dropped before balancing initialization.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let result = (|| {
                let service: IAttachmentExecute =
                    CoCreateInstance(&AttachmentServices, None, CLSCTX_INPROC_SERVER)?;
                service.SetLocalPath(&HSTRING::from(path.as_os_str()))?;
                service.SetSource(&HSTRING::from(["https:", "//cdn.test/item.txt"].concat()))?;
                service.SetReferrer(&HSTRING::from(["https:", "//portal.test/"].concat()))?;
                service.Save()
            })();
            CoUninitialize();
            result
        }
    }

    for real in [true, false] {
        check_attachment_routes(real.then_some(save));
    }
}

fn check_attachment_routes(save: Option<fn(&Path) -> windows::core::Result<()>>) {
    for live in [true, false] {
        let f = Fixture::new();
        let mut engine = f.engine(false);
        let mut rules = Rules::default();
        let folders = vec![f.root.clone(), f.other.clone()];
        rules
            .add(crate::Rule::new("portal.test", folders, true).unwrap())
            .unwrap();
        if live {
            engine.monitor.set_rules(rules.clone()).unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            while !engine.monitor.status().unwrap().ready {
                assert!(Instant::now() < until);
                thread::sleep(Duration::from_millis(10));
            }
        }
        let path = f.root.join("item.txt");
        fs::write(&path, b"test").unwrap();
        if let Some(save) = save {
            save(&path).unwrap();
        } else {
            let mut stream = path.clone().into_os_string();
            stream.push(":Zone.Identifier");
            fs::write(
                stream,
                [
                    "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https:",
                    "//portal.test/\0",
                ]
                .concat(),
            )
            .unwrap();
        }
        assert_eq!(
            crate::read_source(&path).unwrap().site(),
            Some("portal.test")
        );
        let item = if live {
            engine
                .monitor
                .downloads
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
        } else {
            crate::preview(&f.root, &rules).unwrap().pop().unwrap()
        };
        engine.accept(item).unwrap();
        engine.drain();
        let copy = f.other.join("item.txt");
        assert!(crate::source::same_zone(&path, &copy));
        for folder in [&f.root, &f.other] {
            assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
            assert_eq!(fs::read(folder.join("item.txt")).unwrap(), b"test");
        }
    }
}

#[test]
fn built_in_copy_is_durable_idempotent_and_keeps_the_chosen_folder() {
    let f = Fixture::new();
    let mut rules = Rules::default();
    let item = f.download(vec![f.first.clone(), f.other.clone()]);
    rules.add(item.rule.clone()).unwrap();
    let service = Service::start_on(
        f.root.clone(),
        f.paths.clone(),
        rules,
        7,
        f.bin.clone(),
        Arc::new(Shared::new(|| {})),
        Box::new(f.drives()),
    )
    .unwrap();
    let copier = service.copier();
    for _ in 0..2 {
        copier
            .submit(&item.path, item.id, item.size, true, &item.rule)
            .unwrap();
        assert_eq!(Book::load(&f.paths).unwrap().tasks.len(), 1);
    }
    let until = Instant::now() + Duration::from_secs(5);
    while !service.snapshot().0[0].finished {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(20));
    }
    service.shutdown().unwrap();
    for folder in [&f.root, &f.first, &f.other] {
        assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
        assert_eq!(fs::read(folder.join("sample.bin")).unwrap(), b"complete");
    }
}

#[test]
fn claimed_external_file_is_ignored_by_watcher_until_explicit_copier_submit() {
    let f = Fixture::new();
    let mut rules = Rules::default();
    let rule =
        crate::Rule::new("portal.test", vec![f.root.clone(), f.other.clone()], true).unwrap();
    rules.add(rule.clone()).unwrap();
    let service = Service::start_on(
        f.root.clone(),
        f.paths.clone(),
        rules,
        7,
        f.bin.clone(),
        Arc::new(Shared::new(|| {})),
        Box::new(f.drives()),
    )
    .unwrap();
    let copier = service.copier();

    let path = f.root.join("external.bin");
    copier.register_path(&f.root.join("EXTERNAL.BIN"));
    fs::write(&path, b"external-bytes").unwrap();
    let id = crate::file_id(&fs::File::open(&path).unwrap()).unwrap();

    // Even if the external downloader wrote its own Zone.Identifier without OrielDownload=1,
    // the path reservation stops the watcher before the queue has a FileId to claim.
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    fs::write(
        &stream,
        [
            "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https:",
            "//portal.test/\r\n",
        ]
        .concat(),
    )
    .unwrap();
    thread::sleep(Duration::from_millis(750));
    assert!(service.snapshot().0.is_empty());
    assert!(!f.other.join("external.bin").exists());

    // Once confirmed, `copier.submit` copies it to secondary destinations exactly once.
    copier.claim(id).unwrap();
    copier.unregister_path(&path);
    copier.submit(&path, id, 14, true, &rule).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while !service.snapshot().0.first().is_some_and(|s| s.finished) {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(20));
    }
    service.shutdown().unwrap();
    assert_eq!(
        fs::read(f.other.join("external.bin")).unwrap(),
        b"external-bytes"
    );
    assert_eq!(fs::read_dir(&f.other).unwrap().count(), 1);
}

#[test]
fn organizer_reconsiders_a_reserved_file_when_released_without_a_claim() {
    let fixture = Fixture::new();
    let (tx, rx) = mpsc::channel();
    let mut engine = fixture.engine(false);
    let copier = Copier {
        tx,
        shared: engine.shared.clone(),
    };
    let item = fixture.download(vec![fixture.root.clone(), fixture.other.clone()]);
    let path = item.path.clone();
    copier.register_path(&path.with_file_name("SAMPLE.BIN"));
    copier.register_path(&path);
    engine.accept(item).unwrap();
    assert!(engine.book.tasks.is_empty());
    copier.unregister_path(&path);
    assert!(rx.try_recv().is_err());
    copier.unregister_path(&path);
    engine
        .command(rx.try_recv().unwrap(), &mut Rules::default())
        .unwrap();
    assert_eq!(engine.book.tasks.len(), 1);
}

#[test]
fn browser_direct_subfolder_copies_once_and_undo_blocks_late_reports() {
    use crate::browser::{now_ms, Report};
    let f = Fixture::new();
    let mut engine = f.engine(false);
    let first = f.root.join("direct");
    fs::create_dir(&first).unwrap();
    let mut rules = Rules::default();
    let rule = crate::Rule::new("portal.test", vec![first.clone(), f.other.clone()], true).unwrap();
    rules.add(rule.clone()).unwrap();
    engine.monitor.set_rules(rules).unwrap();
    let path = first.join("item.bin");
    fs::write(&path, b"one").unwrap();
    let mut ads = path.clone().into_os_string();
    ads.push(":Zone.Identifier");
    fs::write(ads, "[ZoneTransfer]\nZoneId=3\n").unwrap();
    let now = now_ms();
    let value = serde_json::json!({"browser":"chrome","host":"portal.test","path":path,"size":3,"start":now-3000,"end":now});
    let report = Report::parse(&value).unwrap();
    report.submit(&f.paths, &f.root, &rule).unwrap();
    engine.monitor.inbox().unwrap();
    let item = engine
        .monitor
        .downloads
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    engine.accept(item).unwrap();
    assert_eq!(engine.book.tasks[0].places[0].phase, Phase::Done);
    engine.drain();
    assert!(path.exists());
    assert_eq!(fs::read(f.other.join("item.bin")).unwrap(), b"one");
    engine.undo();
    assert!(path.exists());
    assert!(!f.other.join("item.bin").exists());
    report.submit(&f.paths, &f.root, &rule).unwrap();
    engine.monitor.inbox().unwrap();
    engine.monitor.status().unwrap();
    assert!(engine.monitor.downloads.try_recv().is_err());
    assert_eq!(engine.book.tasks.len(), 1);
}

#[test]
fn redirected_download_reaches_desktop_once_and_keeps_original() {
    let f = Fixture::new();
    let desktop = f.first.join("OneDrive").join("Desktop");
    fs::create_dir_all(&desktop).unwrap();
    let mut rules = Rules::default();
    rules
        .add(crate::Rule::new("portal.test", vec![desktop.clone(), f.root.clone()], true).unwrap())
        .unwrap();
    fs::write(f.file(), b"complete").unwrap();
    let mut stream = f.file().into_os_string();
    stream.push(":Zone.Identifier");
    fs::write(
        stream,
        [
            "[ZoneTransfer]\nZoneId=3\nReferrerUrl=https:",
            "//portal.test/\nHostUrl=https:",
            "//release-assets.cdn.test/",
        ]
        .concat(),
    )
    .unwrap();
    let mut items = crate::preview(&f.root, &rules).unwrap();
    assert_eq!(items.len(), 1);
    let item = items.pop().unwrap();
    assert_eq!(item.site, "portal.test");
    let id = item.id;
    let mut engine = f.engine(false);
    engine.accept(item.clone()).unwrap();
    engine.accept(item).unwrap();
    engine.drain();
    assert_eq!(engine.book.tasks.len(), 1);
    assert_eq!(
        crate::file_id(&fs::File::open(f.file()).unwrap()).unwrap(),
        id
    );
    for folder in [&desktop, &f.root] {
        assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
        assert_eq!(fs::read(folder.join("sample.bin")).unwrap(), b"complete");
    }
}

#[test]
fn downloads_in_second_place_never_overwrites_either_file() {
    let f = Fixture::new();
    let item = f.download(vec![f.first.clone(), f.root.clone()]);
    fs::create_dir(&f.first).unwrap();
    let existing = f.first.join("sample.bin");
    fs::write(&existing, b"keep").unwrap();
    let mut engine = f.engine(false);
    engine.accept(item).unwrap();
    engine.drain();
    assert_eq!(fs::read(&existing).unwrap(), b"keep");
    assert_eq!(fs::read(f.file()).unwrap(), b"complete");
    assert_eq!(fs::read_dir(&f.root).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&f.first).unwrap().count(), 2);
    assert!(fs::read_dir(&f.first)
        .unwrap()
        .any(|e| fs::read(e.unwrap().path()).unwrap() == b"complete"));
}

#[test]
fn original_in_either_position_never_moves_or_duplicates() {
    for reverse in [true, false] {
        let f = Fixture::new();
        let mut folders = vec![f.root.clone(), f.first.clone()];
        if reverse {
            folders.reverse();
        }
        let item = f.download(folders);
        let mut engine = f.engine(false);
        engine.accept(item.clone()).unwrap();
        engine.accept(item).unwrap();
        engine.drain();
        assert_eq!(engine.book.tasks.len(), 1);
        assert_eq!(fs::read(f.file()).unwrap(), b"complete");
        assert_eq!(fs::read_dir(&f.root).unwrap().count(), 1);
        assert_eq!(fs::read(f.first.join("sample.bin")).unwrap(), b"complete");
        engine.undo();
        assert!(f.file().is_file());
        assert!(f.first.join("sample.recycled").is_file());
    }
}

#[test]
fn same_and_cross_volume_preserve_conflicts_and_restore_on_restart() {
    for cross in [false, true] {
        let f = Fixture::new();
        fs::create_dir(&f.first).unwrap();
        fs::write(f.first.join("sample.bin"), b"old").unwrap();
        let mut engine = f.engine(cross);
        let item = f.download(vec![f.first.clone(), f.other.clone()]);
        let id = item.id;
        engine.accept(item).unwrap();
        engine.drain();
        assert!(!f.file().exists(), "{:?}", engine.book.tasks);
        let main = f.first.join("sample (1).bin");
        assert_eq!(fs::read(f.first.join("sample.bin")).unwrap(), b"old");
        assert_eq!(files::OpenFile::open(&main).unwrap().id == id, !cross);
        assert!(crate::read_source(&main).unwrap().marked);
        assert_eq!(fs::read(f.other.join("sample.bin")).unwrap(), b"complete");
        drop(engine);
        fs::write(f.file(), b"later").unwrap();
        let mut engine = f.engine(cross);
        engine.undo();
        assert_eq!(fs::read(f.file()).unwrap(), b"later");
        assert_eq!(
            fs::read(f.root.join("sample (1).bin")).unwrap(),
            b"complete"
        );
        assert!(!main.exists());
        assert!(f.other.join("sample.recycled").exists());
        assert!(
            !String::from_utf8(fs::read(f.paths.download_tasks()).unwrap())
                .unwrap()
                .contains("portal.test")
        );
    }
}

#[test]
fn restart_at_every_write_and_file_boundary() {
    for cross in [false, true] {
        for undo in [false, true] {
            for cut in 1..60 {
                let f = Fixture::new();
                let mut engine = f.engine(cross);
                let item = f.download(vec![f.first.clone(), f.other.clone()]);
                if undo {
                    engine.accept(item.clone()).unwrap();
                    engine.drain();
                }
                engine.test.cut_at.set(cut);
                let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if undo {
                        engine.undo();
                    } else {
                        engine.accept(item.clone()).unwrap();
                        engine.drain();
                    }
                }));
                drop(engine);
                if interrupted.is_ok() {
                    break;
                }
                assert_eq!(
                    interrupted.unwrap_err().downcast_ref::<&str>(),
                    Some(&"power cut")
                );
                let mut restarted = f.engine(cross);
                restarted.accept(item).unwrap();
                restarted.drain();
                let observed: Vec<_> = [&f.root, &f.first, &f.other]
                    .into_iter()
                    .map(|dir| {
                        fs::read_dir(dir)
                            .unwrap()
                            .filter_map(|entry| {
                                let path = entry.unwrap().path();
                                assert!(!journal::is_temp(&path));
                                assert_eq!(fs::read(&path).unwrap(), b"complete");
                                (path.extension().unwrap() == "bin").then_some(())
                            })
                            .count()
                    })
                    .collect();
                let expected = if undo { [1, 0, 0] } else { [0, 1, 1] };
                assert_eq!(observed, expected, "cross {cross}, undo {undo}, cut {cut}");
                assert!(restarted.book.tasks[0].ended.is_some());
                assert!(cut < 59);
            }
        }
    }
}

#[test]
fn interrupted_copy_only_cleans_the_recorded_identity() {
    for replace in [false, true] {
        let f = Fixture::new();
        let mut engine = f.engine(true);
        engine.accept(f.download(vec![f.first.clone()])).unwrap();
        engine.test.stop_copy = true;
        let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.drain()));
        assert!(interrupted.is_err());
        drop(engine);
        let book = Book::load(&f.paths).unwrap();
        let pending = book.tasks[0].places[0].temp.as_ref().unwrap();
        if replace {
            fs::rename(pending, f.first.join("aside")).unwrap();
            fs::write(pending, b"foreign").unwrap();
        }
        let mut restarted = f.engine(true);
        restarted.drain();
        if replace {
            assert_eq!(fs::read(pending).unwrap(), b"foreign");
            assert_eq!(
                restarted.book.tasks[0].places[0].issue,
                Some(Issue::Cleanup)
            );
            assert!(f.file().exists());
        } else {
            assert!(!pending.exists());
            assert_eq!(fs::read(f.first.join("sample.bin")).unwrap(), b"complete");
        }
    }
}

#[test]
fn unmarked_or_different_bytes_never_remove_the_download() {
    for strip in [true, false] {
        let f = Fixture::new();
        let mut engine = f.engine(true);
        engine.test.strip = strip;
        engine
            .accept(f.download(vec![f.first.clone(), f.other.clone()]))
            .unwrap();
        assert!(engine.step().unwrap());
        if !strip {
            let path = f.first.join("sample.bin");
            let modified = fs::metadata(&path).unwrap().modified().unwrap();
            fs::write(&path, b"tampered").unwrap();
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(modified)
                .unwrap();
        }
        engine.drain();
        let task = &engine.book.tasks[0];
        assert_eq!(
            task.retained,
            Some(if strip {
                Issue::Unmarked
            } else {
                Issue::Verification
            })
        );
        assert_eq!(task.places[0].output.as_ref().unwrap().marked, !strip);
        assert_eq!(fs::read(f.file()).unwrap(), b"complete");
        assert_eq!(fs::read(f.other.join("sample.bin")).unwrap(), b"complete");
    }
}

#[test]
fn pause_cancel_space_failure_and_retry_are_per_destination() {
    let f = Fixture::new();
    let mut engine = f.engine(true);
    let blocked = f._dir.path().join("missing").join("leaf");
    let item = f.download(vec![f.first.clone(), blocked, f.other.clone()]);
    let id = item.id;
    engine.accept(item).unwrap();
    engine.apply(id, None, Action::Pause).unwrap();
    engine.drain();
    assert!(!f.first.exists());
    engine.apply(id, Some(0), Action::Resume).unwrap();
    engine.volumes = Box::new(Drives(f.drives().0, 0));
    engine.drain();
    assert_eq!(engine.book.tasks[0].places[0].issue, Some(Issue::NoSpace));
    assert_eq!(fs::read_dir(&f.first).unwrap().count(), 0);
    engine.volumes = Box::new(f.drives());
    engine.apply(id, None, Action::Resume).unwrap();
    engine.drain();
    assert_eq!(engine.book.tasks[0].places[1].issue, Some(Issue::Folder));
    assert!(f.other.join("sample.bin").is_file());
    engine.apply(id, Some(1), Action::Cancel).unwrap();
    engine.apply(id, Some(0), Action::Retry).unwrap();
    engine.drain();
    assert!(!f.file().exists());
    assert_eq!(engine.book.tasks[0].places[1].phase, Phase::Cancelled);
    assert_eq!(fs::read_dir(&f.other).unwrap().count(), 1);
}

#[test]
fn changed_unrecyclable_or_missing_original_are_safe_on_undo() {
    for case in 0..5 {
        let f = Fixture::new();
        let mut engine = f.engine(false);
        engine
            .accept(f.download(vec![f.first.clone(), f.other.clone()]))
            .unwrap();
        engine.drain();
        let copy = f.other.join("sample.bin");
        let main = f.first.join("sample.bin");
        match case {
            0 => fs::write(&copy, b"changed").unwrap(),
            1 => f.bin.refuse.store(true, Ordering::Release),
            2 => fs::write(&main, b"new owner").unwrap(),
            4 => {
                let modified = fs::metadata(&copy).unwrap().modified().unwrap();
                fs::write(&copy, b"tampered").unwrap();
                fs::File::options()
                    .write(true)
                    .open(&copy)
                    .unwrap()
                    .set_modified(modified)
                    .unwrap();
            }
            _ => fs::rename(&main, f.first.join("elsewhere")).unwrap(),
        }
        engine.undo();
        assert!(copy.is_file());
        let task = &engine.book.tasks[0];
        assert_eq!(
            task.places[1].issue,
            Some(match case {
                0 | 4 => Issue::ChangedCopy,
                1 => Issue::Recycle,
                _ => Issue::Restore,
            })
        );
        if case == 2 {
            assert_eq!(fs::read(main).unwrap(), b"new owner");
        }
        assert_eq!(f.file().is_file(), case < 2 || case == 4);
    }
}

#[test]
fn expired_history_drops_only_finished_rows_and_corrupt_history_is_inert() {
    let f = Fixture::new();
    let mut engine = f.engine(false);
    engine.accept(f.download(vec![f.first.clone()])).unwrap();
    engine.drain();
    engine.book.tasks[0].ended = Some(journal::now() - 8 * 86400);
    engine.accept(f.download(vec![f.other.clone()])).unwrap();
    engine.persist().unwrap();
    drop(engine);
    let engine = f.engine(false);
    assert_eq!(engine.book.tasks.len(), 1);
    assert!(engine.book.tasks[0].ended.is_none());
    drop(engine);
    fs::write(f.paths.download_tasks(), b"bad json").unwrap();
    let engine = f.engine(false);
    assert!(engine.book.tasks.is_empty());
    assert!(f.file().exists() && f.first.join("sample.bin").exists());
}

#[test]
fn prefer_original_mount_then_unique_serial_even_if_letter_reused() {
    for case in 0..6 {
        let f = Fixture::new();
        let dest = f.other.join("out");
        let mut engine = f.engine(false);
        let local = (f.root.clone(), Some(1));
        let old = (f.other.clone(), Some(2));
        let online = [local.clone(), old.clone()].into();
        engine.book.resolve(&dest, &online).unwrap();
        engine.roots = [local.clone()].into();
        engine.volumes = Box::new(Drives(engine.roots.clone(), u64::MAX));
        engine
            .accept(f.download(vec![f.root.clone(), dest.clone()]))
            .unwrap();
        engine.drain();
        assert_eq!(engine.book.tasks[0].places[1].phase, Phase::Offline);
        drop(engine);
        let new_root = f.first.clone();
        fs::create_dir(&new_root).unwrap();
        fs::create_dir(&f.other).unwrap();
        let mut drives: volume::Roots = [local, (new_root.clone(), Some(2))].into();
        match case {
            1 | 5 => {
                drives.insert(f.other.clone(), Some(3));
                if case == 5 {
                    drives.remove(&new_root);
                }
            }
            2 => {
                drives.insert(f.other.clone(), Some(2));
            }
            3 => {
                drives.insert(f.other.clone(), None);
            }
            4 => fs::write(f.file(), b"updated").unwrap(),
            _ => {}
        }
        let monitor = Monitor::start(f.root.clone(), f.paths.clone(), Rules::default()).unwrap();
        let mut engine = Engine::new(
            f.paths.clone(),
            monitor,
            f.bin.clone(),
            Arc::new(Shared::new(|| {})),
            Box::new(Drives(drives, u64::MAX)),
            7,
        )
        .unwrap();
        engine.refresh(&Rules::default()).unwrap();
        engine.drain();
        let backup = new_root.join("out").join("sample.bin");
        assert_eq!(backup.exists(), matches!(case, 0 | 1 | 3));
        assert_eq!(dest.exists(), case == 2);
        let issue = engine.book.tasks[0].places[1].issue;
        match case {
            0 | 1 | 3 => {
                engine.refresh(&Rules::default()).unwrap();
                engine.drain();
                assert_eq!(fs::read_dir(backup.parent().unwrap()).unwrap().count(), 1);
                assert_eq!(fs::read(backup).unwrap(), b"complete");
            }
            2 => assert!(dest.join("sample.bin").is_file()),
            4 => assert_eq!(issue, Some(Issue::SourceChanged)),
            _ => {
                assert_eq!(issue, Some(Issue::WrongVolume));
                engine
                    .command(Command::Reselect(dest.clone()), &mut Rules::default())
                    .unwrap();
                engine.drain();
                assert!(dest.join("sample.bin").exists());
            }
        }
    }
}

#[test]
fn rename_precedes_a_queued_copy_and_whole_task_cancel_survives_restart() {
    let f = Fixture::new();
    let mut engine = f.engine(false);
    let item = f.download(vec![f.root.clone(), f.first.clone()]);
    let first = item.id;
    engine.accept(item).unwrap();
    let next = f.root.join("next.bin");
    fs::write(&next, b"next").unwrap();
    let file = files::OpenFile::open(&next).unwrap();
    engine
        .accept(Download {
            path: next.clone(),
            id: file.id,
            size: 4,
            modified: file.stamp.modified,
            marked: false,
            site: "portal.test".into(),
            rule: crate::Rule::new("portal.test", vec![f.other.clone()], true).unwrap(),
        })
        .unwrap();
    drop(file);
    engine.step().unwrap();
    assert!(f.other.join("next.bin").exists());
    assert!(!f.first.exists());
    engine.apply(first, None, Action::Cancel).unwrap();
    drop(engine);
    let mut engine = f.engine(false);
    engine.drain();
    assert!(!f.first.exists());
}

#[test]
fn service_wakes_once_until_read_and_rejects_a_second_owner() {
    let f = Fixture::new();
    let mut rules = Rules::default();
    rules
        .add(crate::Rule::new("portal.test", vec![f.first.clone()], true).unwrap())
        .unwrap();
    let (tx, rx) = mpsc::channel();
    let start = || {
        let tx = tx.clone();
        Service::start_on(
            f.root.clone(),
            f.paths.clone(),
            rules.clone(),
            7,
            f.bin.clone(),
            Arc::new(Shared::new(move || {
                let _ = tx.send(());
            })),
            Box::new(f.drives()),
        )
    };
    let service = start().unwrap();
    assert_eq!(start().err().unwrap().kind(), io::ErrorKind::AlreadyExists);
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    let item = f.download(vec![f.first.clone()]);
    let limit = Instant::now() + Duration::from_secs(12);
    while !f.first.join("sample.bin").exists() {
        assert!(Instant::now() < limit);
        thread::sleep(Duration::from_millis(20));
    }
    assert!(rx.try_recv().is_err());
    let mut event = service.snapshot().1;
    while event.is_empty() {
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        event = service.snapshot().1;
    }
    assert!(matches!(event.first(), Some(Event::Completed(s)) if s.id == item.id));
    service.control(item.id, None, Action::Undo).unwrap();
    loop {
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        if service
            .snapshot()
            .1
            .iter()
            .any(|e| matches!(e, Event::Completed(t) if t.restore.is_some()))
        {
            break;
        }
    }
    service.shutdown().unwrap();
    assert!(f.file().exists());
    start().unwrap().shutdown().unwrap();
}

#[test]
fn source_change_before_publication_discards_the_partial_copy() {
    let f = Fixture::new();
    let mut engine = f.engine(true);
    engine.accept(f.download(vec![f.first.clone()])).unwrap();
    engine.test.change_source = true;
    engine.drain();
    assert_eq!(
        engine.book.tasks[0].places[0].issue,
        Some(Issue::SourceChanged)
    );
    assert_eq!(fs::read(f.file()).unwrap(), b"modified during transfer");
    assert_eq!(fs::read_dir(&f.first).unwrap().count(), 0);
}

#[test]
fn disappearing_destination_during_copy_is_rechecked_on_notification() {
    unplug_during_copy(None);
}

#[test]
fn unlisted_copy_error_on_removed_volume_recovers() {
    unplug_during_copy(Some(1117));
}

fn unplug_during_copy(error: Option<u32>) {
    struct Removable(Arc<AtomicBool>, PathBuf);
    impl volume::Volumes for Removable {
        fn serial(&self, root: &Path) -> Option<u32> {
            (self.0.load(Ordering::Acquire) && root == self.1).then_some(1)
        }
        fn roots(&self) -> volume::Roots {
            if !self.0.load(Ordering::Acquire) {
                return volume::Roots::new();
            }
            [(self.1.clone(), Some(1))].into()
        }
    }
    let f = Fixture::new();
    let mut engine = f.engine(true);
    let online = Arc::new(AtomicBool::new(true));
    engine.volumes = Box::new(Removable(online.clone(), f._dir.path().to_owned()));
    let switch = online.clone();
    engine.test.copy_error = error;
    engine.test.during_copy = Some(Box::new(move |_| switch.store(false, Ordering::Release)));
    engine.accept(f.download(vec![f.first.clone()])).unwrap();
    engine.drain();
    assert!(f.file().is_file());
    assert_eq!(engine.book.tasks[0].places[0].phase, Phase::Offline);
    assert_eq!(fs::read_dir(&f.first).unwrap().count(), 0);
    engine.test.during_copy = None;
    engine.test.copy_error = None;
    online.store(true, Ordering::Release);
    engine.refresh(&Rules::default()).unwrap();
    engine.drain();
    assert!(!f.file().exists());
    assert_eq!(fs::read(f.first.join("sample.bin")).unwrap(), b"complete");
}

#[test]
fn stop_during_a_large_copy_cleans_and_queues_for_restart() {
    let f = Fixture::new();
    let mut engine = f.engine(true);
    let item = f.download(vec![f.first.clone()]);
    fs::write(f.file(), vec![9; 8 * 1024 * 1024]).unwrap();
    let checked = files::OpenFile::open(&f.file()).unwrap();
    engine
        .accept(Download {
            size: checked.stamp.size,
            modified: checked.stamp.modified,
            ..item
        })
        .unwrap();
    drop(checked);
    let (entered, wait) = mpsc::channel();
    engine.test.during_copy = Some(Box::new(move |control| {
        let _ = entered.send(());
        let limit = Instant::now() + Duration::from_secs(5);
        while !control.cancelled() && Instant::now() < limit {
            thread::sleep(Duration::from_millis(1));
        }
    }));
    let shared = engine.shared.clone();
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || engine.run(rx, Rules::default()));
    let service = Service {
        tx,
        shared,
        worker: Some(worker),
    };
    wait.recv_timeout(Duration::from_secs(10)).unwrap();
    let started = Instant::now();
    service.shutdown().unwrap();
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(
        Book::load(&f.paths).unwrap().tasks[0].places[0].phase,
        Phase::Waiting
    );
    assert!(f.file().is_file());
    assert_eq!(fs::read_dir(&f.first).unwrap().count(), 0);
    let mut engine = f.engine(true);
    engine.drain();
    assert_eq!(
        fs::metadata(f.first.join("sample.bin")).unwrap().len(),
        8 * 1024 * 1024
    );
}

#[test]
fn restored_cross_volume_identity_is_ignored_after_monitor_restart() {
    let f = Fixture::new();
    let mut engine = f.engine(true);
    let item = f.download(vec![f.first.clone()]);
    let mut rules = Rules::default();
    rules.add(item.rule.clone()).unwrap();
    engine.accept(item).unwrap();
    engine.drain();
    engine.undo();
    drop(engine);
    let monitor = Monitor::start(f.root.clone(), f.paths.clone(), rules).unwrap();
    assert!(monitor
        .downloads
        .recv_timeout(Duration::from_secs(2))
        .is_err());
    assert_eq!(fs::read(f.file()).unwrap(), b"complete");
}
